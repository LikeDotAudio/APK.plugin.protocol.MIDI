// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
use apkaudio_contracts::device_publish::{Register, Sighting};
use apkaudio_contracts::device_record::{
    DeviceRecordExtra, DeviceRecordExtraMidi, DeviceRecordExtraMidiDirection, DeviceRecordStatus,
};
use rumqttc::{Client, MqttOptions, QoS};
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
    ]
}

/// The attribute topics to CLEAR when a port set shrinks, in publish order.
///
/// RETRACTION IS A ZERO-LENGTH RETAINED PAYLOAD, which is the MQTT way to
/// delete a retained topic and the only one the Discovered table needs no code
/// to understand — it reads `.../name` and a topic that is gone is a row that
/// is gone. The `DeviceRecord` half answers the same question its own way, with
/// `DeviceRecordStatus::Removed`, because a registry keeps history and a
/// vanished row there would be a hole rather than a fact. PLAN-1100.01 step 1:
/// the two halves DO want different answers, and these are they.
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
/// By NAME, not by index — this is the `DeviceRecord` half, which was always
/// keyed on the name, so a port that merely moved from `Dev1` to `Dev0` has not
/// gone anywhere and must not be reported as removed.
pub fn vanished_ports<'a>(previous: &'a [String], current: &[String]) -> Vec<&'a String> {
    previous.iter().filter(|n| !current.contains(n)).collect()
}

/// Publish the ports twice: as the retained attribute topics the Discovered
/// table draws, and as one DeviceRecord each for the registry.
///
/// A MIDI PORT IS A DEVICE HERE, AND THE CONTRACT SAYS SO. `DeviceRecord`
/// carries `extra.midi = {direction, portIndex}` — the schema was written with
/// this protocol in mind, and it is the only `extra` besides VISA's. One
/// interface presenting an in and an out is two ports, and they are addressed
/// separately, controlled separately and fail separately, so they are two rows
/// rather than one device with a hidden pair inside it.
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
/// the ports that moved. The `DeviceRecord` half is unaffected: it was already
/// keyed on the name.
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
    let mut mqttoptions = MqttOptions::new("apkaudio-midi-scanner", broker_ip, port);
    mqttoptions.set_keep_alive(Duration::from_secs(30));
    if let Some((username, password)) = apkaudio_contracts::broker_auth::credentials() {
        mqttoptions.set_credentials(username, password);
    }
    
    let (client, mut connection) = Client::new(mqttoptions, 10);

    // THE DRAIN MUST END WHEN THIS FUNCTION DOES. `drain` runs for as long as
    // its iterator yields, and a rumqttc event loop never stops yielding: it
    // holds a sender to its own request queue, so dropping `client` does not
    // close it, and a connection the broker drops is simply reconnected. Every
    // call used to leave one of these behind, all sharing the client id
    // `apkaudio-midi-scanner` — and a broker that sees a second client with the
    // same id closes the first, which reconnects and closes the second. Sixteen
    // of them were measured on 2026-09-17 (PLAN-3319.01) taking turns about 126
    // times a second on Storage-Broker: 1.3 % of a core in this container for
    // a publish that had finished hours before. `finished` is raised after the
    // flush below and the disconnect's own event is what lets the loop see it.
    let finished = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let running = finished.clone();
    std::thread::spawn(move || {
        apkaudio_contracts::broker_backoff::drain(
            "midi",
            connection
                .iter()
                .take_while(move |_| !running.load(std::sync::atomic::Ordering::Relaxed)),
            |e| matches!(e, rumqttc::ConnectionError::ConnectionRefused(_)),
            |_| {},
        );
    });

    let mut count = 0;
    // This function is called once per scan from a fresh task, so the register
    // starts empty and every port it finds is news. It is here for the topic
    // derivation and the document shape, not to suppress anything.
    let mut discovered = Register::new();
    let now_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0);
    
    // Publish Inputs
    for (i, name) in inputs.iter().enumerate() {
        println!("     ✅ Identified & Published Input: {}", name);
        let topics = port_attribute_topics(base_topic, true, i);
        let _ = client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes());
        let _ = client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "input".as_bytes());
        let _ = client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "");
        count += 3;
        publish_record(&client, &mut discovered, name, i, DeviceRecordExtraMidiDirection::Input,
                       DeviceRecordStatus::Identified, now_ms);
    }

    // Publish Outputs
    for (i, name) in outputs.iter().enumerate() {
        println!("     ✅ Identified & Published Output: {}", name);
        let topics = port_attribute_topics(base_topic, false, i);
        let _ = client.publish(topics[0].clone(), QoS::AtLeastOnce, true, name.as_bytes());
        let _ = client.publish(topics[1].clone(), QoS::AtLeastOnce, true, "output".as_bytes());
        let _ = client.publish(topics[2].clone(), QoS::AtLeastOnce, true, "");
        count += 3;
        publish_record(&client, &mut discovered, name, i, DeviceRecordExtraMidiDirection::Output,
                       DeviceRecordStatus::Identified, now_ms);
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
        // The registry half, by NAME: a port that merely changed index has not
        // gone anywhere.
        for (i, name) in vanished_ports(&prev_inputs, &inputs).into_iter().enumerate() {
            println!("     🧹 Removed from the registry: {}", name);
            publish_record(&client, &mut discovered, name, i, DeviceRecordExtraMidiDirection::Input,
                           DeviceRecordStatus::Removed, now_ms);
        }
        for (i, name) in vanished_ports(&prev_outputs, &outputs).into_iter().enumerate() {
            println!("     🧹 Removed from the registry: {}", name);
            publish_record(&client, &mut discovered, name, i, DeviceRecordExtraMidiDirection::Output,
                           DeviceRecordStatus::Removed, now_ms);
        }
    }

    println!("   📡 [MIDI AGENT] Published {} attributes to {}", count, base_topic);
    
    // allow a brief moment for flush before dropping client
    std::thread::sleep(Duration::from_millis(500));
    finished.store(true, std::sync::atomic::Ordering::Relaxed);
    let _ = client.disconnect();
    Ok(())
}

