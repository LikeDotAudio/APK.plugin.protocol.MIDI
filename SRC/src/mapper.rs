// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
// oaComMidi/Methods/oaMidiMapper_rs/mod.rs
// Author: Gemini Architect
// Version: 20260413.1400.1
//
// Description: MIDI parameter mapping engine. Translates raw 
// MIDI control changes and notes into APK.audio state topic updates.

use apkaudio_contracts::topics::{self, TopicError};
#[cfg(feature = "python")]
use pyo3::prelude::*;
use regex::Regex;
use once_cell::sync::Lazy;

static RE_SANITIZE: Lazy<Regex> = Lazy::new(|| Regex::new(r"[^a-zA-Z0-9]").unwrap());
static RE_UNDERSCORES: Lazy<Regex> = Lazy::new(|| Regex::new(r"_{2,}").unwrap());
static RE_DIGITS: Lazy<Regex> = Lazy::new(|| Regex::new(r"\d+").unwrap());

/// The bus identifier for a MIDI port, from whatever the platform called it.
///
/// Plain Rust rather than a `#[pyfunction]` body on purpose: the workspace lane
/// builds with `--all-features`, which unifies pyo3 to `extension-module` and
/// links no libpython, so a test that touches a `PyResult` cannot link. The
/// translations live here and the pyo3 wrappers below are three lines each.
pub fn sanitized_identifier(port_name: Option<&str>) -> String {
    let name = match port_name {
        Some(given) => given,
        None => return "unknown_device".to_string(),
    };

    // ALSA writes `nanoKONTROL2:  MIDI 1`; everything past the colon is the
    // port ordinal, not the device.
    let name_part = name.split(':').next().unwrap_or(name);
    let sanitized = RE_SANITIZE.replace_all(name_part, "_").to_lowercase();
    let collapsed = RE_UNDERSCORES.replace_all(&sanitized, "_");
    let result = collapsed.trim_matches('_').to_string();

    if result.is_empty() { "unknown".to_string() } else { result }
}

#[cfg(feature = "python")]
#[pyfunction]
fn sanitize_id(port_name: Option<String>) -> PyResult<String> {
    Ok(sanitized_identifier(port_name.as_deref()))
}

/// The retained topic one MIDI event lands on, and the value it carries there.
///
/// A note-off publishes 0 whatever velocity arrived with it: the topic is the
/// note's state, and a release is not a quieter press. That sentence is the
/// measurement behind the `midi` family's `retained-state` class in
/// `contracts/src/topics/tree.ts`; nothing publishes this tree yet, so there is
/// no `retain=` flag anywhere to read it off instead.
///
/// BUILT BY THE CONTRACT, NOT BY `format!` (guideline T2). Until PLAN-452.01
/// this concatenated the topic here, which meant it could not refuse anything:
/// `channel` is a `u8` and `ch200` was a topic this would have published into a
/// namespace no subscriber binds, with no error at either end. The builder
/// returns `Err` for that, and for a device or message type carrying a `/`.
pub fn topic_and_value(
    device_identifier: &str, message_type: &str, channel: u8, note_or_control: u8, value: u8,
) -> Result<(String, u8), TopicError> {
    let channel_leaf = topics::midi_channel(channel)?;
    let (control, carried) = match message_type {
        "control_change" => (format!("cc{}", note_or_control), value),
        "note_on" => (format!("note{}", note_or_control), value),
        "note_off" => (format!("note{}", note_or_control), 0),
        other => (other.to_string(), 0),
    };
    let topic = topics::midi_control(device_identifier, &channel_leaf, &control)?;
    Ok((topic, carried))
}

/// The refusal reaches Python as a `ValueError` rather than a topic nobody
/// binds: the caller passed a channel or a message type the tree cannot carry,
/// and that is a fact about its input, not a transport failure.
#[cfg(feature = "python")]
#[pyfunction]
fn midi_to_topic(dev_id: String, message_type: String, channel: u8, note_or_cc: u8, value: u8) -> PyResult<(String, u8)> {
    topic_and_value(&dev_id, &message_type, channel, note_or_cc, value)
        .map_err(|bad| PyErr::new::<pyo3::exceptions::PyValueError, _>(bad.to_string()))
}

