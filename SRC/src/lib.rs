// Part of the APK.audio project — http://APK.audio — made by Anthony Kuzub
// MIT Licence. Free, for everyone, for ever. Full text in LICENSE at the root.
use midir::{MidiInput, MidiInputConnection, Ignore};
use serde_json::{json, Value};
use tokio::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::error::Error;

/// The unified internal state format for MIDI events
#[derive(Debug, Clone)]
pub struct MidiEvent {
    pub address: String,
    pub value: Value,
}

/// What the system says is plugged in, right now.
///
/// IT IS COMPARED, NOT JUST READ. `PartialEq` is the whole reason this is a
/// type rather than two loose `Vec<String>`s: the supervisor attaches and
/// republishes on a CHANGE in the port set, never once per poll, or the
/// retained device family under `APK.audio/System/Protocols/midi/Device`
/// becomes a poll log. PLAN-1017.01.
///
/// ORDER IS PART OF IDENTITY HERE, and that is deliberate rather than sloppy.
/// The index is what `Dev{n}` in the bus topics is derived from, so a port
/// list that arrives in a different order really is a different attachment and
/// really does need republishing — `mqtt_publish` has the long note on why the
/// registry's identity is the port NAME even though the topic carries the
/// index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MidiPorts {
    pub inputs: Vec<String>,
    pub outputs: Vec<String>,
}

impl MidiPorts {
    /// Nothing is plugged in. Not an error — the ordinary state of a bench
    /// whose keyboard is still in its case.
    pub fn is_empty(&self) -> bool {
        self.inputs.is_empty() && self.outputs.is_empty()
    }
}

/// One pass at asking the platform what is plugged in.
///
/// `Err` IS NOT "NOTHING IS PLUGGED IN". It is the MIDI subsystem itself being
/// unavailable — no ALSA sequencer, no CoreMIDI — which is a configuration
/// fault that will not fix itself, and the supervisor paces it on a completely
/// different curve from an empty port list. `scan::scan_inputs` erased exactly
/// that distinction until PLAN-1101.01 and now keeps it too — but it is still
/// not reused here, and the reverse is also true: this opens BOTH clients and
/// fails if either does, because the supervisor attaches to both sides and
/// cannot run half attached. `scan` opens one at a time for callers that want
/// one side. That module's header has the long form.
pub fn enumerate_ports() -> Result<MidiPorts, String> {
    let midi_in = MidiInput::new("APK.audio MIDI Input List").map_err(|e| e.to_string())?;
    let midi_out = midir::MidiOutput::new("APK.audio MIDI Output List").map_err(|e| e.to_string())?;
    Ok(MidiPorts {
        inputs: midi_in.ports().iter().filter_map(|p| midi_in.port_name(p).ok())
            .filter(|name| !is_own_port(name)).collect(),
        outputs: midi_out.ports().iter().filter_map(|p| midi_out.port_name(p).ok())
            .filter(|name| !is_own_port(name)).collect(),
    })
}

/// A port this agent opened itself, and therefore not a device.
///
/// ON ALSA EVERY CONNECTION IS A SEQUENCER CLIENT WITH A PORT OF ITS OWN, and
/// the next enumeration lists it beside the hardware. The supervisor took each
/// one for a newly plugged-in device, attached to it — which opened another
/// client — and so the port set CHANGED ON EVERY PASS: 1, 2, 3 … 16 ports, a
/// feedback loop of the bridge listening to itself, and a device publish per
/// pass. Measured on 2026-09-17 (PLAN-3319.01): sixteen `APK.audio MIDI Output
/// n` "devices" on a bench with nothing plugged in. Every client this crate
/// opens is named `APK.audio MIDI …`, so that prefix is what is left out.
pub fn is_own_port(name: &str) -> bool {
    name.starts_with("APK.audio MIDI ")
}

/// Run a synchronous platform call without holding a tokio worker hostage.
///
/// `enumerate_ports` and `attach` are ALSA sequencer FFI -- opening a client,
/// walking the port list, connecting -- and the supervisor calls them from an
/// `async fn` the orchestrator spawns on the same multi-thread runtime as
/// `axum::serve`. A sequencer that is slow to answer took one of that pool's
/// workers for as long as it took. PLAN-3317.01.
///
/// `block_in_place` AND NOT `spawn_blocking`, because `attach` borrows `self`
/// and the connections it builds are stored behind that borrow; a
/// `spawn_blocking` closure must be `'static`, which would mean an
/// `Arc<MidiAgent>` in the public signature for the sake of one call. On a
/// multi-thread runtime `block_in_place` hands this worker's other tasks to a
/// fresh one before blocking, which is the property wanted. On a current-thread
/// runtime it panics, and there is no other worker to protect, so the call just
/// runs.
fn off_the_worker<T>(call: impl FnOnce() -> T) -> T {
    use tokio::runtime::{Handle, RuntimeFlavor};
    match Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == RuntimeFlavor::MultiThread => {
            tokio::task::block_in_place(call)
        }
        _ => call(),
    }
}

