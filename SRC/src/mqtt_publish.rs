// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
use apk_plugin_runner::presence;
use apkaudio_contracts::device_publish::Sighting;
use apkaudio_contracts::device_record::{
    DeviceRecordExtra, DeviceRecordExtraMidi, DeviceRecordExtraMidiDirection,
    DeviceRecordExtraMidiPortsItem, DeviceRecordExtraMidiPortsItemDirection,
};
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
/// in `config.ini` is what starts the tracker (the runner reads it). The
/// identity came back in contracts 0.5.0 as the runner's own retained
/// `Discovery/midi/{id}/record`, written only when its shape changes, with
/// `extra.midi` naming the port's slots ([`port_sighting`], ROAD-3437 step 3).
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
        apk_plugin_runner::loopback::published(client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes()).is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "input".as_bytes()).is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "").is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[3].clone(), QoS::AtLeastOnce, true, apkaudio_contracts::presence::ONLINE_NOW.as_bytes()).is_ok());
        count += 4;
    }

    // Publish Outputs
    for (i, name) in outputs.iter().enumerate() {
        println!("     ✅ Identified & Published Output: {}", name);
        let topics = port_attribute_topics(base_topic, false, i);
        apk_plugin_runner::loopback::published(client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes()).is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "output".as_bytes()).is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "").is_ok());
        apk_plugin_runner::loopback::published(client.publish(topics[3].clone(), QoS::AtLeastOnce, true, apkaudio_contracts::presence::ONLINE_NOW.as_bytes()).is_ok());
        count += 4;
    }

    // The presence half: the same sightings the periodic re-sighting says.
    resight(base_topic, &inputs, &outputs);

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
            apk_plugin_runner::loopback::published(client.publish(topic, QoS::AtLeastOnce, true, Vec::new()).is_ok());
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
            presence::gone(&port_sighting(&name, &[]).device_id());
        }
    }

    println!("   📡 [MIDI AGENT] Published {} attributes to {}", count, base_topic);
    
    // allow a brief moment for flush before dropping client
    std::thread::sleep(Duration::from_millis(500));
    finished.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = client.disconnect();
    Ok(())
}

/// Every `(direction, Dev{n})` slot `name` holds in the current port lists,
/// inputs before outputs, each in enumeration order.
pub fn ports_of(name: &str, inputs: &[String], outputs: &[String]) -> Vec<DeviceRecordExtraMidiPortsItem> {
    let slot = |direction, list: &[String]| {
        list.iter()
            .enumerate()
            .filter(|(_, n)| n.as_str() == name)
            .map(|(i, _)| DeviceRecordExtraMidiPortsItem { direction, port_index: i as i64 })
            .collect::<Vec<_>>()
    };
    let mut out = slot(DeviceRecordExtraMidiPortsItemDirection::Input, inputs);
    out.extend(slot(DeviceRecordExtraMidiPortsItemDirection::Output, outputs));
    out
}

/// One MIDI port NAME as a presence sighting. Identity is the NAME (see
/// `departed_names`), so `ports` is every slot that name holds right now —
/// [`ports_of`] — and the record is the same whichever slot is sighting it.
///
/// THE RECORD IS THE ENGINE'S ONLY SOURCE (ROAD-3437 step 3): its MIDI table
/// is built from `Discovery/midi/{id}/record`, re-creating the row key
/// `{Input|Output}/Dev{portIndex}` from `extra.midi` and the row name from
/// `address`. The record's fingerprint covers class, notes and extra, so a
/// name that is both an input and an output must NOT say "Source" from one
/// slot and "Destination" from the other — that would rewrite the record on
/// every pass. Direction words therefore come from the whole set: input only
/// → `MIDI Source`, output only → `MIDI Destination`, both → `MIDI Interface`
/// (which `element.rs::KEYWORDS` on the NMOS bridge reads as both ways).
/// `direction` / `portIndex` name the first slot, input before output.
///
/// An empty `ports` is a sighting good for its device id only (a departure).
pub fn port_sighting(name: &str, ports: &[DeviceRecordExtraMidiPortsItem]) -> Sighting {
    use DeviceRecordExtraMidiPortsItemDirection::{Input, Output};
    let has = |d| ports.iter().any(|p| p.direction == d);
    let (class, notes) = match (has(Input), has(Output)) {
        (true, true) => ("MIDI Interface", "MIDI input and output port"),
        (false, true) => ("MIDI Destination", "MIDI output port"),
        _ => ("MIDI Source", "MIDI input port"),
    };
    let sighting = Sighting::new("midi", name).class(class).made_by("-", name).notes(notes);
    let Some(first) = ports.first() else {
        return sighting;
    };
    let direction = match first.direction {
        Input => DeviceRecordExtraMidiDirection::Input,
        Output => DeviceRecordExtraMidiDirection::Output,
    };
    sighting.extra(DeviceRecordExtra {
        midi: Some(DeviceRecordExtraMidi { direction, port_index: first.port_index, ports: ports.to_vec() }),
        ..Default::default()
    })
}

