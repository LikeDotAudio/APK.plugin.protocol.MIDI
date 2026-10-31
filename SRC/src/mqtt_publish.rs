// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
use apk_plugin_runner::presence;
use apkaudio_contracts::device_publish::Sighting;
use apk_plugin_runner::session::{Session, paced};
use rumqttc::QoS;
use std::time::Duration;

/// Every retained attribute topic the port at `index` owns, in publish order.
///
/// One place, so what is published and what is retracted cannot drift: a
/// retraction that misses a leaf leaves a half-deleted device on the bus, which
/// reads worse than the whole one.
pub fn port_attribute_topics(base_topic: &str, is_input: bool, index: usize) -> Vec<String> {
    let prefix = format!(
        "{}/{}/Dev{}",
        base_topic.trim_end_matches('/'),
        if is_input { "Input" } else { "Output" },
        index
    );
    vec![
        format!("{prefix}/name"),
        format!("{prefix}/type"),
        format!("{prefix}/{}", if is_input { "Read" } else { "Write" }),
        // `-1` while the port is enumerated (`apkaudio_contracts::presence`).
        // The port's panel reads it: retracted (empty), it reads not-online
        // and the runner empties the panel, which a steady retained port that
        // is never restated could not get from silence.
        format!("{prefix}/last_online"),
    ]
}

/// The attribute topics to CLEAR when a port set shrinks, in publish order.
///
/// RETRACTION IS A ZERO-LENGTH RETAINED PAYLOAD, which is the MQTT way to
/// delete a retained topic and the only one the Discovered table needs no code
/// to understand — it reads `.../name` and a topic that is gone is a row that
/// is gone. The presence half answers the same question its own way — the
/// port's `Discovery/midi/{id}` document gets a `lastOffline` stamp — because
/// status keeps history and a vanished row there would be a hole rather than a
/// fact. PLAN-1100.01 step 1: the two halves DO want different answers, and
/// these are they.
///
/// Indices only, never names: `Dev{n}` is enumeration order, so shrinking from
/// two ports to one means `Dev1` no longer exists whatever it used to be
/// called, and `Dev0` is republished with today's first port.
pub fn retraction_topics(
    base_topic: &str,
    previous: (usize, usize),
    current: (usize, usize),
) -> Vec<String> {
    let mut out = Vec::new();
    for i in current.0..previous.0 {
        out.extend(port_attribute_topics(base_topic, true, i));
    }
    for i in current.1..previous.1 {
        out.extend(port_attribute_topics(base_topic, false, i));
    }
    out
}

/// The port names that were in `previous` and are not in `current`.
///
/// By NAME, not by index — this is the presence half, which is keyed on the
/// name, so a port that merely moved from `Dev1` to `Dev0` has not gone
/// anywhere and must not be reported as departed.
pub fn vanished_ports<'a>(previous: &'a [String], current: &[String]) -> Vec<&'a String> {
    previous.iter().filter(|n| !current.contains(n)).collect()
}

/// The names that left the WHOLE port set — inputs and outputs together.
///
/// ONE PRESENCE DOCUMENT PER NAME, NOT PER DIRECTION. The D2 id of a MIDI port
/// is derived from its name alone (no serial), so an interface that shows up as
/// `Keystation 88 MIDI 1` on both sides is ONE `Discovery/midi/{id}` topic. A
/// departure is therefore said only when the name is gone from both sides —
/// otherwise unplugging an output-only cable from a two-way interface would
/// stamp the still-present input offline.
pub fn departed_names(
    previous: (&[String], &[String]),
    current: (&[String], &[String]),
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in previous.0.iter().chain(previous.1.iter()) {
        let still_here = current.0.contains(name) || current.1.contains(name);
        if !still_here && !out.contains(name) {
            out.push(name.clone());
        }
    }
    out
}

/// The attribute-topic prefix of one port: what the presence link hangs under.
pub fn port_prefix(base_topic: &str, is_input: bool, index: usize) -> String {
    format!(
        "{}/{}/Dev{}",
        base_topic.trim_end_matches('/'),
        if is_input { "Input" } else { "Output" },
        index
    )
}

