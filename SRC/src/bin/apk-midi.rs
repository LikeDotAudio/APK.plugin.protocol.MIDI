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
use apkaudio_midi::wire;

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
    // The manifest compiled in (ROAD-3472): the runner serves `GET /status` /
    // `GET /telemetry` on 127.0.0.1:8201 — `running` until the first MIDI
    // message or port change, `serving` after.
    apk_plugin_runner::__declare_manifest!("agent.toml");
    apk_plugin_runner::serve(
        apk_plugin_runner::Plugin {
            token: "midi",
            config_ini: include_str!("../../config.ini"),
            self_test: apkaudio_midi::self_test::self_test_json,
        },
        vec![("run_midi_bridge", Box::new(|host: String, port: u16| run_midi_bridge(&host, port)))],
    )
}

fn run_midi_bridge(mqtt_host: &str, mqtt_port: u16) {
    // TWO WORKERS, NOT ONE PER CORE. The bridge is one receive loop and one
    // port supervisor that wakes every five seconds; the default builder gave it
    // a worker per core of whatever host it lands on (twelve here), each a
    // thread that exists to wait. PLAN-3319.01.
    let runtime = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
        Ok(runtime) => runtime,
        Err(why) => {
            apk_plugin_runner::elog!(error, "🛑 [MIDI] no tokio runtime: {why}");
            apk_plugin_runner::loopback::fatal(format!("no tokio runtime: {why}"));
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
        // Paced by the runner's session pacing (`broker_backoff`): an unpaced
        // refusal here reconnects inside the same millisecond.
        for notification in apk_plugin_runner::session::paced("midi:listener", &mut mqtt_connection) {
            if let rumqttc::Event::Incoming(rumqttc::Packet::ConnAck(_)) = &notification {
                if let Err(why) = subscriber.try_subscribe(midi_out.as_str(), rumqttc::QoS::AtLeastOnce) {
                    apk_plugin_runner::elog!(error, "🎹❌ [MIDI AGENT] could not subscribe to {midi_out} -- {why}; \
                               MIDI OUTPUT is deaf until the next connect, input still republishes.");
                }
            }
            if let rumqttc::Event::Incoming(rumqttc::Packet::Publish(publish)) = notification {
                let payload = String::from_utf8_lossy(&publish.payload).trim().to_string();
                // The grammar, SysEx included, is `apkaudio_midi::wire` (vectors/midi_wire.json).
                if let Some((port_idx, raw_midi)) = wire::output_message(&publish.topic, &payload) {
                    println!("   📡 [MIDI MQTT] ⮞ Output on Dev{} -> {} = {}", port_idx, publish.topic, payload);
                    let _ = output_agent.send(port_idx, &raw_midi);
                }
            }
        }
    });

    let devices_root = device_root.clone();

    // THE PORTS ARE RE-SIGHTED ON A TIMER (ROAD-3437 step 3). The callback
    // below fires only on a CHANGE of the port set, but the engine judges a
    // port alive only while its `…/verified` proof is fresh, and the runner
    // restates the proof only on a sighting — so a steady keyboard would read
    // dead after three verify periods. The timer re-says the current set
    // through presence's own session; an unchanged port writes nothing but the
    // period-limited proof.
    let current: std::sync::Arc<std::sync::Mutex<(Vec<String>, Vec<String>)>> = Default::default();
    let resight_set = current.clone();
    let resight_root = device_root.clone();
    std::thread::spawn(move || loop {
        std::thread::sleep(apkaudio_midi::mqtt_publish::RESIGHT_EVERY);
        let (inputs, outputs) = resight_set.lock().map(|g| g.clone()).unwrap_or_default();
        apkaudio_midi::mqtt_publish::resight(&resight_root, &inputs, &outputs);
    });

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
                    if let Ok(mut set) = current.lock() {
                        *set = (ports.inputs.clone(), ports.outputs.clone());
                    }
                    if ports.is_empty() && previous.is_none() {
                        return;
                    }
                    // TRAFFIC, counted for the loopback telemetry (ROAD-3472):
                    // the host's port set changed — a port appeared or left.
                    apk_plugin_runner::loopback::packet_received();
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
                Ok(None) => {
                    // The port supervisor dropped its sender: no MIDI will
                    // arrive again. Declared before the bridge returns.
                    apk_plugin_runner::elog!(error, "🛑 [MIDI] the port supervisor ended");
                    apk_plugin_runner::loopback::fatal("the MIDI port supervisor ended");
                    break;
                }
                Err(_) => continue,
            };
            let Some(port_idx) = midi_event.value.get("port_index").and_then(|v| v.as_u64()) else {
                continue;
            };
            let raw: Vec<u8> = midi_event
                .value
                .get("raw")
                .and_then(|v| v.as_array())
                .map(|bytes| bytes.iter().filter_map(|b| b.as_u64()).map(|b| b as u8).collect())
                .unwrap_or_default();
            // SysEx included (`Input/Dev<n>/SysEx`, hex): `apkaudio_midi::wire`.
            let Some((subtopic, payload_val)) = wire::input_message(&raw) else {
                continue;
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
    use super::wire::output_message;

    /// The translation the orchestrator's listener did inline, byte for byte —
    /// now `apkaudio_midi::wire`, whose vector file holds the full table.
    #[test]
    fn output_topics_become_the_bytes_the_old_listener_sent() {
        let base = format!("{}/Output", apkaudio_midi::device_root());
        assert_eq!(output_message(&format!("{base}/Dev1/Channel1/Note/60"), "100"), Some((1, vec![144, 60, 100])));
        assert_eq!(output_message(&format!("{base}/Dev1/Channel1/Unknown/1"), "1"), None);
    }
}
