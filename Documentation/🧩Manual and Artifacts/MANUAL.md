# PLUGIN.MIDI operator manual

← [Manual and Artifacts](INDEX.md) · [Wiki home](../README.md) · [Repo README](../../README.md)

This manual is in ASD-STE100 Simplified Technical English.

## Purpose

This plugin connects the MIDI ports of the computer to the bus. A note from a keyboard becomes a bus message. A bus message becomes a note on a port.

## Before you start

- The broker must run on the node.
- The computer must have `/dev/snd`.
- The node must have the `control` role, or you must use the `control` profile.

## Start the plugin

1. Open a terminal in the APK.audio monorepo.
2. Start the container:

```sh
COMPOSE_PROFILES=control docker compose -f 'PODS/POD.THICK/PLUGINS/PLUGIN.MIDI/Docker/docker-compose.yml' up -d
```

3. Connect a MIDI device.
4. Look for `APK.audio/System/Protocols/midi/Device/Input/Dev0/name` within 5 seconds.

## Screen description

Each port presents one panel with the name of the port and its state.

![Shipped MIDI port panel template](../%F0%9F%93%B8Shots/panel-port.png)

The picture shows the shipped template with no device. The Touch Panel Builder draws it.

## Operate

### Read a port

1. Watch `…/Device/Input/Dev<n>/#`.
2. Play a note. The velocity appears on `Channel<c>/Note/<note>`. Zero means released.

### Send to a port

1. Publish to `…/Device/Output/Dev<n>/Channel<c>/Note/<note>`. The payload is the velocity.
2. Publish `0` to release the note.
3. For SysEx, publish hexadecimal text such as `F0 ... F7` to `…/Output/Dev<n>/SysEx`.

### Test by hand

WARNING: The `send` command of the tester plays on a real device.

1. Run `python3 SRC/Test/midi_tester.py list`.
2. Run `python3 SRC/Test/midi_tester.py listen`.
3. Run `python3 SRC/Test/midi_tester.py send --port 1 --note 60 --velocity 100`.

The tester needs `paho-mqtt`.

## Troubleshooting

| Problem | Cause | Action |
|---|---|---|
| No port appears | No MIDI device is connected, or `/dev/snd` is missing | Connect a device; check the compose devices |
| The log repeats that the subsystem is absent | There is no ALSA sequencer on the host | Load the sequencer on the host |
| A message is not sent | The topic or the payload is not in the grammar | Compare with `vectors/midi_wire.json` |
| `Dev<n>` changed | The port list changed | Read the `name` leaf again |

## Limits

- `Dev<n>` is the position in the list of ports. It is not a serial number.
- Ports whose names start with `APK.audio MIDI ` are the ports of the plugin. It ignores them.
- Input messages are not retained.

*Part of APK.audio. MIT Licence.*