/// Publish the ports twice: as the retained attribute topics the Discovered
/// table draws, and as one PRESENCE document per port name, through
/// `apk_plugin_runner::presence` (PLAN-3318.01).
///
/// THE v1 `DeviceRecord` IS GONE FROM THIS CRATE. It rewrote the whole record —
/// make, class, notes, `extra.midi`, `lastSeen` — at `Discovery/midi/{id}` on
/// every change, which is the "discovery information in the database" the
/// owner ruled out on 2026-09-17: that topic now carries status only
/// (`lastOnline` / `lastOffline` / `lastDiscovered`), written by the tracker
/// on a transition and never on a steady bench. Direction and index stay where
/// they always were, on the attribute topics below. `presence_protocols = midi`
/// in `config.ini` is what starts the tracker (the runner reads it).
///
/// IDENTITY IS THE PORT NAME, NOT `Dev{n}`. The index is enumeration order and
/// it moves the moment a class-compliant interface is unplugged — every port
/// after it would be renamed, and the registry would show the whole rack
/// changing because one cable came out. The name is what ALSA reports and what
/// a person recognises.
///
/// THE INDEX IS RULED AS ENUMERATION ORDER AND IS KEPT HONEST BY REPUBLISHING,
/// not by moving the attribute topics onto the port name. PLAN-1100.01 offered
/// both; this is the one that leaves the Discovered table's topic shape alone.
/// Every change republishes EVERY surviving port, so `Dev0` always carries
/// whatever is first today, and every index the set no longer reaches is
/// retracted — so a renumbering can never leave a stale index standing beside
/// the ports that moved. The presence half is unaffected: it is keyed on the
/// name, and each index's `presence_topic` link is re-said when a different
/// port lands on it.
///
/// `previous` is the port set this one is replacing, `None` on the first
/// publish of a process. It is what makes retraction possible at all: a
/// publisher handed only the new set cannot name what went away, which is why
/// an unplugged keyboard stayed advertised for ever.
pub fn publish_devices_mqtt(
    broker_ip: &str,
    port: u16,
    base_topic: &str,
    inputs: Vec<String>,
    outputs: Vec<String>,
    previous: Option<(Vec<String>, Vec<String>)>,
) -> Result<(), String> {
    // THE RUNNER'S SESSION (audit 2026-10-30): client id, credentials and
    // keep-alive decided once, for every agent. The id is unique per node AND
    // per process (`apk-midi-scanner-<node>-<pid>-<nonce>`), which retires the
    // collision below by construction as well as by the drain's end.
    let session = Session::new("midi", "scanner").to(broker_ip, port).capacity(10);
    let label = session.label();
    let (client, mut connection) = session.connect();

    // THE DRAIN MUST END WHEN THIS FUNCTION DOES. A rumqttc event loop never
    // stops yielding: it holds a sender to its own request queue, so dropping
    // `client` does not close it, and a connection the broker drops is simply
    // reconnected. Every call used to leave one of these behind, all sharing
    // the client id `apkaudio-midi-scanner` — and a broker that sees a second
    // client with the same id closes the first, which reconnects and closes the
    // second. Sixteen of them were measured on 2026-09-17 (PLAN-3319.01) taking
    // turns about 126 times a second on Storage-Broker. `finished` is raised
    // after the flush below and the disconnect's own event is what lets the
    // loop see it. Paced by `broker_backoff` through the session's `paced`.
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let running = finished.clone();
    std::thread::spawn(move || {
        for _ in paced(&label, &mut connection) {
            if running.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
        }
    });

    let mut count = 0;
    
    // Publish Inputs
    for (i, name) in inputs.iter().enumerate() {
        println!("     ✅ Identified & Published Input: {}", name);
        let topics = port_attribute_topics(base_topic, true, i);
        let _ = client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes());
        let _ = client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "input".as_bytes());
        let _ = client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "");
        let _ = client.publish(topics[3].clone(), QoS::AtLeastOnce, true, apkaudio_contracts::presence::ONLINE_NOW.as_bytes());
        count += 4;
        presence::seen(&port_sighting(name, true), Some(&port_prefix(base_topic, true, i)));
    }

    // Publish Outputs
    for (i, name) in outputs.iter().enumerate() {
        println!("     ✅ Identified & Published Output: {}", name);
        let topics = port_attribute_topics(base_topic, false, i);
        let _ = client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes());
        let _ = client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "output".as_bytes());
        let _ = client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "");
        let _ = client.publish(topics[3].clone(), QoS::AtLeastOnce, true, apkaudio_contracts::presence::ONLINE_NOW.as_bytes());
        count += 4;
        presence::seen(&port_sighting(name, false), Some(&port_prefix(base_topic, false, i)));
    }

    // RETRACT WHAT WENT AWAY. Nothing in this crate ever did, so a keyboard in
    // its case stayed advertised for as long as the broker kept its retained
    // topics — which is for ever. PLAN-1100.01.
    if let Some((prev_inputs, prev_outputs)) = previous {
        for topic in retraction_topics(base_topic, (prev_inputs.len(), prev_outputs.len()),
                                       (inputs.len(), outputs.len())) {
            println!("     🧹 Retracted: {}", topic);
            // Zero-length AND retained: an empty payload with `retain` clears
            // the broker's copy. Sent without retain it would be an ordinary
            // empty message and the stale one would still be there.
            let _ = client.publish(topic, QoS::AtLeastOnce, true, Vec::new());
            count += 1;
        }
        // The index a port no longer reaches loses its presence link too, or a
        // `…/Dev1/presence_topic` leaf would outlive the Dev1 it described.
        for i in inputs.len()..prev_inputs.len() {
            presence::unlink(&port_prefix(base_topic, true, i));
        }
        for i in outputs.len()..prev_outputs.len() {
            presence::unlink(&port_prefix(base_topic, false, i));
        }
        // The presence half, by NAME: a port that merely changed index has not
        // gone anywhere, and one still present on the other side has not either.
        for name in departed_names((&prev_inputs, &prev_outputs), (&inputs, &outputs)) {
            println!("     🧹 Departed: {}", name);
            presence::gone(&port_sighting(&name, true).device_id());
        }
    }

    println!("   📡 [MIDI AGENT] Published {} attributes to {}", count, base_topic);
    
    // allow a brief moment for flush before dropping client
    std::thread::sleep(Duration::from_millis(500));
    finished.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = client.disconnect();
    Ok(())
}

