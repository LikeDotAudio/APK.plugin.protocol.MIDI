#!/usr/bin/env python3
# Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
# MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
"""
MIDI Tester Script for APK.audio
Tests the rust backend (oamidiengine_rs) MIDI engine.
"""
import sys
import os
import time
import argparse

# THE NODE ROOT IS FOUND, NOT COUNTED, for the reason `Protocol-RS232/SERIAL.py`
# spells out above its own `_node_root()`: this crate has moved three times, a
# hard-coded parent count was wrong after two of them, and it SAID NOTHING
# either time -- `sys.path.insert` of a directory that is not there does not
# raise, it just adds a path nothing is under.
#
# THE COUNT WAS WRONG WHEN THIS WAS WRITTEN, and in the direction that hides it.
# The comment here said `APK:DOCKERS/APK:BareMetal/` was three parents up and
# held `Core/`. Three parents up is `APK:DOCKERS/APK:BareMetal/SRC/`, which is a
# different directory that ALSO holds a `Core/` -- so the insert was right and
# the sentence explaining it was wrong, which is the worst version of this
# defect: the next person to move this file recounts against the sentence.
# PLAN-910.03; PLAN-861.02 swept the dead `backend/` level out of it and left
# the arithmetic as it found it.
#
# THE MARKER IS THE THING THE FALLBACK IMPORTS: `Core/Cargo.toml`, the
# oaRustCore crate, because `Core.oaRustCore` resolves only from the directory
# that holds `Core/`. The old marker (`Cargo.toml` beside `contracts/`) stopped
# matching anything once the node lost its workspace Cargo.toml, so the climb
# ran out and returned `PODS/POD.THICK/PLUGINS`, where no `Core/` is
# (LOOSE-plugin-midi-testmiditesterpy-noderoot-resolves). The plugin and the
# node are siblings in the pod now, so each level is also asked for
# `NODE.BareMetal/SRC/Core/` beside it. Bounded at six levels so a copy of this
# file dropped outside the pod fails as a missing engine, not a climb to `/`.
from pathlib import Path as _Path


def _holds_core(directory):
    return (directory / "Core" / "Cargo.toml").is_file()


def _node_root(start):
    directory = start
    for _ in range(6):
        parent = directory.parent
        if parent == directory:
            break
        directory = parent
        if _holds_core(directory):
            return directory
        sibling = directory / "NODE.BareMetal" / "SRC"
        if _holds_core(sibling):
            return sibling
    # Not found: say so in the STDERR note below rather than guess a directory.
    return start.parent


_NODE_ROOT = _node_root(_Path(__file__).resolve())
sys.path.insert(0, str(_NODE_ROOT))

# WHY THIS PRINTS INSTEAD OF PASSING. `except ImportError: pass  # Will handle
# gracefully below` is what turned a wrong path into a quiet no-op: the two
# imports are separate facts and one `pass` covered both, so a missing engine
# and a missing `Core` were the same silence. They are reported separately now,
# on STDERR -- every consumer of this script reads stdout, and the outcome, the
# listing and the exit code are all unchanged by a note on the other stream.
#
# `oamidiengine_rs` IS NOT A WHEEL OF ITS OWN. It is a submodule of oaRustCore
# (`NODE.BareMetal/SRC/Core`, `add_submodule!(engine, oamidiengine_rs, …)`),
# which registers it in `sys.modules` under its bare names WHEN oaRustCore IS
# IMPORTED — so `import oamidiengine_rs` works only after one of these did.
# No image builds oaRustCore (the NODE.BareMetal image builds only the
# orchestrator binary), so it is built by hand, once (LOOSE-midi):
#
#     maturin build --release -o /tmp/wheels \
#         -m PODS/POD.THICK/NODE.BareMetal/SRC/Core/Cargo.toml
#     pip install --target /tmp/oarust /tmp/wheels/oarustcore-*.whl
#     PYTHONPATH=/tmp/oarust python3 PODS/POD.THICK/PLUGINS/PLUGIN.MIDI/SRC/Test/midi_tester.py list
#
# `oaRustCore` (the installed wheel) is tried first, then `Core.oaRustCore`
# (a .so dropped beside the node's Core/). Each miss is reported on STDERR;
# every consumer of this script reads stdout.
BUILD_HINT = ("build it: maturin build --release -o /tmp/wheels -m "
              "PODS/POD.THICK/NODE.BareMetal/SRC/Core/Cargo.toml, then pip install "
              "--target /tmp/oarust /tmp/wheels/oarustcore-*.whl and set PYTHONPATH=/tmp/oarust")
_loaded = None
for _module in ("oaRustCore", "Core.oaRustCore"):
    try:
        __import__(_module)
        _loaded = _module
        break
    except ImportError as _err:
        print(f"\u2139 [MIDI] {_module} is not importable (node root {_NODE_ROOT}): {_err}",
              file=sys.stderr)

