# Delivery — PLUGIN.MIDI

How it is built, tested and shipped, and where it lands.

← [Publishing](INDEX.md) · [Wiki home](../README.md)

## Build

- **No Dockerfile of its own.** `apk-midi` is built into the shared plugin image `apk-plugins:local` by `PODS/POD.THICK/DISCOVERY.Engine/Docker/Dockerfile`, whose build stage installs the ALSA headers `midir` needs (`cargo build --release --locked --bins --keep-going` over the `DISCOVERY.Engine/SRC` workspace, of which `SRC/` is a member). A crate that fails to compile becomes a sleeping stub listed in `/usr/local/bin/FAILED`. The `python` feature is never turned on there.
- **The Python door** is built only as part of oaRustCore. The NODE.BareMetal image builds that wheel with maturin and installs it, and its build fails if `oaRustCore.midi_engine` or `oaRustCore.midi_mapper` does not import. Off the image: `maturin build --release -o /tmp/wheels -m PODS/POD.THICK/NODE.BareMetal/SRC/Core/Cargo.toml` (checked 2026-10-30: the wheel builds).

## Test

By hand, before a push — nothing runs these automatically:

```sh
cd PODS/POD.THICK/DISCOVERY.Engine/SRC
cargo test -p apkaudio-midi
cargo check -p apkaudio-midi --features python
```

`python3 .apk.scripts/smoke.py PODS/POD.THICK/PLUGINS/PLUGIN.MIDI` writes [SMOKE.md](../%F0%9F%A7%A9Manual%20and%20Artifacts/SMOKE.md).

## Ship

- **Where it lands:** container `Plugin-MIDI` in the compose project `apk-audio`, on the compose **bridge** network (`plugin-bridge` base; the broker is `broker`), with `/dev/snd` and group `audio`, started by DockTor when a node declares the `control` role; `DISCOVERY.Engine/Docker/docker-compose.yml` `include:`s `Docker/docker-compose.yml`.
- **No port, no volume** beyond the shared log and OUI-cache volumes.
- **Live URL:** none; it is reached through the bus and the `midi` console.
- **Source:** pushed with the monorepo's `.apk.scripts/deploy_all.py`.

## Not automated

- The monorepo CI builds and tests nothing here (`.github/workflows/ci.yml` only deploys the website).
- No registry: the image is built on each bench.
- The `--features python` check and the oaRustCore wheel are manual; so is playing a real controller into it.