/// One MIDI port as a presence sighting. Identity is the NAME (see
/// `departed_names`); the class and make are carried for the D2 id derivation
/// only — the tracker publishes none of them.
///
/// The class still carries the direction word, because `element.rs::KEYWORDS`
/// on the NMOS bridge side reads it off the attribute tree, and a sighting
/// that disagreed with the tree would be a second opinion about one port.
pub fn port_sighting(name: &str, is_input: bool) -> Sighting {
    Sighting::new("midi", name)
        .class(if is_input { "MIDI Source" } else { "MIDI Destination" })
        .made_by("-", name)
        .notes(if is_input { "MIDI input port" } else { "MIDI output port" })
}

/// What a shrinking port set does to the retained topics — proved without a broker.
///
/// `publish_devices_mqtt` opens a real MQTT client and sleeps half a second to
/// flush it, so what it publishes cannot be asserted here. The topic derivation
/// and the retraction rule are therefore pure functions, and these are the
/// tests of them. PLAN-1100.01.
#[cfg(test)]
mod retraction_tests {
    use super::*;

    /// The fixture's root — held to the contract's by `the_fixture_root_is_the_contract_s`,
    /// so it is the expected value of `device_root()`, not a second spelling of it.
    const BASE: &str = "APK.audio/System/Protocols/midi/Device";

    #[test]
    fn the_fixture_root_is_the_contract_s() {
        assert_eq!(BASE, crate::device_root());
    }

    /// THE PLAN'S CLOSE CONDITION. Two ports, then one, and the topics the
    /// vanished port owned are named for retraction rather than left standing.
    #[test]
    fn a_two_port_set_shrinking_to_one_retracts_everything_the_vanished_port_owned() {
        let gone = retraction_topics(BASE, (2, 0), (1, 0));
        assert_eq!(
            gone,
            vec![
                format!("{BASE}/Input/Dev1/name"),
                format!("{BASE}/Input/Dev1/type"),
                format!("{BASE}/Input/Dev1/Read"),
                format!("{BASE}/Input/Dev1/last_online"),
            ],
            "the vanished port's topics were not all named: {gone:?}"
        );
        // Every leaf the publisher writes is a leaf the retraction clears —
        // a half-deleted device reads worse than a whole stale one.
        assert_eq!(gone, port_attribute_topics(BASE, true, 1));
        // And the surviving port is not touched.
        assert!(!gone.iter().any(|t| t.contains("Dev0")), "{gone:?}");
    }