# Inline comment: Logic for main
def main():
    ap = argparse.ArgumentParser(prog="midi_tester")
    ap.add_argument("action", nargs="?", default="daemon", choices=["list", "listen", "publish", "daemon"])
    ap.add_argument("--port", type=int, default=0, help="Port index to listen to")
    arguments = ap.parse_args()

    try:
        import oamidiengine_rs
        engine = oamidiengine_rs.MidiEngine()
        print("🔧 [MIDI] Using Rust backend (oamidiengine_rs)")
    except ImportError as e:
        print(f"❌ [MIDI] Could not import Rust MIDI backend: {e} — {BUILD_HINT}")
        sys.exit(1)

    print("\n🔎 [MIDI] Inputs:")
    inputs = engine.list_inputs()
    for i, name in enumerate(inputs):
        print(f"   [{i}] {name}")

    print("\n🔎 [MIDI] Outputs:")
    outputs = engine.list_outputs()
    for i, name in enumerate(outputs):
        print(f"   [{i}] {name}")

    if arguments.action == "publish":
        print("\n🚀 [MIDI-MQTT] Publishing discovered devices to MQTT...")
        import configparser
        configuration = configparser.ConfigParser()
        ini_path = os.path.join(os.path.dirname(__file__), "..", "config.ini")
        configuration.read(ini_path)
        base_topic = configuration.get("midi", "topic_device", fallback="APK.audio/System/Protocols/midi/Device")
        
        try:
            engine.publish_devices_mqtt("127.0.0.1", 1883, base_topic)
            print("✅ [MIDI-MQTT] Publish complete!")
        except Exception as e:
            print(f"❌ [MIDI-MQTT] Publish failed: {e}")
        
        sys.exit(0)

    if arguments.action == "listen":
        if not inputs:
            print("\n❌ No inputs to listen to.")
            sys.exit(1)
        
        if arguments.port >= len(inputs):
            print(f"\n❌ Port index {arguments.port} is out of range.")
            sys.exit(1)

        print(f"\n🎧 [MIDI] Opening input port {arguments.port} ({inputs[arguments.port]})...")
        engine.open_input(arguments.port)
        
        print("   Listening for events... (Press Ctrl+C to stop)")
        try:
            while True:
                events = engine.get_buffered_events()
                for event in events:
                    print(f"   📥 [MIDI IN] timestamp: {event['timestamp']}, data: {list(event['data'])}")
                time.sleep(0.01)
        except KeyboardInterrupt:
            print("\n🛑 Stopped listening.")
        finally:
            engine.close()

    if arguments.action == "daemon":
        if not inputs:
            print("\n❌ No inputs to listen to.")
            sys.exit(1)
        
        if arguments.port >= len(inputs):
            print(f"\n❌ Port index {arguments.port} is out of range.")
            sys.exit(1)

        import configparser
        import json
        try:
            import paho.mqtt.client as mqtt
            from paho.mqtt.enums import CallbackAPIVersion
        except ImportError:
            print("❌ Please install paho-mqtt: pip install paho-mqtt")
            sys.exit(1)

        # Auto-detect physical port if user didn't explicitly specify one
        target_port = arguments.port
        if len(sys.argv) == 1 and len(inputs) > 1 and "Through" in inputs[0]:
            target_port = 1

        configuration = configparser.ConfigParser()
        ini_path = os.path.join(os.path.dirname(__file__), "..", "config.ini")
        configuration.read(ini_path)
        base_topic = configuration.get("midi", "topic_device", fallback="APK.audio/System/Protocols/midi/Device")

        client = mqtt.Client(callback_api_version=CallbackAPIVersion.VERSION2, client_id=f"midi-tester-{os.getpid()}")
        client.connect("127.0.0.1", 1883, 60)
        client.loop_start()

        print(f"\n🎧 [MIDI DAEMON] Opening input port {target_port} ({inputs[target_port]})...")
        engine.open_input(target_port)
        
        print(f"   Listening for events and publishing to {base_topic}/Input/Dev{target_port}/... (Press Ctrl+C to stop)")
        try:
            while True:
                events = engine.get_buffered_events()
                for event in events:
                    message_bytes = list(event['data'])
                    if len(message_bytes) >= 1:
                        status = message_bytes[0]
                        channel = (status & 0x0F) + 1
                        command = status & 0xF0
                        
                        data1 = message_bytes[1] if len(message_bytes) > 1 else 0
                        data2 = message_bytes[2] if len(message_bytes) > 2 else 0
                        
                        subtopic = ""
                        payload_value = 0
                        
                        if command == 128:
                            subtopic = f"Channel{channel}/Note/{data1}"
                            payload_value = 0
                        elif command == 144:
                            subtopic = f"Channel{channel}/Note/{data1}"
                            payload_value = data2
                        elif command == 176:
                            subtopic = f"Channel{channel}/ControlChange/{data1}"
                            payload_value = data2
                        elif command == 192:
                            subtopic = f"Channel{channel}/ProgramChange"
                            payload_value = data1
                        elif command == 224:
                            subtopic = f"Channel{channel}/PitchBend"
                            payload_value = (data2 << 7) | data1
                        else:
                            subtopic = f"Channel{channel}/Raw/{command}"
                            payload_value = data1
                            
                        print(f"   📥 [MIDI IN] raw: {message_bytes}")
                        topic = f"{base_topic}/Input/Dev{target_port}/{subtopic}"
                        print(f"   📡 [MQTT PUB] {topic} = {payload_value}")
                        client.publish(topic, str(payload_value))
                time.sleep(0.01)
        except KeyboardInterrupt:
            print("\n🛑 Stopped listening.")
        finally:
            engine.close()
            client.loop_stop()
            client.disconnect()

if __name__ == "__main__":
    main()
