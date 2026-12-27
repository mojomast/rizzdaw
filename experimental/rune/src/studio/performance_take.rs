//! Explicit UI-clock recording of original, accepted instrument gestures.
//! The Record edge owns tick zero, even if the first key comes much later.
//! Only Keep touches the document. Monitor replay never enters this module.

use super::Studio;
use anyhow::{Context, Result, ensure};
use rizz_core::{
    ProjectId, TrackId,
    time::{PPQ, TICKS_PER_BAR, TempoBpm},
};
use rizzdaw_rune::{
    controller::{MidiNote, forge::live_midi, monitor::Input},
    midi_input::{MAX_TAKE_BARS, MAX_TAKE_NOTES},
};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

const END: i64 = MAX_TAKE_BARS as i64 * TICKS_PER_BAR;

// Studio can still display Stopped after Play is queued, or while the
// device finishes its stop fade. Neither interval is safe for a take.
fn playback(s: &Studio) -> bool {
    s.playing || s.song.ctl.playback_pending_or_active()
}

fn busy(s: &Studio) -> bool {
    s.record.active() || s.midiin.active() || s.automation.active() || crate::forge::pending(s)
}

#[derive(Clone, Copy)]
struct Target {
    session: ProjectId,
    revision: u64,
    track: TrackId,
    start: i64,
    tempo: TempoBpm,
}

impl Target {
    fn selected(s: &Studio) -> Result<Self> {
        ensure!(!playback(s), "Stop playback first");
        ensure!(!s.lost, "Reconnect the audio output first");
        ensure!(
            !busy(s),
            "Finish the current pass, take or Forge draft first"
        );
        s.song.ctl.ensure_midi_batch_ready()?;
        let track = s
            .song
            .doc()
            .tracks()
            .get(s.track)
            .context("Select an instrument track first")?;
        ensure!(
            track.native_instrument().is_some_and(|slot| slot.enabled)
                && live_midi(track)
                && !rizz_engine::freeze::is_frozen(track),
            "Select an enabled, unfrozen live Forge track"
        );
        ensure!(
            !s.song.ctl.track_locked(track.id())?,
            "Unlock the instrument track first"
        );
        Ok(Self {
            session: s.session_id,
            revision: s.song.ctl.document_revision(),
            track: track.id(),
            start: s.position,
            tempo: s.song.doc().tempo(),
        })
    }

    // A seek cannot redirect a take. A document change, even edit + undo,
    // invalidates its instrument snapshot. Track indices are never owners.
    fn same_snapshot(self, s: &Studio) -> bool {
        self.session == s.session_id
            && self.revision == s.song.ctl.document_revision()
            && self.tempo.get() == s.song.doc().tempo().get()
    }

    fn track_selected(self, s: &Studio) -> bool {
        s.song
            .doc()
            .tracks()
            .get(s.track)
            .is_some_and(|t| t.id() == self.track)
    }

    fn can_continue(self, s: &Studio) -> bool {
        self.same_snapshot(s) && self.track_selected(s) && !playback(s) && !s.lost && !busy(s)
    }
}

// Typing, keybed and MIDI have disjoint ID ranges. Never match by pitch
// alone: independent owners may play the same key on the same channel.
type Key = (u8, u8, i32);

struct Gate {
    index: usize,
    sustained: bool,
}

struct Take {
    target: Target,
    origin: Instant,
    last: Instant,
    device_edge: Instant,
    ui_edge: Instant,
    recording: bool,
    sustain: bool,
    open: BTreeMap<Key, Gate>,
    // Store in attack order. Open notes share the completed note budget.
    attacks: Vec<Instant>,
    notes: Vec<MidiNote>,
}

impl Take {
    fn new(target: Target, origin: Instant) -> Self {
        Self {
            target,
            origin,
            last: origin,
            device_edge: origin,
            ui_edge: origin,
            recording: true,
            sustain: false,
            open: BTreeMap::new(),
            attacks: Vec::new(),
            notes: Vec::new(),
        }
    }

    fn rate(&self) -> f64 {
        self.target.tempo.get() * PPQ as f64 / 60.
    }

    fn remaining(&self, at: Instant) -> Duration {
        Duration::from_secs_f64(END as f64 / self.rate())
            .saturating_sub(at.saturating_duration_since(self.origin))
    }

