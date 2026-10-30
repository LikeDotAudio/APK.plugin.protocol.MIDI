# Principles — PLUGIN.MIDI

The rules this bridge keeps, each pointed at the code that keeps it. Ecosystem rules (identity is what the device says it is, tunables in config.ini, one owner per resource) live in the monorepo's root `Documentation/🏛Philosophy/` and are cited, not copied. The repo [README](../../README.md#philosophy) has the short list. Paths are under `SRC/`.

← [Philosophy](INDEX.md) · [Wiki home](../README.md)

## Kept

| Principle | Where the code keeps it |
|---|---|
| **"Nothing plugged in" is not "no MIDI here".** An empty port list (250 ms → 5 s) and a missing subsystem (2 s → 60 s) are different facts, paced and logged apart. | `src/lib.rs:60` (`enumerate_ports`), `:207` (`supervise`); `src/scan.rs:75` (`subsystem_absent`) |
| **Publish on change, retract what left.** The retained device family goes out when the port set changes, never per poll; vanished indices are cleared with zero-length retained publishes. | `src/mqtt_publish.rs:41` (`retraction_topics`), `:61` (`vanished_ports`), `:130` (`publish_devices_mqtt`); `src/lib.rs:162` (`start_with`) |
| **Identity is the name the device gives, not its slot.** Topics carry `Dev{n}`; presence is keyed on the port name, so a port moving from `Dev1` to `Dev0` has not departed. | `src/mqtt_publish.rs:73` (`departed_names`), `:239` (`port_sighting`) |
| **Do not discover yourself.** Ports this process opened are filtered out. | `src/lib.rs:81` (`is_own_port`) |
| **A broken half does not kill a working half.** A refused output subscribe leaves input republishing; the subscription is renewed on every CONNACK. | `src/bin/apk-midi.rs:63` (`run_midi_bridge`) |
| **Wait without stealing workers.** Blocking `midir` calls run off the async worker; the runtime has two workers, not one per core. | `src/lib.rs:101` (`off_the_worker`); `src/bin/apk-midi.rs:68` |
| **Live events are not kept.** MIDI input is published unretained, QoS 1. | `apk_plugin_runner::republish`, used in `src/bin/apk-midi.rs` |
| **The bus never names a wire channel.** Channels are 1-based on the bus, 0-based on the wire; `Channel0` clamps rather than wraps. | `src/bin/apk-midi.rs:26` (`output_message`) and its test |
| **One parser for the translations.** Port name → identifier and event → topic are plain Rust used by the bridge, the self test and the pyo3 door alike. | `src/mapper.rs:26` (`sanitized_identifier`), `:61` (`topic_and_value`) |
| **A name that promises a thing does it.** `listen` and the `mqtt_listen` stub — functions named for work they did not do — were removed (PLAN-1101.01, LOOSE-midi). | `src/lib.rs` (the two notes where they were) |

## Where the code falls short

- **Two `config.ini` keys are read by nothing.** `input_port` and `output_port` say `auto`; the bridge attaches to every port (`MidiAgent::new(None)`).
- **The pyo3 door ships nowhere.** `src/engine.rs` and the `#[pyfunction]`s in `src/mapper.rs` compile (`cargo check --features python` is clean) and oaRustCore links them, but no image builds oaRustCore; `Test/midi_tester.py` needs a wheel built by hand.
- **The compose label promises an RTP-MIDI socket** (`audio.apk.endpoint.1: udp://127.0.0.1:5004`) that nothing in this crate opens; the bridge speaks ALSA sequencer only.
- **No `tick()`.** The bridge never calls `apk_plugin_runner::tick()`, so a wedged runtime that does not return is invisible to the stall watchdog.
