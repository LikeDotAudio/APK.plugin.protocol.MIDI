// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! `apk-midi` — the MIDI bridge as its own container: ports in, MQTT out, and
//! `…/midi/Device/Output/#` back out to the ports.
//!
//! THE PUMP THAT WAS `orchestrator/src/services/bridges.rs`, moved into this
//! crate by PLAN-3316.01 (audit §10.2, step 6.4). The topics it reads and writes
//! are unchanged. What changed is who holds `/dev/snd`: this container, and no
//! longer the process that serves the web API.

use apk_plugin_runner::republish::{publisher, republish, PublishTally};

/// How long the pump waits for a MIDI event before it comes round to tick
/// anyway. Well inside the runner's default 120 s stall window.
const PUMP_WAKE: std::time::Duration = std::time::Duration::from_secs(5);

fn main() {
    // This crate's own name and version into `incoming/api` (PLAN-3407.01).
    apk_plugin_runner::stamp!();
    // Every port presents its own panel, retained at
    // `APK.audio/System/Gui/Panels/midi-<Input|Output>-Dev<n>`; a retracted
    // port's empty `last_online` empties it.
    apk_plugin_runner::panel!("midi");
    apk_plugin_runner::serve(
        apk_plugin_runner::Plugin {
            token: "midi",
            config_ini: include_str!("../../config.ini"),
            self_test: apkaudio_midi::self_test::self_test_json,
        },
        vec![("run_midi_bridge", Box::new(|host: String, port: u16| run_midi_bridge(&host, port)))],
    )
}

/// `…/Output/Dev1/Channel1/Note/60` + payload → raw MIDI bytes, or `None` for a
/// topic that names no message this bridge knows how to send.
fn output_message(topic: &str, payload: &str) -> Option<(usize, Vec<u8>, u8)> {
    if !topic.contains("/Output/Dev") {
        return None;
    }
    let parts: Vec<&str> = topic.split('/').collect();
    // THE LEVEL AFTER `Output`, NOT THE FIRST ONE STARTING `Dev`. The
    // orchestrator's listener searched for the first `Dev…` level, and in
    // `…/midi/Device/Output/Dev1` that is `Device` — whose `ice` never parsed,
    // so every output press was dropped without a line. Fixed in the move.
    let dev_idx = parts.iter().position(|&p| p == "Output")? + 1;
    if !parts.get(dev_idx)?.starts_with("Dev") {
        return None;
    }
    let port_idx = parts[dev_idx].trim_start_matches("Dev").parse::<usize>().ok()?;
    if !(dev_idx + 2 < parts.len() && parts[dev_idx + 1].starts_with("Channel")) {
        return None;
    }
    let channel_display = parts[dev_idx + 1].trim_start_matches("Channel").parse::<u8>().ok()?;
    // Channel1 on the bus is channel 0 on the wire.
    let channel = channel_display.saturating_sub(1);
    let message_type = parts[dev_idx + 2];
    let data1 = parts.get(dev_idx + 3).and_then(|d| d.parse::<u8>().ok()).unwrap_or(0);
    let value = payload.parse::<u8>().unwrap_or(0);
    let raw = match message_type {
        "Note" if value > 0 => vec![144 | channel, data1, value],
        "Note" => vec![128 | channel, data1, 0],
        "ControlChange" => vec![176 | channel, data1, value],
        "ProgramChange" => vec![192 | channel, value, 0],
        "PitchBend" => {
            let pval = payload.parse::<u16>().unwrap_or(0);
            vec![224 | channel, (pval & 0x7F) as u8, ((pval >> 7) & 0x7F) as u8]
        }
        _ => return None,
    };
    Some((port_idx, raw, value))
}