    fn tick(&self, at: Instant) -> i64 {
        // Round both edges against Record, never round an elapsed gate length.
        ((at.saturating_duration_since(self.origin).as_secs_f64() * self.rate()).round() as i64)
            .min(END)
    }

    fn close(&mut self, key: Key, tick: i64) {
        if let Some(gate) = self.open.remove(&key) {
            let note = &mut self.notes[gate.index];
            note.duration = (tick - note.start).max(1);
        }
    }

    fn release(&mut self, key: Key, tick: i64) {
        if !self.sustain {
            self.close(key, tick);
        } else if let Some(gate) = self.open.get_mut(&key) {
            gate.sustained = true;
        }
    }

    fn close_all(&mut self, tick: i64, pedal_only: bool) {
        self.open.retain(|_, gate| {
            if pedal_only && !gate.sustained {
                return true;
            }
            let note = &mut self.notes[gate.index];
            note.duration = (tick - note.start).max(1);
            false
        });
    }

    fn push(&mut self, at: Instant, events: &[Input]) -> Result<()> {
        if !self.recording || at < self.origin {
            return Ok(());
        }
        let tick = self.tick(at);
        for &event in events {
            // MIDI and the UI are independently ordered. A device callback can
            // wait in the queue across a later typing edge. A stale release
            // from the same stream must never consume a more recent attack.
            let edge = match event {
                Input::NoteOn { note_id, .. } | Input::NoteOff { note_id, .. }
                    if (0x20000..0x20800).contains(&note_id) =>
                {
                    &mut self.device_edge
                }
                _ => &mut self.ui_edge,
            };
            if at < *edge {
                continue;
            }
            *edge = at;
            self.last = self.last.max(at);
            match event {
                Input::NoteOn {
                    channel,
                    pitch,
                    note_id,
                    velocity,
                    ..
                } => {
                    ensure!(
                        channel < 16
                            && pitch < 128
                            && note_id >= 0
                            && (0.0..=1.0).contains(&velocity),
                        "Invalid instrument note"
                    );
                    let key = (channel, pitch, note_id);
                    if velocity == 0. {
                        self.release(key, tick);
                        continue;
                    }
                    ensure!(
                        self.notes.len() < MAX_TAKE_NOTES,
                        "Instrument take exceeds {MAX_TAKE_NOTES} notes"
                    );
                    self.close(key, tick);
                    // Compare original times, including attacks that quantize
                    // to the same tick. Preserve received order for ties.
                    let index = self.attacks.partition_point(|&time| time <= at);
                    if index != self.notes.len() {
                        for gate in self.open.values_mut() {
                            if gate.index >= index {
                                gate.index += 1;
                            }
                        }
                    }
                    self.attacks.insert(index, at);
                    self.open.insert(
                        key,
                        Gate {
                            index,
                            sustained: false,
                        },
                    );
                    self.notes.insert(
                        index,
                        MidiNote {
                            start: tick.min(END - 1),
                            duration: 1,
                            key: pitch,
                            velocity: ((velocity * 127.).round() as u8).max(1),
                        },
                    );
                }
                Input::NoteOff {
                    channel,
                    pitch,
                    note_id,
                    ..
                } => self.release((channel, pitch, note_id), tick),
                Input::Sustain { on, .. } => {
                    self.sustain = on;
                    if !on {
                        self.close_all(tick, true);
                    }
                }
                Input::AllNotesOff { .. } if self.sustain => {
                    for gate in self.open.values_mut() {
                        gate.sustained = true;
                    }
                }
                Input::AllNotesOff { .. } => self.close_all(tick, false),
                Input::Panic { .. } => {
                    self.sustain = false;
                    self.close_all(tick, false);
                }
                Input::Bend { .. } | Input::Pressure { .. } | Input::Wheel { .. } => (),
            }
        }
        Ok(())
    }
}

#[derive(Default)]
pub(super) struct State(Option<Take>);

impl State {
    pub(super) fn active(&self) -> bool {
        self.0.is_some()
    }

    pub(super) fn recording(&self) -> bool {
        self.0.as_ref().is_some_and(|take| take.recording)
    }
}

