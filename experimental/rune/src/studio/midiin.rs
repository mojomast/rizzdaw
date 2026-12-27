//! MIDI input lifecycle and take recording, surfaced beside audio recording.
//! The driver-facing service lives in `rizzdaw_rune::midi_input`; this module
//! owns port enumeration on a background thread, loss verification, the
//! armed-target capture and commit flow, and the panel section.
use super::{Page, Palette, Studio};
use rizzdaw_rune::controller::MidiNote as Note;
use rizzdaw_rune::controller::forge::live_midi;
use rizzdaw_rune::controller::monitor::Input as MonitorEvent;
use rizzdaw_rune::midi_input::{Input, MAX_TAKE_BARS, Taken};
use rune::{El, Tx, el};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};

type Ports = Vec<(String, String)>;

/// Reserve the original destination at start. Only a successful stop fills
/// the notes; an empty reservation must never be offered for commit.
struct Pending {
    track: rizz_core::TrackId,
    start: i64,
    notes: Vec<Taken>,
}

#[derive(Default)]
pub struct State {
    pub input: Input,
    pub monitor: bool,
    monitor_track: Option<rizz_core::TrackId>,
    monitor_generation: u64,
    // A callback delivered after menu dismissal can carry an older timestamp.
    pub(super) resumed_at: Option<Instant>,
    // Menu ownership can outlive the take (limit) or monitor (overflow).
    pub(super) menu_gap: Option<Instant>,
    // Only gates accepted for this monitor epoch, never the recorder's full
    // sounding set (which can span blur, Stop, or a change of instrument).
    gates: Vec<MonitorEvent>,
    // Last accepted value for each instrument-wide control during preparation.
    // Unlike a controller backlog this stays bounded even on a slow machine.
    expression: [Option<MonitorEvent>; 3],
    connected_id: Option<String>,
    ports: Ports,
    selected: Option<usize>,
    scan: Option<JoinHandle<Result<Ports, String>>>,
    last_verify: Option<Instant>,
    pending: Option<Pending>,
}

fn instrument(s: &Studio) -> Option<rizz_core::TrackId> {
    let t = s.song.doc().tracks().get(s.track)?;
    #[cfg(feature = "manifold-experimental")]
    if crate::typing::native_candidate(t) {
        return Some(t.id());
    }
    (t.native_instrument()?.enabled && live_midi(t) && !rizz_engine::freeze::is_frozen(t))
        .then_some(t.id())
}

/// Arming is explicit. A different selection can never take over a running
/// performance, even when two tracks have identical patches and names.
pub fn monitoring(s: &Studio) -> bool {
    s.midiin.monitor
        && (matches!(s.page, Page::Record | Page::Notes)
            || crate::forge::keybed::eligible(s)
            || crate::timeline_tools::sounds_visible(s))
        && s.midiin.input.connected()
        && s.midiin.monitor_generation == s.midiin.input.generation()
        && !s.lost
        && s.midiin.monitor_track.is_some()
        && s.midiin.monitor_track == instrument(s)
        && s.midiin
            .pending
            .as_ref()
            .is_none_or(|p| s.midiin.input.recording() && Some(p.track) == s.midiin.monitor_track)
}

fn disarm(s: &mut Studio) {
    if s.midiin.monitor {
        crate::typing::cancel(s);
    }
    s.midiin.monitor = false;
    s.midiin.monitor_track = None;
    s.midiin.input.clear_monitor_events();
}

pub(crate) fn toggle_monitor(s: &mut Studio) {
    if s.midiin.monitor {
        disarm(s);
        s.notice = "Instrument monitor off".into();
        return;
    }
    let Some(track) = instrument(s) else {
        s.notice = "Select an enabled instrument track to monitor MIDI".into();
        return;
    };
    if s.midiin
        .pending
        .as_ref()
        .is_some_and(|p| !s.midiin.input.recording() || p.track != track)
    {
        s.notice = "Return to the recording track or finish the take first".into();
        return;
    }
    if !s.midiin.input.connected() || s.lost {
        s.notice = "Connect MIDI and an audio output first".into();
        return;
    }
    s.midiin.input.cancel_monitor_input();
    s.midiin.monitor_track = Some(track);
    s.midiin.monitor_generation = s.midiin.input.generation();
    s.midiin.resumed_at = None;
    s.midiin.monitor = true;
    #[cfg(feature = "manifold-experimental")]
    if s.song
        .doc()
        .track(track)
        .is_some_and(|t| crate::typing::native_candidate(t))
    {
        s.notice = "Manifold · dry preview · bend ±2 and sustain · no wheel or pressure".into();
        return;
    }
    s.notice = "Forge monitor · track FX and mix · expression is live only".into();
}

fn panic_input(s: &mut Studio) {
    disarm(s);
    s.midiin.input.panic("All keys released");
    s.notice = "MIDI panic · all keys released".into();
}

pub(crate) fn reset_gates(s: &mut Studio) {
    clear_replay(s);
    s.midiin.input.cancel_monitor_input();
}