/// The first run of digits in a topic segment, or 0 when it carries none.
pub fn first_number(topic_part: &str) -> u8 {
    RE_DIGITS
        .find(topic_part)
        .and_then(|digits| digits.as_str().parse::<u8>().ok())
        .unwrap_or(0)
}

#[cfg(feature = "python")]
#[pyfunction]
fn parse_channel_and_val(topic_part: String) -> PyResult<u8> {
    Ok(first_number(&topic_part))
}

#[cfg(feature = "python")]
#[pymodule]
// Inline comment: Logic for oamidimapper_rs
pub fn oamidimapper_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(sanitize_id, m)?)?;
    m.add_function(wrap_pyfunction!(midi_to_topic, m)?)?;
    m.add_function(wrap_pyfunction!(parse_channel_and_val, m)?)?;
    Ok(())
}


// These exercise the two pure translations this crate owns. They must not
// `unwrap()` a `PyResult`: the workspace lane builds with `--all-features`, which
// unifies pyo3 to `extension-module` — no libpython is linked, so anything that
// reaches `PyErr`'s Debug impl leaves `PyExc_TypeError` undefined at link time.

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_change_becomes_its_topic_and_carries_its_value() {
        assert_eq!(
            topic_and_value("nanokontrol2", "control_change", 0, 7, 100).unwrap(),
            ("APK.audio/MIDI/nanokontrol2/ch0/cc7".to_string(), 100)
        );
    }

    #[test]
    fn note_off_publishes_zero_whatever_velocity_arrived_with_it() {
        assert_eq!(
            topic_and_value("keystep", "note_off", 3, 60, 127).unwrap(),
            ("APK.audio/MIDI/keystep/ch3/note60".to_string(), 0)
        );
    }

    #[test]
    fn an_unknown_message_type_still_lands_somewhere_named() {
        assert_eq!(
            topic_and_value("keystep", "Aftertouch", 1, 0, 9).unwrap(),
            ("APK.audio/MIDI/keystep/ch1/Aftertouch".to_string(), 0)
        );
    }

    /// The channel arrives as a `u8` and the MIDI 1.0 status byte carries four
    /// bits, so 16 is not a channel. Before the contract built this topic there
    /// was nothing here to say so and `ch200` went out silently.
    #[test]
    fn a_channel_the_wire_cannot_carry_is_refused_rather_than_published() {
        assert!(topic_and_value("keystep", "note_on", 16, 60, 100).is_err());
        assert!(topic_and_value("keystep", "note_on", 200, 60, 100).is_err());
        assert!(topic_and_value("keystep", "note_on", 15, 60, 100).is_ok());
    }

    /// A message type is passed through verbatim by the fourth arm above, so it
    /// is the one segment a driver rather than this crate decides. A `/` in it
    /// would publish one level deeper than anything subscribes.
    #[test]
    fn a_message_type_carrying_a_separator_is_refused() {
        assert!(topic_and_value("keystep", "sysex/raw", 0, 0, 0).is_err());
        assert!(topic_and_value("key/step", "note_on", 0, 60, 1).is_err());
    }

    #[test]
    fn a_port_name_reduces_to_one_identifier_and_a_missing_one_says_so() {
        assert_eq!(sanitized_identifier(Some("nanoKONTROL2:  MIDI 1")), "nanokontrol2");
        assert_eq!(sanitized_identifier(Some("---")), "unknown");
        assert_eq!(sanitized_identifier(None), "unknown_device");
    }

    #[test]
    fn a_channel_is_read_out_of_the_digits_and_a_wordless_part_is_zero() {
        assert_eq!(first_number("ch12"), 12);
        assert_eq!(first_number("cc"), 0);
    }
}