pub(super) fn record(s: &mut Studio) {
    if s.performance_take.active() {
        s.notice = "Finish or cancel the instrument take first".into();
        return;
    }
    let target = match Target::selected(s) {
        Ok(target) => target,
        Err(err) => {
            s.notice = err.to_string();
            return;
        }
    };
    if target.start < 0 || target.start.checked_add(END).is_none() {
        s.notice = "Move the playhead to a valid recording position".into();
        return;
    }
    // Keep replaces the track snapshot. If Record beats the next poll, a
    // stale monitor would cancel the new take on its first key. Retire it
    // before arming, but reuse a matching prepared or warming voice.
    if crate::typing::ready(s) || crate::typing::warming(s) {
        crate::typing::reset_gates(s);
    } else {
        crate::typing::cancel(s);
    }
    s.performance_take.0 = Some(Take::new(target, Instant::now()));
    s.notice = format!(
        "Recording instrument at tick {} · UI timing · up to {MAX_TAKE_BARS} bars",
        target.start
    );
}

/// Called only at the original typing down/up and capture_original sites.
pub(super) fn accept(s: &mut Studio, track: TrackId, at: Instant, events: &[Input]) {
    let Some(take) = s.performance_take.0.as_ref().filter(|t| t.recording) else {
        return;
    };
    if take.target.track != track || at < take.origin {
        return;
    }
    if !take.target.can_continue(s) {
        // This packet was refused. Its timestamp cannot date an unrelated
        // interruption of an already held key.
        retire(s, Instant::now());
        return;
    }
    if take.remaining(at).is_zero() {
        retire(s, at);
        return;
    }
    if let Some(take) = &mut s.performance_take.0
        && let Err(err) = take.push(at, events)
    {
        s.performance_take.0 = None;
        s.notice = format!("{err} · take cancelled, record again");
    }
}

/// Gate reset (blur, text focus, monitor loss or transport stop) freezes the
/// take for review. Never call back into typing here: it owns that reset.
pub(super) fn retire(s: &mut Studio, at: Instant) {
    let interrupted = s.performance_take.recording() && playback(s);
    let at = s.menus.input_cutoff().map_or(at, |cutoff| at.min(cutoff));
    let Some(take) = s.performance_take.0.as_mut().filter(|t| t.recording) else {
        return;
    };
    let at = at.max(take.last);
    let limit = take.remaining(at).is_zero();
    take.close_all(take.tick(at), false);
    take.recording = false;
    if take.notes.is_empty() {
        s.performance_take.0 = None;
        s.notice = if interrupted {
            "No instrument notes recorded · Stop playback and record again"
        } else {
            "No instrument notes recorded · Record and play a key"
        }
        .into();
    } else {
        let reason = if interrupted {
            "Playback interrupted recording"
        } else if limit {
            "16-bar limit"
        } else {
            "Instrument stopped"
        };
        let action = if interrupted {
            "Stop playback to Keep, or Cancel"
        } else {
            "Keep or Cancel"
        };
        s.notice = format!(
            "{reason} · {} notes at tick {} · {action}",
            take.notes.len(),
            take.target.start
        );
    }
}

pub(super) fn stop(s: &mut Studio) {
    if s.performance_take.recording() {
        retire(s, Instant::now());
        crate::typing::reset_gates(s);
    }
}

fn capture_stop(s: &mut Studio, tx: &rune::Tx, cutoff: Instant) -> Result<()> {
    if !s.midiin.monitor {
        return Ok(());
    }
    let target = s
        .performance_take
        .0
        .as_ref()
        .context("Missing take")?
        .target;
    ensure!(
        target.can_continue(s)
            && crate::midiin::monitoring(s)
            && crate::typing::stop_eligible(s, tx),
        "MIDI input or focus changed"
    );
    // The live route can prepare or enqueue a voice. A Stop snapshot belongs
    // solely to this take, including when its first attack is still queued.
    let events = s
        .midiin
        .input
        .take_stop_gates(cutoff)
        .map_err(anyhow::Error::msg)?;
    capture_gates(s, cutoff, events)
}

/// Reuse the ordinary poll's single drain when the menu spans frames.
/// Delayed releases can still shorten a held note until dismissal or Stop.
pub(super) fn capture_gates(
    s: &mut Studio,
    cutoff: Instant,
    events: Vec<(Instant, Input)>,
) -> Result<()> {
    let take = s.performance_take.0.as_ref().context("Missing take")?;
    ensure!(
        take.recording && take.target.can_continue(s),
        "Take changed"
    );
    let take = s.performance_take.0.as_mut().context("Missing take")?;
    for (at, gate) in events {
        if at <= cutoff
            && matches!(gate, Input::NoteOn { .. } | Input::NoteOff { .. })
            && !take.remaining(at).is_zero()
        {
            take.push(at, &[gate])?;
        }
    }
    Ok(())
}

