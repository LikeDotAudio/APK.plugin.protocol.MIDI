// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! The bus grammar of one MIDI message, both ways — the bridge's Published
//! Language, pinned by `SRC/vectors/midi_wire.json` (audit 2026-10-30).
//!
//! Under the contract's root `device_root()` = `APK.audio/System/Protocols/midi/Device`:
//!
//! ```text
//! Input/Dev<n>/Channel<c>/Note/<note>           payload velocity (0 = released)
//! Input/Dev<n>/Channel<c>/ControlChange/<cc>    payload value
//! Input/Dev<n>/Channel<c>/ProgramChange         payload program
//! Input/Dev<n>/Channel<c>/PitchBend             payload 0..16383 (8192 = centre)
//! Input/Dev<n>/Channel<c>/Raw/<status & 0xF0>   payload data1 (anything else)
//! Input/Dev<n>/SysEx                            payload hex bytes, "F0 … F7"
//! Output/Dev<n>/…                               the same shapes, sent to the port
//! ```
//!
//! `Channel1` on the bus is channel 0 on the wire. Every Input publish is
//! unretained (an event, not a state). SysEx crosses both ways so a HUI/MCU
//! surface's LCD text (`F0 00 00 66 05 00 …`) can travel the bus; a GUI sender
//! or a CSV writer tests itself against the same vector file.

/// The leaf a SysEx message rides under `Dev<n>`.
pub const SYSEX: &str = "SysEx";

/// One message read off a port → the topic path under `Input/Dev<n>/` and its payload.
///
/// `None` for an empty message only; every other status lands somewhere named.
pub fn input_message(raw: &[u8]) -> Option<(String, String)> {
    let status = *raw.first()?;
    if status == 0xF0 {
        return Some((SYSEX.to_owned(), sysex_hex(raw)));
    }
    let channel = (status & 0x0F) as u16 + 1;
    let command = status & 0xF0;
    let data1 = raw.get(1).copied().unwrap_or(0) as u16;
    let data2 = raw.get(2).copied().unwrap_or(0) as u16;
    let (path, value) = match command {
        0x80 => (format!("Channel{channel}/Note/{data1}"), 0),
        0x90 => (format!("Channel{channel}/Note/{data1}"), data2),
        0xB0 => (format!("Channel{channel}/ControlChange/{data1}"), data2),
        0xC0 => (format!("Channel{channel}/ProgramChange"), data1),
        0xE0 => (format!("Channel{channel}/PitchBend"), (data2 << 7) | data1),
        _ => (format!("Channel{channel}/Raw/{command}"), data1),
    };
    Some((path, value.to_string()))
}

/// `…/Output/Dev1/Channel1/Note/60` + payload → (port index, raw MIDI bytes), or
/// `None` for a topic that names no message this bridge knows how to send.
pub fn output_message(topic: &str, payload: &str) -> Option<(usize, Vec<u8>)> {
    let parts: Vec<&str> = topic.split('/').collect();
    // THE LEVEL AFTER `Output`, NOT THE FIRST ONE STARTING `Dev`. The
    // orchestrator's listener searched for the first `Dev…` level, and in
    // `…/midi/Device/Output/Dev1` that is `Device` — whose `ice` never parsed,
    // so every output press was dropped without a line. Fixed in the move.
    let dev_idx = parts.iter().position(|&p| p == "Output")? + 1;
    let port_idx = parts.get(dev_idx)?.strip_prefix("Dev")?.parse::<usize>().ok()?;
    let payload = payload.trim();
    if parts.get(dev_idx + 1) == Some(&SYSEX) && parts.len() == dev_idx + 2 {
        return parse_sysex(payload).map(|bytes| (port_idx, bytes));
    }
    if !(dev_idx + 2 < parts.len() && parts[dev_idx + 1].starts_with("Channel")) {
        return None;
    }
    let channel_display = parts[dev_idx + 1].trim_start_matches("Channel").parse::<u8>().ok()?;
    // Channel1 on the bus is channel 0 on the wire; Channel0 clamps to it. Past
    // Channel16 is refused: OR-ed into the status byte it would change the
    // COMMAND (Channel17 Note-on read as polyphonic aftertouch).
    if channel_display > 16 {
        return None;
    }
    let channel = channel_display.saturating_sub(1);
    let message_type = parts[dev_idx + 2];
    let data1 = parts.get(dev_idx + 3).and_then(|d| d.parse::<u8>().ok()).unwrap_or(0);
    let value = payload.parse::<u8>().unwrap_or(0);
    let raw = match message_type {
        "Note" if value > 0 => vec![0x90 | channel, data1, value],
        "Note" => vec![0x80 | channel, data1, 0],
        "ControlChange" => vec![0xB0 | channel, data1, value],
        "ProgramChange" => vec![0xC0 | channel, value, 0],
        "PitchBend" => {
            let pval = payload.parse::<u16>().unwrap_or(0);
            vec![0xE0 | channel, (pval & 0x7F) as u8, ((pval >> 7) & 0x7F) as u8]
        }
        _ => return None,
    };
    Some((port_idx, raw))
}

