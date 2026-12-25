# PLUGIN.MIDI contracts

← [Standards and Protocols](INDEX.md) · [Wiki home](../README.md) · [Repo README](../../README.md)

Every contract that this code keeps. Paths are under `SRC/`. The message grammar is `vectors/midi_wire.json` (version 1), shared by the tests and the tester.

## Input (published, not retained)

Root: `APK.audio/System/Protocols/midi/Device` (`src/lib.rs:535`).

| Topic under `Input/Dev<n>/` | MIDI status | Payload |
|---|---|---|
| `Channel<c>/Note/<note>` | 0x90, 0x80 | velocity; 0 = released |
| `Channel<c>/ControlChange/<cc>` | 0xB0 | value |
| `Channel<c>/ProgramChange` | 0xC0 | program |
| `Channel<c>/PitchBend` | 0xE0 | 0 to 16383, 14-bit |
| `Channel<c>/Raw/<status>` | other | first data byte |
| `SysEx` | 0xF0 | hexadecimal text of the whole message |

`c` is 1 to 16 (`src/wire.rs`, `input_message`).

## Output (subscribed)

`Output/Dev<n>/…` takes the same paths for `Note`, `ControlChange`, `ProgramChange`, `PitchBend` and `SysEx`. A topic or payload that names no message is refused (`src/wire.rs`, `output_message`; vectors with `refused`).

## Port family (retained)

`…/Device/{Input,Output}/Dev<n>/{name, type, Read|Write, last_online}`. `last_online` is `-1` while the port exists (`src/mqtt_publish.rs:18`). A port that goes away gets an empty retained payload on each leaf.

## Re-sight and supervision

The port set is enumerated again on a timer; a publish happens only on a change (`src/lib.rs:16-21`). Ports are re-sighted every 30 s (`src/mqtt_publish.rs:324`).

## Device paths

`/dev/snd`, group `audio` (`Docker/docker-compose.yml`). The plugin runs on the bridge network and reaches the broker as `broker`.

## Configuration keys (`config.ini`, `[midi]`)

`raise` = `on-sighting`, `enabled`, `presence_protocols` = `midi`, `presence_inactive_after_s` = 0. There are no port keys.

## Command line of the tester

`midi_tester.py list | listen | send [--port N] [--channel C] (--note N --velocity V | --cc N --value V | --sysex HEX)`. Environment: `MQTT_HOST`, `MQTT_PORT`, `APK_MQTT_USERNAME`, `APK_MQTT_PASSWORD`.

## Shared runner contracts

The binary is built on `apk-plugin-runner` (the `APK.plugin.SDK` repository). The runner keeps these contracts for this module. File paths are those of the monorepo engine tree.

| Contract | Value | Kept by |
|---|---|---|
| Broker | `MQTT_HOST`, `MQTT_PORT`, `APK_MQTT_USERNAME`, `APK_MQTT_PASSWORD` | `DISCOVERY.Engine/SRC/RUNNER/src/lib.rs:363` (usage text), `Docker/plugin-base.yml` |
| Config, retained | `APK.audio/System/Protocols/midi/config` (the compiled-in `config.ini` as JSON), `/status` = `online`, `/host` on a broker the bench owns | `DISCOVERY.Engine/SRC/RUNNER/src/wire.rs:181` |
| Last will, retained | `APK.audio/System/Protocols/midi/incoming/state` = `unavailable` | `DISCOVERY.Engine/SRC/RUNNER/src/wire.rs:36` |
| Tick | `APK.audio/System/Protocols/midi/incoming/telemetry`: `uptime_s`, `pid`, `last_tick_age_s`, `image_rev`, `counters` | `DISCOVERY.Engine/SRC/RUNNER/src/lib.rs:409` |
| API description | `APK.audio/System/Protocols/midi/incoming/api` (retained); asked again on `APK.audio/System/Protocols/midi/outgoing/api_get` | `DISCOVERY.Engine/SRC/RUNNER/src/api.rs:262`, `wire.rs:152` |
| Self test | `APK.audio/System/Protocols/midi/outgoing/selftest` and `/outgoing/selftest_run`; the result comes back in the `incoming/` family | `DISCOVERY.Engine/SRC/RUNNER/src/wire.rs:159`, `wire.rs:337` |
| Override | `APK_PLUGIN_CONFIG` = a `config.ini` file that replaces the compiled-in one | `DISCOVERY.Engine/SRC/RUNNER/src/group.rs:34` |
| Watchdog | `APK_PLUGIN_STALL_SECS` (default 120), `APK_PLUGIN_DRAIN_SECS` (default 8), `APK_POD` | `DISCOVERY.Engine/SRC/RUNNER/src/lib.rs:369` |
| Command line | no arguments runs; `--help`, `--version` print and exit; anything else exits 2 | `DISCOVERY.Engine/SRC/RUNNER/src/lib.rs:355` |
| Disable | `enabled = false` in the module section: the process idles and reports `stub`, "disabled in config" | `DISCOVERY.Engine/SRC/RUNNER/src/lib.rs:446` |
| Health check | `apk-plugin-health` reads the file the tick writes | `DISCOVERY.Engine/Docker/plugin-base.yml` |
| Loopback telemetry | `GET /status` and `GET /telemetry` on `127.0.0.1:8201`; `APK_TELEMETRY_PORT` moves it, `0` turns it off | `SRC` `agent.toml` `[telemetry]`, `DISCOVERY.Engine/SRC/RUNNER/src/loopback.rs:53` |
| Presence, retained | `APK.audio/Discovery/midi/{deviceId}`, plus a `presence_topic` leaf beside each device | `DISCOVERY.Engine/SRC/RUNNER/src/presence/mod.rs:4` |
| Device panels, retained | `APK.audio/System/Gui/Panels/<key>`, built from `gui/manifest.json` and its template | `DISCOVERY.Engine/SRC/RUNNER/src/panels.rs:92` |