// A delayed pedal packet must be rejected before the driver translates
// key releases. Never fence the queue again after the recording snapshot.
pub(super) fn resume_monitor(s: &mut Studio, resumed: Instant) -> Result<()> {
    s.midiin
        .input
        .resume_monitor_after_gap(resumed)
        .map_err(anyhow::Error::msg)?;
    s.midiin.resumed_at = Some(resumed);
    Ok(())
}

/// The menu has just closed, but an ordinary poll has not necessarily run.
/// Drain once, retaining only gates from before the menu took ownership.
/// Close held notes there and leave the take clock running across the rest.
pub(super) fn resume_after_menu(s: &mut Studio, tx: &rune::Tx, cutoff: Instant) {
    resume_after_menu_with_clock(s, tx, cutoff, Instant::now);
}

fn resume_after_menu_with_clock(
    s: &mut Studio,
    tx: &rune::Tx,
    cutoff: Instant,
    now: impl FnOnce() -> Instant,
) {
    let owned = s.midiin.menu_gap.take() == Some(cutoff);
    if !s.performance_take.recording() || !s.midiin.monitor {
        // A limit or poll failure may already have retired this take.
        // Clear only its monitor gap, never a separate recorder's input.
        if owned
            && !s.midiin.input.recording()
            && let Err(err) = resume_monitor(s, now())
        {
            s.notice = format!("MIDI interrupted · {err} · {}", s.notice);
        }
        return;
    }
    // Even a refused snapshot may already have consumed a pedal change.
    // Always release menu ownership, preserving the first interruption.
    let snapshot = capture_stop(s, tx, cutoff);
    // The snapshot discards the whole menu-owned prefix. Start admitting
    // new packets only after that drain; never fence the queue again here.
    let resumed = now();
    if let Err(err) = snapshot.and(resume_monitor(s, resumed)) {
        retire(s, cutoff);
        crate::typing::reset_gates(s);
        s.notice = format!("MIDI interrupted · {err} · {}", s.notice);
        return;
    }
    if let Some(take) = &mut s.performance_take.0 {
        take.close_all(take.tick(cutoff), false);
        take.sustain = false;
        take.device_edge = take.device_edge.max(resumed);
    }
}

pub(super) fn finish_input(s: &mut Studio, tx: &mut rune::Tx) {
    finish_input_at(s, tx, Instant::now());
}

pub(super) fn finish_input_at(s: &mut Studio, tx: &mut rune::Tx, cutoff: Instant) {
    if !s.performance_take.recording() {
        return;
    }
    s.song.ctl.panic_monitor();
    // Alt or F10 can own input before a popup (and its scrim) exists.
    // Release that ownership without the ordinary dismissal snapshot.
    let cutoff = if let Some(menu) = s.menus.input_cutoff() {
        s.menus.close();
        tx.instant();
        cutoff.min(menu)
    } else {
        cutoff
    };
    let result = capture_stop(s, tx, cutoff);
    s.midiin.menu_gap = None;
    retire(s, cutoff);
    crate::typing::reset_gates(s);
    let result = if s.midiin.monitor {
        // reset_gates fenced the pending queue. Delayed controller events
        // must not change the state of the next live performance.
        result.and(resume_monitor(s, Instant::now()))
    } else {
        result
    };
    if let Err(err) = result {
        s.notice = format!("MIDI interrupted · {err} · {}", s.notice);
    }
}

pub(super) fn cancel(s: &mut Studio) {
    if let Some(take) = s.performance_take.0.take() {
        if take.recording {
            crate::typing::reset_gates(s);
        }
        s.notice = "Instrument take cancelled".into();
    }
}

pub(super) fn poll(s: &mut Studio, tx: &mut rune::Tx) -> bool {
    let Some(take) = s.performance_take.0.as_ref().filter(|t| t.recording) else {
        return false;
    };
    let delay = take.remaining(Instant::now());
    if !take.target.can_continue(s) || tx.text_focused() || delay.is_zero() {
        stop(s);
        return true;
    }
    tx.wake_after(delay);
    false
}

