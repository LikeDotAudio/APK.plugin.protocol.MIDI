# APK:plugin:MIDI

The MIDI bridge — port input republished to `…/midi/Device/Input/…`, `…/midi/Device/Output/#` sent to the ports, one container.

| | |
|---|---|
| **Recipe** | `Docker/docker-compose.yml` — no Dockerfile: it runs a binary from the shared plugin image built by `APK:plugins:Build` |
| **Source** | `SRC/` (this repository — https://github.com/LikeDotAudio/APK.plugin.protocol.MIDI.git) — bin `apk-midi`; oaRustCore and the plugin image build it |
| **Profile** | `control` |
| **Talks to** | the broker; `/dev/snd` |

Was a pump in `orchestrator/src/services/bridges.rs`. It is the one container here that holds the ALSA sequencer, which the web API's process no longer does. The move also fixed the output path, which never matched a topic (see `src/bin/apk-midi.rs`). Moved into its own container by PLAN-3316.01 (step 6.4).

---

*© 2026 — Written & Maintained by Anthony P. Kuzub. MIT Licence.*