## Other options of the tester

`--program N`, `--bend 0..16383` (8192 is the centre) and `--seconds S` (default 2.0, the time that `list` collects retained ports) (`SRC/Test/midi_tester.py:74`).

## Exported name and topic rules

| Item | Contract | Kept by |
|---|---|---|
| `mapper::sanitized_identifier` | a port name to one topic level: cut at `:`, other characters to `_`, lower case; `unknown` or `unknown_device` when empty | `src/mapper.rs:23` |
| `mapper::topic_and_value` | builds `APK.audio/MIDI/{device}/ch{0..15}/{cc<n>\|note<n>\|type}`; a note off carries 0. The function is exported and tested. No code in this plugin publishes this family | `src/mapper.rs:52` |
| `mapper::first_number` | the first digits in a topic level, else 0 | `src/mapper.rs:67` |

## Panel manifest

`gui/manifest.json` declares the family `midi`: `tab` `10_MIDI`, `tree` `7_Device_Consoles`, `bim.part` `protocol/midi`. The template is `gui/midi/midi.json`.

## Log lines and problem records (shared runner)

| Topic | Direction | Retained | Content | Kept by (engine tree) |
|---|---|---|---|---|
| `APK.audio/System/Log/midi/{level}` | publish | no | contract `LogLine`: every line the runner or `elog!` prints | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:5`, `:273` |
| `APK.audio/System/Problems/midi/{key}` | publish, clear | yes | contract `ProblemRecord`: raised while a fault lasts | `DISCOVERY.Engine/SRC/RUNNER/src/report.rs:177`, `:185` |

## Names in the source that are not contracts

The source holds these names. Each one is not a contract, for the reason given.

| Name | File and line | Why |
|---|---|---|
| `APK.audio/MIDI/nanokontrol2/ch0/cc7` | `SRC/src/mapper.rs:86` | test value in unit test code: instance of pattern `APK.audio/MIDI/{device}/ch{0..15}/{cc<n>\|note<n>\|type}` |
| `APK.audio/MIDI/keystep/ch3/note60` | `SRC/src/mapper.rs:94` | test value in unit test code: instance of pattern `APK.audio/MIDI/{device}/ch{0..15}/{cc<n>\|note<n>\|type}` |
| `APK.audio/MIDI/keystep/ch1/Aftertouch` | `SRC/src/mapper.rs:102` | test value in unit test code: instance of pattern `APK.audio/MIDI/{device}/ch{0..15}/{cc<n>\|note<n>\|type}` |

## Additions from the line-by-line audit

Paths follow the convention at the top of this page.

### Bus and ALSA details

| Contract | Detail | Kept at |
|---|---|---|
| Port family topics | `…/Device/{Input,Output}/Dev<n>/…`, retained, QoS 1 | `src/mqtt_publish.rs:18-33`, `:185-216` |
| Output subscription | `…/Device/Output/#`, QoS 1; SysEx text must be `F0 … F7` | `src/bin/apk-midi.rs:65-74`, `src/wire.rs:51-110` |
| ALSA client names | `APK.audio MIDI …`; own ports are not listed | `src/lib.rs:56-77`, `:361`, `:427` |
| Presence | classes `MIDI Interface`, `MIDI Destination`, `MIDI Source`; `extra.midi{direction, port_index, ports}` | `src/mqtt_publish.rs:246-295` |
| Container | `/dev/snd`, group `audio`, profile `control`, `Plugin-MIDI` | `Docker/docker-compose.yml` |

## Audit coverage

**Read line by line** (15 files): `.gitignore`, `Docker/docker-compose.yml`, `SRC/Cargo.toml`, `SRC/Test/midi_tester.py`, `SRC/agent.toml`, `SRC/config.ini`, `SRC/gui/manifest.json`, `SRC/src/bin/apk-midi.rs`, `SRC/src/lib.rs`, `SRC/src/mapper.rs`, `SRC/src/mqtt_publish.rs`, `SRC/src/scan.rs`, `SRC/src/self_test.rs`, `SRC/src/wire.rs`, `SRC/vectors/midi_wire.json`.

Limit of that reading: blank lines, comment-only `//` lines, lines that hold only a closing bracket, and inline `#[cfg(test)]` modules were left out. A line was cut at 300 characters.

**Scanned by script only** for widget types and topics: `SRC/gui/midi/midi.json`.

**Not read:** `.github/workflows/ci.yml`.

*Part of APK.audio. MIT Licence.*