pub(super) fn keep(s: &mut Studio) {
    let Some(take) = s.performance_take.0.as_ref().filter(|t| !t.recording) else {
        return;
    };
    let target = take.target;
    if !target.same_snapshot(s) {
        s.notice = "Project changed · Cannot keep this take · Cancel and record again".into();
        return;
    }
    if !target.track_selected(s) {
        s.notice = "Selection changed · Return to the original track to Keep, or Cancel".into();
        return;
    }
    if let Err(err) = Target::selected(s) {
        s.notice = format!("{err} · Take still pending · retry Keep or Cancel");
        return;
    }
    // Preserve review on a rejected edit (overlap, unavailable engine, etc.).
    let notes = take.notes.clone();
    let mut added = None;
    s.run(|ctl| {
        added = Some(ctl.record_midi(target.track, target.start, notes)?);
        Ok(())
    });
    if let Some(id) = added {
        s.performance_take.0 = None;
        if let Some(index) = s.song.doc().tracks()[s.track]
            .clips()
            .iter()
            .position(|c| c.id() == id)
        {
            let next = s.song.doc().tracks()[s.track].clips()[index].end().get();
            s.select_clip(s.track, index);
            s.seek(next);
            if !s.notice.is_empty() {
                s.notice = format!("Take kept · could not cue the next take: {}", s.notice);
                return;
            }
        }
        s.notice = "Instrument take kept as editable MIDI · Undo removes the take".into();
    } else {
        s.notice.push_str(&format!(
            " · Take still pending at tick {} · retry Keep or Cancel",
            target.start
        ));
    }
}