pub(super) fn clear_replay(s: &mut Studio) {
    s.midiin.gates.clear();
    s.midiin.expression = [None; 3];
}

pub(crate) fn replay_expression(s: &Studio, events: &mut Vec<MonitorEvent>) {
    if monitoring(s) {
        events.extend(s.midiin.expression.iter().flatten().copied());
    }
}

pub(crate) fn replay(s: &Studio, events: &mut Vec<MonitorEvent>) {
    if monitoring(s) {
        events.extend_from_slice(&s.midiin.gates);
    }
}

/// Coalesce channels for the key face only; the corresponding voices keep
/// independent IDs. Deferred releases stay lit until the channel pedal lifts.
pub(crate) fn key_state(s: &Studio, pitch: u8) -> (bool, bool) {
    let mut held = false;
    let mut sustained = false;
    for event in &s.midiin.gates {
        if let MonitorEvent::NoteOn {
            channel,
            pitch: key,
            ..
        } = *event
            && key == pitch
        {
            if s.midiin.input.key_down(channel, key) {
                held = true;
            } else {
                sustained = true;
            }
        }
    }
    (held, sustained)
}

// A pedal-deferred release changes the key face without changing sounding
// count, pedal status or the monitor batch. Invalidate that frame too.
fn held_count(s: &Studio) -> usize {
    s.midiin.gates.iter().filter(|event| matches!(event,
        MonitorEvent::NoteOn {channel, pitch, ..} if s.midiin.input.key_down(*channel, *pitch)
    )).count()
}

/// Drain the projection exactly once. While warming keep just the outstanding
/// attacks in performance order, never taps or a backlog of controller moves.
fn route_input(s: &mut Studio, tx: &mut Tx) -> bool {
    if !monitoring(s) {
        disarm(s);
        return false;
    }
    if tx.text_focused() {
        s.midiin.input.clear_monitor_events();
        return false;
    }
    let result = s
        .midiin
        .input
        .take_timed_monitor_events()
        .and_then(|mut events| {
            if let Some(resumed) = s.midiin.resumed_at {
                events.retain(|(at, _)| *at >= resumed);
            }
            if events.is_empty() {
                return Ok(false);
            }
            if let Some(cutoff) = crate::typing::paused_take(s, tx) {
                crate::performance_take::capture_gates(s, cutoff, events)
                    .map_err(|err| err.to_string())?;
                return Ok(true);
            }
            if !crate::typing::begin(s, tx) {
                return Ok(false);
            }
            if crate::typing::ready(s) {
                // Preserve monitor admission as one ordered, all-or-nothing batch.
                let batch: Vec<_> = events.iter().map(|&(_, event)| event).collect();
                s.song
                    .ctl
                    .monitor_inputs(&batch)
                    .map_err(|e| e.to_string())?;
            }
            for (at, event) in events {
                if matches!(
                    event,
                    MonitorEvent::NoteOn { .. } | MonitorEvent::NoteOff { .. }
                ) {
                    crate::typing::capture_original_at(
                        s,
                        crate::typing::Origin::Midi,
                        at,
                        std::slice::from_ref(&event),
                    );
                }
                match event {
                MonitorEvent::NoteOn { .. } => s.midiin.gates.push(event),
                MonitorEvent::NoteOff { note_id, .. } => s.midiin.gates.retain(|gate| {
                    !matches!(gate, MonitorEvent::NoteOn { note_id: id, .. } if *id == note_id)
                }),
                MonitorEvent::Bend { .. } => s.midiin.expression[0] = Some(event),
                MonitorEvent::Wheel { .. } => s.midiin.expression[1] = Some(event),
                MonitorEvent::Pressure { .. } => s.midiin.expression[2] = Some(event),
                _ => {}
            }
            }
            Ok(true)
        });
    match result {
        Ok(changed) => {
            if changed {
                tx.instant();
            }
            changed
        }
        Err(message) => {
            disarm(s);
            s.notice = format!("Monitor stopped · {message}");
            true
        }
    }
}

impl State {
    /// Block close and project changes while a take or a pending commit
    /// would be stranded.
    pub fn active(&self) -> bool {
        self.input.recording() || self.pending.is_some()
    }

    pub(super) fn take_owner(&self) -> Option<rizz_core::TrackId> {
        self.pending.as_ref().map(|p| p.track)
    }

    pub(super) fn pending_notes(&self) -> Option<usize> {
        self.pending
            .as_ref()
            .filter(|p| !self.input.recording() && !p.notes.is_empty())
            .map(|p| p.notes.len())
    }
}

fn scan(s: &mut Studio) {
    if s.midiin.scan.is_some() {
        return;
    }
    match Builder::new()
        .name("midi-in-list".into())
        .spawn(Input::scan)
    {
        Ok(handle) => {
            s.midiin.scan = Some(handle);
            if !s.midiin.input.connected() {
                s.notice = "Finding MIDI inputs…".into();
            }
        }
        Err(e) => s.notice = e.to_string(),
    }
}

