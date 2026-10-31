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
| **The bus never names a wire channel.** Channels are 1-based on the bus, 0-based on the wire; `Channel0` clamps rather than wraps. | `src/wire.rs` (`output_message`), `vectors/midi_wire.json` |
| **One parser for the translations.** Port name → identifier and event → topic are plain Rust used by the bridge and the self test; the bus grammar both ways is `src/wire.rs`, held by a vector file. | `src/mapper.rs:26` (`sanitized_identifier`), `:61` (`topic_and_value`) |
| **A name that promises a thing does it.** `listen` and the `mqtt_listen` stub — functions named for work they did not do — were removed (PLAN-1101.01, LOOSE-midi). | `src/lib.rs` (the two notes where they were) |

## Where the code falls short

- **Only the pump ticks.** `run_midi_bridge` calls `apk_plugin_runner::tick()` on every pass, waking at least every 5 s (`PUMP_WAKE`); the port supervisor and the output listener do not, so one of them wedged while the pump idles is not caught (`src/bin/apk-midi.rs`).

## Kept by design (audit 2026-10-30)

- **Compose `extends` DISCOVERY.Engine's `plugin-base.yml`, and the image builds the engine `[patch]`.** One plugin image and one base service per node; the SDK tag governs this repository's standalone build, the `[patch]` the monorepo's (`.apk.scripts/plugin_standalone.py` docstring). The house pattern, not a gap here.
- **Version policy.** The crate's MINOR moves with any change to the bus shape (topics, payloads, vectors) — 0.2.0 added SysEx and dropped the pyo3 doors — so `build.plugin_version` at `incoming/api` means something. Repository tags are the owner's to publish.
