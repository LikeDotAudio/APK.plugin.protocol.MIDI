# Development ideas in PLUGIN.MIDI

← [Notes and Ideas](INDEX.md) · [Wiki home](../README.md) · [Repo README](../../README.md)

These are directions that the code and its history show. This page holds no to-do list. Roadmap items live only in the monorepo `roadmap.htm`.

## The grammar is data

`vectors/midi_wire.json` is the published language. The Rust tests and the Python tester read the same file, so a GUI sender can test itself against it.

## One MIDI path

The in-process Python engine is retired. The bridge is the only way between the ports and the bus.

## SysEx carries display text

Whole SysEx messages travel on the bus as hexadecimal. The comment in `src/wire.rs` gives a control surface that draws text on its display as the reason.

## A port is a device

Each port presents itself with a panel and a presence document, like every other thing on the bench.

*Part of APK.audio. MIT Licence.*