fn connect_selected(s: &mut Studio) {
    let Some((id, label)) = s
        .midiin
        .selected
        .and_then(|i| s.midiin.ports.get(i))
        .map(|(id, name)| (id.clone(), name.clone()))
    else {
        s.notice = "Scan and choose a MIDI input first".into();
        return;
    };
    s.notice = match s.midiin.input.connect(&id, label.clone()) {
        Ok(()) => {
            disarm(s);
            s.midiin.connected_id = Some(id);
            format!("MIDI input: {label}")
        }
        Err(e) => e,
    };
}

fn record_target(s: &Studio) -> Result<rizz_core::TrackId, &'static str> {
    if !s.midiin.input.connected() {
        return Err("Connect a MIDI input first");
    }
    if s.midiin.active() {
        return Err("Finish the current take first");
    }
    if s.playing {
        return Err("Stop playback before recording MIDI");
    }
    let Some(target) = s.song.doc().tracks().get(s.track) else {
        return Err("Select a track first");
    };
    // Strings can monitor live keys, but record_midi cannot commit a
    // generic MIDI clip into the part's reserved print slot.
    #[cfg(feature = "manifold-experimental")]
    if crate::typing::native_candidate(target) {
        return Err("Choose another track · edit Strings in Notes");
    }
    Ok(target.id())
}

fn start(s: &mut Studio) {
    if s.performance_take.active() {
        s.notice = "Keep or cancel the instrument take first".into();
        return;
    }
    let track = match record_target(s) {
        Ok(track) => track,
        Err(reason) => {
            s.notice = reason.into();
            return;
        }
    };
    let bpm = s.song.doc().tempo().get();
    let start = s.position.max(0);
    // start_take drains the pre-roll. Close its monitored gates too; keep
    // the prepared voice so the first recorded chord needs no new worker.
    if s.midiin.monitor {
        crate::typing::reset_gates(s);
    }
    match s.midiin.input.start_take(Instant::now(), bpm, start) {
        Ok(()) => {
            s.midiin.pending = Some(Pending {
                track,
                start,
                notes: Vec::new(),
            });
            #[cfg(feature = "workspace-experimental")]
            s.record.next_capture();
            s.notice = "Recording MIDI · Stop in Record".into();
        }
        Err(e) => s.notice = e,
    }
}

pub(super) fn stop(s: &mut Studio) {
    // Stop can race the duration limit or a previous stop. Calling stop_take
    // after delivery returns an error, not a reason to drop a finished take.
    if !s.midiin.input.recording() {
        return;
    }
    disarm(s);
    match s.midiin.input.stop_take(Instant::now()) {
        Ok((start, notes)) => {
            if let Some(pending) = &mut s.midiin.pending {
                pending.start = start;
                pending.notes = notes;
            }
            s.notice = "Review MIDI in Record · Keep take or discard".into();
        }
        Err(e) => {
            s.midiin.pending = None;
            s.notice = e;
        }
    }
}

fn cancel_recording(s: &mut Studio) {
    if !s.midiin.input.recording() {
        return;
    }
    disarm(s);
    s.midiin.input.cancel_take();
    s.midiin.pending = None;
    s.notice = "MIDI recording cancelled".into();
}

pub(super) fn discard(s: &mut Studio) {
    if s.midiin.pending_notes().is_some() {
        s.midiin.pending = None;
        s.notice = "MIDI take discarded".into();
    }
}

pub(super) fn commit(s: &mut Studio) {
    if s.midiin.input.recording() {
        return;
    }
    let Some(pending) = s.midiin.pending.take_if(|p| !p.notes.is_empty()) else {
        return;
    };
    let notes: Vec<Note> = pending
        .notes
        .iter()
        .map(|t| Note {
            start: i64::from(t.start),
            duration: i64::from(t.duration),
            key: t.key,
            velocity: t.velocity,
        })
        .collect();
    let mut placed = None;
    let track = pending.track;
    let start = pending.start;
    s.run(|ctl| {
        placed = Some(ctl.record_midi(track, start, notes.clone()));
        Ok(())
    });
    match placed {
        Some(Ok(id)) => {
            if let Some((track_i, clip_i)) = s
                .song
                .doc()
                .tracks()
                .iter()
                .enumerate()
                .find_map(|(i, t)| t.clips().iter().position(|c| c.id() == id).map(|j| (i, j)))
            {
                s.select_clip(track_i, clip_i);
                s.first = track_i;
                s.scroll(0);
                if !s.record.active() {
                    s.switch(Page::Arrange);
                }
                s.notice = "MIDI take added · Save the project to keep the edit".into();
            }
        }
        outcome => {
            // The take is not lost: restore it untouched so the musician can
            // clear the overlap or unlock the track and commit again.
            if let Some(Err(e)) = outcome {
                s.notice = format!("{e:#}");
            }
            s.midiin.pending = Some(pending);
        }
    }
}

