# Architecture — PLUGIN.MIDI

How to use it and how it works inside. The repo [README](../../README.md) has the topic and config tables; this page is the map. Paths are under `SRC/`.

← [Manual and Artifacts](INDEX.md) · [Wiki home](../README.md)

## Using it

1. Start it on a node with the `control` role (DockTor `K8:runner.py up`), or alone: `COMPOSE_PROFILES=control docker compose -f 'PODS/POD.THICK/PLUGINS/PLUGIN.MIDI/Docker/docker-compose.yml' up -d`. It needs `/dev/snd` and the `audio` group, and reaches the broker as `broker` on the compose network.
2. Ports appear retained under `APK.audio/System/Protocols/midi/Device/{Input,Output}/Dev{n}/{name,type,…}`; plugging a cable in is live within five seconds.
3. Played notes arrive on `…/Input/Dev{n}/Channel{c}/Note/{note}` (velocity), `ControlChange/{cc}`, `ProgramChange`, `PitchBend`, `Raw/{status}`, and whole SysEx messages on `…/Input/Dev{n}/SysEx` (hex).
4. Send by publishing to `…/Output/Dev{n}/Channel{c}/Note/{note}` (velocity, `0` = note-off), `ControlChange/{cc}`, `ProgramChange`, `PitchBend`, or `…/Output/Dev{n}/SysEx` (hex `F0 … F7`).
5. By hand, against the running container: `Test/midi_tester.py list|listen|send` (over the bus; topics from `vectors/midi_wire.json`).

## Entry point

`src/bin/apk-midi.rs` — `main` calls `apk_plugin_runner::serve` with one agent, `run_midi_bridge` (written out, not `main!`, because the bridge lives in the bin). It builds a two-worker tokio runtime, starts `MidiAgent::start_with` (the port supervisor), republishes every `MidiEvent`, and subscribes to `…/Output/#` on every CONNACK, turning each publish into bytes with `wire::output_message`; the scanner's one-shot session and the listener are the runner's `Session` / `paced`.

## Inside

| File | Role |
|---|---|
| `src/lib.rs` | `MidiEvent`, `MidiPorts`, `enumerate_ports`, `is_own_port`, `off_the_worker`, `MidiAgent` (`start`, `start_with`, `supervise` — the hot-plug loop over a platform trait, scripted in tests). |
| `src/mqtt_publish.rs` | The retained device family: `port_attribute_topics`, `port_prefix`, `publish_devices_mqtt`, `retraction_topics`, `vanished_ports`, `departed_names`, `port_sighting` (presence). |
| `src/mapper.rs` | `sanitized_identifier`, `topic_and_value`, `first_number`. |
| `src/wire.rs` | The bus grammar both ways: `input_message` (bytes → path + payload), `output_message` (topic + payload → bytes), `sysex_hex` / `parse_sysex`; pinned by `vectors/midi_wire.json`. |
| `src/scan.rs` | One-shot enumeration per side and `subsystem_absent`, for the self test. |
| `src/self_test.rs` | Self-test topics, `config.ini` names the module, a port name becomes a legal segment. |
| `Test/midi_tester.py` | Bench tool over the bus (`list`, `listen`, `send`). |
| `vectors/midi_wire.json` | The Input/Output grammar as data (version 1), for this crate's tests and any GUI sender. |
| `config.ini`, `gui/` | Module config (compiled in), the `midi` console family. |

## Data flow

```
 ALSA sequencer ─▶ MidiAgent (enumerate, attach every port, filter own) ─▶ MidiEvent ─▶ republish …/Input/Dev{n}/Channel{c}/…
                  └─ port set changed ─▶ publish_devices_mqtt (retained) + retractions + presence
 …/Output/# (subscribed per CONNACK) ─▶ wire::output_message ─▶ bytes ─▶ the port's output connection
```

## Tests

`cd PODS/POD.THICK/DISCOVERY.Engine/SRC && cargo test -p apkaudio-midi` — checked 2026-10-30: 42 + 1 passed.