/// `F0 00 66 F7` — upper-case hex, one space between bytes.
pub fn sysex_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// A SysEx payload off the bus: hex bytes (spaces optional, any case), which
/// must open with `F0`, close with `F7` and carry only 7-bit data between —
/// anything else is refused rather than sent half-formed to a port.
pub fn parse_sysex(text: &str) -> Option<Vec<u8>> {
    let digits: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if digits.len() < 4 || digits.len() % 2 != 0 {
        return None;
    }
    let bytes = (0..digits.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&digits[i..i + 2], 16).ok())
        .collect::<Option<Vec<u8>>>()?;
    let (first, last) = (*bytes.first()?, *bytes.last()?);
    let inner_ok = bytes[1..bytes.len() - 1].iter().all(|b| *b < 0x80);
    (first == 0xF0 && last == 0xF7 && inner_ok).then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    const VECTORS: &str = include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/vectors/midi_wire.json"));

    fn bytes(v: &Value) -> Vec<u8> {
        v.as_array().unwrap().iter().map(|b| b.as_u64().unwrap() as u8).collect()
    }

    /// The vector file's root is the contract's, so a GUI sender testing
    /// against the file tests against the topics this bridge really uses.
    #[test]
    fn the_vectors_name_the_contract_root() {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        assert_eq!(v["version"], 1);
        assert_eq!(v["root"], crate::device_root());
    }

    #[test]
    fn every_output_vector_holds() {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        let root = crate::device_root();
        for case in v["output"].as_array().unwrap() {
            let topic = format!("{root}/{}", case["topic"].as_str().unwrap());
            let payload = case["payload"].as_str().unwrap();
            let got = output_message(&topic, payload);
            if case["refused"].as_bool() == Some(true) {
                assert_eq!(got, None, "{case}");
            } else {
                let want = (case["port"].as_u64().unwrap() as usize, bytes(&case["bytes"]));
                assert_eq!(got, Some(want), "{case}");
            }
        }
    }

    #[test]
    fn every_input_vector_holds() {
        let v: Value = serde_json::from_str(VECTORS).unwrap();
        for case in v["input"].as_array().unwrap() {
            let got = input_message(&bytes(&case["bytes"])).unwrap();
            assert_eq!(got.0, case["path"].as_str().unwrap(), "{case}");
            assert_eq!(got.1, case["payload"].as_str().unwrap(), "{case}");
        }
    }

    /// SysEx in and SysEx out are one shape: what the bridge publishes off a
    /// port is what it will send to one.
    #[test]
    fn sysex_round_trips() {
        let lcd = [0xF0, 0x00, 0x00, 0x66, 0x05, 0x00, 0x12, 0x00, 0x48, 0x49, 0xF7];
        let (path, payload) = input_message(&lcd).unwrap();
        assert_eq!(path, SYSEX);
        let topic = format!("{}/Output/Dev3/{path}", crate::device_root());
        assert_eq!(output_message(&topic, &payload), Some((3, lcd.to_vec())));
    }

    #[test]
    fn an_input_topic_is_not_an_output() {
        let topic = format!("{}/Input/Dev1/Channel1/Note/60", crate::device_root());
        assert_eq!(output_message(&topic, "1"), None);
    }
}