/// Keep draining the input even with another page visible; verify a hardware
/// connection against periodic rescans so a vanished device fails the take
/// instead of dropping events silently.
pub fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(handle) = s.midiin.scan.take() {
        if !handle.is_finished() {
            s.midiin.scan = Some(handle);
            tx.wake_after(Duration::from_millis(16));
        } else {
            changed = true;
            s.midiin.last_verify = Some(Instant::now());
            match handle.join() {
                Ok(Ok(ports)) => {
                    let found = ports.len();
                    // Reselection honesty: if the connected hardware port is
                    // gone, the take fails now rather than losing events.
                    if s.midiin.input.connected()
                        && !s.midiin.input.injected()
                        && !ports
                            .iter()
                            .any(|(id, _)| Some(id) == s.midiin.connected_id.as_ref())
                    {
                        disarm(s);
                        s.midiin.connected_id = None;
                        s.midiin.input.disconnect("MIDI input lost");
                        if s.midiin
                            .pending
                            .as_ref()
                            .is_some_and(|p| p.notes.is_empty())
                        {
                            s.midiin.pending = None;
                        }
                        s.notice = "MIDI input lost · reconnect in Record".into();
                        s.midiin.ports = ports;
                        s.midiin.selected = (!s.midiin.ports.is_empty()).then_some(0);
                        return true;
                    }
                    let selected = s
                        .midiin
                        .selected
                        .and_then(|i| s.midiin.ports.get(i))
                        .and_then(|(id, _)| ports.iter().position(|(other, _)| other == id));
                    s.midiin.selected = selected.or_else(|| (!ports.is_empty()).then_some(0));
                    s.midiin.ports = ports;
                    if !s.midiin.input.connected() {
                        s.notice = format!("{found} MIDI inputs found");
                    }
                }
                Ok(Err(e)) => {
                    disarm(s);
                    s.notice = format!("MIDI scan: {e}");
                }
                Err(_) => {
                    disarm(s);
                    s.notice = "MIDI scan failed".into();
                }
            }
        }
    }
    let hardware = s.midiin.input.connected() && !s.midiin.input.injected();
    if hardware
        && s.midiin.scan.is_none()
        && s.midiin
            .last_verify
            .is_none_or(|t| t.elapsed() > Duration::from_secs(2))
    {
        scan(s);
    }
    let bpm = s.song.doc().tempo().get();
    let now = Instant::now();
    // End the editable take before the recorder's independent safety limit.
    // Keep it pending for explicit commit/discard, including held releases.
    if s.midiin.input.take_position(now).is_some_and(|(_, ticks)| {
        ticks >= f64::from(MAX_TAKE_BARS) * rizz_core::time::TICKS_PER_BAR as f64
    }) {
        stop(s);
        return true;
    }
    let before = (s.midiin.input.activity(), held_count(s));
    if !s.midiin.input.poll(now, bpm) {
        disarm(s);
        s.notice = s.midiin.input.notice().to_owned();
        changed = true;
    } else {
        changed |= route_input(s, tx);
    }
    changed |= before != (s.midiin.input.activity(), held_count(s));
    // An involuntary end (overflow, reset, panic, disconnect) drops only
    // the empty reservation. This is an invariant, not a transition observation:
    // panics and disconnects raised inside event handlers never present a
    // recording frame for poll to compare against.
    if !s.midiin.input.recording()
        && s.midiin.pending.is_some()
        && let Some(reason) = s.midiin.input.take_failure()
    {
        let broken = s
            .midiin
            .pending
            .as_ref()
            .is_some_and(|p| p.notes.is_empty());
        if broken {
            s.midiin.pending = None;
            s.notice = reason.to_owned();
            changed = true;
        }
    }
    if s.midiin.input.recording() || s.midiin.input.connected() {
        tx.wake_after(Duration::from_millis(if monitoring(s) { 4 } else { 75 }));
    }
    changed
}

fn destination(s: &Studio) -> String {
    let tracks = s.song.doc().tracks();
    let (index, tick) = match &s.midiin.pending {
        Some(take) => (tracks.iter().position(|t| t.id() == take.track), take.start),
        None => (Some(s.track), s.position.max(0)),
    };
    let Some((i, track)) = index.and_then(|i| tracks.get(i).map(|t| (i, t))) else {
        return "No target track".into();
    };
    let name = track.name().chars().take(16).collect::<String>();
    format!(
        "Track {} · {name} · {}",
        i + 1,
        crate::record::location(tick)
    )
}

