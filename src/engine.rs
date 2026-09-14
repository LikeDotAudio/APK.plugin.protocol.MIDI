// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
// oaComMidi/Methods/oaMidiEngine_rs/mod.rs
// Author: Anthony Peter Kuzub (via Gemini)
// Version: 20260413.1400.1
//
// Description: Low-latency MIDI I/O engine. Utilizes `midir` for 
// platform-agnostic device management and provides an asynchronous 
// event bridge to the central Python orchestrator.

use pyo3::prelude::*;
use pyo3::types::{PyList, PyDict, PyBytes};
use midir::{MidiInput, MidiOutput, MidiInputConnection, MidiOutputConnection};
use crossbeam_channel::{unbounded, Receiver};
use std::sync::Mutex;

#[pyclass]
struct MidiEngine {
    input_conn: Mutex<Option<MidiInputConnection<()>>>,
    output_conn: Mutex<Option<MidiOutputConnection>>,
    receiver: Mutex<Receiver<MidiEvent>>,
}

struct MidiEvent {
    timestamp: u64,
    data: Vec<u8>,
}

#[pymethods]
impl MidiEngine {
    #[new]
    fn new() -> Self {
        let (_, rx) = unbounded();
        MidiEngine {
            input_conn: Mutex::new(None),
            output_conn: Mutex::new(None),
            receiver: Mutex::new(rx),
        }
    }

    fn list_inputs(&self) -> PyResult<Vec<String>> {
        let midi_in = MidiInput::new("APK.audio MIDI Input List").map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(e.to_string()))?;
        let ports = midi_in.ports();
        let names: Vec<String> = ports.iter().map(|p| midi_in.port_name(p).unwrap_or_default()).collect();
        Ok(names)
    }

    fn list_outputs(&self) -> PyResult<Vec<String>> {
        let midi_out = MidiOutput::new("APK.audio MIDI Output List").map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(e.to_string()))?;
        let ports = midi_out.ports();
        let names: Vec<String> = ports.iter().map(|p| midi_out.port_name(p).unwrap_or_default()).collect();
        Ok(names)
    }

    fn open_input(&self, port_index: usize) -> PyResult<()> {
        let midi_in = MidiInput::new("APK.audio MIDI Input").map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(e.to_string()))?;
        let ports = midi_in.ports();
        if port_index >= ports.len() {
            return Err(PyErr::new::<pyo3::exceptions::PyValueError, _>("Port index out of range"));
        }
        
        let (transmitter, receiver) = unbounded();
        {
            let mut receiver_lock = self.receiver.lock().unwrap();
            *receiver_lock = receiver;
        }
        
        let port = &ports[port_index];
        let conn = midi_in.connect(port, "APK.audio-Input-Connection", move |timestamp, data, _| {
            let _ = transmitter.send(MidiEvent { timestamp: timestamp, data: data.to_vec() });
        }, ()).map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(e.to_string()))?;
        
        let mut conn_lock = self.input_conn.lock().unwrap();
        *conn_lock = Some(conn);
        Ok(())
    }

    fn get_buffered_events<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyList>> {
        let list = PyList::empty_bound(py);
        let receiver = self.receiver.lock().unwrap();
        while let Ok(event) = receiver.try_recv() {
            let dict = PyDict::new_bound(py);
            dict.set_item("timestamp", event.timestamp)?;
            dict.set_item("data", PyBytes::new_bound(py, &event.data))?;
            list.append(dict)?;
        }
        Ok(list)
    }

    fn publish_devices_mqtt(&self, broker_ip: &str, port: u16, base_topic: &str) -> PyResult<()> {
        // A MISSING SUBSYSTEM RAISES; AN EMPTY BENCH PUBLISHES — PLAN-1101.01.
        // `scan_*` used to hand back `vec![]` for both, so a container with no
        // ALSA sequencer published an empty retained device family that reads
        // on the bus as "this node has no MIDI hardware plugged in" — which is
        // a claim about the bench made by a process that could not look.
        let inputs = crate::scan::scan_inputs()
            .map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(
                format!("the MIDI input subsystem is unavailable, so there is nothing \
                         to publish about: {e}")))?;
        let outputs = crate::scan::scan_outputs()
            .map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(
                format!("the MIDI output subsystem is unavailable, so there is nothing \
                         to publish about: {e}")))?;
        // `previous` is `None`: this door is a ONE-SHOT. `publish_devices_mqtt`
        // takes the prior port set so a keyboard that went away can have its
        // retained topics cleared (PLAN-1100.01), and that is `MidiAgent`'s
        // business — it supervises the port set and knows what changed. A
        // single call from Python has no prior pass to compare against and must
        // not invent one, which would clear topics it never published.
        crate::mqtt_publish::publish_devices_mqtt(broker_ip, port, base_topic, inputs, outputs, None)
            .map_err(|e| PyErr::new::<pyo3::exceptions::PyRuntimeError, _>(e))
    }

    fn close(&self) {
        let mut in_lock = self.input_conn.lock().unwrap();
        *in_lock = None;
        let mut out_lock = self.output_conn.lock().unwrap();
        *out_lock = None;
    }
}

#[pymodule]
// Inline comment: Logic for oamidiengine_rs
pub fn oamidiengine_rs(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MidiEngine>()?;
    Ok(())
}
