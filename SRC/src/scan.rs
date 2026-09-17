// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
//! One-shot port enumeration, one side at a time.
//!
//! `Err` IS NOT "NOTHING IS PLUGGED IN". It is the MIDI subsystem itself being
//! unavailable — no ALSA sequencer, no CoreMIDI — which is a configuration
//! fault that will not fix itself. An `Ok` carrying an empty vector is the
//! ordinary state of a bench whose keyboard is still in its case. The two want
//! different responses from every caller, which is the contract
//! `crate::enumerate_ports` states at length and the reason this module now
//! keeps it too: both functions here returned `vec![]` for both facts until
//! PLAN-1101.01, so the crate's own self test read `0 in, 0 out` on a machine
//! with no MIDI subsystem at all and called it a pass.
//!
//! TWO CLIENTS AND NOT ONE `enumerate_ports`, DELIBERATELY. That function opens
//! an input client AND an output client and fails if either does, which is
//! right for the supervisor — it attaches to both sides and cannot run half
//! attached. It is wrong here: a caller asking only for inputs should not be
//! told the subsystem is gone because the output side is what refused, and on
//! ALSA the two really can differ (a sequencer with no writable client). So
//! these stay two calls, each opening only the client it needs, and the
//! difference between the two shapes is a fact about what the caller is doing
//! rather than duplication.

use midir::{MidiInput, MidiOutput};

/// The input ports, or why the input subsystem could not be asked.
pub fn scan_inputs() -> Result<Vec<String>, String> {
    let midi_in = MidiInput::new("APK.audio Scanner Input").map_err(|e| e.to_string())?;
    Ok(midi_in
        .ports()
        .iter()
        .filter_map(|p| midi_in.port_name(p).ok())
        .collect())
}

/// The output ports, or why the output subsystem could not be asked.
pub fn scan_outputs() -> Result<Vec<String>, String> {
    let midi_out = MidiOutput::new("APK.audio Scanner Output").map_err(|e| e.to_string())?;
    Ok(midi_out
        .ports()
        .iter()
        .filter_map(|p| midi_out.port_name(p).ok())
        .collect())
}

/// The one sentence a reader gets about a scan, and it says WHICH of the two
/// facts was measured.
///
/// This is the whole of PLAN-1101.01 step 2. `0 in, 0 out` and "there is no
/// MIDI subsystem on this machine" are different evidence about different
/// problems — one is a keyboard in its case, the other is a container started
/// without `/dev/snd` — and the self test printed the first sentence for both.
///
/// A FUNCTION AND NOT A `format!` AT THE CALL SITE, so the branch has a name
/// and can be proved without an ALSA sequencer: nothing in a test can take the
/// subsystem away halfway through, but everything in a test can hand this
/// function the two shapes and read the sentence back.
pub fn describe(inputs: &Result<Vec<String>, String>, outputs: &Result<Vec<String>, String>) -> String {
    match (inputs, outputs) {
        (Ok(i), Ok(o)) => format!("{} in, {} out", i.len(), o.len()),
        (Err(i), Err(o)) if i == o => {
            format!("there is no MIDI subsystem on this machine: {i}")
        }
        (Err(i), Err(o)) => {
            format!("there is no MIDI subsystem on this machine: input {i}, output {o}")
        }
        (Err(i), Ok(o)) => format!("no MIDI input subsystem ({i}); {} out", o.len()),
        (Ok(i), Err(o)) => format!("{} in; no MIDI output subsystem ({o})", i.len()),
    }
}

/// True when neither side could be opened at all — the subsystem is absent
/// rather than idle. The self test grades on this and not on a port count.
pub fn subsystem_absent(
    inputs: &Result<Vec<String>, String>,
    outputs: &Result<Vec<String>, String>,
) -> bool {
    inputs.is_err() && outputs.is_err()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn no_subsystem() -> Result<Vec<String>, String> {
        Err("ALSA sequencer not available".to_string())
    }

    /// PLAN-1101.01's close condition: the scan door reports a subsystem
    /// failure distinctly from an empty port list. These are the two sentences
    /// that used to be one.
    #[test]
    fn an_empty_bench_and_a_missing_subsystem_do_not_read_the_same() {
        let empty = describe(&Ok(Vec::new()), &Ok(Vec::new()));
        let absent = describe(&no_subsystem(), &no_subsystem());

        assert_eq!(empty, "0 in, 0 out");
        assert!(absent.contains("no MIDI subsystem"), "{absent}");
        assert_ne!(empty, absent);

        assert!(!subsystem_absent(&Ok(Vec::new()), &Ok(Vec::new())));
        assert!(subsystem_absent(&no_subsystem(), &no_subsystem()));
    }

    /// One side gone is not "no subsystem". `enumerate_ports` cannot say this
    /// at all — it opens both clients and fails on either — which is why these
    /// two functions were not collapsed into it.
    #[test]
    fn one_side_failing_names_the_side_and_is_not_a_missing_subsystem() {
        let ports = Ok(vec!["Launchpad".to_string()]);
        let out_gone = describe(&ports, &no_subsystem());
        let in_gone = describe(&no_subsystem(), &ports);

        assert!(out_gone.starts_with("1 in;"), "{out_gone}");
        assert!(out_gone.contains("no MIDI output subsystem"), "{out_gone}");
        assert!(in_gone.contains("no MIDI input subsystem"), "{in_gone}");
        assert!(in_gone.ends_with("1 out"), "{in_gone}");

        assert!(!subsystem_absent(&ports, &no_subsystem()));
        assert!(!subsystem_absent(&no_subsystem(), &ports));
    }

    /// The counts are the port counts and not the vector's debug shape.
    #[test]
    fn a_populated_bench_reads_as_counts() {
        let inputs = Ok(vec!["A".to_string(), "B".to_string(), "C".to_string()]);
        let outputs = Ok(vec!["A".to_string()]);
        assert_eq!(describe(&inputs, &outputs), "3 in, 1 out");
    }
}