pub struct MidiAgent {
    pub target_port_name: Option<String>,
    // Hold onto the input connections to keep them alive
    _conn_in: Arc<Mutex<Vec<MidiInputConnection<()>>>>,
    /// The output connections, ONE SLOT PER ENUMERATED PORT, `None` where no
    /// connection was made. It is a sparse vector rather than a packed one
    /// because `Dev{n}` on the bus is an ENUMERATION index -- `publish_devices_mqtt`
    /// numbers the whole output list -- while `attach` only connects the ports
    /// that pass `wanted()`, and skips one that vanished between the two. A
    /// packed vector made those two numbers the same only when nothing was
    /// filtered: with one of three filtered out, a `Note On` addressed at
    /// `Dev2` was played by whatever ended up third. PLAN-1102.01, and the
    /// same confusion PLAN-1017.01 fixed on the input side.
    pub conn_out: Arc<Mutex<Vec<Option<midir::MidiOutputConnection>>>>,
}

impl MidiAgent {
    pub fn new(target_port_name: Option<String>) -> Self {
        Self {
            target_port_name,
            _conn_in: Arc::new(Mutex::new(Vec::new())),
            conn_out: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Watch the MIDI ports for as long as anybody is listening.
    ///
    /// IT DOES NOT RETURN WHILE `tx` HAS A RECEIVER. Until PLAN-1017.01 this
    /// function asked the system for its ports exactly once and returned
    /// `Ok(())`, so a bench that booted with nothing plugged in had no MIDI for
    /// the life of the orchestrator, and a keyboard unplugged and replugged was
    /// gone — the callbacks were established against one enumeration and
    /// nothing ever asked again. This is the AES70 defect of `PLAN-836.01` in
    /// its other shape: there a read loop had four permanent exits, here there
    /// was no loop to exit because the enumeration never repeated.
    pub async fn start(&self, tx: mpsc::Sender<MidiEvent>) {
        self.start_with(tx, |_, _| {}).await
    }

    /// `start`, plus a callback fired once per CHANGE of the port set.
    ///
    /// The orchestrator publishes the device scan from here. That scan used to
    /// be a second one-shot beside the one-shot enumeration — a
    /// `spawn_blocking` calling `scan_inputs`/`scan_outputs` once at boot — so
    /// the bus's picture of what was plugged in was frozen at boot too. It is
    /// the same fact, so it is now derived from the same pass.
    ///
    /// The callback is handed the PREVIOUS port set as well as the new one —
    /// `None` on the first change of a process. Without it the publisher could
    /// name only what is there, never what went away, so an unplugged keyboard
    /// kept its retained topics for ever. PLAN-1100.01.
    pub async fn start_with<C>(&self, tx: mpsc::Sender<MidiEvent>, on_change: C)
    where
        C: FnMut(Option<&MidiPorts>, &MidiPorts),
    {
        self.supervise(
            tx,
            || off_the_worker(enumerate_ports),
            |ports: &MidiPorts, tx: &mpsc::Sender<MidiEvent>| off_the_worker(|| self.attach(ports, tx)),
            on_change,
        )
        .await
    }

    /// The supervision loop, with the platform held at arm's length.
    ///
    /// `enumerate` and `attach` ARE PARAMETERS BECAUSE `midir` ENUMERATES REAL
    /// HARDWARE. A test cannot plug a keyboard in, so the only way to prove the
    /// thing this plan is about — that a port appearing on the SECOND
    /// enumeration is connected — is to script the answers. `start` supplies
    /// the real pair; `mod tests` below supplies a scripted one.
    ///
    /// PACING IS `apkaudio_contracts::broker_backoff`, ON BOTH OF ITS AXES, and
    /// the two axes map onto the two things that can be wrong here:
    ///
    /// * **The MIDI subsystem is not there at all** — `MidiInput::new` failed.
    ///   That is a configuration fault in this process's environment, it will
    ///   not fix itself, and beating on it is precisely the shape that filled
    ///   366 GiB in that module's own header. Refusal curve, 2 s to 60 s,
    ///   speaking on the module's own throttle.
    /// * **The subsystem is there and the port list is empty** — a bench whose
    ///   keyboard is not plugged in yet. That is *expected* to fix itself,
    ///   within seconds, by a human, without anything else changing, which is
    ///   `broker_backoff`'s definition of transient. 250 ms to 5 s, so a cable
    ///   going in is live within five seconds of going in.
    ///
    /// A port set that is present and attached is a success: the curve resets
    /// and the watch settles onto `TRANSIENT_CEILING`, which is a named
    /// constant from that module rather than a sleep literal invented here.
    ///
    /// `tokio::time::sleep`, never `broker_backoff::step` or `drain`: both of
    /// those are `std::thread::sleep`, which inside a `tokio::spawn` blocks a
    /// worker thread carrying other agents' futures. Same reasoning as
    /// `Aes70Agent::start`, and the same reason its refusal *sentence* is not
    /// reused either — it names `.rig/broker.env` and two MQTT credential
    /// variables, which is a lie about a MIDI port.
    pub async fn supervise<E, A, C>(
        &self,
        tx: mpsc::Sender<MidiEvent>,
        mut enumerate: E,
        mut attach: A,
        mut on_change: C,
    ) where
        E: FnMut() -> Result<MidiPorts, String>,
        A: FnMut(&MidiPorts, &mpsc::Sender<MidiEvent>) -> Result<(usize, usize), String>,
        C: FnMut(Option<&MidiPorts>, &MidiPorts),
    {
        let mut backoff = apkaudio_contracts::broker_backoff::Backoff::new();
        // What is currently attached. `None` until the first successful attach,
        // so the first enumeration is always a change and always publishes.
        let mut attached: Option<MidiPorts> = None;
        // The last thing said out loud. A condition that has just CHANGED is
        // news; a condition that is merely persisting is not, and a poll loop
        // that reports every pass is the 15,187-identical-lines failure.
        let mut last_reason: Option<String> = None;

        loop {
            if tx.is_closed() {
                println!(
                    "🎹 [MIDI AGENT] the event channel has no receiver left — stopping \
                     rather than watching the ports for nobody"
                );
                return;
            }

            let wait = match enumerate() {
                Err(why) => {
                    let retry = backoff.on_failure(true);
                    let reason = format!("the MIDI subsystem could not be opened — {why}");
                    // The throttle rule is `Retry::is_news`, not a comparison
                    // retyped here: speak when the refusal curve's own throttle
                    // comes round, and always when the reason has changed. It
                    // advances the latch itself. This site used to read
                    // the `Retry::message` field for the schedule -- a MIDI
                    // watcher consulting a sentence about MQTT credentials to
                    // learn when it may print. PLAN-3303.01.
                    if retry.is_news(&reason, &mut last_reason) {
                        apk_plugin_runner::elog!(error, "🎹❌ [MIDI AGENT] {reason} — asking again in {:?}", retry.wait);
                    }
                    retry.wait
                }
                Ok(ports) => {
                    let mut attach_failed = false;
                    if attached.as_ref() != Some(&ports) {
                        match attach(&ports, &tx) {
                            Ok((ins, outs)) => {
                                println!(
                                    "🎹 [MIDI AGENT] the port set changed — {} input(s) and {} \
                                     output(s) attached out of {} in / {} out",
                                    ins,
                                    outs,
                                    ports.inputs.len(),
                                    ports.outputs.len()
                                );
                                // Only after the connections are live, and only
                                // on a change: this is what keeps the retained
                                // device family from becoming a poll log.
                                //
                                // BOTH SETS, because the publisher's job is not
                                // only to advertise what is here. `attached` is
                                // still the previous set at this point — it is
                                // advanced on the next line — and it is the
                                // only place the vanished ports still exist.
                                on_change(attached.as_ref(), &ports);
                                attached = Some(ports.clone());
                                last_reason = None;
                            }
                            Err(why) => {
                                // `attached` is deliberately NOT advanced, so
                                // the next pass tries the same set again.
                                let reason = format!("attaching to the changed port set failed: {why}");
                                // THE ONE LATCH IN THIS FILE THAT IS STILL
                                // HAND-ROLLED, AND WHY. `Retry::is_news` needs
                                // a `Retry`, and there is none here: the
                                // failure this reports is not recorded on the
                                // backoff until the `attach_failed` branch
                                // below, and calling `on_failure` early to
                                // manufacture one would advance the curve twice
                                // for one pass. A `Retry`-free sibling in
                                // `broker_backoff` would serve this single
                                // caller and would still leave the throttle
                                // half of the rule to be written at the call
                                // site, so it is not obviously less code in one
                                // place. Left as a plain change-latch on
                                // purpose. PLAN-3303.01.
                                if last_reason.as_deref() != Some(reason.as_str()) {
                                    apk_plugin_runner::elog!(warn, "🎹⚠️ [MIDI AGENT] {reason}");
                                }
                                last_reason = Some(reason);
                                attach_failed = true;
                            }
                        }
                    }

                    if attach_failed || ports.is_empty() {
                        // The failure is recorded BEFORE the line rather than
                        // after it, so the empty-port latch has a `Retry` to
                        // ask and can use `is_news` like the two sites above.
                        // Same call, same curve, same count -- `on_failure` is
                        // still reached exactly once per pass through here.
                        // PLAN-3303.01.
                        let retry = backoff.on_failure(false);
                        if ports.is_empty() {
                            let reason = "no MIDI ports available".to_string();
                            if retry.is_news(&reason, &mut last_reason) {
                                println!(
                                    "🎹❌ [MIDI AGENT] {reason} — still watching, so a port \
                                     plugged in from here is picked up"
                                );
                            }
                        }
                        retry.wait
                    } else {
                        backoff.on_success();
                        apkaudio_contracts::broker_backoff::TRANSIENT_CEILING
                    }
                }
            };

            tokio::time::sleep(wait).await;
        }
    }

    /// Does this port name pass the agent's target filter?
    fn wanted(&self, port_name: &str) -> bool {
        match &self.target_port_name {
            Some(want) => port_name.contains(want.as_str()),
            None => true,
        }
    }

    /// Attach to `ports`, replacing whatever was attached before.
    ///
    /// REPLACING IS HOW AN UNPLUG IS HANDLED. Assigning the new vectors drops
    /// the old `MidiInputConnection`s, which is midir's own way of closing
    /// them; an empty `ports` therefore detaches everything, which is exactly
    /// right for a keyboard that has just been pulled out.
    ///
    /// PORTS ARE RE-FOUND BY NAME, not by index. `connect` consumes its
    /// `MidiInput`, so a fresh client has to be opened per connection, and the
    /// old code then indexed that fresh client's port list with the loop
    /// counter of the OUTER list — which silently connected to the wrong port
    /// the moment `target_port_name` skipped one. The index that reaches the
    /// bus as `Dev{n}` is still the outer one, because that is what
    /// `mqtt_publish` derives its topics from.
    ///
    /// Returns how many inputs and outputs were actually attached, which is not
    /// `ports.inputs.len()` whenever a filter or a race dropped one.
    fn attach(&self, ports: &MidiPorts, tx: &mpsc::Sender<MidiEvent>) -> Result<(usize, usize), String> {
        let mut connections = Vec::new();
        for (i, name) in ports.inputs.iter().enumerate() {
            if !self.wanted(name) {
                continue;
            }

            let mut midi_in = MidiInput::new(&format!("APK.audio MIDI Input {}", i))
                .map_err(|e| e.to_string())?;
            midi_in.ignore(Ignore::None);

            let live = midi_in.ports();
            let Some(idx) = live
                .iter()
                .position(|p| midi_in.port_name(p).ok().as_deref() == Some(name.as_str()))
            else {
                // The port went away between the enumeration and this connect.
                // Not an error: the next pass will see the shorter list.
                continue;
            };
            println!("🎹 [MIDI AGENT] Connecting to port {}: {}", i, name);

            let tx_clone = tx.clone();
            let connection_in = midi_in
                .connect(
                    &live[idx],
                    &format!("APK.audio-Input-Connection-{}", i),
                    move |stamp, message, _| {
                        if message.is_empty() { return; }
                        // TRAFFIC, counted for the loopback telemetry
                        // (ROAD-3472): one MIDI message off an input port.
                        apk_plugin_runner::loopback::packet_received();

                        let status = message[0];
                        let channel = status & 0x0F;
                        let command = status & 0xF0;

                        let value = json!({
                            "timestamp": stamp,
                            "status": status,
                            "channel": channel,
                            "command": command,
                            "data1": message.get(1).copied().unwrap_or(0),
                            "data2": message.get(2).copied().unwrap_or(0),
                            "raw": message,
                            "port_index": i,
                        });

                        let event = MidiEvent {
                            address: format!("Dev{}/Channel/{}/Command/{}", i, channel, command),
                            value,
                        };

                        let _ = tx_clone.try_send(event);
                    },
                    (),
                )
                .map_err(|e| e.to_string())?;

            connections.push(connection_in);
        }

        // SIZED TO THE ENUMERATION, filled at the enumerated index. Pushing in
        // attach order was the defect: it closed the gap a filtered port left,
        // and `send` then delivered `Dev{n}` to the n-th SURVIVOR.
        let slots = self.output_slots(&ports.outputs);
        let mut out_connections: Vec<Option<midir::MidiOutputConnection>> =
            slots.iter().map(|_| None).collect();
        for (i, name) in ports.outputs.iter().enumerate() {
            if !slots[i] {
                continue;
            }

            let midi_out = midir::MidiOutput::new(&format!("APK.audio MIDI Output {}", i))
                .map_err(|e| e.to_string())?;
            let live = midi_out.ports();
            let Some(idx) = live
                .iter()
                .position(|p| midi_out.port_name(p).ok().as_deref() == Some(name.as_str()))
            else {
                continue;
            };
            let connection_out = midi_out
                .connect(&live[idx], &format!("APK.audio-Output-Connection-{}", i))
                .map_err(|e| e.to_string())?;
            out_connections[i] = Some(connection_out);
        }

        let inputs = connections.len();
        // The COUNT is still how many attached, not how many slots there are --
        // it is what the supervisor logs and what "2 of 3 outputs" means.
        let outputs = out_connections.iter().filter(|slot| slot.is_some()).count();
        // Both assignments drop the previous connections. No `await` is reached
        // while either lock is held, and neither guard outlives this function.
        //
        // A POISONED LOCK IS TAKEN ANYWAY -- see `send` for why that is safe.
        // Refusing it here was the input-side twin of `send`'s unwrap: every
        // later pass would fail to attach, for the life of the process.
        *self._conn_in.lock().unwrap_or_else(|p| p.into_inner()) = connections;
        *self.conn_out.lock().unwrap_or_else(|p| p.into_inner()) = out_connections;
        Ok((inputs, outputs))
    }

    /// Play `data` on the port the bus calls `Dev{port_index}`.
    ///
    /// `port_index` IS THE ENUMERATED INDEX and indexes `conn_out` directly,
    /// which is the whole reason that vector is sparse; see its declaration.
    ///
    /// AN UNATTACHED PORT IS AN ERROR, NOT A NO-OP. This used to be
    /// `if port_index < out_lock.len() { … }` with no else, so a send to a port
    /// that was filtered out, unplugged, or never existed was swallowed in
    /// silence -- and the case that silence was hiding is the worse one: the
    /// guard PASSED for an in-range index and the wrong instrument played.
    /// Saying which index had nothing behind it is what makes a mis-addressed
    /// `Note On` findable. PLAN-1102.01 step 3.
    ///
    /// A POISONED LOCK DOES NOT END MIDI OUTPUT. It was an `unwrap` on the lock, so
    /// one panic anywhere while this vector was held turned every later `send`
    /// into a panic too -- output dead until a restart. Nothing here can be
    /// left half-written: the vector is only ever replaced whole by `attach`,
    /// and a connection whose `send` panicked is at worst a connection whose
    /// next `send` errors, which this function already reports. PLAN-3317.01.
    pub fn send(&self, port_index: usize, data: &[u8]) -> Result<(), Box<dyn Error + Send + Sync>> {
        let mut out_lock = self.conn_out.lock().unwrap_or_else(|p| p.into_inner());
        let slots = out_lock.len();
        let Some(Some(connection)) = out_lock.get_mut(port_index) else {
            return Err(format!(
                "MIDI output Dev{port_index} is not attached ({slots} port(s) enumerated); \
                 nothing was sent"
            )
            .into());
        };
        connection
            .send(data)
            .map_err(|e| -> Box<dyn Error + Send + Sync> { e.to_string().into() })?;
        Ok(())
    }

    /// Which enumerated outputs `attach` would connect, as one flag per port.
    ///
    /// The shape of `conn_out`, without the hardware: `attach` cannot run in a
    /// test because `midir::MidiOutput::connect` wants a real port, and the
    /// proposition worth holding is not about midir at all -- it is that the
    /// slot for `Dev{n}` is `n` whatever the filter does. PLAN-1102.01.
    fn output_slots(&self, outputs: &[String]) -> Vec<bool> {
        outputs.iter().map(|name| self.wanted(name)).collect()
    }
}

// `engine` (the pyo3 `MidiEngine` oaRustCore mounted as `midi_engine`) IS
// RETIRED with the `python` feature (audit 2026-10-30): NODE.BareMetal links no
// plugin in-process any more, and it was a second MIDI I/O path beside
// `MidiAgent`. Bench testing goes over the bus: SRC/Test/midi_tester.py.
pub mod mapper;

/// The bus grammar of a MIDI event, both ways (`wire`).
pub mod wire;

pub mod scan;

// `listen` WAS HERE AND IT IS GONE — PLAN-1101.01. `listen_to_port` opened a
// third one-shot enumeration, found a port by substring, connected once and
// returned; `grep -rn listen_to_port --include=*.rs` found only its own
// definition, so nothing had ever met it. It carried the exact defect
// PLAN-1017.01 closed in `MidiAgent` — a `MidiInput::new` failure and an empty
// port list both leaving as `None` — and dead code carrying a closed defect is
// a trap for whoever revives it. What it was reaching for is `MidiAgent`, which
// supervises the attachment instead of taking one snapshot of it.
pub mod mqtt_publish;

/// `APK.audio/System/Protocols/midi/Device` — the midiDeviceTree root every
/// port family hangs off (`{root}/Input/Dev{n}/...`, `{root}/Output/Dev{n}/...`).
///
/// **Derived, never typed** (RP-07, LOOSE-sdk-plugin-midi):
/// `apkaudio_contracts::topics::protocols` owns the
/// `System/Protocols/{proto}/{...path}` shape. The bridge used to spell this
/// root out four times, one of them a `format!` on the hot input path; a
/// rename of the tree would have left input and output on different roots.
/// Both segments are literals of this crate, so the contract's refusal is
/// unreachable.
pub fn device_root() -> String {
    apkaudio_contracts::topics::protocols("midi", &["Device"])
        .expect("`midi` and `Device` are plain segments the contract cannot refuse")
}

#[cfg(test)]
mod device_root_tests {
    /// The root is the contract's own spelling of the midiDeviceTree.
    #[test]
    fn the_device_root_is_the_contract_protocols_root() {
        assert_eq!(super::device_root(), "APK.audio/System/Protocols/midi/Device");
    }
}
// `mqtt_listen` WAS HERE AND IT IS GONE TOO — a three-line `listen_mqtt` that
// printed "Subscribing to …" and subscribed to nothing, with no caller in this
// crate, the binary or oaRustCore. A function named for a subscription that
// does not subscribe is the same trap as `listen` above. LOOSE-midi.

/// This crate's own self test — what it can prove about itself with nothing
/// plugged in. Reached from the bus through `outgoing/selftest_run`; see
/// `apkaudio_contracts::self_test` for the two inputs and the withdrawal the
/// first of them performs. PLAN-459.01.
pub mod self_test;

/// The supervision loop, driven against a SCRIPTED platform.
///
/// `midir` enumerates real hardware, so none of this can be proved against the
/// real `enumerate_ports`: the bench either has a keyboard or it does not, and
/// either way nothing in a test can plug one in halfway through. Every test
/// here scripts the enumeration answers and records what `attach` was asked to
/// do, which is the exact seam `supervise` exists to expose. PLAN-1017.01.
#[cfg(test)]
mod tests {
    /// The manifest the binary compiles in parses, declares the loopback port
    /// and lists every key of config.ini's [midi] that code reads (ROAD-3472).
    #[test]
    fn the_compiled_in_manifest_parses_and_reads_every_config_key() {
        let manifest = apkaudio_contracts::embedded_manifest!().expect("agent.toml parses");
        assert_eq!(manifest.name, "midi");
        assert_eq!(manifest.telemetry_port, 8201);
        let config = apk_plugin_runner::ini_to_json(include_str!("../config.ini"));
        let keys: Vec<&str> = config["midi"].as_object().unwrap().keys().map(String::as_str).collect();
        // `enabled` is read by apk-plugin-runner (module_enabled; agent.toml [config]).
        assert_eq!(manifest.unread_config_keys(keys), Some(0), "every [midi] key is read — `enabled` by the runner (module_enabled)");
    }

    use super::*;
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    /// The agent's own sequencer clients are not devices; hardware and the
    /// kernel's through port are. PLAN-3319.01.
    #[test]
    fn the_agents_own_clients_are_not_enumerated_as_devices() {
        assert!(is_own_port("APK.audio MIDI Output 0:APK.audio-Output-Connection-0 129:0"));
        assert!(is_own_port("APK.audio MIDI Input 3:APK.audio-Input-Connection-3 133:0"));
        assert!(!is_own_port("Midi Through:Midi Through Port-0 14:0"));
        assert!(!is_own_port("Launchpad X:Launchpad X LPX DAW In 20:0"));
    }

    /// A scripted platform: the answers `enumerate` will give, in order, and a
    /// record of every port set `attach` was handed.
    struct Bench {
        script: Vec<Result<MidiPorts, String>>,
        next: Cell<usize>,
        attached: RefCell<Vec<MidiPorts>>,
        announced: RefCell<Vec<MidiPorts>>,
        /// The port set each announcement was told it was REPLACING.
        preceded_by: RefCell<Vec<Option<MidiPorts>>>,
    }

    impl Bench {
        fn new(script: Vec<Result<MidiPorts, String>>) -> Rc<Self> {
            Rc::new(Self {
                script,
                next: Cell::new(0),
                attached: RefCell::new(Vec::new()),
                announced: RefCell::new(Vec::new()),
                preceded_by: RefCell::new(Vec::new()),
            })
        }

        /// The answers run out by repeating the last one for ever, so a test
        /// that wants many polls of an unchanged set does not need to spell
        /// them all out.
        fn enumerate(&self) -> Result<MidiPorts, String> {
            let i = self.next.get();
            self.next.set(i + 1);
            self.script
                .get(i)
                .or_else(|| self.script.last())
                .cloned()
                .unwrap_or_else(|| Ok(MidiPorts::default()))
        }

        fn polls(&self) -> usize {
            self.next.get()
        }
    }

    fn ports(inputs: &[&str], outputs: &[&str]) -> MidiPorts {
        MidiPorts {
            inputs: inputs.iter().map(|s| s.to_string()).collect(),
            outputs: outputs.iter().map(|s| s.to_string()).collect(),
        }
    }

    /// Run `supervise` against a scripted bench until `stop_after` polls have
    /// happened, then let its own "nobody is listening" exit end it.
    ///
    /// `start_paused` is what makes this instant: the supervisor sleeps on
    /// `broker_backoff`'s real curves, and tokio's paused clock advances them
    /// the moment every task is idle rather than in wall time.
    async fn run(bench: &Rc<Bench>, target: Option<String>, stop_after: usize) {
        let agent = MidiAgent::new(target);
        let (tx, rx) = mpsc::channel(8);
        let rx_slot = Rc::new(RefCell::new(Some(rx)));

        let enumerate = {
            let bench = bench.clone();
            let rx_slot = rx_slot.clone();
            move || {
                if bench.polls() >= stop_after {
                    // Dropping the receiver is the supervisor's own documented
                    // way to stop, so the test exercises that path rather than
                    // aborting the future from outside.
                    rx_slot.borrow_mut().take();
                }
                bench.enumerate()
            }
        };
        let attach = {
            let bench = bench.clone();
            move |p: &MidiPorts, _tx: &mpsc::Sender<MidiEvent>| {
                bench.attached.borrow_mut().push(p.clone());
                Ok((p.inputs.len(), p.outputs.len()))
            }
        };
        let on_change = {
            let bench = bench.clone();
            move |prev: Option<&MidiPorts>, p: &MidiPorts| {
                bench.announced.borrow_mut().push(p.clone());
                bench.preceded_by.borrow_mut().push(prev.cloned());
            }
        };

        agent.supervise(tx, enumerate, attach, on_change).await;
        drop(rx_slot);
    }

    /// THE PLAN'S CLOSE CONDITION. Empty on the first enumeration, a keyboard
    /// on the second. Before PLAN-1017.01 `start` printed "No MIDI input ports
    /// available", returned `Ok(())`, and nothing ever asked again.
    #[tokio::test(start_paused = true)]
    async fn a_port_that_appears_after_the_first_enumeration_is_connected() {
        let bench = Bench::new(vec![
            Ok(MidiPorts::default()),
            Ok(ports(&["M-Audio Keystation 49"], &[])),
        ]);
        run(&bench, None, 4).await;

        let attached = bench.attached.borrow();
        assert!(
            attached.iter().any(|p| p.inputs == vec!["M-Audio Keystation 49".to_string()]),
            "the port that appeared on the second enumeration was never attached — \
             the agent still enumerates once: {attached:?}"
        );
    }

    /// And the empty first answer is not itself swallowed: it is attached to,
    /// because attaching to nothing is how a previous set gets detached.
    #[tokio::test(start_paused = true)]
    async fn the_empty_boot_set_is_attached_before_the_keyboard_arrives() {
        let bench = Bench::new(vec![
            Ok(MidiPorts::default()),
            Ok(ports(&["Keystation"], &[])),
        ]);
        run(&bench, None, 4).await;
        assert_eq!(
            bench.attached.borrow()[0],
            MidiPorts::default(),
            "the first attach should be the empty boot set"
        );
    }

    /// A port set that does not change is not re-announced, however many times
    /// it is polled — or the retained device family becomes a poll log.
    #[tokio::test(start_paused = true)]
    async fn an_unchanged_port_set_is_announced_exactly_once() {
        let bench = Bench::new(vec![Ok(ports(&["Keystation"], &["Keystation"]))]);
        run(&bench, None, 12).await;

        assert!(bench.polls() >= 12, "the supervisor stopped polling early");
        assert_eq!(
            bench.announced.borrow().len(),
            1,
            "an unchanged port set was announced {} times across {} polls",
            bench.announced.borrow().len(),
            bench.polls()
        );
    }

    /// A keyboard that is pulled out is a change too, and it detaches.
    #[tokio::test(start_paused = true)]
    async fn a_port_that_vanishes_is_detached_and_announced() {
        let bench = Bench::new(vec![
            Ok(ports(&["Keystation"], &[])),
            Ok(ports(&["Keystation"], &[])),
            Ok(MidiPorts::default()),
        ]);
        run(&bench, None, 6).await;

        let announced = bench.announced.borrow();
        assert_eq!(announced.len(), 2, "expected plug and unplug: {announced:?}");
        assert_eq!(announced[1], MidiPorts::default(), "the unplug was not announced");
    }

    /// The MIDI subsystem being absent is not the same fact as no ports being
    /// present, and it is retried too — on the other curve.
    #[tokio::test(start_paused = true)]
    async fn a_missing_midi_subsystem_is_retried_rather_than_fatal() {
        let bench = Bench::new(vec![
            Err("ALSA sequencer not available".to_string()),
            Err("ALSA sequencer not available".to_string()),
            Ok(ports(&["Keystation"], &[])),
        ]);
        run(&bench, None, 5).await;

        assert!(
            bench.attached.borrow().iter().any(|p| !p.inputs.is_empty()),
            "the agent gave up on a subsystem error instead of asking again"
        );
    }

    /// The supervisor stops when there is nobody left to publish for, rather
    /// than watching the ports for ever after the bridge has gone.
    #[tokio::test(start_paused = true)]
    async fn the_supervisor_stops_when_the_receiver_is_gone() {
        let bench = Bench::new(vec![Ok(ports(&["Keystation"], &[]))]);
        // `run` drops the receiver at poll 3 and the loop must then return; if
        // it did not, this test would hang rather than fail, which is the one
        // failure mode worth naming out loud.
        run(&bench, None, 3).await;
        assert!(bench.polls() >= 3);
    }

    /// The target filter still filters, and it filters on the NAME the
    /// enumeration reported.
    #[test]
    fn the_target_filter_matches_on_the_reported_port_name() {
        let agent = MidiAgent::new(Some("Keystation".to_string()));
        assert!(agent.wanted("M-Audio Keystation 49"));
        assert!(!agent.wanted("Midi Through Port-0"));
        assert!(MidiAgent::new(None).wanted("anything at all"));
    }

    /// The defect this plan is about, in the shape a test can hold: filter out
    /// the FIRST of three outputs and `Dev2` must still be the THIRD enumerated
    /// port. Packed push order put it second.
    #[test]
    fn a_filtered_output_leaves_a_hole_rather_than_shifting_the_ones_after_it() {
        let outputs: Vec<String> = ["Midi Through Port-0", "Piano A", "Piano B"]
            .iter()
            .map(|s| s.to_string())
            .collect();

        let agent = MidiAgent::new(Some("Piano".to_string()));
        let slots = agent.output_slots(&outputs);
        assert_eq!(slots, vec![false, true, true]);
        assert_eq!(slots.len(), outputs.len(), "one slot per ENUMERATED port");
        // `Dev2` is `outputs[2]`, and the slot it addresses is slot 2 -- which
        // is the assertion the packed vector could not make: with the first
        // filtered out it held two entries, and `conn_out[2]` did not exist
        // while `conn_out[1]` was Piano B.
        assert!(slots[2], "Dev2 must address Piano B");
        assert_eq!(outputs[2], "Piano B");

        // No filter, no hole -- the case that made the defect invisible, since
        // `bridges.rs` constructs `MidiAgent::new(None)`.
        assert_eq!(
            MidiAgent::new(None).output_slots(&outputs),
            vec![true, true, true]
        );
    }

    /// A send to a port with nothing behind it SAYS SO.
    #[test]
    fn a_send_to_an_unattached_output_is_an_error_naming_the_index() {
        let agent = MidiAgent::new(None);
        let err = agent
            .send(2, &[0x90, 60, 100])
            .expect_err("an unattached port must not report success");
        let text = err.to_string();
        assert!(text.contains("Dev2"), "{text}");
        assert!(text.contains("not attached"), "{text}");
    }

    /// A panic while the output lock was held does not turn every later
    /// `send` into a panic. PLAN-3317.01.
    #[test]
    fn a_poisoned_output_lock_does_not_end_midi_output() {
        let agent = MidiAgent::new(None);
        let conn_out = agent.conn_out.clone();
        let _ = std::thread::spawn(move || {
            let _held = conn_out.lock().expect("a fresh lock is not poisoned");
            panic!("poisoning the output lock on purpose");
        })
        .join();
        assert!(agent.conn_out.is_poisoned(), "the setup did not poison the lock");

        let err = agent
            .send(0, &[0x90, 60, 100])
            .expect_err("nothing is attached, so this is still an error -- but not a panic");
        assert!(err.to_string().contains("not attached"), "{err}");
    }

    /// The platform calls run where they always did when there is no
    /// multi-thread pool to protect -- no runtime, or a current-thread one.
    #[tokio::test]
    async fn off_the_worker_runs_the_call_on_a_current_thread_runtime() {
        assert_eq!(off_the_worker(|| 7), 7);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn off_the_worker_runs_the_call_on_a_multi_thread_runtime() {
        assert_eq!(off_the_worker(|| 7), 7);
    }
}