/// The MIDI input section inside the Record page, laid out below the audio
/// recording controls.
pub fn section(s: &Studio, p: &Palette, u: f32) -> El {
    let input = &s.midiin.input;
    let connected = input.connected();
    let recording = input.recording();
    let target = destination(s);
    let ready = record_target(s);
    let device = if connected {
        input
            .device_label()
            .unwrap_or("MIDI input")
            .chars()
            .take(25)
            .collect()
    } else if let Some(i) = s.midiin.selected {
        s.midiin
            .ports
            .get(i)
            .map(|(_, name)| {
                format!(
                    "{} · not connected",
                    name.chars().take(22).collect::<String>()
                )
            })
            .unwrap_or_else(|| "No MIDI input".into())
    } else {
        "No MIDI input".into()
    };
    let (sounding, pedal) = input.activity();
    let status = if recording {
        let bars = input
            .take_position(Instant::now())
            .map(|(_, pos)| (pos / rizz_core::time::TICKS_PER_BAR as f64) as u32 + 1)
            .unwrap_or(1);
        format!(
            "Recording · {bars}/{MAX_TAKE_BARS} bars · {sounding} sounding · Sustain {}",
            if pedal { "on" } else { "off" }
        )
    } else if let Some(count) = s.midiin.pending_notes() {
        let unit = if count == 1 { "note" } else { "notes" };
        format!("Review · {count} {unit} · Keep take adds a MIDI clip")
    } else if connected && let Err(reason) = ready {
        reason.into()
    } else if connected {
        format!(
            "Ready at playhead · {sounding} sounding · Sustain {}",
            if pedal { "on" } else { "off" }
        )
    } else if s.midiin.scan.is_some() {
        "Scanning for MIDI inputs…".into()
    } else if s.midiin.ports.is_empty() {
        "Scan for a MIDI input, then connect it.".into()
    } else {
        "Connect the selected input to record at the playhead.".into()
    };
    let mut sect = el()
        .child(
            p.label("MIDI input", 16., 700., p.accent)
                .absolute(28. * u, 402. * u),
        )
        .child(
            p.label(target.clone(), 13., 600., p.ink)
                .absolute(28. * u, 428. * u),
        )
        .child(
            p.label(status, 13., 550., p.dim)
                .absolute(28. * u, 452. * u),
        )
        .child(
            p.label(device, 13., 550., p.dim)
                .absolute(146. * u, 405. * u),
        );
    if connected && (recording || s.midiin.pending.is_none()) {
        let label = if !s.midiin.monitor {
            "Monitor off"
        } else if !crate::typing::ready(s) {
            "Preparing…"
        } else if s.null {
            "Silent driver"
        } else {
            "Monitor on"
        };
        sect = sect.child(
            p.control(
                "midi-monitor",
                label,
                118.,
                s.midiin.monitor,
                toggle_monitor,
            )
            .label("Monitor through track effects and mixer · notes recorded, expression live only")
            .absolute(330. * u, 476. * u),
        );
    }
    if !connected && !recording && s.midiin.pending.is_none() {
        sect = sect.child(
            p.control("midi-scan", "Scan", 70., false, scan)
                .disabled(s.midiin.scan.is_some())
                .label("Scan for MIDI inputs")
                .absolute(28. * u, 476. * u),
        );
        if !s.midiin.ports.is_empty() {
            sect = sect.child(
                p.control("midi-connect", "Connect", 90., false, connect_selected)
                    .absolute(106. * u, 476. * u),
            );
            if s.midiin.ports.len() > 1 {
                sect = sect.child(
                    p.control("midi-next", "Next input", 100., false, |s| {
                        let count = s.midiin.ports.len();
                        if count > 0 {
                            s.midiin.selected =
                                Some(s.midiin.selected.map_or(0, |i| (i + 1) % count));
                        }
                    })
                    .absolute(205. * u, 476. * u),
                );
            }
        }
    } else if connected && !recording && s.midiin.pending.is_none() {
        sect = sect
            .child(
                p.control("midi-record", "Record MIDI", 102., ready.is_ok(), start)
                    .disabled(ready.is_err())
                    .label(match ready {
                        Ok(_) => format!("Record MIDI at playhead · {target}"),
                        Err(reason) => format!("Record MIDI unavailable · {reason}"),
                    })
                    .absolute(28. * u, 476. * u),
            )
            .child(
                p.control("midi-disconnect", "Disconnect", 105., false, |s| {
                    disarm(s);
                    s.midiin.connected_id = None;
                    s.midiin.input.disconnect("");
                    s.notice = "MIDI input disconnected".into();
                })
                .absolute(138. * u, 476. * u),
            )
            .child(
                p.control("midi-panic", "Panic", 65., false, panic_input)
                    .label("MIDI panic · release all keys")
                    .absolute(251. * u, 476. * u),
            );
    } else if recording {
        sect = sect
            .child(
                p.control("midi-stop", "Stop MIDI", 102., true, stop)
                    .label(format!("Stop MIDI and review take · {target}"))
                    .absolute(28. * u, 476. * u),
            )
            .child(
                p.control("midi-cancel-take", "Cancel", 85., false, cancel_recording)
                    .label("Cancel MIDI recording and lose this take")
                    .absolute(138. * u, 476. * u),
            )
            .child(
                p.control("midi-panic", "Panic", 80., false, panic_input)
                    .label("MIDI panic · release all keys and cancel take")
                    .absolute(231. * u, 476. * u),
            );
    } else if s.midiin.pending_notes().is_some() {
        sect = sect
            .child(
                p.control("midi-commit", "Keep take", 120., true, commit)
                    .label(format!("Keep take as a MIDI clip · {target}"))
                    .absolute(28. * u, 476. * u),
            )
            .child(
                p.control("midi-discard", "Discard", 85., false, discard)
                    .label("Discard MIDI take without adding a clip")
                    .absolute(156. * u, 476. * u),
            );
    }
    sect
}