    /// The case the orchestrator's callback used to return early on: everything
    /// unplugged. Nothing to publish is not nothing to say.
    #[test]
    fn an_emptied_bench_retracts_every_port_it_used_to_advertise() {
        let gone = retraction_topics(BASE, (1, 2), (0, 0));
        assert_eq!(gone.len(), 12, "{gone:?}");
        assert!(gone.contains(&format!("{BASE}/Input/Dev0/name")), "{gone:?}");
        assert!(gone.contains(&format!("{BASE}/Output/Dev1/Write")), "{gone:?}");
    }

    /// A set that grew, or did not change, retracts nothing.
    #[test]
    fn a_growing_or_unchanged_set_retracts_nothing() {
        assert!(retraction_topics(BASE, (1, 1), (3, 2)).is_empty());
        assert!(retraction_topics(BASE, (2, 2), (2, 2)).is_empty());
    }

    /// An output's third leaf is `Write` and an input's is `Read`, and the
    /// retraction knows the difference because it asks the same function the
    /// publisher does.
    #[test]
    fn the_direction_decides_the_third_leaf_on_both_sides_of_the_publish() {
        assert!(port_attribute_topics(BASE, true, 0)[2].ends_with("/Read"));
        assert!(port_attribute_topics(BASE, false, 0)[2].ends_with("/Write"));
        // A trailing slash on the base is absorbed, as the publisher always did.
        assert_eq!(
            port_attribute_topics("a/b/", true, 4)[0],
            "a/b/Input/Dev4/name"
        );
    }

    /// The presence half is keyed on the NAME, so a port that only moved index
    /// has not gone anywhere.
    ///
    /// Unplug the first of two interfaces and what was `Dev1` becomes `Dev0`.
    /// The attribute topics are retracted by index — `Dev1` is genuinely no
    /// longer a thing — but the presence document for the surviving port must not be
    /// stamped offline just because its index moved under it.
    #[test]
    fn a_port_that_only_changed_index_is_not_reported_as_removed() {
        let previous = vec!["Keystation".to_string(), "Fireface".to_string()];
        let current = vec!["Fireface".to_string()];
        let gone = vanished_ports(&previous, &current);
        assert_eq!(gone, vec![&"Keystation".to_string()], "{gone:?}");
        // The attribute side still retracts an index, because Dev1 is gone.
        assert_eq!(retraction_topics(BASE, (2, 0), (1, 0)).len(), 4);
    }

    /// A two-way interface that loses only its output has not departed: its
    /// name is one presence document, and the input still holds it up.
    #[test]
    fn a_name_still_present_on_the_other_side_has_not_departed() {
        let both = vec!["Keystation".to_string()];
        let none: Vec<String> = Vec::new();
        assert!(departed_names((&both, &both), (&both, &none)).is_empty());
        assert_eq!(departed_names((&both, &both), (&none, &none)), vec!["Keystation".to_string()]);
    }

    /// Input and output of one name are ONE device id — which is why the
    /// departure above is decided over both sides.
    #[test]
    fn input_and_output_of_one_name_share_a_presence_topic() {
        assert_eq!(port_sighting("Fireface", true).device_id(), port_sighting("Fireface", false).device_id());
        let topic = port_sighting("Fireface", true).topic().expect("a legal topic");
        assert!(topic.starts_with("APK.audio/Discovery/midi/"), "{topic}");
    }

    /// The link prefix is the attribute prefix, leaf-less.
    #[test]
    fn the_presence_link_hangs_under_the_port_attribute_prefix() {
        assert_eq!(port_prefix(BASE, true, 1), format!("{BASE}/Input/Dev1"));
        assert!(port_attribute_topics(BASE, false, 0)[0].starts_with(&port_prefix(BASE, false, 0)));
    }
}