/// Every slot of the current port set as `(sighting, attribute prefix)`,
/// inputs then outputs. Both slots of one name carry the identical sighting,
/// because the set of slots is computed per name BEFORE anything is sighted.
pub fn port_sightings(base_topic: &str, inputs: &[String], outputs: &[String]) -> Vec<(Sighting, String)> {
    let mut out = Vec::new();
    for (is_input, list) in [(true, inputs), (false, outputs)] {
        for (i, name) in list.iter().enumerate() {
            out.push((port_sighting(name, &ports_of(name, inputs, outputs)), port_prefix(base_topic, is_input, i)));
        }
    }
    out
}

/// Sight every current port through presence. Called on each port-set change
/// by [`publish_devices_mqtt`] and on a timer by the bridge
/// ([`RESIGHT_EVERY`]): the engine judges a port alive only while its
/// `…/verified` proof is younger than 3 × the verify period, and the runner
/// restates that proof only on a sighting. An unchanged port costs a map
/// lookup — no record, no leaf is rewritten.
pub fn resight(base_topic: &str, inputs: &[String], outputs: &[String]) {
    for (sighting, prefix) in port_sightings(base_topic, inputs, outputs) {
        presence::seen(&sighting, Some(&prefix));
    }
}

/// How often the bridge re-sights its ports while the set is unchanged:
/// inside the 60 s verify period `presence_inactive_after_s = 0` gives.
pub const RESIGHT_EVERY: Duration = Duration::from_secs(30);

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
        let one = vec!["Fireface".to_string()];
        let both = port_sightings(BASE, &one, &one);
        assert_eq!(both[0].0.device_id(), both[1].0.device_id());
        assert_eq!(both[0].0.device_id(), port_sighting("Fireface", &[]).device_id());
        let topic = both[0].0.topic().expect("a legal topic");
        assert!(topic.starts_with("APK.audio/Discovery/midi/"), "{topic}");
    }

    /// The link prefix is the attribute prefix, leaf-less.
    #[test]
    fn the_presence_link_hangs_under_the_port_attribute_prefix() {
        assert_eq!(port_prefix(BASE, true, 1), format!("{BASE}/Input/Dev1"));
        assert!(port_attribute_topics(BASE, false, 0)[0].starts_with(&port_prefix(BASE, false, 0)));
    }

    /// A name that is both an input and an output is ONE record, and both of
    /// its slots sight it identically — class, notes and extra — so the
    /// record never flip-flops between them.
    #[test]
    fn a_bidirectional_name_is_one_identical_record_from_both_slots() {
        let inputs = vec!["Keystation".to_string(), "Fireface".to_string()];
        let outputs = vec!["Fireface".to_string()];
        let all = port_sightings(BASE, &inputs, &outputs);
        assert_eq!(all.len(), 3);
        let (from_input, input_prefix) = &all[1];
        let (from_output, output_prefix) = &all[2];
        assert_eq!(format!("{from_input:?}"), format!("{from_output:?}"), "the two slots disagree");
        assert_eq!(input_prefix, &format!("{BASE}/Input/Dev1"));
        assert_eq!(output_prefix, &format!("{BASE}/Output/Dev0"));
        assert_eq!(from_input.device_class, "MIDI Interface");
        let midi = from_input.extra.as_ref().and_then(|e| e.midi.clone()).expect("extra.midi");
        assert_eq!(midi.direction, DeviceRecordExtraMidiDirection::Input);
        assert_eq!(midi.port_index, 1, "the first slot is the input's Dev1");
        assert_eq!(
            midi.ports,
            vec![
                DeviceRecordExtraMidiPortsItem { direction: DeviceRecordExtraMidiPortsItemDirection::Input, port_index: 1 },
                DeviceRecordExtraMidiPortsItem { direction: DeviceRecordExtraMidiPortsItemDirection::Output, port_index: 0 },
            ]
        );
        // And the record, minus lastSeen, is the same text from either slot.
        use apkaudio_contracts::device_publish::fingerprint;
        assert_eq!(
            fingerprint(&from_input.record_since(1, 1).unwrap()),
            fingerprint(&from_output.record_since(1, 2).unwrap())
        );
    }

    /// One-way ports keep their direction words and name their only slot.
    #[test]
    fn one_way_ports_name_their_only_slot() {
        let inputs = vec!["Keystation".to_string()];
        let outputs = vec!["Synth".to_string()];
        let all = port_sightings(BASE, &inputs, &outputs);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0.device_class, "MIDI Source");
        assert_eq!(all[1].0.device_class, "MIDI Destination");
        let out = all[1].0.extra.as_ref().and_then(|e| e.midi.clone()).expect("extra.midi");
        assert_eq!((out.direction, out.port_index), (DeviceRecordExtraMidiDirection::Output, 0));
        assert_eq!(out.ports.len(), 1);
        assert_eq!(all[1].0.address, "Synth");
        assert!(port_sightings(BASE, &[], &[]).is_empty());
    }
}
