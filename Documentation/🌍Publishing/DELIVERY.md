# Delivery — PLUGIN.MIDI

How it is built, tested and shipped, and where it lands.

← [Publishing](INDEX.md) · [Wiki home](../README.md)

## Build

- **No Dockerfile of its own.** `apk-midi` is built into the shared plugin image `apk-plugins:local` by `PODS/POD.THICK/DISCOVERY.Engine/Docker/Dockerfile`, whose build stage installs the ALSA headers `midir` needs (`cargo build --release --locked --bins --keep-going` over the `DISCOVERY.Engine/SRC` workspace, of which `SRC/` is a member). A crate that fails to compile becomes a sleeping stub listed in `/usr/local/bin/FAILED`.

## Test

By hand, before a push — nothing runs these automatically:

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
cargo test -p apkaudio-midi
python3 -m py_compile ../../PLUGINS/PLUGIN.MIDI/SRC/Test/midi_tester.py
```

`python3 .apk.scripts/smoke.py PODS/POD.THICK/PLUGINS/PLUGIN.MIDI` writes [SMOKE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md).

## Ship

- **Where it lands:** container `Plugin-MIDI` in the compose project `apk-audio`, on the compose **bridge** network (`plugin-bridge` base; the broker is `broker`), with `/dev/snd` and group `audio`, started by DockTor when a node declares the `control` role; `DISCOVERY.Engine/Docker/docker-compose.yml` `include:`s `Docker/docker-compose.yml`.
- **No port, no volume** beyond the shared log and OUI-cache volumes.
- **Live URL:** none; it is reached through the bus and the `midi` console.
- **Source:** pushed with the monorepo's `.apk.scripts/deploy_all.py`.

## Not automated

- The monorepo CI builds and tests nothing here; this repository's `.github/workflows/ci.yml` runs the SDK's `plugin-ci.yml@sdk-v0.9`.
- No registry: the image is built on each bench.
- Playing a real controller into it is manual (`Test/midi_tester.py listen`).

## Delivered 2026-10-31: portable file names (no `:` `|` or case twins)

- The monorepo now checks out on Windows and macOS: no tracked name holds `<>:"|?*`, a trailing dot or space, a device name or a case-only twin. Colon folders became dot folders (the POD.x convention).
- References to the renamed folders updated (`K8.runner.py`). Docs/comments only, no behaviour change.

## Delivered from the 2026-10-30 audit

Part of the plugin image (`apk-plugins:local`) as `Plugin-MIDI`; reaches the running container on the next `up-stack.sh` of the plugins (needs owner).

- **Scanner on the runner's session** — `src/mqtt_publish.rs` `publish_devices_mqtt` opens `Session::new("midi", "scanner")` (unique client id, credentials, keep-alive) and drains through `session::paced`; the bin's output listener drains through `paced` too. The `sdk-v0.5` pin is served by the engine `[patch]` (Kept by design); standalone needs the next SDK tag (needs owner).
- **Topic roots from the contract** — every runtime topic hangs off `device_root()` (`topics::protocols`); the test fixture `BASE` is held equal to it by `the_fixture_root_is_the_contract_s`.
- **Output/Input grammar as a contract vector** — `src/wire.rs` + `SRC/vectors/midi_wire.json` (version 1, root = the contract's): 13 output and 7 input cases, run by `every_output_vector_holds` / `every_input_vector_holds`; GUI senders can test against the same file. Kept in this repository (the grammar's owner) rather than the SDK.
- **SysEx both ways** (handoff from S02-capture) — `Input/Dev<n>/SysEx` (hex `F0 … F7`, unretained) and `Output/Dev<n>/SysEx` (validated: F0…F7, 7-bit data); `sysex_round_trips`. Channel past 16 on Output is refused instead of corrupting the status byte.
- **One `midi_tester.py`** — the NODE.BareMetal copy is already gone; `SRC/Test/midi_tester.py` now tests over the bus (`list`/`listen`/`send`, topics from the vector file) instead of importing the retired oaRustCore `midi_engine` (handoff from W04). `py_compile` and a topic check run.
- **pyo3 doors retired** — `src/engine.rs` and the `mapper.rs` `#[pyfunction]`s deleted, `python` feature and `pyo3`/`crossbeam-channel` dropped: NODE.BareMetal links no plugin in-process (its Core/Cargo.toml says so).
- **Version means something** — crate `0.2.0` for the bus change (SysEx, pyo3 gone); policy in PRINCIPLES.md. The engine `Cargo.lock` records the new version (handoff to DISCOVERY.Engine to commit it). Tags: needs owner.
- **CI pinned** — `plugin-ci.yml@sdk-v0.5`.
- **Shared volumes included** — compose includes `plugin-volumes.yml`; `docker compose config` byte-identical.
- **Compose `extends` plugin-base.yml / patched image** — Kept by design (PRINCIPLES.md).

Tested: `cd PODS/POD.THICK/DISCOVERY.Engine/SRC && cargo test -p apkaudio-midi` — 42 + 1 passed, no warnings.
- **SDK tag `sdk-v0.7`** (a3d5a71 → dda1d62) — `SRC/Cargo.toml` (runner and contracts) and `.github/workflows/ci.yml` (`plugin-ci.yml@sdk-v0.7`). v0.7 carries the runner's `session`, `unkept` and `docker/plugin-volumes.yml`, so the standalone build the items above waited on now works. Verified 2026-10-31: `git archive HEAD`, extracted alone, `cd SRC && cargo test` 42 + 1 passed.
- **SDK `sdk-v0.9`** (PLAN-3432.01) — `SRC/Cargo.toml` takes the SDK at `tag = "sdk-v0.9"`; `.github/workflows/ci.yml` calls `plugin-ci.yml@sdk-v0.9`. Verified 2026-10-31: the tree alone (`git archive`, no `.cargo` patch) against GitHub, `cargo test --workspace --locked` in `SRC` — 43 pass; one `apkaudio-contracts` in the lock.

## Delivered 2026-11-11 – 2026-11-12

From this repository's own commits (the commit message is the record):

- pin sdk-v2.4 (ROAD-3731: contracts 2.4.0 published) (`9dec015`)
- ROAD-3731: error/warn prints go through apk_plugin_runner::elog! (5 lines) so they reach System/Log/<token>/<level> (`9eccc0f`)

## Releases
- **Released `2.0.0`, tag `v2.0.0`** (2026-11-01, ROAD-3452, the owner's V2) — on `sdk-v2.0` (contracts 2.0.0); every manifest says 2.0.0; GitHub release `v2.0.0`.
