# 🔍 Architecture audit — PLUGIN.MIDI (2026-10-30)

Audited against the APK.audio multi-repo architecture standard: coupling, boundaries, duplication, contracts.
← [Audits](INDEX.md) · Improvements: [🛣Roadmap/IMPROVEMENTS.md](../%F0%9F%9B%A3Roadmap/IMPROVEMENTS.md)

## Bounded context
The MIDI bridge: ALSA sequencer ports ↔ MQTT, one container (`Plugin-MIDI`, bin `apk-midi`) holding `/dev/snd`. Rust crate `apkaudio-midi` (~1.8k lines in `SRC/src/`), plus a Python bench tester. Whole repo read.

## Context map
| Talks to | How (topic / endpoint / file / import) | Relationship |
|---|---|---|
| APK.plugin.SDK (`apk-plugin-runner`, `apkaudio-contracts`) | git deps pinned `tag = "sdk-v0.5"` (`SRC/Cargo.toml:10-11`); `serve`, `stamp!`, `panel!`, `republish`, `presence`, `topics`, `self_test`, `broker_backoff` | Conformist to a versioned SDK |
| DISCOVERY.Engine | compose `extends: ../../../DISCOVERY.Engine/Docker/plugin-base.yml` (`Docker/docker-compose.yml:18-19`); workspace member `members/PLUGIN.MIDI`; its `[patch]` swaps the SDK tag for local paths | Customer–Supplier (by relative path) |
| NODE.BareMetal Core | path-depends on this crate with `features = ["python"]` | Supplier (by source) |
| Bus | publishes `APK.audio/System/Protocols/midi/Device/Input/…`, retained panels `APK.audio/System/Gui/Panels/midi-<Input\|Output>-Dev<n>`, presence `APK.audio/Discovery/midi/{deviceId}`; subscribes `…/midi/Device/Output/#` (`SRC/src/bin/apk-midi.rs:21,96`) | Published Language |
| Orchestrator GUI merge | `SRC/gui/manifest.json`, `SRC/gui/midi/midi.json` | Published Language (file) |
| DATABASE.volume.Log-STORAGE | `apk-audio-logs` bind volume redeclared (`Docker/docker-compose.yml:50-60`) | Shared Kernel (volume) |

## Scorecard
| Category | Score (0–3) | Finding |
|---|---|---|
| Coupling & Cohesion | 3 | Source deps are versioned git tags; compose `extends` and the engine `[patch]` are the documented house pattern (PRINCIPLES.md). No in-process consumer is left. |
| Boundary Integrity | 3 | midir sits behind `scan.rs`/`lib.rs`; topics from `apkaudio_contracts::topics`; every MQTT session from the runner (`Session`, `publisher`, `paced`). |
| Duplication Control | 3 | One tester (bus-only); one MQTT constructor; volumes included, not copied; pyo3 second I/O path retired. |
| Testing & Contracts | 3 | 42 Rust tests incl. the `wire` grammar run from `vectors/midi_wire.json`; self test; SDK CI pinned. |
| Change management | 3 | SDK and CI pinned to `sdk-v0.5`; crate `0.2.0` for the bus change, policy written down; tags are the owner's. |
Score key: 3 meets the standard · 2 minor gaps · 1 significant gaps · 0 absent / violated.

## Findings
1. **GOOD: built on the SDK, pinned.** `SRC/Cargo.toml` pins `apk-plugin-runner` and `apkaudio-contracts` to `sdk-v0.5`; `SRC/src/bin/apk-midi.rs` is a thin `apk_plugin_runner::serve(...)` with `stamp!()` and `panel!("midi")` — exactly the house pattern.
2. **GOOD: vendor library behind local modules.** `midir` is confined to `scan.rs`, `lib.rs` and the bin; `mapper.rs` and `wire.rs` are pure translation, testable without hardware.
3. **GOOD: config is honest.** `SRC/config.ini` holds only keys the code reads, presence tunables, and the published topic; no hard-coded device/port lists (opens every port found).

Delivered items are recorded in [🌍Publishing/DELIVERY.md](../%F0%9F%8C%8DPublishing/DELIVERY.md).
