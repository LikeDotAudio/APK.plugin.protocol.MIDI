# APK:plugin:MIDI

The MIDI bridge — port input republished to `…/midi/Device/Input/…`, `…/midi/Device/Output/#` sent to the ports, one container.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — no Dockerfile: it `extends:` the `plugin-bridge` service in `PODS/POD.THICK/DISCOVERY.Engine/Docker/plugin-base.yml` and runs one binary from the shared `apk-plugins:local` image (target `plugins` of `DISCOVERY.Engine/Docker/Dockerfile`, which installs the ALSA headers `midir` needs) |
| **Container** | `Plugin-MIDI`, compose project `apk-audio`, **bridge** network (MIDI is not on the LAN), broker reached as `broker` (`APK_PLUGIN_BRIDGE_MQTT_HOST`); `/dev/snd` passed in, group `audio` |
| **Source** | `SRC/` (this repository — https://github.com/LikeDotAudio/APK.plugin.protocol.MIDI.git) — crate `apkaudio-midi`, bin `apk-midi`; a member of the `DISCOVERY.Engine/SRC` Cargo workspace |
| **Profile** | `control` |
| **Talks to** | the broker; the ALSA sequencer through `/dev/snd` |
| **Module token** | `midi` |

Was a pump in the old orchestrator's `services/bridges.rs`. It is the one container here that holds the ALSA sequencer, which the web API's process no longer does. The move also fixed the output path, which never matched a topic (see `output_message` in `src/bin/apk-midi.rs`). Moved into its own container by PLAN-3316.01 (step 6.4).

**Wiki:** [Documentation/README.md](Documentation/README.md) — principles (with the code that keeps each), architecture, delivery.

## What runs

`src/bin/apk-midi.rs` calls `apk_plugin_runner::serve` with one agent,
`run_midi_bridge` (written out rather than through `main!` because the bridge
lives in the bin, not the lib). It runs a two-worker tokio runtime and:

1. **supervises the ports** — `MidiAgent::start_with` (`src/lib.rs`)
   re-enumerates inputs and outputs, attaches to every port, and on a *change*
   in the port set republishes the retained device family and retracts what
   left. An empty port list is retried on a 250 ms → 5 s curve, so a cable
   plugged in is live within five seconds; no MIDI subsystem at all is retried
   on a 2 s → 60 s curve. Ports this process opened itself are filtered out
   (`is_own_port`) so the bridge does not discover itself;
2. **republishes input** — every incoming message becomes one topic;
3. **sends output** — it subscribes to `…/midi/Device/Output/#` on every
   CONNACK (a clean session forgets subscriptions) and writes the bytes to the
   port. A failed subscribe leaves input running.

## Topics

Root `APK.audio/System/Protocols/midi/Device`. `Dev{n}` is the port's index in
enumeration order; channels are 1-based on the bus, 0-based on the wire.

| Topic | Dir | Retained | Payload |
|---|---|---|---|
| `Input/Dev{n}/{name,type,Read,last_online}` and `Output/Dev{n}/{name,type,Write,last_online}` | out | yes | port name, `input`/`output`, empty, `-1`. Cleared with a zero-length retained publish when the port set shrinks |
| `Input/Dev{n}/Channel{c}/Note/{note}` | out | no | velocity (`0` for note-off) |
| `Input/Dev{n}/Channel{c}/ControlChange/{cc}` | out | no | value |
| `Input/Dev{n}/Channel{c}/ProgramChange` | out | no | program |
| `Input/Dev{n}/Channel{c}/PitchBend` | out | no | 14-bit value |
| `Input/Dev{n}/Channel{c}/Raw/{status}` | out | no | data1 |
| `Output/Dev{n}/Channel{c}/{Note/{note} \| ControlChange/{cc} \| ProgramChange \| PitchBend}` | in | — | the value; Note `0` sends note-off |
| `APK.audio/Discovery/midi/{deviceId}` | out | yes | presence, one document per port **name** (both directions share it); departures only |

Plus what every runner plugin has under `APK.audio/System/Protocols/midi/…` —
`config`, `status`, `host`, `incoming/{state,telemetry,api}`, `outgoing/selftest`.

## Configuration — `SRC/config.ini`

Compiled into the binary; `APK_PLUGIN_CONFIG=<file>` overrides it.

| Key | Value | Read by |
|---|---|---|
| `enabled` | `true` | the runner's config publication |
| `topic` | `APK.audio/System/Protocols/midi` | the runner (`module_topic`) |
| `input_port`, `output_port` | `auto` | **nothing** — the bridge attaches to every port (`MidiAgent::new(None)`) |
| `presence_protocols` | `midi` | `apk_plugin_runner::presence` |
| `presence_inactive_after_s` | `0` — departures only: the supervisor says a port once when it appears and once when it leaves | `apk_plugin_runner::presence` |

Environment: `MQTT_HOST` (`APK_PLUGIN_BRIDGE_MQTT_HOST`, default `broker`),
`MQTT_PORT` (default `1883`), `APK_MQTT_USERNAME`, `APK_MQTT_PASSWORD`.

## Console

`SRC/gui/manifest.json` declares the `midi` family (tab `10_MIDI`) in tree
`7_Device_Consoles`; the panel template is `gui/midi/midi.json`. Each port
presents its own panel: `apk-midi.rs` calls `apk_plugin_runner::panel!("midi")`,
so the runner keeps it retained at
`APK.audio/System/Gui/Panels/midi-<Input|Output>-Dev<n>`. The ports are retained
and never restated, so silence cannot retire one; the port's retained
`last_online` (`-1`) is cleared with the rest when the set shrinks, and that
reads offline and empties the panel. The panel's Direction field reads `type`.

## Other code in this crate

* `src/engine.rs` — a `pyo3` MIDI engine (`oamidiengine_rs`), compiled only with
  `--features python`; `src/mapper.rs` has `pyo3` bindings behind the same
  feature. Nothing in the container uses either; oaRustCore
  (`NODE.BareMetal/SRC/Core`) links them as its `midi_engine` / `midi_mapper`
  submodules, and the NODE.BareMetal image builds and installs oaRustCore.
* `src/scan.rs` — one-shot port enumeration per side, used by the self test.
* `Test/midi_tester.py` — a manual script (`list`, `listen`, `publish`,
  `daemon`) against `oamidiengine_rs`, which exists once oaRustCore is
  imported. In `Node-BareMetal` it is installed; elsewhere build it by hand, once:
  `maturin build --release -o /tmp/wheels -m PODS/POD.THICK/NODE.BareMetal/SRC/Core/Cargo.toml`,
  `pip install --target /tmp/oarust /tmp/wheels/oarustcore-*.whl`, then
  `PYTHONPATH=/tmp/oarust python3 …/Test/midi_tester.py list`. Checked
  2026-10-30: the wheel built and `list` named this bench's four inputs and
  four outputs.

## Build, run, test

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC && cargo test -p apkaudio-midi
COMPOSE_PROFILES=control docker compose -f 'PODS/POD.THICK/PLUGINS/PLUGIN.MIDI/Docker/docker-compose.yml' up -d --build
```

The self test (`src/self_test.rs`, module `midi`) checks that the self-test
topics build, `config.ini` names the module, and a port name — even an empty
one — becomes a legal topic segment. Last checked 2026-10-30: `cargo test -p
apkaudio-midi` — 35 + 1 passed, and `cargo check -p apkaudio-midi --features
python` — clean, no warnings (its `crossbeam-channel 0.5.17` had to be fetched
once; offline afterwards).

## Philosophy

What this code actually does, and where it does it.

* **"Nothing plugged in" is not "no MIDI here".** An empty port list and a
  missing subsystem are different facts, paced on different curves and logged
  differently — `src/lib.rs` (`enumerate_ports`, the supervisor), `src/scan.rs`.
* **Publish on change, retract what left.** The retained device family goes
  out when the port set changes, never per poll, and vanished indices are
  cleared — `src/mqtt_publish.rs`, `start_with` in `src/lib.rs`.
* **Identity is the name the device gives, not its slot.** Topics carry the
  index, presence is keyed on the port name, so a port that moves from `Dev1`
  to `Dev0` has not departed — `src/mqtt_publish.rs`.
* **Do not discover yourself.** Ports the bridge opened are not devices —
  `is_own_port`, `src/lib.rs`.
* **A broken half does not kill a working half.** A refused output subscribe
  leaves input republishing; subscriptions are renewed on every CONNACK —
  `run_midi_bridge`, `src/bin/apk-midi.rs`.
* **Wait without stealing workers.** The supervisor sleeps with
  `tokio::time::sleep`, and the runtime has two workers, not one per core —
  `src/lib.rs`, `src/bin/apk-midi.rs`.
* **Live events are not kept.** MIDI input is published unretained, QoS 1 —
  `republish`, `apk_plugin_runner::republish`.

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*

<!-- wiki:smoke -->
**Smoke test** — ✅ PASS 2/2 since 2026-10-30 12:51 EDT — [results](Documentation/%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md)
<!-- /wiki:smoke -->
