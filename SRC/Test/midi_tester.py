#!/usr/bin/env python3
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
"""Bench tester for the MIDI bridge (`apk-midi`, container Plugin-MIDI) — OVER THE BUS.

    python3 midi_tester.py list                        # the ports the bridge advertises (retained)
    python3 midi_tester.py listen                      # every Input event, SysEx included, until Ctrl+C
    python3 midi_tester.py send --port 1 --note 60 --velocity 100
    python3 midi_tester.py send --port 1 --cc 7 --value 64 --channel 2
    python3 midi_tester.py send --port 4 --sysex "F0 00 00 66 05 00 12 00 48 F7"

WHY OVER THE BUS (audit 2026-10-30). This used to drive the pyo3 `MidiEngine`
oaRustCore mounted in-process (`oamidiengine_rs`). The node links no plugin
in-process any more and the plugin's `python` feature is retired, so the one
MIDI I/O path is the bridge itself; this tester exercises exactly what a GUI
sender does. Topics come from `../vectors/midi_wire.json` — the same table the
bridge's `src/wire.rs` tests hold — so the tester and the bridge cannot drift.
The copy in NODE.BareMetal's docs was retired in favour of this one.

Broker: MQTT_HOST / MQTT_PORT (default 127.0.0.1:1883); credentials
APK_MQTT_USERNAME / APK_MQTT_PASSWORD, the runner's rule. Needs `paho-mqtt`.
"""
import argparse
import json
import os
import sys
import time
from pathlib import Path

VECTORS = json.loads((Path(__file__).resolve().parent.parent / "vectors" / "midi_wire.json").read_text())
ROOT = VECTORS["root"]


def output_topic(args):
    """The Output topic and payload for one `send`, in the bridge's grammar."""
    dev = f"{ROOT}/Output/Dev{args.port}"
    if args.sysex is not None:
        return f"{dev}/SysEx", args.sysex
    channel = f"Channel{args.channel}"
    if args.note is not None:
        return f"{dev}/{channel}/Note/{args.note}", str(args.velocity)
    if args.cc is not None:
        return f"{dev}/{channel}/ControlChange/{args.cc}", str(args.value)
    if args.program is not None:
        return f"{dev}/{channel}/ProgramChange", str(args.program)
    if args.bend is not None:
        return f"{dev}/{channel}/PitchBend", str(args.bend)
    raise SystemExit("send needs one of --note, --cc, --program, --bend, --sysex")


def connect():
    try:
        import paho.mqtt.client as mqtt
        from paho.mqtt.enums import CallbackAPIVersion
    except ImportError:
        raise SystemExit("❌ install paho-mqtt: pip install 'paho-mqtt>=2'")
    client = mqtt.Client(callback_api_version=CallbackAPIVersion.VERSION2, client_id=f"midi-tester-{os.getpid()}")
    user = os.environ.get("APK_MQTT_USERNAME")
    if user:
        client.username_pw_set(user, os.environ.get("APK_MQTT_PASSWORD"))
    client.connect(os.environ.get("MQTT_HOST", "127.0.0.1"), int(os.environ.get("MQTT_PORT", "1883")), 30)
    return client


def main():
    ap = argparse.ArgumentParser(prog="midi_tester", description=__doc__.splitlines()[0])
    ap.add_argument("action", choices=["list", "listen", "send"])
    ap.add_argument("--port", type=int, default=0, help="Dev<n> on the bus")
    ap.add_argument("--channel", type=int, default=1, help="1..16 (Channel1 is wire channel 0)")
    ap.add_argument("--note", type=int)
    ap.add_argument("--velocity", type=int, default=100)
    ap.add_argument("--cc", type=int)
    ap.add_argument("--value", type=int, default=0)
    ap.add_argument("--program", type=int)
    ap.add_argument("--bend", type=int, help="0..16383, 8192 = centre")
    ap.add_argument("--sysex", help='hex bytes, "F0 … F7"')
    ap.add_argument("--seconds", type=float, default=2.0, help="list: how long to collect retained ports")
    args = ap.parse_args()

    if args.action == "send":
        topic, payload = output_topic(args)
        client = connect()
        client.loop_start()
        client.publish(topic, payload).wait_for_publish(5)
        print(f"📡 {topic} = {payload}")
        client.loop_stop()
        client.disconnect()
        return 0

    client = connect()
    seen = {}

    def on_message(_c, _u, msg):
        text = msg.payload.decode("utf-8", "replace")
        if args.action == "listen":
            print(f"📥 {msg.topic[len(ROOT) + 1:]} = {text}")
        elif text:
            seen[msg.topic[len(ROOT) + 1:]] = text

    client.on_message = on_message
    client.subscribe(f"{ROOT}/Input/#" if args.action == "listen" else f"{ROOT}/+/+/name")
    if args.action == "listen":
        print(f"🎧 {ROOT}/Input/# (Ctrl+C to stop)")
        try:
            client.loop_forever()
        except KeyboardInterrupt:
            pass
        return 0
    client.loop_start()
    time.sleep(args.seconds)
    client.loop_stop()
    if not seen:
        print(f"no ports advertised under {ROOT} (is Plugin-MIDI up?)")
        return 1
    for leaf in sorted(seen):
        print(f"   {leaf.rsplit('/name', 1)[0]}: {seen[leaf]}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
