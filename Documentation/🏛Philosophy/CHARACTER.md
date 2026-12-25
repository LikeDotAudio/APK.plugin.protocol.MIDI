# The character of PLUGIN.MIDI

← [Philosophy](INDEX.md) · [Wiki home](../README.md) · [Repo README](../../README.md)

## What it cares about

It cares that a note goes to the port that you named. It cares that the bridge never listens to itself.

## Its voice

The comments tell the story with numbers: "1, 2, 3 … 16 ports, a feedback loop of the bridge listening to itself" (`src/lib.rs:73`).

A log line of the agent is short and marked: "[MIDI AGENT] Connecting to port" (`src/lib.rs:374`).

## Odd choices, and the scars behind them

- **It ignores its own ports.** Each ALSA connection creates a new sequencer port. The supervisor took each one as new hardware. On 2026-09-17 a bench with nothing connected showed sixteen output "devices" (PLAN-3319.01, `src/lib.rs:73`).
- **A sparse list of outputs.** With one of three outputs filtered out, a note to `Dev2` went to another port. The list now keeps one slot for each enumerated port (PLAN-1102.01, `src/lib.rs:108`).
- **The word `Device` once broke output.** A listener looked for the first level that starts with `Dev`. That level was `Device`, so every output was dropped without a line. The code now looks for the level after `Output` (`src/wire.rs`).
- **Unplugged is not forgotten.** A device that went away kept its retained topics for ever. Now it gets an empty retained payload (PLAN-1100.01).
- **A poll is not an event.** The family is published on a change only, or it "becomes a poll log" (`src/lib.rs:15`).

*Part of APK.audio. MIT Licence.*
