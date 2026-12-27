//! Opt-in, volatile history of accepted performance gates on the UI thread.
//! The caller stamps original gestures, never the monitor's cold replay. MIDI
//! and keybed projections already defer their own pedal releases. An explicit
//! monitor Sustain event, in contrast, applies to the whole instrument.

use rizz_core::{
    ProjectId, TrackId,
    time::{PPQ, TICKS_PER_BAR, TempoBpm},
};
use rizzdaw_rune::{
    controller::{MidiNote, monitor::Input},
    midi_input::{MAX_TAKE_BARS, MAX_TAKE_NOTES},
};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const HISTORY: Duration = Duration::from_secs(60);
const MAX_TICKS: i64 = MAX_TAKE_BARS as i64 * TICKS_PER_BAR;

/// Retain this stamp with the opening owner. Never look it up again on
/// release: typing and MIDI both reuse their note IDs across monitor resets.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct Target {
    session: ProjectId,
    pub(super) track: TrackId,
    generation: u64,
}

/// Review is a receipt, not a second copy of the musician's performance.
/// Each attack gets a new serial, even when two arrive at the same instant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Phrase {
    pub(super) owner: Target,
    serial: u64,
    oldest: Instant,
}

#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd)]
struct Key {
    channel: u8,
    pitch: u8,
    note_id: i32,
}

/// Original monitor gestures only. Keybed and MIDI emit pedal-resolved
/// releases; preparation replay must never pass through this adapter.
#[derive(Default)]
pub(super) struct Openings(std::collections::BTreeMap<Key, Target>);

impl Openings {
    pub(super) fn clear(&mut self) {
        self.0.clear();
    }

    pub(super) fn accept(
        &mut self,
        state: &mut State,
        session: ProjectId,
        track: TrackId,
        at: Instant,
        event: Input,
    ) {
        // A delayed packet can predate opt-in or Clear. Check before arm():
        // such a packet must not even replace the current capture owner.
        if !state.accepts_time(at) {
            return;
        }
        let (key, attack) = match event {
            Input::NoteOn {
                channel,
                pitch,
                note_id,
                velocity,
                ..
            } if channel < 16
                && pitch <= 127
                && note_id >= 0
                && (0.0..=1.0).contains(&velocity) =>
            {
                (
                    Key {
                        channel,
                        pitch,
                        note_id,
                    },
                    velocity > 0.,
                )
            }
            Input::NoteOff {
                channel,
                pitch,
                note_id,
                ..
            } => (
                Key {
                    channel,
                    pitch,
                    note_id,
                },
                false,
            ),
            _ => return,
        };
        // An out-of-order release must not consume a newer opening stamp.
        if state.target(session, track).is_some() && !state.in_order(key.note_id, at) {
            return;
        }
        if attack {
            let Some(stamp) = state.arm(session, track) else {
                return;
            };
            if self.0.len() >= MAX_TAKE_NOTES && !self.0.contains_key(&key) {
                return;
            }
            self.0.insert(key, stamp);
            state.push(stamp, at, false, event);
        } else if let Some(stamp) = self.0.get(&key).copied()
            && (stamp.session, stamp.track) == (session, track)
        {
            self.0.remove(&key);
            state.push(stamp, at, false, event);
        }
    }
}

#[derive(Clone, Copy)]
enum Gate {
    Down,
    Sustained,
    Ended(Instant),
}

struct Attack {
    key: Key,
    velocity: u8,
    at: Instant,
    gate: Gate,
}

#[derive(Default)]
pub(super) struct State {
    enabled: bool,
    accept_from: Option<Instant>,
    serial: u64,
    owner: Option<(ProjectId, TrackId)>,
    generation: u64,
    sustain: bool,
    last: Option<Instant>,
    device_edge: Option<Instant>,
    ui_edge: Option<Instant>,
    // Ordered by attack, even when releases arrive in the opposite order.
    // The same budget covers unfinished, pedal-held and completed notes.
    notes: VecDeque<Attack>,
}