#[cfg(test)]
#[path = "midiin/monitor_tests.rs"]
mod monitor_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};
    use rune::{Env, Runtime};
    use std::fs;
    use std::path::PathBuf;

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn studio(tag: &str) -> anyhow::Result<(Folder, Studio)> {
        let folder = Folder(
            std::env::temp_dir().join(format!("rune-midiin-{tag}-{}", rizz_core::ProjectId::new())),
        );
        fs::create_dir(&folder.0)?;
        let path = Controller::create(&folder.0.join("Song.rizz"))?;
        Ok((folder, Studio::new(Score::load(&path, true)?)))
    }

    fn harness(s: Studio) -> Runtime<Studio> {
        let mut rt = Runtime::new(s, crate::view, (1100., 900.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.update(|s, _| s.switch(crate::Page::Record));
        rt.frame(0.016);
        rt
    }

    fn write(rt: &mut Runtime<Studio>, writer: &mut rizzdaw_rune::midi_input::Writer, msg: &[u8]) {
        writer.receive(0, msg, std::time::Instant::now());
        rt.frame(0.016);
        rt.frame(0.016);
    }

    #[test]
    fn arrange_sounds_monitor_requires_opt_in_and_rejects_retargeting() -> anyhow::Result<()> {
        let (_dir, mut s) = studio("sounds-monitor")?;
        let first = s.song.ctl.add_live_forge_track("Ballast")?;
        let second = s.song.ctl.add_live_forge_track("Ballast")?;
        s.song.reindex();
        let lane = |s: &Studio, id| {
            s.song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == id)
                .unwrap()
        };
        s.select_track(lane(&s, first));
        let _writer = s.midiin.input.inject("Keys");
        crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
        assert!(!monitoring(&s));
        toggle_monitor(&mut s);
        assert!(monitoring(&s));
        s.select_track(lane(&s, second));
        assert!(!monitoring(&s));
        disarm(&mut s);
        s.select_track(lane(&s, first));
        assert!(!monitoring(&s));
        toggle_monitor(&mut s);
        crate::timeline_tools::close(&mut s);
        assert!(!monitoring(&s));
        Ok(())
    }

    #[test]
    fn monitor_fence_stop_refocus_and_cold_expression_across_polls() -> anyhow::Result<()> {
        use super::{MonitorEvent, replay, replay_expression, toggle_monitor};
        let (_folder, mut studio) = studio("monitor-fence")?;
        let track = studio.song.ctl.add_forge_track("Ballast")?;
        studio.song.reindex();
        let lane = studio
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        studio.select_track(lane);
        studio.switch(crate::Page::Record);
        let mut writer = studio.midiin.input.inject("Keys");
        toggle_monitor(&mut studio);
        let mut rt = Runtime::new(studio, crate::view, (1280., 720.), Env::new(true, 1.));
        let mut origin = None;
        let mut send = |data: &[u8]| {
            let now = Instant::now();
            let elapsed = now.duration_since(*origin.get_or_insert(now));
            writer.receive(elapsed.as_nanos().div_ceil(1000) as u64, data, now);
        };
        send(&[0x90, 60, 100]);
        rt.state.stop_transport();
        rt.update(|s, tx| {
            super::poll(s, tx);
        });
        assert!(rt.state.midiin.gates.is_empty());
        crate::typing::focus(&mut rt.state, false);
        send(&[0x90, 61, 100]);
        crate::typing::focus(&mut rt.state, true);
        send(&[0xe0, 0, 96]);
        rt.update(|s, tx| {
            super::poll(s, tx);
        });
        let mut events = Vec::new();
        replay_expression(&rt.state, &mut events);
        replay(&rt.state, &mut events);
        assert!(matches!(
            events.as_slice(),
            [MonitorEvent::Bend { value: 0.5, .. }]
        ));
        send(&[0xb0, 121, 0]);
        send(&[0x90, 62, 100]);
        rt.update(|s, tx| {
            super::poll(s, tx);
        });
        events.clear();
        replay_expression(&rt.state, &mut events);
        replay(&rt.state, &mut events);
        assert!(matches!(
            events.as_slice(),
            [
                MonitorEvent::Bend { value: 0., .. },
                MonitorEvent::NoteOn { pitch: 62, .. }
            ]
        ));
        Ok(())
    }

    #[test]
    fn cold_monitor_restores_last_expression_before_surviving_gates() -> anyhow::Result<()> {
        use super::{MonitorEvent, replay, replay_expression, toggle_monitor};
        let (_folder, mut studio) = studio("cold-expression")?;
        let track = studio.song.ctl.add_forge_track("Ballast")?;
        studio.song.reindex();
        studio.select_track(
            studio
                .song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == track)
                .unwrap(),
        );
        studio.switch(crate::Page::Record);
        let mut writer = studio.midiin.input.inject("Keys");
        toggle_monitor(&mut studio);
        let mut rt = Runtime::new(studio, crate::view, (1280., 720.), Env::new(true, 1.));
        for message in [
            &[0xe0, 0, 96][..],
            &[0xb0, 1, 5],
            &[0xb1, 1, 127],
            &[0xd0, 127],
            &[0xb0, 121, 0],
            &[0x90, 60, 96],
        ] {
            writer.receive(0, message, std::time::Instant::now());
        }
        rt.update(|s, tx| {
            super::poll(s, tx);
        });
        let mut events = Vec::new();
        replay_expression(&rt.state, &mut events);
        replay(&rt.state, &mut events);
        assert!(matches!(
            events.as_slice(),
            [
                MonitorEvent::Bend { value: 0., .. },
                MonitorEvent::Wheel { value: 1., .. },
                MonitorEvent::Pressure { value: 0., .. },
                MonitorEvent::NoteOn { pitch: 60, .. }
            ]
        ));
        crate::typing::cancel(&mut rt.state);
        events.clear();
        replay_expression(&rt.state, &mut events);
        replay(&rt.state, &mut events);
        assert!(events.is_empty());
        Ok(())
    }

    #[test]
    fn midi_take_records_commits_and_undoes_once() -> anyhow::Result<()> {
        let (_folder, s) = studio("journey")?;
        let mut rt = harness(s);
        // The section renders inside the Record page with scan available.
        assert!(rt.find("midi-scan").is_some(), "scan control missing");
        let mut writer = None;
        rt.update(|s, _| writer = Some(s.midiin.input.inject("Test rig")));
        rt.frame(0.016);
        let mut writer = writer.unwrap();
        assert!(
            rt.find("midi-record").is_some(),
            "connected input offers recording"
        );

        rt.click("midi-record");
        rt.frame(0.016);
        assert!(rt.find("midi-stop").is_some(), "recording offers stop");
        // A small performance: two notes plus a pedal gesture on channel 0.
        write(&mut rt, &mut writer, &[0xb0, 64, 127]);
        write(&mut rt, &mut writer, &[0x90, 60, 85]);
        write(&mut rt, &mut writer, &[0x80, 60, 0]);
        write(&mut rt, &mut writer, &[0xb0, 64, 0]);
        write(&mut rt, &mut writer, &[0x90, 64, 90]);
        write(&mut rt, &mut writer, &[0x80, 64, 0]);

        rt.click("midi-stop");
        rt.frame(0.016);
        assert!(
            rt.find("midi-commit").is_some(),
            "a captured take offers commit"
        );
        rt.click("midi-commit");
        rt.frame(0.016);

        // The committed clip carries both notes with their keys and velocities.
        let mut found = None;
        rt.update(|s, _| {
            let track = &s.song.doc().tracks()[0];
            found = track.clips().first().map(|c| c.id());
        });
        let clip = found.expect("take must commit a clip");
        let mut grid = None;
        rt.update(|s, _| {
            let clip = s.song.doc().tracks()[0]
                .clips()
                .iter()
                .find(|c| c.id() == clip)
                .unwrap();
            grid = crate::Controller::midi_grid(clip).ok();
        });
        let grid = grid.expect("clip decodes as a pattern");
        assert_eq!(
            grid.notes.len(),
            2,
            "both played gates recorded: {:?}",
            grid.notes
        );
        assert!(
            grid.notes.iter().any(|n| n.key == 60 && n.velocity == 85),
            "first note identity survives"
        );
        assert!(
            grid.notes.iter().any(|n| n.key == 64 && n.velocity == 90),
            "second note identity survives"
        );

        // One undo removes the whole take: the commit is a single edit.
        rt.update(|s, _| {
            s.run(|ctl| ctl.undo().map(|_| ()));
        });
        rt.frame(0.016);
        let mut clips = usize::MAX;
        rt.update(|s, _| clips = s.song.doc().tracks()[0].clips().len());
        assert_eq!(clips, 0, "one undo reverts the whole take");
        Ok(())
    }

    #[test]
    fn undo_cannot_remove_the_destination_of_a_pending_take() -> anyhow::Result<()> {
        let (_folder, mut s) = studio("take-owner")?;
        crate::tracks::create(&mut s, crate::tracks::Create::Audio);
        let owner = s.song.doc().tracks()[s.track].id();
        let mut writer = s.midiin.input.inject("Keys");
        start(&mut s);
        writer.receive(0, &[0x90, 60, 89], Instant::now());
        let original = destination(&s);
        s.position = 3840;
        s.select_track(0);
        assert_eq!(destination(&s), original);
        stop(&mut s);
        assert_eq!(destination(&s), original);
        assert_eq!(s.midiin.pending_notes(), Some(1));
        let before = s.song.doc().clone();
        s.undo();
        assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.midiin.take_owner(), Some(owner));
        commit(&mut s);
        assert!(!s.midiin.active(), "{}", s.notice);
        assert_eq!(s.song.doc().track(owner).unwrap().clips().len(), 1);
        Ok(())
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn monitoring_strings_does_not_offer_an_uncommittable_midi_take() -> anyhow::Result<()> {
        let (_folder, mut s) = studio("strings-preflight")?;
        crate::native_part::add(&mut s);
        let _writer = s.midiin.input.inject("Keys");
        start(&mut s);
        assert!(!s.midiin.active());
        assert!(s.notice.contains("Strings") && s.notice.contains("another track"));
        Ok(())
    }

    #[test]
    fn late_stop_and_cancel_cannot_erase_a_take_waiting_for_retry() -> anyhow::Result<()> {
        let (_folder, mut s) = studio("late-stop")?;
        let mut writer = s.midiin.input.inject("Keys");
        s.position = 3840;
        // The writer anchors the first timestamp. Reusing zero for the
        // second take would correctly classify that attack as pre-Record.
        let mut origin = None;
        for key in [60, 67] {
            start(&mut s);
            let now = Instant::now();
            let elapsed = now.duration_since(*origin.get_or_insert(now));
            let micros = elapsed.as_nanos().div_ceil(1000) as u64;
            writer.receive(micros, &[0x90, key, 89], now);
            stop(&mut s);
            assert_eq!(s.midiin.pending_notes(), Some(1), "{}", s.notice);
            commit(&mut s);
        }
        // Both takes started at the same tick. The second commit must fail
        // on overlap and retain the complete take, even after a device loss.
        assert_eq!(s.midiin.pending_notes(), Some(1));
        s.midiin.input.disconnect("MIDI input lost");
        stop(&mut s);
        cancel_recording(&mut s);
        let pending = s.midiin.pending.as_ref().unwrap();
        assert_eq!(pending.notes[0].key, 67);
        assert_eq!(pending.start, 3840);
        assert_eq!(pending.track, s.song.doc().tracks()[0].id());
        s.undo();
        commit(&mut s);
        assert!(!s.midiin.active(), "{}", s.notice);
        let clip = &s.song.doc().tracks()[0].clips()[0];
        assert_eq!(clip.start().get(), 3840);
        assert_eq!(Controller::midi_grid(clip)?.notes[0].key, 67);
        Ok(())
    }

    #[test]
    fn midi_overflow_panic_reselection_and_disconnect_lifecycle() -> anyhow::Result<()> {
        let (_folder, s) = studio("lifecycle")?;
        let mut rt = harness(s);
        let mut writer = None;
        rt.update(|s, _| writer = Some(s.midiin.input.inject("Rig A")));
        rt.frame(0.016);
        let mut writer = writer.unwrap();

        // Overflow: flooding past the bounded ring fails the take honestly.
        rt.click("midi-record");
        rt.frame(0.016);
        write(&mut rt, &mut writer, &[0x90, 60, 85]);
        for i in 0..(rizzdaw_rune::midi_input::CAPACITY + 8) {
            writer.receive(
                0,
                &[0x90, 30 + (i % 60) as u8, 60],
                std::time::Instant::now(),
            );
        }
        rt.frame(0.016);
        rt.frame(0.016);
        let mut recording = true;
        let mut failure = None;
        rt.update(|s, _| {
            recording = s.midiin.input.recording();
            failure = s.midiin.input.take_failure().map(str::to_owned);
        });
        assert!(!recording, "overflow ends the take");
        assert!(
            failure.as_deref().is_some_and(|r| r.contains("overflow")),
            "sticky overflow reason: {failure:?}"
        );
        assert!(
            rt.find("midi-commit").is_none(),
            "a broken take offers no commit"
        );

        // Reselection: injecting rig B replaces rig A with clean state.
        rt.update(|s, _| {
            writer = s.midiin.input.inject("Rig B");
        });
        rt.frame(0.016);
        let mut clean = (usize::MAX, true);
        rt.update(|s, _| clean = s.midiin.input.activity());
        assert_eq!(clean, (0, false), "reselection clears owned state");

        // Panic: the device stays connected but the take dies.
        rt.click("midi-record");
        rt.frame(0.016);
        let mut guard = false;
        rt.update(|s, _| guard = s.midiin.active());
        assert!(guard, "an active take blocks close and project changes");
        write(&mut rt, &mut writer, &[0x90, 62, 80]);
        rt.click("midi-panic");
        rt.frame(0.016);
        let mut state = (true, true);
        rt.update(|s, _| {
            state = (s.midiin.input.recording(), s.midiin.input.connected());
        });
        assert_eq!(
            state,
            (false, true),
            "panic ends the take, keeps the device"
        );
        rt.update(|s, _| guard = s.midiin.active());
        assert!(!guard, "a failed take no longer blocks the session");

        // Disconnect mid-take fails it the same way.
        rt.click("midi-record");
        rt.frame(0.016);
        write(&mut rt, &mut writer, &[0x90, 65, 80]);
        rt.update(|s, _| s.midiin.input.disconnect("MIDI input lost"));
        rt.frame(0.016);
        let mut lost = None;
        rt.update(|s, _| lost = s.midiin.input.take_failure().map(str::to_owned));
        assert_eq!(lost.as_deref(), Some("MIDI input lost"));
        assert!(
            rt.find("midi-record").is_none(),
            "a disconnected input offers no recording"
        );
        Ok(())
    }
}