fn run_midi_bridge(mqtt_host: &str, mqtt_port: u16) {
    // TWO WORKERS, NOT ONE PER CORE. The bridge is one receive loop and one
    // port supervisor that wakes every five seconds; the default builder gave it
    // a worker per core of whatever host it lands on (twelve here), each a
    // thread that exists to wait. PLAN-3319.01.
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(runtime) => runtime,
        Err(why) => {
            eprintln!("🛑 [MIDI] no tokio runtime: {why}");
            return;
        }
    };
    println!("🚀 [AGENT] Launching Native MIDI Agent...");

    let (dev_host, dev_port) = (mqtt_host.to_string(), mqtt_port);
    let midi_agent = std::sync::Arc::new(apkaudio_midi::MidiAgent::new(None));
    let (mqtt_client, mut mqtt_connection) = publisher("apkaudio-midi-listener", mqtt_host, mqtt_port);

    // SUBSCRIBED ON EVERY CONNACK, not once before the first connect. A clean
    // session forgets its subscriptions, so the orchestrator's one-shot left
    // MIDI OUTPUT deaf after the first broker restart. A refusal still does NOT
    // stop the bridge: the input half does not depend on it, and killing a
    // working half to punish a broken one turns one silent failure into two.
    // One root, from the contract, for every topic this bridge reads or writes.
    let device_root = apkaudio_midi::device_root();
    let midi_out = format!("{device_root}/Output/#");
    let subscriber = mqtt_client.clone();

    let output_agent = midi_agent.clone();
    std::thread::spawn(move || {
        // Paced: an unpaced refusal here reconnects inside the same millisecond.
        apkaudio_contracts::broker_backoff::drain(
            "midi-listener",
            mqtt_connection.iter(),
            |e| matches!(e, rumqttc::ConnectionError::ConnectionRefused(_)),
            |notification| {
                if let rumqttc::Event::Incoming(rumqttc::Packet::ConnAck(_)) = &notification {
                    if let Err(why) = subscriber.try_subscribe(midi_out.as_str(), rumqttc::QoS::AtLeastOnce) {
                        eprintln!("🎹❌ [MIDI AGENT] could not subscribe to {midi_out} -- {why}; \
                                   MIDI OUTPUT is deaf until the next connect, input still republishes.");
                    }
                }
                if let rumqttc::Event::Incoming(rumqttc::Packet::Publish(publish)) = notification {
                    let payload = String::from_utf8_lossy(&publish.payload).trim().to_string();
                    if let Some((port_idx, raw_midi, value)) = output_message(&publish.topic, &payload) {
                        println!("   📡 [MIDI MQTT] ⮞ Output on Dev{} -> {} = {}", port_idx, publish.topic, value);
                        let _ = output_agent.send(port_idx, &raw_midi);
                    }
                }
            },
        );
    });

    let devices_root = device_root.clone();
    let input_root = format!("{device_root}/Input");
    runtime.block_on(async move {
        let (midi_tx, mut midi_rx) = tokio::sync::mpsc::channel(100);

        // `start_with` SUPERVISES: it re-enumerates the ports while this channel
        // has a receiver (PLAN-1017.01), and the callback publishes the retained
        // device family on a CHANGE in the port set, retracting what vanished
        // (PLAN-1100.01).
        tokio::spawn(async move {
            midi_agent
                .start_with(midi_tx, move |was: Option<&apkaudio_midi::MidiPorts>,
                                           ports: &apkaudio_midi::MidiPorts| {
                    let previous = was.map(|p| (p.inputs.clone(), p.outputs.clone()));
                    if ports.is_empty() && previous.is_none() {
                        return;
                    }
                    // `publish_devices_mqtt` opens a client and sleeps half a
                    // second to flush it, so it does not run on a tokio worker.
                    let (host, port) = (dev_host.clone(), dev_port);
                    let root = devices_root.clone();
                    let (inputs, outputs) = (ports.inputs.clone(), ports.outputs.clone());
                    tokio::task::spawn_blocking(move || {
                        let _ = apkaudio_midi::mqtt_publish::publish_devices_mqtt(
                            &host,
                            port,
                            &root,
                            inputs,
                            outputs,
                            previous,
                        );
                    });
                })
                .await;
        });

        let mut midi_failures = PublishTally::new("MIDI");
        // THE PUMP TICKS THE RUNNER'S WATCHDOG, waking every PUMP_WAKE so a
        // silent keyboard is idle, not stalled; a pump that stops coming round
        // goes quiet past `APK_PLUGIN_STALL_SECS` and the runner exits.
        loop {
            apk_plugin_runner::tick();
            let midi_event = match tokio::time::timeout(PUMP_WAKE, midi_rx.recv()).await {
                Ok(Some(event)) => event,
                Ok(None) => break,
                Err(_) => continue,
            };
            let Some(port_idx) = midi_event.value.get("port_index").and_then(|v| v.as_u64()) else {
                continue;
            };
            let channel = midi_event.value.get("channel").and_then(|v| v.as_u64()).unwrap_or(0) + 1;
            let command = midi_event.value.get("command").and_then(|v| v.as_u64()).unwrap_or(0);
            let data1 = midi_event.value.get("data1").and_then(|v| v.as_u64()).unwrap_or(0);
            let data2 = midi_event.value.get("data2").and_then(|v| v.as_u64()).unwrap_or(0);

            let (subtopic, payload_val) = match command {
                128 => (format!("Channel{}/Note/{}", channel, data1), 0),
                144 => (format!("Channel{}/Note/{}", channel, data1), data2),
                176 => (format!("Channel{}/ControlChange/{}", channel, data1), data2),
                192 => (format!("Channel{}/ProgramChange", channel), data1),
                224 => (format!("Channel{}/PitchBend", channel), (data2 << 7) | data1),
                _ => (format!("Channel{}/Raw/{}", channel, command), data1),
            };

            let topic = format!("{input_root}/Dev{port_idx}/{subtopic}");
            let payload = payload_val.to_string();
            if republish(&mqtt_client, &mut midi_failures, &topic, &payload) {
                println!("   📡 [MIDI MQTT] ⮜ Input on Dev{} -> {} = {}", port_idx, subtopic, payload_val);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::output_message;

    /// The translation the orchestrator's listener did inline, byte for byte.
    #[test]
    fn output_topics_become_the_bytes_the_old_listener_sent() {
        let base = format!("{}/Output", apkaudio_midi::device_root());
        assert_eq!(output_message(&format!("{base}/Dev1/Channel1/Note/60"), "100"), Some((1, vec![144, 60, 100], 100)));
        assert_eq!(output_message(&format!("{base}/Dev1/Channel2/Note/60"), "0"), Some((1, vec![129, 60, 0], 0)));
        assert_eq!(output_message(&format!("{base}/Dev0/Channel16/ControlChange/7"), "64"), Some((0, vec![191, 7, 64], 64)));
        assert_eq!(output_message(&format!("{base}/Dev2/Channel1/ProgramChange"), "5"), Some((2, vec![192, 5, 0], 5)));
        assert_eq!(output_message(&format!("{base}/Dev1/Channel1/PitchBend"), "8192"), Some((1, vec![224, 0, 64], 0)));
        // Channel0 was clamped to wire channel 0, not wrapped.
        assert_eq!(output_message(&format!("{base}/Dev1/Channel0/Note/1"), "1"), Some((1, vec![144, 1, 1], 1)));
        assert_eq!(output_message(&format!("{base}/Dev1/Channel1/Unknown/1"), "1"), None);
        assert_eq!(output_message(&format!("{}/Input/Dev1/Channel1/Note/60", apkaudio_midi::device_root()), "1"), None);
    }
}