impl State {
    pub(super) fn enabled(&self) -> bool {
        self.enabled
    }

    pub(super) fn set_enabled(&mut self, enabled: bool) {
        if self.enabled != enabled {
            self.enabled = enabled;
            self.clear();
        }
    }

    pub(super) fn clear(&mut self) {
        self.clear_at(Instant::now());
    }

    fn clear_at(&mut self, at: Instant) {
        self.accept_from = self.enabled.then_some(at);
        self.reset_history();
    }

    fn accepts_time(&self, at: Instant) -> bool {
        self.accept_from.is_some_and(|first| at >= first)
    }

    fn reset_history(&mut self) {
        self.owner = None;
        self.generation = self.generation.wrapping_add(1);
        self.notes.clear();
        self.sustain = false;
        self.last = None;
        self.device_edge = None;
        self.ui_edge = None;
    }

    /// Bind explicitly, never as a side effect of receiving a delayed event.
    pub(super) fn arm(&mut self, session: ProjectId, track: TrackId) -> Option<Target> {
        if !self.enabled {
            return None;
        }
        if self.owner != Some((session, track)) {
            // The first eligible packet can be older than this UI drain.
            self.reset_history();
            self.owner = Some((session, track));
        }
        self.target(session, track)
    }

    /// Read-only check for a preview or an already-armed input source.
    pub(super) fn target(&self, session: ProjectId, track: TrackId) -> Option<Target> {
        (self.enabled && self.owner == Some((session, track))).then_some(Target {
            session,
            track,
            generation: self.generation,
        })
    }

    // MIDI events are already ordered within the driver queue. That queue
    // can drain after a newer typing edge, so only compare like clocks.
    fn device(id: i32) -> bool {
        (0x20000..0x20800).contains(&id)
    }

    fn in_order(&self, id: i32, at: Instant) -> bool {
        let edge = if Self::device(id) {
            self.device_edge
        } else {
            self.ui_edge
        };
        edge.is_none_or(|last| at >= last)
            && self
                .last
                .is_none_or(|last| last.saturating_duration_since(at) < HISTORY)
    }

    fn advance(&mut self, at: Instant) {
        let latest = self.last.map_or(at, |last| last.max(at));
        self.last = Some(latest);
        self.expire(latest);
    }

    /// Idle expiry must not move the timestamp fence for buffered input.
    pub(super) fn expire(&mut self, at: Instant) -> Option<Duration> {
        while self
            .notes
            .front()
            .is_some_and(|n| at.saturating_duration_since(n.at) >= HISTORY)
        {
            self.notes.pop_front();
        }
        self.notes
            .front()
            .map(|n| HISTORY.saturating_sub(at.saturating_duration_since(n.at)))
    }

    pub(super) fn phrase(&self, owner: Target, now: Instant) -> Option<Phrase> {
        let oldest = self.notes.front()?.at;
        if self.target(owner.session, owner.track) != Some(owner)
            || now.saturating_duration_since(oldest) >= HISTORY
            || self
                .notes
                .iter()
                .any(|n| !matches!(n.gate, Gate::Ended(off) if off <= now))
        {
            return None;
        }
        Some(Phrase {
            owner,
            serial: self.serial,
            oldest,
        })
    }