/// One MIDI port, as the document the NMOS bridge reads.
///
/// The class carries the direction word on purpose: `element.rs::KEYWORDS`
/// infers which way a discovered thing faces from the class string, and a MIDI
/// input is a thing this bench RECEIVES from — so it earns a Sender on the
/// bridge side, and an output earns a Receiver. Saying just "MIDI Port" would
/// leave the one fact the protocol is certain about on the floor.
fn publish_record(
    client: &Client,
    discovered: &mut Register,
    name: &str,
    port_index: usize,
    direction: DeviceRecordExtraMidiDirection,
    status: DeviceRecordStatus,
    now_ms: i64,
) {
    let is_input = matches!(direction, DeviceRecordExtraMidiDirection::Input);
    let sighting = Sighting::new("midi", name)
        .class(if is_input { "MIDI Source" } else { "MIDI Destination" })
        .made_by("-", name)
        .notes(if is_input { "MIDI input port" } else { "MIDI output port" })
        .status(status)
        .extra(DeviceRecordExtra {
            midi: Some(DeviceRecordExtraMidi {
                direction,
                port_index: port_index as i64,
            }),
            visa: None,
        });
    match discovered.observe(&sighting, now_ms) {
        Ok(Some(publication)) => {
            let _ = client.publish(
                publication.topic,
                QoS::AtLeastOnce,
                true,
                publication.payload.into_bytes(),
            );
        }
        Ok(None) => {}
        Err(e) => eprintln!("   ⚠️  [MIDI] {name} not published as a DeviceRecord: {e}"),
    }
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

    const BASE: &str = "APK.audio/System/Protocols/midi/Device";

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
        assert_eq!(gone.len(), 9, "{gone:?}");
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

    /// The registry half is keyed on the NAME, so a port that only moved index
    /// has not gone anywhere.
    ///
    /// Unplug the first of two interfaces and what was `Dev1` becomes `Dev0`.
    /// The attribute topics are retracted by index — `Dev1` is genuinely no
    /// longer a thing — but the DeviceRecord for the surviving port must not be
    /// stamped `removed` just because its index moved under it.
    #[test]
    fn a_port_that_only_changed_index_is_not_reported_as_removed() {
        let previous = vec!["Keystation".to_string(), "Fireface".to_string()];
        let current = vec!["Fireface".to_string()];
        let gone = vanished_ports(&previous, &current);
        assert_eq!(gone, vec![&"Keystation".to_string()], "{gone:?}");
        // The attribute side still retracts an index, because Dev1 is gone.
        assert_eq!(retraction_topics(BASE, (2, 0), (1, 0)).len(), 3);
    }
}