#[cfg(test)]
#[path = "performance_take/journey.rs"]
mod journey;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};
    use rizzdaw_cli::Staging;
    use std::sync::Arc;

    pub(super) fn on(channel: u8, note_id: i32, velocity: u8) -> Input {
        Input::NoteOn {
            sample: 0,
            channel,
            pitch: 60,
            note_id,
            velocity: f32::from(velocity) / 127.,
        }
    }

    fn off(channel: u8, note_id: i32) -> Input {
        Input::NoteOff {
            sample: 0,
            channel,
            pitch: 60,
            note_id,
        }
    }

    fn expected(start: i64, duration: i64, velocity: u8) -> MidiNote {
        MidiNote {
            start,
            duration,
            velocity,
            key: 60,
        }
    }

    fn take(origin: Instant) -> Take {
        Take::new(
            Target {
                session: ProjectId::new(),
                revision: 0,
                track: TrackId::new(),
                start: 720,
                tempo: TempoBpm::new(120.).unwrap(),
            },
            origin,
        )
    }

    #[test]
    fn delayed_device_release_survives_a_later_typing_attack() -> Result<()> {
        let origin = Instant::now();
        let ms = |n| origin + Duration::from_millis(n);
        let mut t = take(origin);
        t.push(origin, &[on(0, 0x2003c, 85)])?;
        t.push(ms(150), &[on(0, 0x10000, 96)])?;
        t.push(ms(125), &[off(0, 0x2003c)])?;
        assert_eq!(t.last, ms(150));
        t.push(ms(400), &[off(0, 0x10000)])?;
        assert_eq!(t.notes, [expected(0, 240, 85), expected(288, 480, 96)]);
        assert!(t.open.is_empty());
        Ok(())
    }

    #[test]
    fn delayed_attack_preserves_rests_retrigger_order_and_both_gate_owners() -> Result<()> {
        let origin = Instant::now();
        let ms = |n| origin + Duration::from_millis(n);
        let mut t = take(origin);
        t.push(ms(250), &[on(0, 0x10000, 96)])?;
        t.push(ms(125), &[on(0, 0x2003c, 85)])?;
        t.push(ms(250), &[off(0, 0x2003c), on(0, 0x2003c, 74)])?;
        t.push(ms(200), &[off(0, 0x2003c), off(0, 0x10000)])?;
        assert_eq!(t.open.len(), 2);
        t.push(ms(500), &[off(0, 0x10000)])?;
        t.push(ms(375), &[off(0, 0x2003c)])?;
        assert_eq!(
            t.notes,
            [
                expected(240, 240, 85),
                expected(480, 480, 96),
                expected(480, 240, 74),
            ]
        );
        assert!(t.open.is_empty());
        Ok(())
    }

    #[test]
    fn overlapping_unisons_keep_independent_edges_and_attack_order() -> Result<()> {
        let origin = Instant::now();
        let ms = |n| origin + Duration::from_millis(n);
        let mut t = take(origin);
        t.push(ms(125), &[on(0, 1, 96), on(1, 1, 74)])?;
        t.push(ms(250), &[on(0, 2, 127)])?;
        t.push(ms(375), &[off(0, 2), off(0, 2), off(2, 1)])?;
        t.push(ms(500), &[on(1, 1, 0)])?;
        t.push(ms(625), &[off(0, 1)])?;
        // The edges round to 1933 and 1947; rounding the 7 ms duration
        // separately would shorten the gate to 13 ticks.
        t.push(ms(1007), &[on(0, 1, 55)])?;
        t.push(ms(1014), &[off(0, 1)])?;
        assert_eq!(
            t.notes,
            [
                expected(240, 960, 96),
                expected(240, 720, 74),
                expected(480, 240, 127),
                expected(1933, 14, 55)
            ]
        );
        assert!(t.open.is_empty());
        Ok(())
    }

    #[test]
    fn retrigger_ends_sustained_gate_and_pedal_lift_skips_down_keys() -> Result<()> {
        let origin = Instant::now();
        let ms = |n| origin + Duration::from_millis(n);
        let mut t = take(origin);
        t.target.tempo = TempoBpm::new(60.).unwrap();
        t.push(
            origin,
            &[
                Input::Sustain {
                    sample: 0,
                    on: true,
                },
                on(0, 1, 90),
            ],
        )?;
        t.push(ms(100), &[off(0, 1)])?;
        t.push(ms(250), &[on(0, 1, 91), on(0, 2, 92)])?;
        t.push(ms(300), &[off(0, 2)])?;
        t.push(
            ms(500),
            &[Input::Sustain {
                sample: 0,
                on: false,
            }],
        )?;
        t.push(ms(750), &[off(0, 1)])?;
        assert_eq!(
            t.notes,
            [
                expected(0, 240, 90),
                expected(240, 480, 91),
                expected(240, 240, 92)
            ]
        );
        Ok(())
    }

    fn fixture() -> Result<(Staging, Studio, TrackId)> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Instrument.rizz"))?;
        let mut song = Score::load(&path, true)?;
        let id = song.ctl.add_forge_track("Lip Slide")?;
        song.reindex();
        let mut s = Studio::new(song);
        s.select_track(1);
        assert_eq!(s.song.doc().tracks()[1].id(), id);
        Ok((dir, s, id))
    }

    #[test]
    fn arrange_record_opens_keyboard_and_stop_release_never_commits() -> Result<()> {
        let dir = Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Played.rizz"))?;
        let mut song = Score::load(&path, true)?;
        let id = song.ctl.add_live_forge_track("Ballast")?;
        song.reindex();
        let mut state = Studio::new(song);
        state.select_track(1);
        let before = state.song.doc().clone();
        let mut rt =
            rune::Runtime::new(state, crate::view, (1280., 720.), rune::Env::new(true, 1.));
        rt.frame(0.);
        rt.click("arrange-midi-take");
        rt.frame(0.25);
        assert!(crate::timeline_tools::sounds_visible(&rt.state));
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
        let origin = rt.state.performance_take.0.as_ref().unwrap().origin;
        accept(&mut rt.state, id, origin, &[on(0, 1, 100)]);
        let (x, y) = rt.find("arrange-midi-stop").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        retire(&mut rt.state, origin + Duration::from_millis(500));
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(rt.state.performance_take.active());
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        rt.click("arrange-midi-keep");
        rt.frame(0.016);
        let clip = rt.state.selected().unwrap();
        assert_eq!(Controller::midi_grid(clip)?.notes, [expected(0, 960, 100)]);
        assert_eq!(rt.state.position, clip.end().get());
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
        Ok(())
    }

    #[test]
    fn keep_at_record_playhead_is_one_edit_with_leading_rest_and_stop_tail() -> Result<()> {
        let (_dir, mut s, id) = fixture()?;
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        s.position = 16_123;
        record(&mut s);
        let origin = s.performance_take.0.as_ref().unwrap().origin;
        let ms = |n| origin + Duration::from_millis(n);
        accept(&mut s, id, ms(250), &[on(0, 1, 96), on(0, 2, 80)]);
        accept(&mut s, id, ms(375), &[off(0, 1)]);
        keep(&mut s);
        assert!(s.performance_take.recording());
        retire(&mut s, ms(750));
        accept(&mut s, id, ms(900), &[off(0, 2)]);
        assert!(Arc::ptr_eq(s.song.doc(), &before));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        s.position = 0;
        keep(&mut s);
        assert!(!s.performance_take.active(), "{}", s.notice);
        let clip = s.selected().unwrap();
        assert_eq!(clip.start().get(), 16_123);
        assert_eq!(
            s.position,
            clip.end().get(),
            "the next pass starts beyond the kept clip"
        );
        assert_eq!(
            Controller::midi_grid(clip)?.notes,
            [expected(480, 240, 96), expected(480, 960, 80)]
        );
        keep(&mut s);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(s.song.ctl.undo()?);
        assert!(Arc::ptr_eq(s.song.doc(), &before));
        Ok(())
    }

    #[test]
    fn rejected_destinations_and_cancel_do_not_publish_or_consume_review() -> Result<()> {
        let (_dir, mut s, id) = fixture()?;
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let session = s.session_id;
        s.position = 240; // inside the empty starter, not its writable origin
        record(&mut s);
        let at = s.performance_take.0.as_ref().unwrap().origin;
        accept(&mut s, TrackId::new(), at, &[on(0, 2, 70)]);
        accept(&mut s, id, at, &[on(0, 1, 96), off(0, 1)]);
        stop(&mut s);
        assert_eq!(
            s.performance_take.0.as_ref().unwrap().notes,
            [expected(0, 1, 96)]
        );
        s.session_id = ProjectId::new();
        keep(&mut s);
        assert!(s.notice.contains("Cancel and record again"));
        s.session_id = session;
        s.select_track(0);
        keep(&mut s);
        assert!(s.notice.contains("Return to the original track"));
        s.select_track(1);
        s.position = 0; // Seeking to a writable origin cannot redirect this review.
        keep(&mut s);
        assert!(s.notice.contains("occupies"), "{}", s.notice);
        assert!(s.notice.contains("pending at tick 240"));
        assert!(s.performance_take.active());
        cancel(&mut s);
        assert!(!s.performance_take.active());
        assert!(Arc::ptr_eq(s.song.doc(), &before));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);

        record(&mut s);
        accept(&mut s, id, Instant::now(), &[on(0, 1, 82), off(0, 1)]);
        stop(&mut s);
        keep(&mut s);
        assert!(!s.performance_take.active(), "{}", s.notice);
        let clip = s.selected().unwrap();
        assert_eq!(clip.start().get(), 0);
        assert_eq!(Controller::midi_grid(clip)?.notes, [expected(0, 1, 82)]);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 1);
        Ok(())
    }

    #[test]
    fn undo_to_same_snapshot_cannot_revive_a_stale_take() -> Result<()> {
        let (_dir, mut s, id) = fixture()?;
        let before = s.song.doc().clone();
        record(&mut s);
        accept(&mut s, id, Instant::now(), &[on(0, 1, 100)]);
        stop(&mut s);
        s.song.ctl.set_track_locked(id, true)?;
        assert!(s.song.ctl.undo()?);
        keep(&mut s);
        assert!(s.performance_take.active());
        assert!(s.notice.contains("changed"));
        assert!(Arc::ptr_eq(s.song.doc(), &before));
        assert!(s.song.ctl.undo_stack().can_redo());
        Ok(())
    }

    #[test]
    fn bar_limit_ends_held_gates_but_note_overflow_rejects_the_whole_take() -> Result<()> {
        let (_dir, mut s, id) = fixture()?;
        let depth = s.song.ctl.undo_stack().undo_len();
        record(&mut s);
        let origin = s.performance_take.0.as_ref().unwrap().origin;
        accept(&mut s, id, origin, &[on(0, 1, 90)]);
        accept(
            &mut s,
            id,
            origin + Duration::from_secs(32),
            &[on(0, 2, 70)],
        );
        assert!(!s.performance_take.recording());
        assert_eq!(
            s.performance_take.0.as_ref().unwrap().notes,
            [expected(0, 61_440, 90)]
        );
        assert!(s.notice.contains("limit"));
        cancel(&mut s);
        record(&mut s);
        let attacks: Vec<_> = (0..4096).map(|n| on(0, n, 80)).collect();
        accept(&mut s, id, Instant::now(), &attacks);
        assert!(s.performance_take.recording());
        accept(&mut s, id, Instant::now(), &[on(0, 4096, 80)]);
        assert!(!s.performance_take.active());
        assert!(s.notice.contains("4096"));
        keep(&mut s);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }
}