    /// Stop, blur or panic: close even sustained gates, retain the phrase for
    /// review, and invalidate every outstanding release and pedal stamp.
    pub(super) fn retire(&mut self, at: Instant) {
        let Some(first) = self.accept_from else {
            return;
        };
        // Per-stream clocks reset when a new track arms. Carry the cancellation
        // boundary across that handoff, even if the previous track was silent.
        // Previously completed notes remain available for deliberate review.
        let at = self.last.map_or(at, |last| last.max(at)).max(first);
        self.accept_from = Some(at);
        if self.owner.is_none() {
            return;
        }
        self.ui_edge = Some(at);
        self.device_edge = Some(at);
        self.advance(at);
        for note in &mut self.notes {
            if !matches!(note.gate, Gate::Ended(_)) {
                note.gate = Gate::Ended(at);
            }
        }
        self.sustain = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(super) fn push(&mut self, target: Target, at: Instant, text_focused: bool, event: Input) {
        if !self.accepts_time(at) || self.target(target.session, target.track) != Some(target) {
            return;
        }
        if text_focused {
            self.retire(at);
            return;
        }
        match event {
            Input::NoteOn { note_id, .. } | Input::NoteOff { note_id, .. } => {
                if !self.in_order(note_id, at) {
                    return;
                }
                if Self::device(note_id) {
                    self.device_edge = Some(at);
                } else {
                    self.ui_edge = Some(at);
                }
            }
            Input::Bend { .. } | Input::Wheel { .. } | Input::Pressure { .. } => return,
            _ => {
                if self.last.is_some_and(|last| at < last) {
                    return;
                }
                self.ui_edge = Some(at);
                self.device_edge = Some(at);
            }
        }
        self.advance(at);
        let release = if self.sustain {
            Gate::Sustained
        } else {
            Gate::Ended(at)
        };
        match event {
            Input::NoteOn {
                channel,
                pitch,
                note_id,
                velocity,
                ..
            } => {
                if channel >= 16 || pitch > 127 || note_id < 0 || !(0.0..=1.0).contains(&velocity) {
                    return;
                }
                let key = Key {
                    channel,
                    pitch,
                    note_id,
                };
                if velocity == 0.0 {
                    self.close(key, release);
                    return;
                }
                // A retrigger replaces its previous gate even under sustain.
                self.close(key, Gate::Ended(at));
                let mut index = self.notes.partition_point(|n| n.at <= at);
                if self.notes.len() == MAX_TAKE_NOTES {
                    if index == 0 {
                        return;
                    }
                    self.notes.pop_front();
                    index -= 1;
                }
                self.serial = self.serial.wrapping_add(1);
                self.notes.insert(
                    index,
                    Attack {
                        key,
                        velocity: ((velocity * 127.).round() as u8).max(1),
                        at,
                        gate: Gate::Down,
                    },
                );
            }
            Input::NoteOff {
                channel,
                pitch,
                note_id,
                ..
            } => {
                self.close(
                    Key {
                        channel,
                        pitch,
                        note_id,
                    },
                    release,
                );
            }
            Input::Sustain { on, .. } => {
                self.sustain = on;
                if !on {
                    for note in &mut self.notes {
                        if matches!(note.gate, Gate::Sustained) {
                            note.gate = Gate::Ended(at);
                        }
                    }
                }
            }
            Input::AllNotesOff { .. } => {
                for note in &mut self.notes {
                    if matches!(note.gate, Gate::Down) {
                        note.gate = release;
                    }
                }
            }
            Input::Panic { .. } => self.retire(at),
            Input::Wheel { .. } | Input::Bend { .. } | Input::Pressure { .. } => (),
        }
    }

    fn close(&mut self, key: Key, gate: Gate) {
        if let Some(note) = self
            .notes
            .iter_mut()
            .rev()
            .find(|n| n.key == key && !matches!(n.gate, Gate::Ended(_)))
        {
            note.gate = gate;
        }
    }

    /// Snapshot completed notes only. Rebase the first attack to zero; for
    /// long performances keep the last editable 16 bars up to the last off.
    /// Map both edges from one origin at the requested project tempo.
    pub(super) fn preview(&self, target: Target, now: Instant, tempo: TempoBpm) -> Vec<MidiNote> {
        if self.target(target.session, target.track) != Some(target) {
            return Vec::new();
        }
        let completed = self.notes.iter().filter_map(|note| match note.gate {
            Gate::Ended(off) if off <= now && now.saturating_duration_since(note.at) < HISTORY => {
                Some((note, off))
            }
            _ => None,
        });
        let Some(last) = completed.clone().map(|(_, off)| off).max() else {
            return Vec::new();
        };
        let rate = tempo.get() * PPQ as f64 / 60.;
        let span = Duration::from_secs_f64(MAX_TICKS as f64 / rate);
        let completed = completed.filter(|(_, off)| last.duration_since(*off) < span);
        let Some((first, _)) = completed.clone().next() else {
            return Vec::new();
        };
        let origin = last
            .checked_sub(span)
            .map_or(first.at, |at| at.max(first.at));
        let ticks = |at: Instant| {
            (at.saturating_duration_since(origin).as_secs_f64() * rate).round() as i64
        };
        completed
            .map(|(note, off)| {
                let start = ticks(note.at).min(MAX_TICKS - 1);
                MidiNote {
                    start,
                    duration: (ticks(off).min(MAX_TICKS) - start).max(1),
                    key: note.key.pitch,
                    velocity: note.velocity,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEMPO: TempoBpm = TempoBpm::DEFAULT;
    const PEDAL: Input = Input::Sustain {
        sample: 0,
        on: true,
    };

    fn armed() -> (State, Target) {
        let mut state = State::default();
        state.set_enabled(true);
        let target = state.arm(ProjectId::new(), TrackId::new()).unwrap();
        (state, target)
    }

    fn on(channel: u8, note_id: i32, velocity: u8) -> Input {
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

    #[test]
    fn late_device_batch_preserves_chronology_and_does_not_consume_a_newer_gate() {
        let (mut state, owner) = armed();
        let mut midi = Openings::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        state.push(owner, ms(150), false, on(0, 0x10000, 96));
        midi.accept(
            &mut state,
            owner.session,
            owner.track,
            start,
            on(0, 0x2003c, 85),
        );
        midi.accept(
            &mut state,
            owner.session,
            owner.track,
            ms(125),
            off(0, 0x2003c),
        );
        midi.accept(
            &mut state,
            owner.session,
            owner.track,
            ms(250),
            on(0, 0x2003c, 72),
        );
        midi.accept(
            &mut state,
            owner.session,
            owner.track,
            ms(200),
            off(0, 0x2003c),
        );
        midi.accept(
            &mut state,
            owner.session,
            owner.track,
            ms(375),
            off(0, 0x2003c),
        );
        state.push(owner, ms(400), false, off(0, 0x10000));
        assert_eq!(
            state.preview(owner, ms(500), TEMPO),
            [
                expected(0, 240, 85),
                expected(288, 480, 96),
                expected(480, 240, 72)
            ]
        );
        assert!(state.phrase(owner, ms(500)).is_some());
    }

    #[test]
    fn projected_keybed_and_midi_release_only_their_original_gate() {
        let (mut state, owner) = armed();
        let mut keys = Openings::default();
        let mut midi = Openings::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let (session, track) = (owner.session, owner.track);
        keys.accept(&mut state, session, track, start, on(0, 0x30001, 90));
        midi.accept(&mut state, session, track, start, on(0, 0x2003c, 83));
        keys.accept(&mut state, session, TrackId::new(), ms(50), off(0, 0x30001));
        midi.accept(&mut state, session, track, ms(125), off(0, 0x2003c));
        midi.accept(&mut state, session, track, ms(200), off(0, 0x2003c));
        keys.accept(&mut state, session, track, ms(500), off(0, 0x30001));
        assert_eq!(
            state.preview(owner, ms(500), TEMPO),
            [expected(0, 960, 90), expected(0, 240, 83)]
        );
    }

    #[test]
    fn delayed_attack_from_before_blur_cannot_rebind_recent_notes() {
        let (mut state, owner) = armed();
        let mut midi = Openings::default();
        let start = Instant::now();
        let ms = |n| start + Duration::from_millis(n);
        let next = TrackId::new();
        state.push(owner, start, false, on(0, 0x10000, 96));
        state.retire(ms(125));
        let review = state.target(owner.session, owner.track).unwrap();
        // This event was already queued before the old owner's gates retired.
        midi.accept(&mut state, owner.session, next, ms(100), on(0, 0x2003c, 70));
        assert_eq!(state.target(owner.session, owner.track), Some(review));
        assert_eq!(
            state.preview(review, ms(150), TEMPO),
            [expected(0, 240, 96)]
        );
        assert!(midi.0.is_empty());
        midi.accept(&mut state, owner.session, next, ms(160), on(0, 0x2003c, 85));
        midi.accept(&mut state, owner.session, next, ms(285), off(0, 0x2003c));
        let fresh = state.target(owner.session, next).unwrap();
        assert_eq!(state.preview(fresh, ms(300), TEMPO), [expected(0, 240, 85)]);
    }

    #[test]
    fn retirement_before_first_key_fences_buffered_input() {
        let mut state = State::default();
        state.set_enabled(true);
        let old = Instant::now();
        state.retire(old + Duration::from_millis(50));
        let mut midi = Openings::default();
        midi.accept(
            &mut state,
            ProjectId::new(),
            TrackId::new(),
            old,
            on(0, 0x2003c, 75),
        );
        assert!(state.owner.is_none() && state.notes.is_empty() && midi.0.is_empty());
    }

    #[test]
    fn queued_device_attacks_before_opt_in_or_clear_cannot_enter_recent_notes() {
        let mut state = State::default();
        let mut projected = Openings::default();
        let session = ProjectId::new();
        let track = TrackId::new();
        let queued = Instant::now() - Duration::from_millis(15);
        state.set_enabled(true);
        // Monitor input can already be queued when the user enables capture.
        // Deliver it after the switch; neither an owner nor a gate may be created.
        projected.accept(&mut state, session, track, queued, on(0, 0x2003c, 72));
        assert!(state.owner.is_none() && state.notes.is_empty());
        assert!(projected.0.is_empty());
        let first = Instant::now();
        projected.accept(&mut state, session, track, first, on(0, 0x2003c, 80));
        assert_eq!(state.notes.len(), 1);
        let queued_before_clear = first + Duration::from_millis(2);
        state.clear_at(first + Duration::from_millis(5));
        projected.accept(
            &mut state,
            session,
            track,
            queued_before_clear,
            on(0, 0x2003d, 110),
        );
        assert!(state.owner.is_none() && state.notes.is_empty());
        let fresh = first + Duration::from_millis(10);
        projected.accept(&mut state, session, track, fresh, on(0, 0x2003c, 94));
        let end = fresh + Duration::from_millis(125);
        projected.accept(&mut state, session, track, end, off(0, 0x2003c));
        let current = state.target(session, track).unwrap();
        assert_eq!(state.preview(current, end, TEMPO), [expected(0, 240, 94)]);
    }

    #[test]
    fn projected_release_after_clear_never_arms_or_steals_a_new_target() {
        let (mut state, owner) = armed();
        let mut opens = Openings::default();
        let at = Instant::now();
        opens.accept(&mut state, owner.session, owner.track, at, on(1, 12, 71));
        state.clear();
        let new = state.arm(owner.session, owner.track).unwrap();
        let at = Instant::now();
        state.push(new, at, false, on(1, 12, 91));
        assert_eq!(state.notes.len(), 1);
        opens.accept(&mut state, owner.session, owner.track, at, off(1, 12));
        assert!(state.preview(new, at, TEMPO).is_empty());
        state.clear();
        opens.accept(&mut state, owner.session, owner.track, at, off(1, 12));
        assert!(state.owner.is_none());
    }

    #[test]
    fn review_expires_at_attack_deadline_even_without_another_input() {
        let (mut state, owner) = armed();
        let start = Instant::now();
        let end = start + Duration::from_millis(250);
        state.push(owner, start, false, on(0, 1, 96));
        state.push(owner, end, false, off(0, 1));
        let reviewed = state.phrase(owner, end).unwrap();
        let deadline = start + Duration::from_secs(60);
        assert_eq!(
            state.phrase(owner, deadline - Duration::from_nanos(1)),
            Some(reviewed)
        );
        assert_eq!(state.phrase(owner, deadline), None);
        assert_eq!(state.expire(deadline), None);
        assert!(state.notes.is_empty());
        assert_eq!(state.last, Some(end));
    }

    #[test]
    fn keep_cannot_clear_a_new_performance_or_an_unfinished_gate() {
        let (mut state, owner) = armed();
        let at = Instant::now();
        state.push(owner, at, false, on(0, 1, 96));
        state.push(owner, at, false, off(0, 1));
        let reviewed = state.phrase(owner, at).unwrap();
        state.push(owner, at, false, on(0, 2, 88));
        assert!(state.phrase(owner, at).is_none());
        state.push(owner, at, false, off(0, 2));
        assert_ne!(state.phrase(owner, at).unwrap(), reviewed);
        assert_eq!(
            state.preview(owner, at, TEMPO),
            [expected(0, 1, 96), expected(0, 1, 88)]
        );
        state.retire(at);
        assert!(state.phrase(owner, at).is_none());
    }

    #[test]
    fn delayed_release_cannot_close_same_pitch_on_another_track_or_return_visit() {
        let (mut state, a) = armed();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        state.push(a, start, false, on(0, 1, 96));
        let b = state.arm(a.session, TrackId::new()).unwrap();
        state.push(b, at(100), false, on(0, 1, 90));
        state.push(a, at(200), false, off(0, 1));
        state.push(b, at(600), false, off(0, 1));
        assert_eq!(state.preview(b, at(600), TEMPO), [expected(0, 960, 90)]);
        let again = state.arm(a.session, a.track).unwrap();
        assert_ne!(a, again);
        state.push(again, at(700), false, on(0, 1, 85));
        state.push(a, at(750), false, off(0, 1));
        state.push(again, at(650), false, off(0, 1));
        state.push(again, at(950), false, off(0, 1));
        assert_eq!(state.preview(again, at(950), TEMPO), [expected(0, 480, 85)]);
        assert!(state.preview(a, at(950), TEMPO).is_empty());
        let reopened = state.arm(ProjectId::new(), a.track).unwrap();
        assert!(state.preview(reopened, at(950), TEMPO).is_empty());
        assert!(state.target(a.session, a.track).is_none());
    }

    #[test]
    fn channels_and_owners_release_independently_and_preview_is_read_only() {
        let (mut state, target) = armed();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        state.push(target, start, false, on(0, -1, 96));
        state.push(target, start, false, off(0, -1));
        state.push(target, start, false, on(0, 1, 96));
        state.push(target, at(125), false, on(1, 1, 88));
        state.push(target, at(125), false, on(1, 2, 127));
        state.push(target, at(125), false, on(1, 2, 0));
        state.push(target, at(250), false, off(1, 1));
        state.push(target, at(500), false, off(0, 1));
        let notes = state.preview(target, at(500), TEMPO);
        assert_eq!(
            notes,
            [
                expected(0, 960, 96),
                expected(240, 240, 88),
                expected(240, 1, 127)
            ]
        );
        assert_eq!(
            state.preview(target, at(500), TempoBpm::new(60.).unwrap())[0].duration,
            480
        );
        assert_eq!(state.preview(target, at(500), TEMPO), notes);
    }

    #[test]
    fn sustain_defers_until_retrigger_or_lift_and_skips_held_keys() {
        let (mut state, target) = armed();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        state.push(target, start, false, PEDAL);
        state.push(target, start, false, on(0, 1, 80));
        state.push(target, at(100), false, off(0, 1));
        assert!(state.preview(target, at(100), TEMPO).is_empty());
        state.push(target, at(250), false, on(0, 1, 81));
        state.push(target, at(350), false, Input::AllNotesOff { sample: 0 });
        state.push(target, at(375), false, on(0, 2, 82));
        state.push(
            target,
            at(500),
            false,
            Input::Sustain {
                sample: 0,
                on: false,
            },
        );
        assert_eq!(
            state.preview(target, at(500), TEMPO),
            [expected(0, 480, 80), expected(480, 480, 81)]
        );
        state.push(target, at(625), false, off(0, 2));
        assert_eq!(
            state.preview(target, at(625), TEMPO)[2],
            expected(720, 480, 82)
        );
    }

    #[test]
    fn panic_closes_every_gate_resets_pedal_and_fences_old_events() {
        let (mut state, old) = armed();
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        state.push(old, start, false, PEDAL);
        state.push(old, start, false, on(0, 1, 80));
        state.push(old, at(100), false, off(0, 1));
        state.push(old, at(250), false, on(0, 2, 81));
        state.push(old, at(500), false, Input::Panic { sample: 0 });
        let target = state.target(old.session, old.track).unwrap();
        assert_ne!(target, old);
        state.push(target, at(500), false, on(0, 1, 82));
        state.push(old, at(600), false, PEDAL);
        state.push(old, at(650), false, off(0, 1));
        state.push(target, at(750), false, off(0, 1));
        assert_eq!(
            state.preview(target, at(750), TEMPO),
            [
                expected(0, 960, 80),
                expected(480, 480, 81),
                expected(960, 480, 82)
            ]
        );
    }

    #[test]
    fn disabled_clear_and_text_focus_do_not_collect_or_resurrect_notes() {
        let mut state = State::default();
        let session = ProjectId::new();
        let track = TrackId::new();
        assert!(!state.enabled());
        assert!(state.arm(session, track).is_none());
        state.set_enabled(true);
        let old = state.arm(session, track).unwrap();
        let start = Instant::now();
        let end = start + Duration::from_millis(250);
        state.push(old, start, false, on(0, 1, 96));
        state.push(old, end, true, on(0, 2, 127));
        let current = state.target(session, track).unwrap();
        state.push(current, end, false, off(0, 2));
        assert_eq!(state.preview(current, end, TEMPO), [expected(0, 480, 96)]);
        state.clear();
        assert!(state.enabled());
        let fresh = state.arm(session, track).unwrap();
        assert_ne!(fresh, current);
        assert!(state.preview(fresh, end, TEMPO).is_empty());
        state.push(fresh, end, false, on(0, 1, 96));
        state.set_enabled(false);
        state.push(fresh, end, false, off(0, 1));
        state.set_enabled(true);
        let after = state.arm(session, track).unwrap();
        assert_ne!(after, fresh);
        assert!(state.preview(after, end, TEMPO).is_empty());
    }

    #[test]
    fn budget_includes_held_notes_and_expiry_applies_while_idle() {
        let (mut state, target) = armed();
        let start = Instant::now();
        state.push(target, start, false, on(0, 0, 1));
        for id in 1..=4096 {
            state.push(target, start, false, on(0, id, 100));
        }
        state.push(target, start, false, Input::AllNotesOff { sample: 0 });
        let notes = state.preview(target, start, TEMPO);
        assert_eq!(notes.len(), 4096);
        assert!(notes.iter().all(|n| *n == expected(0, 1, 100)));
        assert!(
            state
                .preview(target, start + Duration::from_secs(60), TEMPO)
                .is_empty()
        );
    }

    #[test]
    fn newest_sixteen_bars_clip_spanning_gates_and_drop_earlier_notes() {
        let (mut state, target) = armed();
        let start = Instant::now();
        let at = |seconds| start + Duration::from_secs(seconds);
        state.push(target, start, false, on(0, 1, 96));
        state.push(target, at(1), false, off(0, 1));
        state.push(target, at(2), false, on(0, 2, 80));
        state.push(target, at(39), false, on(0, 3, 90));
        state.push(target, at(40), false, Input::AllNotesOff { sample: 0 });
        assert_eq!(
            state.preview(target, at(40), TEMPO),
            [expected(0, 61_440, 80), expected(59_520, 1_920, 90)]
        );
    }
}
