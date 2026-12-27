//! Native synth patterns live on the clip, never on the shared media or in
//! the legacy extension map. All work here is on the document thread.
#[cfg(test)]
mod boundary_tests;
#[cfg(test)]
#[path = "notes/group_tests.rs"]
mod group_tests;
#[cfg(test)]
#[path = "notes/quantize_tests.rs"]
mod quantize_tests;
mod seam;
mod smf;

use super::{DocumentController, project};
use anyhow::{Context, Result, ensure};
use rizz_core::time::TICKS_PER_BAR as BAR;
use rizz_core::{Clip, ClipId, Document, MediaId, Passthrough, Ticks, TimeMap, Track, TrackId};
use rizz_engine::{
    CompileIssueKind, DspProcessorFactory, EngineConfig, MediaCacheProvider, NoPlugins, compile,
    freeze, inspire::Tone, music::pattern::Scale,
};
use rizz_media::{ImportOptions, import::VerifiedSnapshot};
use serde_json::{Value, json};
#[cfg(test)]
use std::fs;
use std::{
    collections::{HashMap, HashSet},
    io::Write,
    sync::Arc,
};

const PATTERN: &str = "org.rizzdaw.pattern";
const MAX_BYTES: usize = 1024 * 1024;
const MAX_BARS: i64 = 16;
// Project recipes may span the full arrangement. Keep the recording and
// new-pattern budgets independent of the existing-clip editing window.
const EXISTING_BARS: i64 = rizz_engine::music::MAX_PATTERN_BARS as i64;
const MAX_NOTES: usize = rizz_engine::music::pattern::MAX_NOTES;
const STEPS: [i64; 6] = [960, 480, 320, 240, 160, 120];

/// Relative changes per selected note. Both start and length use pattern ticks.
#[derive(Default, Clone, Copy, Debug)]
pub struct MidiTransform {
    pub ticks: i64,
    pub semitones: i16,
    pub length: i64,
    pub velocity: i16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
pub struct Note {
    pub start: i64,
    pub duration: i64,
    pub key: u8,
    pub velocity: u8,
}

/// Scheduled interval of a note group in project time, before mixer latency.
/// Frame edges are exact. Tick edges round outwards for transport controls.
#[derive(Debug, PartialEq, Eq)]
pub struct NoteSpan {
    pub frames: std::ops::Range<i64>,
    pub ticks: std::ops::Range<i64>,
    pub playing: usize,
    /// Scheduled notes cut at either placement edge (excludes hidden notes).
    pub shortened: usize,
}

impl Note {
    /// An edit may keep the original timing of a trimmed attack (for example
    /// to adjust its velocity), but new timing must play in full. Callers
    /// bound the window to the score length as well as the placement.
    pub fn permits_timing(self, window: &std::ops::Range<i64>, start: i64, duration: i64) -> bool {
        (start, duration) == (self.start, self.duration)
            || (window.contains(&start)
                && duration > 0
                && start
                    .checked_add(duration)
                    .is_some_and(|off| off <= window.end))
    }

    fn check_timing(self, window: &std::ops::Range<i64>, after: Self) -> Result<()> {
        ensure!(
            self.permits_timing(window, after.start, after.duration),
            "Nothing changed · note would extend outside the playable clip"
        );
        Ok(())
    }

    fn fits(self, length: i64) -> bool {
        (0..length).contains(&self.start)
            && (1..=length - self.start).contains(&self.duration)
            && self.key <= 127
            && (1..=127).contains(&self.velocity)
    }
}

/// Clipboard coordinates are absolute source ticks, even after a cut. Check
/// the full editable score before doing arithmetic. Only the relative span
/// from first attack through final release has to fit the destination.
fn clipboard_span(notes: &[Note]) -> Result<std::ops::Range<i64>> {
    ensure!(
        (1..=MAX_NOTES).contains(&notes.len()),
        "Copy 1–{MAX_NOTES} notes first"
    );
    let mut first = EXISTING_BARS * BAR;
    let mut end = 0;
    for &note in notes {
        ensure!(
            note.fits(EXISTING_BARS * BAR),
            "Invalid clipboard note · copy again from a pattern of up to {EXISTING_BARS} bars"
        );
        first = first.min(note.start);
        end = end.max(note.start + note.duration);
    }
    Ok(first..end)
}

pub struct Grid {
    pub bars: i64,
    pub step: i64,
    pub tone: &'static str,
    pub root: u8,
    pub scale: Scale,
    pub notes: Vec<Note>,
    fields: Value,
}

impl Grid {
    pub(super) fn write(mut self, clip: &Clip) -> Result<Arc<Clip>> {
        let midi = &mut self.fields[PATTERN]["midi"];
        midi["step"] = json!(self.step);
        midi["root"] = json!(self.root);
        midi["scale"] = json!(self.scale);
        midi["notes"] = json!(self.notes);
        self.fields.sort_all_objects();
        let raw = self.fields.to_string();
        ensure!(raw.len() <= MAX_BYTES, "Pattern too large");
        Ok(Arc::new(
            clip.clone().with_passthrough(Passthrough::from_json(raw)),
        ))
    }

    /// Bound the write by both the pattern and the placement on the timeline.
    pub fn step_fits(&self, window: &std::ops::Range<i64>, tick: i64, duration: i64) -> bool {
        let end = (self.bars * BAR).min(window.end);
        self.notes.len() < MAX_NOTES
            && (window.start..end).contains(&tick)
            && (1..=end - tick).contains(&duration)
    }

    /// Step stamps are ordered from the root up. Validate the entire voicing
    /// against the same window and capacity used for a single step.
    pub fn stamp_fits(
        &self,
        window: &std::ops::Range<i64>,
        tick: i64,
        duration: i64,
        keys: &[u8],
    ) -> bool {
        self.step_fits(window, tick, duration)
            && keys.len() <= MAX_NOTES - self.notes.len()
            && keys.last().is_some_and(|&key| key <= 127)
            && keys.windows(2).all(|pair| pair[0] < pair[1])
    }

    /// Validate a whole chord progression before anything is written. Every
    /// chord must fit its own slot, and the combined voicing must respect the
    /// single pattern capacity rather than checking each chord against the
    /// unchanged base list.
    pub fn progression_fits(
        &self,
        window: &std::ops::Range<i64>,
        start: i64,
        stride: i64,
        duration: i64,
        chords: &[Vec<u8>],
    ) -> bool {
        if chords.is_empty() || stride <= 0 || duration <= 0 {
            return false;
        }
        let Some(total) = chords
            .iter()
            .try_fold(0usize, |sum, keys| sum.checked_add(keys.len()))
        else {
            return false;
        };
        if total > MAX_NOTES.saturating_sub(self.notes.len()) {
            return false;
        }
        chords.iter().enumerate().all(|(i, keys)| {
            let slot = i64::try_from(i)
                .ok()
                .and_then(|i| i.checked_mul(stride))
                .and_then(|offset| start.checked_add(offset));
            slot.is_some_and(|tick| self.stamp_fits(window, tick, duration, keys))
        })
    }

    fn selection_mask(&self, indices: &[usize]) -> Result<Vec<bool>> {
        ensure!(!indices.is_empty(), "No notes selected");
        ensure!(indices.len() <= self.notes.len(), "Too many notes selected");
        let mut mask = vec![false; self.notes.len()];
        for &index in indices {
            let selected = mask.get_mut(index).context("Note not found")?;
            ensure!(!*selected, "Repeated note in selection");
            *selected = true;
        }
        Ok(mask)
    }

    /// Split a single played note, distributing residual ticks from the
    /// first strike. Bound allocation before converting the requested count.
    pub fn ratchet_plan(
        &self,
        index: usize,
        window: std::ops::Range<i64>,
        count: usize,
    ) -> Result<Vec<Note>> {
        self.gated_ratchet_plan(index, window, count, (1, 1))
    }

    /// A gate changes the sounding length of each strike, never the
    /// spacing of the next attack. Reject partial ticks before publication.
    pub fn gated_ratchet_plan(
        &self,
        index: usize,
        window: std::ops::Range<i64>,
        count: usize,
        (numerator, denominator): (u32, u32),
    ) -> Result<Vec<Note>> {
        ensure!(
            denominator > 0 && numerator <= denominator,
            "Gate must be a fraction up to 1/1"
        );
        ensure!(numerator > 0, "Zero gate would write silent strikes");
        let note = *self.notes.get(index).context("Select a note again")?;
        ensure!(
            note.start >= window.start && note.fits(window.end.min(self.bars * BAR)),
            "Reveal the entire note before subdividing"
        );
        ensure!(
            count >= 2 && count - 1 <= MAX_NOTES.saturating_sub(self.notes.len()),
            "Enter at least two strikes within the pattern limit"
        );
        let n = count as i64;
        ensure!(
            n <= note.duration,
            "Too many strikes · each needs a whole tick"
        );
        let mut strikes = Vec::with_capacity(count);
        let mut start = note.start;
        for i in 0..n {
            let spacing = note.duration / n + i64::from(i < note.duration % n);
            let scaled = spacing
                .checked_mul(i64::from(numerator))
                .context("Gate exceeds tick range")?;
            let divisor = i64::from(denominator);
            ensure!(
                scaled % divisor == 0,
                "Gate needs whole ticks for every strike"
            );
            let duration = scaled / divisor;
            strikes.push(Note {
                start,
                duration,
                ..note
            });
            start += spacing;
        }
        // Check the first attack at or after each stationary onset. This
        // includes notes sustained across the slipped head of a clip.
        for (i, other) in self.notes.iter().enumerate() {
            if i == index || other.key != note.key {
                continue;
            }
            let at = strikes.partition_point(|s| s.start < other.start);
            if let Some(hit) = strikes.get(at) {
                ensure!(
                    hit.start - other.start >= other.duration,
                    "Pitch occupied at tick {}",
                    hit.start
                );
            }
        }
        Ok(strikes)
    }

    /// Translate a release anchor into the same first-attack destination
    /// used by move_phrase_to. The longest hold may not be the last attack.
    pub fn phrase_end_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        release: i64,
    ) -> Result<(i64, Vec<Note>)> {
        let end = window.end.min(self.bars * BAR);
        ensure!(
            release > window.start && release <= end,
            "Release outside the playable clip"
        );
        ensure!(
            !indices.is_empty() && indices.len() <= self.notes.len(),
            "Select notes first"
        );
        let mut first = end;
        let mut last = 0;
        for &i in indices {
            let note = *self.notes.get(i).context("Note not found")?;
            ensure!(
                note.start >= window.start && note.fits(end),
                "Reveal all selected notes before moving"
            );
            first = first.min(note.start);
            last = last.max(note.start + note.duration);
        }
        ensure!(last != release, "Phrase already ends here");
        let at = release
            .checked_sub(last - first)
            .filter(|&tick| tick >= window.start)
            .context("Phrase would cross the clip start")?;
        Ok((at, self.phrase_move_plan(indices, window, at)?))
    }

    /// Move the earliest attack to `at` without changing the recipe order.
    /// A stationary sustain can start before the window or inside a moved
    /// note. Sweep both sets by onset, retaining the longest active tail
    /// per pitch on each side. Overlaps within either set are intentional.
    pub fn phrase_move_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        at: i64,
    ) -> Result<Vec<Note>> {
        let selected = self.selection_mask(indices)?;
        let end = window.end.min(self.bars * BAR);
        ensure!(
            (window.start..end).contains(&at),
            "Target outside the playable clip"
        );
        let first = indices
            .iter()
            .map(|&i| self.notes[i].start)
            .min()
            .context("Select notes first")?;
        ensure!(at != first, "Phrase already starts here");
        let mut moved = Vec::with_capacity(indices.len());
        for &index in indices {
            let mut n = self.notes[index];
            ensure!(
                n.start >= window.start && n.fits(end),
                "Reveal all selected notes before moving"
            );
            n.start = at
                .checked_add(n.start - first)
                .context("Move outside pattern")?;
            ensure!(n.fits(end), "Phrase would cross the clip end");
            moved.push(n);
        }
        self.check_stationary(selected, &moved)?;
        Ok(moved)
    }

    /// Count distinct selected attacks from one. A velocity-only edit can
    /// include archived voices; the playback window must not renumber beats.
    pub fn accent_plan(
        &self,
        indices: &[usize],
        every: usize,
        delta: i16,
    ) -> Result<Vec<(usize, u8)>> {
        self.selection_mask(indices)?;
        ensure!(indices.len() >= 2, "Select multiple notes to accent");
        ensure!(
            every > 0 && delta != 0,
            "Enter an interval and a nonzero velocity change"
        );
        let mut ordered = indices.to_vec();
        ordered.sort_unstable_by_key(|&i| (self.notes[i].start, i));
        let mut changes = Vec::new();
        let steps = ordered.chunk_by(|&a, &b| self.notes[a].start == self.notes[b].start);
        for (index, voices) in steps.enumerate() {
            if !(index + 1).is_multiple_of(every) {
                continue;
            }
            for &i in voices {
                let note = self.notes[i];
                let value = i32::from(note.velocity) + i32::from(delta);
                ensure!(
                    (1..=127).contains(&value),
                    "Velocity {value} at tick {} is outside 1–127",
                    note.start
                );
                changes.push((i, value as u8));
            }
        }
        ensure!(!changes.is_empty(), "No selected attack at step {every}");
        Ok(changes)
    }

    /// Spread a chord in pitch order. Use recipe index for doubles, not the
    /// order in which the user selected them. Return in caller index order.
    pub fn strum_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        interval: i64,
    ) -> Result<Vec<Note>> {
        let selected = self.selection_mask(indices)?;
        ensure!(
            indices.len() >= 2 && interval != 0,
            "Select a chord and enter a nonzero interval"
        );
        let start = self.notes[indices[0]].start;
        let end = window.end.min(self.bars * BAR);
        let mut notes: Vec<_> = indices.iter().map(|&i| self.notes[i]).collect();
        let mut order: Vec<_> = (0..notes.len()).collect();
        order.sort_unstable_by_key(|&i| (notes[i].key, indices[i]));
        for (rank, i) in order.into_iter().enumerate() {
            let note = &mut notes[i];
            ensure!(
                note.start == start,
                "Select simultaneous attacks · Ctrl+Shift+U"
            );
            ensure!(
                start >= window.start && note.fits(end),
                "Reveal all selected notes before strumming"
            );
            let release = start + note.duration;
            let onset = interval
                .checked_mul(rank as i64)
                .and_then(|d| start.checked_add(d))
                .context("Strum interval too large")?;
            ensure!(
                onset >= window.start && onset >= 0,
                "Strum crosses the clip start"
            );
            ensure!(onset < release, "Strum reaches a note release");
            note.start = onset;
            note.duration = release - onset;
        }
        self.check_stationary(selected, &notes)?;
        Ok(notes)
    }

    fn check_stationary(&self, selected: Vec<bool>, moved: &[Note]) -> Result<()> {
        let mut spans: Vec<(i64, u8, i64, usize)> = Vec::with_capacity(self.notes.len());
        for (n, moving) in self.notes.iter().zip(selected) {
            if !moving {
                ensure!(n.fits(self.bars * BAR), "Invalid stationary note");
                spans.push((n.start, n.key, n.start + n.duration, 0));
            }
        }
        for n in moved {
            spans.push((n.start, n.key, n.start + n.duration, 1));
        }
        spans.sort_unstable();
        let mut tails = [[0_i64; 128]; 2];
        for (on, key, off, side) in spans {
            let k = usize::from(key);
            ensure!(
                tails[1 - side][k] <= on,
                "Pitch {key} occupied at tick {on}"
            );
            tails[side][k] = tails[side][k].max(off);
        }
        Ok(())
    }

    /// Plan every repeat before preview or publication. Preserve doubles
    /// belonging to one phrase, but never combine attacks from two copies.
    pub fn repeat_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        count: usize,
        interval: i64,
    ) -> Result<Vec<Note>> {
        self.dynamic_repeat_plan(indices, window, count, interval, 0)
    }

    pub fn dynamic_repeat_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        count: usize,
        interval: i64,
        increment: i16,
    ) -> Result<Vec<Note>> {
        self.selection_mask(indices)?;
        ensure!(
            count > 0 && interval > 0,
            "Enter a positive count and beat interval"
        );
        let room = MAX_NOTES.saturating_sub(self.notes.len()) / indices.len();
        ensure!(count <= room, "Pattern has room for {room} repeats");
        let end = window.end.min(self.bars * BAR);
        let mut limit = end;
        for &index in indices {
            let n = self.notes[index];
            ensure!(
                n.start >= window.start && n.fits(end),
                "Reveal all selected notes before repeating"
            );
            limit = limit.min((end - n.start - n.duration) / interval);
        }
        ensure!(
            count as i64 <= limit,
            "Only {limit} repeats fit before the clip end"
        );
        let mut occupied: HashSet<_> = self.notes.iter().map(|n| (n.start, n.key)).collect();
        let mut copies = Vec::with_capacity(indices.len() * count);
        for k in 1..=count {
            let first = copies.len();
            // count is bounded by both capacity and available whole ticks.
            let offset = k as i64 * interval;
            for &index in indices {
                let mut n = self.notes[index];
                n.start += offset;
                // k is bounded by the 4096-note pattern limit. Every
                // simultaneous voice keeps its own base velocity.
                let velocity = i32::from(n.velocity) + k as i32 * i32::from(increment);
                ensure!(
                    (1..=127).contains(&velocity),
                    "Repeat {k} would set velocity {velocity} · choose a smaller increment"
                );
                n.velocity = velocity as u8;
                ensure!(
                    !occupied.contains(&(n.start, n.key)),
                    "Repeat {k} meets an existing attack at tick {}",
                    n.start
                );
                copies.push(n);
            }
            occupied.extend(copies[first..].iter().map(|n| (n.start, n.key)));
        }
        Ok(copies)
    }

    /// Preview selected Snap in caller order with the same trim and unison
    /// checks as publication. Existing doubles can move together.
    pub fn quantize_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        strength: u8,
    ) -> Result<Vec<Note>> {
        ensure!(
            (1..=100).contains(&strength),
            "Quantize strength must be 1–100%"
        );
        ensure!(STEPS.contains(&self.step), "Unsupported quantize grid");
        let selected = self.selection_mask(indices)?;
        let mut origins = HashMap::with_capacity(self.notes.len());
        for (note, moving) in self.notes.iter().zip(selected) {
            if !moving {
                origins.insert((note.start, note.key), note.start);
            }
        }
        let mut result = Vec::with_capacity(indices.len());
        for &index in indices {
            let before = self.notes[index];
            let mut note = before;
            let delta = (note.start + self.step / 2) / self.step * self.step - note.start;
            let distance = (delta.abs() * i64::from(strength) + 50) / 100;
            note.start += delta.signum() * distance;
            ensure!(note.fits(self.bars * BAR), "Quantized note outside pattern");
            before.check_timing(&window, note)?;
            let origin = origins
                .entry((note.start, note.key))
                .or_insert(before.start);
            ensure!(
                *origin == before.start,
                "A note already starts here at this pitch"
            );
            result.push(note);
        }
        Ok(result)
    }

    /// Mirror selected notes in time within explicit half-open clip source
    /// bounds `[bounds.start, bounds.end)` using note ends:
    /// `start' = from + to - (start + duration)`.
    /// Strict symmetric checks guarantee every accepted edit is invertible by
    /// running retrograde a second time with the same bounds and selection.
    pub fn retrograde_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        bounds: std::ops::Range<i64>,
    ) -> Result<Vec<Note>> {
        let selected = self.selection_mask(indices)?;
        let pattern_end = self.bars * BAR;
        ensure!(
            bounds.start >= 0 && bounds.start < bounds.end && bounds.end <= pattern_end,
            "Bounds must be half-open source ticks within 0–{pattern_end}"
        );
        let playable_end = window.end.min(pattern_end);
        let mut originals = Vec::with_capacity(indices.len());
        let mut mirrored = Vec::with_capacity(indices.len());
        let mut starts: HashMap<(u8, i64), i64> = HashMap::with_capacity(indices.len());
        let mut ends: HashMap<(u8, i64), i64> = HashMap::with_capacity(indices.len());
        for &index in indices {
            let note = self.notes[index];
            ensure!(note.fits(pattern_end), "Invalid selected note");
            let release = note
                .start
                .checked_add(note.duration)
                .context("Note release overflow")?;
            ensure!(
                note.start >= window.start && release <= playable_end,
                "Reveal all selected notes before retrograding"
            );
            ensure!(
                note.start >= bounds.start && release <= bounds.end,
                "Selected note at tick {}–{} crosses or lies outside bounds {}–{}",
                note.start,
                release,
                bounds.start,
                bounds.end
            );
            if let Some(prev_end) = starts.insert((note.key, note.start), release) {
                ensure!(
                    prev_end == release,
                    "Selected same-pitch notes share an attack with different releases"
                );
            }
            if let Some(prev_start) = ends.insert((note.key, release), note.start) {
                ensure!(
                    prev_start == note.start,
                    "Selected same-pitch notes share a release with different attacks"
                );
            }
            let mirrored_start = bounds.start + (bounds.end - release);
            let next = Note {
                start: mirrored_start,
                ..note
            };
            let next_release = next.start + next.duration;
            ensure!(
                next.start >= window.start && next_release <= playable_end,
                "Retrograde would move a note outside the playable clip"
            );
            originals.push(note);
            mirrored.push(next);
        }
        self.check_stationary(selected.clone(), &originals)?;
        self.check_stationary(selected, &mirrored)?;
        Ok(mirrored)
    }

    /// Shorten each playable sustain independently. Match the caller's index
    /// order even for unsorted chords and doubles. Round down so every gate
    /// below 100% shortens a multi-tick note; retain one tick at minimum.
    pub fn staccato_plan(
        &self,
        indices: &[usize],
        window: std::ops::Range<i64>,
        percent: u8,
    ) -> Result<Vec<Note>> {
        ensure!((1..=99).contains(&percent), "Gate must be 1–99%");
        let end = window.end.min(self.bars * BAR);
        self.length_limit(indices, window)?;
        let mut notes = Vec::with_capacity(indices.len());
        for &index in indices {
            let mut note = self.notes[index];
            let playable = note.duration.min(end - note.start);
            note.duration = (playable * i64::from(percent) / 100).max(1);
            notes.push(note);
        }
        Ok(notes)
    }

    /// Reflect selected MIDI pitches about `pivot`: `2 * pivot - key`.
    /// Rejects out-of-range pitches and new same-onset unisons with unselected
    /// notes atomically; timing, velocity, order, and selected doubles stay intact.
    pub fn invert_plan(&self, indices: &[usize], pivot: u8) -> Result<Vec<Note>> {
        ensure!(pivot <= 127, "Pivot must be a MIDI pitch in 0–127");
        let selected = self.selection_mask(indices)?;
        let mut stationary = HashSet::new();
        for (note, is_selected) in self.notes.iter().zip(selected) {
            if !is_selected {
                stationary.insert((note.start, note.key));
            }
        }
        let mut notes = Vec::with_capacity(indices.len());
        for &index in indices {
            let before = self.notes[index];
            let reflected = 2 * i32::from(pivot) - i32::from(before.key);
            ensure!(
                (0..=127).contains(&reflected),
                "Inversion about MIDI {pivot} would move key {} to {reflected} (outside 0–127)",
                before.key
            );
            let after = Note {
                key: reflected as u8,
                ..before
            };
            ensure!(
                after.key == before.key || !stationary.contains(&(after.start, after.key)),
                "Inversion would collide with an unselected note at tick {} key {}",
                after.start,
                after.key
            );
            notes.push(after);
        }
        Ok(notes)
    }

    /// Largest common duration that preserves every selected onset. A
    /// selected attack hidden before the source slip cannot be resized.
    pub fn length_limit(&self, indices: &[usize], window: std::ops::Range<i64>) -> Result<i64> {
        self.selection_mask(indices)?;
        let end = window.end.min(self.bars * BAR);
        let mut limit = end;
        for &index in indices {
            let start = self.notes[index].start;
            ensure!(
                (window.start..end).contains(&start),
                "Reveal the hidden attack before changing its length"
            );
            limit = limit.min(end - start);
        }
        Ok(limit)
    }
}

fn unlocked(fields: &Value) -> Result<()> {
    ensure!(
        fields.is_object() && fields["locked"] != true && fields["org.rizzdaw.locked"] != true,
        "Track or clip is locked"
    );
    Ok(())
}

fn editable(track: &Track) -> Result<()> {
    freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
    unlocked(&serde_json::from_str(
        track.passthrough().as_json().unwrap_or("{}"),
    )?)
}

// The engine's draft owns the v1 inner schema. Keep the original envelope
// for writes: neither a named preset nor a sparse patch should be re-encoded
// from the resolved tone. CR-014 scores belong to the Forge compiler.
fn decode(fields: Value) -> Option<Grid> {
    let recipe = &fields[PATTERN];
    if fields.get(rizz_engine::forge_score::KEY).is_some()
        || recipe.as_object()?.len() != 3
        || recipe["version"].as_u64()? != 1
        || recipe["instrument"] != "synth"
    {
        return None;
    }
    let midi = rizz_engine::music::pattern::Pattern::decode(&recipe["midi"]).ok()?;
    Some(Grid {
        bars: i64::from(midi.bars),
        step: i64::from(midi.step),
        tone: midi.tone.name(),
        root: midi.root,
        scale: midi.scale,
        notes: midi
            .notes
            .into_iter()
            .map(|n| Note {
                start: i64::from(n.start),
                duration: i64::from(n.duration),
                key: n.key,
                velocity: n.velocity,
            })
            .collect(),
        fields,
    })
}

impl DocumentController {
    pub fn midi_placement(
        &self,
        clip: &Clip,
    ) -> Option<rizz_engine::forge_score::MidiPlacement<'_>> {
        let media = self.project().media().get(&clip.media())?;
        rizz_engine::forge_score::MidiPlacement::new(clip, &self.audio.map, media.native_rate())
    }

    pub fn note_span(&self, source: &Arc<Clip>, indices: &[usize]) -> Result<NoteSpan> {
        ensure!(
            self.project()
                .tracks()
                .iter()
                .any(|t| t.clip(source.id()).is_some_and(|c| Arc::ptr_eq(c, source))),
            "MIDI clip changed · select the notes again"
        );
        let grid = Self::midi_grid(source)?;
        grid.selection_mask(indices)?;
        let placement = self
            .midi_placement(source)
            .context("No playback clock for this clip")?;
        let mut span: Option<NoteSpan> = None;
        for &index in indices {
            let note = grid.notes[index];
            let Some(frames) = placement.scheduled_frames(note.start, note.duration) else {
                continue;
            };
            let (_, shortened) = placement
                .played(note.start, note.duration)
                .context("Missing note coverage")?;
            let first = placement
                .seek_tick(note.start, note.duration)
                .context("Missing onset")?;
            let end = placement
                .release_tick(note.start, note.duration)
                .context("Missing release")?;
            if let Some(s) = &mut span {
                s.frames.start = s.frames.start.min(frames.start);
                s.frames.end = s.frames.end.max(frames.end);
                s.ticks.start = s.ticks.start.min(first);
                s.ticks.end = s.ticks.end.max(end);
                s.playing += 1;
                s.shortened += usize::from(shortened);
            } else {
                span = Some(NoteSpan {
                    frames,
                    ticks: first..end,
                    playing: 1,
                    shortened: usize::from(shortened),
                });
            }
        }
        span.context("Selection is outside the played clip · adjust trim or slip")
    }

    /// Whole source ticks that survive sample-accurate placement. The grid
    /// separately bounds the pattern; this query does not parse the score.
    pub fn midi_window(&self, clip: &Clip) -> std::ops::Range<i64> {
        let Some(media) = self.project().media().get(&clip.media()) else {
            return 0..0;
        };
        rizz_engine::forge_score::midi_tick_window(
            clip,
            &self.audio.map,
            media.native_rate(),
            EXISTING_BARS * BAR,
        )
        .unwrap_or(0..0)
    }

    pub fn midi_grid(clip: &Clip) -> Result<Grid> {
        let raw = clip
            .passthrough()
            .as_json()
            .context("Select a synth MIDI clip or start a new pattern")?;
        ensure!(raw.len() <= MAX_BYTES, "Oversized pattern · read only");
        let fields: Value = serde_json::from_str(raw)?;
        ensure!(
            fields.get(PATTERN).is_some(),
            "Select a synth MIDI clip or start a new pattern"
        );
        decode(fields).context("Unsupported MIDI recipe · read only")
    }

    /// Display only: no Grid, defaults, guessed pitch, or partially decoded
    /// list. Additional recipe/row fields may affect playback, so this must
    /// never be an admission path for editing, exporting or scheduling.
    pub fn midi_overview(clip: &Clip) -> Option<(i64, Vec<Note>)> {
        let raw = clip
            .passthrough()
            .as_json()
            .filter(|s| s.len() <= MAX_BYTES)?;
        let data: Value = serde_json::from_str(raw).ok()?;
        let midi = &data[PATTERN]["midi"];
        let bars = midi["bars"].as_i64().filter(|b| *b > 0)?;
        let length = bars.checked_mul(BAR)?;
        let rows = midi["notes"].as_array().filter(|a| a.len() <= MAX_NOTES)?;
        let mut notes = Vec::with_capacity(rows.len());
        for row in rows {
            let note = Note {
                start: row["start"].as_i64()?,
                duration: row["duration"].as_i64()?,
                key: row["key"].as_u64()?.try_into().ok()?,
                velocity: row["velocity"].as_u64()?.try_into().ok()?,
            };
            if !note.fits(length) {
                return None;
            }
            notes.push(note);
        }
        Some((bars, notes))
    }

    /// Navigation and edits must agree on which recipes are writable.
    pub fn editable_midi_grid(track: &Track, clip: &Clip) -> Result<Grid> {
        editable(track)?;
        let grid = Self::midi_grid(clip)?;
        unlocked(&grid.fields)?;
        ensure!(
            grid.fields.get("org.rizzdaw.link").is_none(),
            "Unlink clip before editing notes"
        );
        Ok(grid)
    }

    // An over-budget synth silently falls back to its original WAV. Preflight
    // before submitting so an accepted edit always plays the new notes.
    fn preflight_midi(&self, next: &Document) -> Result<()> {
        let codec = project::Builtins;
        let processors = DspProcessorFactory::new();
        let forge = rizzdaw_cli::forge::ProjectForge::new(self.source(), &codec, &processors);
        let plan = compile(
            next,
            &MediaCacheProvider::new(self.audio.cache.clone()),
            &forge,
            &NoPlugins,
            EngineConfig::new(self.audio.map.sample_rate(), 4096),
        )
        .map_err(|r| anyhow::anyhow!("Compiling pattern: {:?}", r.errors))?;
        ensure!(
            !plan
                .report()
                .warnings
                .iter()
                .any(|w| w.kind == CompileIssueKind::SynthBudgetExceeded),
            "Synth voice limit reached · reduce overlapping notes"
        );
        Ok(())
    }

    fn publish_midi(&mut self, next: Arc<Document>, label: &str) -> Result<()> {
        self.preflight_midi(&next)?;
        self.commit_midi(next, label)
    }

    fn commit_midi(&mut self, next: Arc<Document>, label: &str) -> Result<()> {
        self.audio.rebuild(&next)?;
        self.history.push(label, next);
        Ok(())
    }

    pub(super) fn change_midi(
        &mut self,
        source: &Arc<Clip>,
        label: &str,
        edit: impl FnOnce(&mut Grid) -> Result<bool>,
    ) -> Result<()> {
        let doc = self.project();
        let mut tracks = doc.tracks().to_vec();
        let track = tracks
            .iter_mut()
            .find(|t| t.clip(source.id()).is_some())
            .context("Clip removed")?;
        let mut clips = track.clips().to_vec();
        let clip = clips
            .iter_mut()
            .find(|c| Arc::ptr_eq(c, source))
            .context("MIDI clip changed · select the note again")?;
        let mut grid = Self::editable_midi_grid(track, clip)?;
        if !edit(&mut grid)? {
            return self.audio.ensure_ready();
        }
        *clip = grid.write(clip)?;
        *track = Arc::new((**track).clone().with_clips(clips));
        self.publish_midi(Arc::new((**doc).clone().with_tracks(tracks)), label)
    }

    pub fn add_note(
        &mut self,
        source: &Arc<Clip>,
        start: i64,
        key: u8,
        velocity: u8,
    ) -> Result<()> {
        let window = self.midi_window(source);
        self.change_midi(source, "Add note", |grid| {
            let length = (grid.bars * BAR).min(window.end);
            ensure!(
                (window.start..length).contains(&start),
                "Nothing written · note starts outside the clip"
            );
            ensure!(
                grid.notes.len() < MAX_NOTES && key <= 127 && (1..=127).contains(&velocity),
                "Invalid note or pattern full"
            );
            grid.notes.push(Note {
                start,
                duration: grid.step.min(length - start),
                key,
                velocity,
            });
            Ok(true)
        })
    }

    /// Step entry: one note of an explicit duration at an explicit position.
    /// Unlike [`Self::add_note`], which sizes to the grid step for pointer
    /// input, the whole shape is caller-chosen — and the write refuses
    /// entirely when any part of the note would fall outside the clip, so a
    /// stopped insert can never partially write or silently skip.
    pub fn insert_note(
        &mut self,
        source: &Arc<Clip>,
        start: i64,
        key: u8,
        duration: i64,
        velocity: u8,
    ) -> Result<()> {
        self.insert_notes(source, start, &[key], duration, velocity)
    }

    pub fn insert_notes(
        &mut self,
        source: &Arc<Clip>,
        start: i64,
        keys: &[u8],
        duration: i64,
        velocity: u8,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        let label = if keys.len() == 1 {
            "Insert note"
        } else {
            "Insert chord"
        };
        self.change_midi(source, label, |grid| {
            ensure!(
                grid.stamp_fits(&window, start, duration, keys) && (1..=127).contains(&velocity),
                "Note does not fit inside the clip"
            );
            grid.notes.extend(keys.iter().map(|&key| Note {
                start,
                duration,
                key,
                velocity,
            }));
            Ok(true)
        })
    }

    /// Place every chord in one undoable edit. All slots are validated against
    /// the playable window, pattern length, pitch range and pattern capacity
    /// before the snapshot is written, so an end-of-clip clash refuses the
    /// whole progression instead of leaving earlier chords behind.
    pub fn insert_progression(
        &mut self,
        source: &Arc<Clip>,
        start: i64,
        stride: i64,
        chords: &[Vec<u8>],
        duration: i64,
        velocity: u8,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Insert chord progression", |grid| {
            ensure!(
                grid.progression_fits(&window, start, stride, duration, chords)
                    && (1..=127).contains(&velocity),
                "Progression does not fit inside the clip · nothing written"
            );
            for (i, keys) in chords.iter().enumerate() {
                let tick = start + i as i64 * stride;
                grid.notes.extend(keys.iter().map(|&key| Note {
                    start: tick,
                    duration,
                    key,
                    velocity,
                }));
            }
            Ok(true)
        })
    }

    pub fn remove_note(&mut self, source: &Arc<Clip>, index: usize) -> Result<()> {
        self.change_midi(source, "Remove note", |grid| {
            ensure!(index < grid.notes.len(), "Note not found");
            grid.notes.remove(index);
            Ok(true)
        })
    }

    /// Check current editor admission without mutating the project. Pending
    /// gestures and plugin changes need not change the snapshot revision.
    pub fn ensure_midi_batch_ready(&self) -> Result<()> {
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.history.in_gesture() && !self.plugin_changes_pending(),
            "Finish pending edits first"
        );
        Ok(())
    }

    /// Append in clipboard order with the earliest attack at clip tick `at`.
    /// The returned indices address the new clip snapshot.
    pub fn paste_notes(
        &mut self,
        source: &Arc<Clip>,
        notes: &[Note],
        at: i64,
    ) -> Result<std::ops::Range<usize>> {
        self.ensure_midi_batch_ready()?;
        let mut inserted = 0..0;
        let window = self.midi_window(source);
        self.change_midi(source, "Paste notes", |grid| {
            let span = clipboard_span(notes)?;
            let first = grid.notes.len();
            ensure!(
                notes.len() <= MAX_NOTES - first,
                "Only {} of {MAX_NOTES} note slots free · paste fewer notes or choose another pattern",
                MAX_NOTES - first
            );
            let length = grid.bars * BAR;
            let duration = span.end - span.start;
            ensure!(
                (0..length).contains(&at) && duration <= length - at,
                "Paste outside pattern · need {duration} ticks · start earlier or paste across adjacent clips"
            );
            ensure!(
                at >= window.start && at + duration <= window.end,
                "Nothing pasted · phrase extends outside the trimmed clip · choose a point with {duration} playable ticks"
            );
            // Only pre-existing attacks block a paste. Keep doubles in the phrase.
            let existing: HashSet<_> = grid.notes.iter().map(|n| (n.start, n.key)).collect();
            for mut note in notes.iter().copied() {
                note.start = at + (note.start - span.start);
                ensure!(
                    !existing.contains(&(note.start, note.key)),
                    "A note already starts here at this pitch"
                );
                grid.notes.push(note);
            }
            inserted = first..grid.notes.len();
            Ok(true)
        })?;
        Ok(inserted)
    }

    pub fn ratchet_note(&mut self, source: &Arc<Clip>, index: usize, count: usize) -> Result<()> {
        self.gated_ratchet_note(source, index, count, (1, 1))
    }

    pub fn gated_ratchet_note(
        &mut self,
        source: &Arc<Clip>,
        index: usize,
        count: usize,
        gate: (u32, u32),
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Ratchet note", |grid| {
            let strikes = grid.gated_ratchet_plan(index, window, count, gate)?;
            // Preserve the primary and all stationary indices.
            grid.notes[index] = strikes[0];
            grid.notes.extend(strikes.into_iter().skip(1));
            Ok(true)
        })
    }

    /// One additional pass inside the selected pattern. An integer source
    /// translation preserves musical phase even when successive passes round
    /// to different sample lengths. Never round a fractional slip to fit.
    pub fn loop_copy_plan(
        &self,
        source: &Arc<Clip>,
        indices: &[usize],
        interval: i64,
    ) -> Result<Vec<Note>> {
        self.ensure_midi_batch_ready()?;
        let doc = self.project();
        let (a, b) = doc.loop_range().context("Set a rehearsal loop first")?;
        ensure!(
            b > a && interval.checked_abs() == Some(b.get() - a.get()),
            "Rehearsal pass changed · preview again"
        );
        let track = doc
            .tracks()
            .iter()
            .find(|t| t.clip(source.id()).is_some_and(|c| Arc::ptr_eq(c, source)))
            .context("MIDI clip changed · preview again")?;
        let grid = Self::editable_midi_grid(track, source)?;
        let placement = self
            .midi_placement(source)
            .context("Missing playback clock")?;
        let offset = placement
            .aligned_offset()
            .context("Loop copy needs a tick-aligned source offset")?;
        grid.selection_mask(indices)?;
        ensure!(
            indices.len() <= MAX_NOTES.saturating_sub(grid.notes.len()),
            "Not enough room in this pattern"
        );
        let window = self.midi_window(source);
        let end = window.end.min(grid.bars * BAR);
        let mut copies = Vec::with_capacity(indices.len());
        let origin = source.start().get() - offset;
        for &i in indices {
            let mut note = grid.notes[i];
            ensure!(
                note.start >= window.start && note.fits(end),
                "Reveal all selected notes before copying"
            );
            let attack = origin
                .checked_add(note.start)
                .context("Loop copy overflow")?;
            let release = attack
                .checked_add(note.duration)
                .context("Loop copy overflow")?;
            ensure!(
                a.get() <= attack && release <= b.get(),
                "Select whole notes inside the rehearsal loop"
            );
            note.start = note
                .start
                .checked_add(interval)
                .context("Loop copy overflow")?;
            ensure!(
                note.start >= window.start && note.fits(end),
                "Copied notes would cross a clip edge"
            );
            copies.push(note);
        }
        // Originals remain stationary. Reject a hold crossing either edge
        // of a copy, but preserve doubles within the selected phrase.
        grid.check_stationary(vec![false; grid.notes.len()], &copies)?;
        Ok(copies)
    }

    pub fn copy_loop_pass(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        interval: i64,
    ) -> Result<()> {
        let copies = self.loop_copy_plan(source, indices, interval)?;
        let label = if interval < 0 {
            "Copy notes one loop earlier"
        } else {
            "Copy notes one loop later"
        };
        self.change_midi(source, label, |grid| {
            grid.notes.extend(copies);
            Ok(true)
        })
    }

    pub fn repeat_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        count: usize,
        interval: i64,
    ) -> Result<usize> {
        self.repeat_notes_with_velocity(source, indices, count, interval, 0)
    }

    pub fn repeat_notes_with_velocity(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        count: usize,
        interval: i64,
        increment: i16,
    ) -> Result<usize> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        let mut added = 0;
        self.change_midi(source, "Repeat selected notes", |grid| {
            let copies = grid.dynamic_repeat_plan(indices, window, count, interval, increment)?;
            added = copies.len();
            grid.notes.extend(copies);
            Ok(true)
        })?;
        Ok(added)
    }

    /// Remove distinct indices from the original snapshot in one undo step.
    pub fn remove_notes(&mut self, source: &Arc<Clip>, indices: &[usize]) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        self.change_midi(source, "Remove notes", |grid| {
            let remove = grid.selection_mask(indices)?;
            let mut index = 0;
            grid.notes.retain(|_| {
                let keep = !remove[index];
                index += 1;
                keep
            });
            Ok(true)
        })
    }

    /// Recheck the complete preview against the still-current placement.
    pub fn strum_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        interval: i64,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Strum chord", |grid| {
            let notes = grid.strum_plan(indices, window, interval)?;
            for (&index, note) in indices.iter().zip(notes) {
                grid.notes[index] = note;
            }
            Ok(true)
        })
    }

    pub fn move_phrase_to(&mut self, source: &Arc<Clip>, indices: &[usize], at: i64) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Move phrase", |grid| {
            let moved = grid.phrase_move_plan(indices, window, at)?;
            for (&index, note) in indices.iter().zip(moved) {
                grid.notes[index] = note;
            }
            Ok(true)
        })
    }

    /// Transform distinct snapshot indices in one undo step, preserving note order.
    /// Velocity clamps to 1–127; invalid timing or pitch rejects the whole edit.
    pub fn transform_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        delta: MidiTransform,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Transform notes", |grid| {
            let selected = grid.selection_mask(indices)?;
            // Only stationary attacks block a move. Doubles within the selection
            // move together, and length/velocity edits may leave doubles in place.
            let mut blocked = HashSet::new();
            if delta.ticks != 0 || delta.semitones != 0 {
                for (note, moving) in grid.notes.iter().zip(selected) {
                    if !moving {
                        blocked.insert((note.start, note.key));
                    }
                }
            }
            let length = grid.bars * BAR;
            let mut changed = false;
            for &index in indices {
                let note = &mut grid.notes[index];
                let before = *note;
                note.start = note
                    .start
                    .checked_add(delta.ticks)
                    .context("Move outside pattern")?;
                note.duration = note
                    .duration
                    .checked_add(delta.length)
                    .context("Invalid note length")?;
                let key = i32::from(note.key) + i32::from(delta.semitones);
                ensure!(
                    (0..=127).contains(&key),
                    "Transpose would exceed MIDI pitch range"
                );
                note.key = key as u8;
                note.velocity =
                    (i32::from(note.velocity) + i32::from(delta.velocity)).clamp(1, 127) as u8;
                ensure!(note.fits(length), "Note outside pattern or invalid length");
                before.check_timing(&window, *note)?;
                ensure!(
                    !blocked.contains(&(note.start, note.key)),
                    "A note already starts here at this pitch"
                );
                changed |= *note != before;
            }
            Ok(changed)
        })
    }

    pub fn set_note_velocity(
        &mut self,
        source: &Arc<Clip>,
        index: usize,
        velocity: u8,
    ) -> Result<()> {
        self.set_note_velocities(source, &[(index, velocity)])
    }

    /// One undo step and plan swap for an entire stroke. Reject duplicate
    /// targets so the result does not depend on pointer sampling order.
    pub fn set_note_velocities(
        &mut self,
        source: &Arc<Clip>,
        changes: &[(usize, u8)],
    ) -> Result<()> {
        self.change_midi(source, "Note velocity", |grid| {
            ensure!(
                changes.len() <= grid.notes.len(),
                "Too many velocity changes"
            );
            let mut seen = vec![false; grid.notes.len()];
            let mut changed = false;
            for &(index, velocity) in changes {
                ensure!((1..=127).contains(&velocity), "Velocity must be 1–127");
                let note = grid.notes.get_mut(index).context("Note not found")?;
                ensure!(!seen[index], "Repeated note in velocity stroke");
                seen[index] = true;
                changed |= note.velocity != velocity;
                note.velocity = velocity;
            }
            Ok(changed)
        })
    }

    pub fn move_note(
        &mut self,
        source: &Arc<Clip>,
        index: usize,
        start: i64,
        key: u8,
    ) -> Result<()> {
        let window = self.midi_window(source);
        self.change_midi(source, "Move note", |grid| {
            let note = grid.notes.get_mut(index).context("Note not found")?;
            ensure!(
                key <= 127 && (0..=grid.bars * BAR - note.duration).contains(&start),
                "Move outside pattern or MIDI range"
            );
            let before = *note;
            note.start = start;
            note.key = key;
            before.check_timing(&window, *note)?;
            Ok(before != *note)
        })
    }

    pub fn resize_note(&mut self, source: &Arc<Clip>, index: usize, duration: i64) -> Result<()> {
        let window = self.midi_window(source);
        self.change_midi(source, "Resize note", |grid| {
            let note = grid.notes.get_mut(index).context("Note not found")?;
            ensure!(
                (1..=grid.bars * BAR - note.start).contains(&duration),
                "Invalid note length"
            );
            let before = *note;
            note.duration = duration;
            before.check_timing(&window, *note)?;
            Ok(before != *note)
        })
    }

    /// Set, rather than offset, the duration of every selected note. Validate
    /// the tightest release bound before mutating even the private draft.
    pub fn set_note_lengths(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        duration: i64,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Set note length", |grid| {
            let max = grid.length_limit(indices, window)?;
            ensure!(
                (1..=max).contains(&duration),
                "Length must be 1–{max} ticks"
            );
            let mut changed = false;
            for &index in indices {
                changed |= grid.notes[index].duration != duration;
                grid.notes[index].duration = duration;
            }
            Ok(changed)
        })
    }

    pub fn transpose_midi(&mut self, source: &Arc<Clip>, semitones: i8) -> Result<()> {
        self.change_midi(source, "Transpose pattern", |grid| {
            for note in &mut grid.notes {
                note.key = note
                    .key
                    .checked_add_signed(semitones)
                    .filter(|&k| k <= 127)
                    .context("Transpose would exceed MIDI pitch range")?;
            }
            Ok(semitones != 0 && !grid.notes.is_empty())
        })
    }

    /// Visual guide only. Keep the complete pattern, including hidden notes.
    pub fn set_midi_key(&mut self, source: &Arc<Clip>, root: u8, scale: Scale) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        ensure!(root < 12, "Key center must be a pitch class");
        self.change_midi(source, "Set MIDI key", |grid| {
            let changed = (grid.root, grid.scale) != (root, scale);
            grid.root = root;
            grid.scale = scale;
            Ok(changed)
        })
    }

    /// Changing the drawing grid never quantizes existing notes implicitly.
    pub fn set_midi_step(&mut self, source: &Arc<Clip>, step: i64) -> Result<()> {
        self.change_midi(source, "MIDI grid", |grid| {
            ensure!(STEPS.contains(&step), "Unsupported MIDI step");
            let changed = grid.step != step;
            grid.step = step;
            Ok(changed)
        })
    }

    /// Split only sustains crossing the cursor. Appending the new attacks
    /// keeps every previous index stable, including unselected doubles.
    pub fn split_notes_at(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        tick: i64,
    ) -> Result<std::ops::Range<usize>> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        let mut added = 0..0;
        self.change_midi(source, "Split selected notes", |grid| {
            let selected = grid.selection_mask(indices)?;
            ensure!(
                window.contains(&tick),
                "Step cursor is outside the played clip"
            );
            let mut occupied = [false; 128];
            for n in grid.notes.iter().filter(|n| n.start == tick) {
                occupied[usize::from(n.key)] = true;
            }
            let mut cuts = Vec::new();
            for (i, n) in grid.notes.iter().enumerate() {
                let end = n.start + n.duration;
                if !selected[i] || n.start >= tick || end <= tick {
                    continue;
                }
                ensure!(
                    n.start >= window.start && end <= window.end,
                    "Split would change a trimmed sustain"
                );
                let taken = &mut occupied[usize::from(n.key)];
                ensure!(!*taken, "A note of this pitch already starts at the split");
                *taken = true;
                cuts.push((
                    i,
                    Note {
                        start: tick,
                        duration: end - tick,
                        ..*n
                    },
                ));
            }
            ensure!(
                !cuts.is_empty(),
                "Move the step cursor inside a selected note"
            );
            let first = grid.notes.len();
            ensure!(
                cuts.len() <= MAX_NOTES - first,
                "Too many notes for pattern"
            );
            added = first..first + cuts.len();
            for (index, tail) in cuts {
                let head = &mut grid.notes[index];
                head.duration = tick - head.start;
                grid.notes.push(tail);
            }
            Ok(true)
        })?;
        Ok(added)
    }

    pub fn retrograde_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        bounds: std::ops::Range<i64>,
    ) -> Result<usize> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        let mut changed = 0;
        self.change_midi(source, "Retrograde notes", |grid| {
            let notes = grid.retrograde_plan(indices, window, bounds)?;
            for (&index, note) in indices.iter().zip(notes) {
                if grid.notes[index] != note {
                    grid.notes[index] = note;
                    changed += 1;
                }
            }
            Ok(changed > 0)
        })?;
        Ok(changed)
    }

    pub fn staccato_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        percent: u8,
    ) -> Result<usize> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        let mut changed = 0;
        self.change_midi(source, "Staccato notes", |grid| {
            let notes = grid.staccato_plan(indices, window, percent)?;
            for (&index, note) in indices.iter().zip(notes) {
                if grid.notes[index].duration != note.duration {
                    grid.notes[index].duration = note.duration;
                    changed += 1;
                }
            }
            Ok(changed > 0)
        })?;
        Ok(changed)
    }

    pub fn invert_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        pivot: u8,
    ) -> Result<usize> {
        self.ensure_midi_batch_ready()?;
        let mut changed = 0;
        self.change_midi(source, "Invert notes", |grid| {
            let notes = grid.invert_plan(indices, pivot)?;
            for (&index, note) in indices.iter().zip(notes) {
                if grid.notes[index].key != note.key {
                    grid.notes[index].key = note.key;
                    changed += 1;
                }
            }
            Ok(changed > 0)
        })?;
        Ok(changed)
    }

    /// Join each selected release to the next distinct attack of that pitch
    /// in this placement. Stationary notes count as destinations. A final
    /// release has no destination, so keep its original articulation.
    pub fn legato_notes(&mut self, source: &Arc<Clip>, indices: &[usize]) -> Result<usize> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        // A successor in the final partial tick is audible and a legal
        // release boundary, even though no whole note fits at its onset.
        let edge = self
            .midi_placement(source)
            .and_then(|p| p.scheduled_frames(window.end, 1));
        let mut changed = 0;
        self.change_midi(source, "Legato by pitch", |grid| {
            // Validate all selected onsets first, including terminal notes.
            grid.length_limit(indices, window.clone())?;
            let mut attacks: Vec<_> = grid
                .notes
                .iter()
                .filter(|n| window.contains(&n.start) || (n.start == window.end && edge.is_some()))
                .map(|n| (n.key, n.start))
                .collect();
            attacks.sort_unstable();
            for &index in indices {
                let note = &mut grid.notes[index];
                let next = attacks.partition_point(|&point| point <= (note.key, note.start));
                if let Some(&(key, off)) = attacks.get(next)
                    && key == note.key
                    && off != note.start + note.duration
                {
                    note.duration = off - note.start;
                    changed += 1;
                }
            }
            Ok(changed > 0)
        })?;
        Ok(changed)
    }

    /// Move selected attacks 1–100% toward the nearest grid tick (ties later).
    /// Preserve durations and reject the batch if distinct same-key attacks merge.
    pub fn quantize_notes(
        &mut self,
        source: &Arc<Clip>,
        indices: &[usize],
        strength: u8,
    ) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Quantize notes", |grid| {
            let notes = grid.quantize_plan(indices, window, strength)?;
            let mut changed = false;
            for (&index, note) in indices.iter().zip(notes) {
                changed |= grid.notes[index] != note;
                grid.notes[index] = note;
            }
            Ok(changed)
        })
    }

    /// Move each chord as one attack. At the score end, use the last grid
    /// line that fits the longest sustain. A trim crossing any member keeps
    /// that onset stationary; new moves still have to fit the placement.
    pub fn quantize_midi(&mut self, source: &Arc<Clip>) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        let window = self.midi_window(source);
        self.change_midi(source, "Quantize pattern", |grid| {
            let length = grid.bars * BAR;
            let step = grid.step;
            let mut holds = HashMap::with_capacity(grid.notes.len());
            for note in &grid.notes {
                let longest = holds.entry(note.start).or_insert(note.duration);
                *longest = (*longest).max(note.duration);
            }
            let mut changed = false;
            let mut origins = HashMap::with_capacity(grid.notes.len());
            for note in &mut grid.notes {
                let before = *note;
                let hold = holds[&before.start];
                if note.start >= window.start && note.start + hold <= window.end {
                    let last = (length - hold) / step * step;
                    note.start = ((note.start + step / 2) / step * step).min(last);
                    before.check_timing(&window, *note)?;
                    changed |= before != *note;
                }
                // A stationary edge-crossing note can occupy a destination,
                // regardless of whether it appears before or after the mover.
                let origin = origins
                    .entry((note.start, note.key))
                    .or_insert(before.start);
                ensure!(
                    *origin == before.start,
                    "A note already starts here at this pitch"
                );
            }
            Ok(changed)
        })
    }

    /// Append one bar. Even empty synth clips need real, resolvable media.
    /// Use a new silent PCM file so fallback never plays unrelated audio.
    pub fn append_midi(&mut self, id: TrackId) -> Result<ClipId> {
        self.append_midi_bars(id, 1)
    }

    /// New MIDI clips have explicit musical length, independent of how long
    /// the last note rings. Changing the default must never trim an older take.
    pub fn append_midi_bars(&mut self, id: TrackId, bars: i64) -> Result<ClipId> {
        ensure!((1..=MAX_BARS).contains(&bars), "Choose 1–16 bars");
        self.append_phrase(id, None, bars)
    }

    pub fn import_midi(&mut self, id: TrackId, path: &std::path::Path) -> Result<ClipId> {
        self.append_phrase(id, Some(path), 1)
    }

    fn append_phrase(
        &mut self,
        id: TrackId,
        path: Option<&std::path::Path>,
        empty_bars: i64,
    ) -> Result<ClipId> {
        self.ensure_midi_batch_ready()?;
        ensure!(!self.track_locked(id)?, "Unlock the track first");
        self.stage_phrase(
            self.project().clone(),
            id,
            path,
            empty_bars,
            false,
            |doc, _| Ok(doc),
        )
    }

    /// Build the new track, starter clip and native instrument in a single
    /// snapshot. A rejected patch must not leave a new track or media behind.
    pub(super) fn create_instrument_phrase(
        &mut self,
        name: &str,
        bind: impl FnOnce(Document, TrackId) -> Result<Document>,
    ) -> Result<TrackId> {
        self.ensure_midi_batch_ready()?;
        ensure!(
            !self.forge_edit_active(),
            "Wait for the Forge print to finish"
        );
        let id = TrackId::new();
        let staged = super::apply(
            self.project(),
            &super::EditCommand::AddTrack {
                id,
                name: name.to_owned(),
                color: rizz_core::Rgb::new(84, 196, 180),
                index: None,
            },
        )?;
        self.stage_phrase(staged, id, None, 4, true, bind)?;
        Ok(id)
    }

    /// A captured take is one edit. An untouched starter can receive notes
    /// in place; any other intersection leaves the take pending for retry.
    pub fn record_midi(&mut self, id: TrackId, start: i64, notes: Vec<Note>) -> Result<ClipId> {
        self.record_midi_span(id, start, notes, 0)
    }

    /// A selected source can end with intentional silence. Reserve the full
    /// extent in the same edit, including collision checks and starter reuse.
    pub(super) fn record_midi_span(
        &mut self,
        id: TrackId,
        start: i64,
        notes: Vec<Note>,
        minimum_ticks: i64,
    ) -> Result<ClipId> {
        self.ensure_midi_batch_ready()?;
        ensure!(!self.track_locked(id)?, "Unlock the track first");
        ensure!(
            start >= 0 && !notes.is_empty() && notes.len() <= MAX_NOTES,
            "Invalid MIDI take"
        );
        ensure!(
            (0..=MAX_BARS * BAR).contains(&minimum_ticks)
                && notes.iter().all(|n| n.fits(MAX_BARS * BAR)),
            "Take must fit in 16 editable bars"
        );
        let last = notes.iter().map(|n| n.start + n.duration).max().unwrap();
        let bars = (last.max(minimum_ticks) + BAR - 1) / BAR;
        let end = start.checked_add(bars * BAR).context("Track too long")?;
        let track = self.project().track(id).context("Select a track")?;
        editable(track)?;
        #[cfg(feature = "manifold-experimental")]
        super::manifold::ensure_phrase_target(track)?;
        let mut overlaps = track
            .clips()
            .iter()
            .filter(|c| c.end().get() > start && c.start().get() < end);
        if let Some(clip) = overlaps.next() {
            ensure!(
                overlaps.next().is_none()
                    && super::forge::live_midi(track)
                    && clip.start().get() == start
                    && clip.source_offset().get() == 0
                    && clip.end().get() >= end,
                "A clip already occupies the take range"
            );
            let clip = clip.clone();
            self.change_midi(&clip, "Record MIDI", |grid| {
                ensure!(
                    grid.notes.is_empty() && grid.bars >= bars,
                    "A clip already occupies the take range"
                );
                grid.notes = notes;
                Ok(true)
            })?;
            return Ok(clip.id());
        }
        self.place_phrase(
            self.project().clone(),
            id,
            Phrase {
                bars,
                notes,
                start,
                label: "Record MIDI",
            },
            |doc, _| Ok(doc),
        )
    }

    fn stage_phrase(
        &mut self,
        staged: Arc<Document>,
        id: TrackId,
        path: Option<&std::path::Path>,
        empty_bars: i64,
        new_instrument: bool,
        bind: impl FnOnce(Document, TrackId) -> Result<Document>,
    ) -> Result<ClipId> {
        self.audio.ensure_ready()?;
        let track = staged.track(id).context("Select a track")?;
        editable(track)?;
        #[cfg(feature = "manifold-experimental")]
        super::manifold::ensure_phrase_target(track)?;
        ensure!(
            track.native_instrument().is_none() || super::forge::live_midi(track),
            "Choose a MIDI track instead of a Forge print"
        );
        let (bars, notes, label) = if let Some(path) = path {
            let (bars, notes) = smf::load(path)?;
            (bars, notes, "Import MIDI")
        } else {
            (empty_bars, vec![], "Create MIDI clip")
        };
        let end = track
            .clips()
            .iter()
            .map(|c| c.end().get())
            .max()
            .unwrap_or(0);
        let start = end.checked_add(BAR - 1).context("Track too long")? / BAR * BAR;
        let label = if new_instrument {
            "Add Forge instrument"
        } else {
            label
        };
        self.place_phrase(
            staged,
            id,
            Phrase {
                bars,
                notes,
                start,
                label,
            },
            bind,
        )
    }

    fn place_phrase(
        &mut self,
        staged: Arc<Document>,
        id: TrackId,
        phrase: Phrase,
        bind: impl FnOnce(Document, TrackId) -> Result<Document>,
    ) -> Result<ClipId> {
        let Phrase {
            bars,
            notes,
            start,
            label,
        } = phrase;
        let length = bars * BAR;
        self.audio.ensure_ready()?;
        let track = staged.track(id).context("Select a track")?;
        ensure!(
            !super::forge::has_forge(track)
                || (track.native_instrument().is_some() && super::forge::live_midi(track)),
            "Choose an editable MIDI instrument instead of a Forge print"
        );
        ensure!(
            start.checked_add(length).is_some_and(|n| self
                .audio
                .map
                .ticks_to_samples(Ticks(n))
                .get()
                < i64::MAX / 2),
            "Track too long"
        );
        let rate = self.audio.map.sample_rate();
        // A fixed compatibility fallback, not the duration of the generated
        // source. Tempo changes must leave these bytes and their identity alone.
        let frames = u32::try_from(self.audio.map.ticks_to_samples(Ticks(length)).get())?;
        let cost = u64::from(frames) * 4;
        ensure!(
            cost <= 64 << 20 && cost * 2 + 44 <= self.import_remaining,
            "Insufficient resident audio budget"
        );
        let mid = MediaId::new();
        let dest = super::generated::Destination::new(
            self.source(),
            staged.meta().id,
            &format!("Pattern-{mid}.wav"),
        )?;
        let name = dest.relative();
        let path = dest.absolute()?.to_owned();
        let (pending, mut file) = dest.stage(mid, self.audio.cache.clone())?;
        {
            let bytes = frames * 2;
            file.write_all(b"RIFF")?;
            file.write_all(&(36 + bytes).to_le_bytes())?;
            file.write_all(b"WAVEfmt \x10\0\0\0\x01\0\x01\0")?;
            file.write_all(&rate.to_le_bytes())?;
            file.write_all(&(rate * 2).to_le_bytes())?;
            file.write_all(b"\x02\0\x10\0data")?;
            file.write_all(&bytes.to_le_bytes())?;
            file.set_len(44 + u64::from(bytes))?;
            file.sync_all()?;
            drop(file);
            let options = ImportOptions {
                media_id: Some(mid),
                ..Default::default()
            };
            let media = rizz_media::import_blocking(pending.path(), &options)?
                .media_ref()?
                .with_path_absolute(path)
                .with_path_relative(Some(name));
            let cid = ClipId::new();
            let mut data = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
                "version":1,"bars":bars,"root":0,"scale":"Chromatic","step":240,"tone":Tone::SILK,"notes":notes
            }}});
            data.sort_all_objects();
            let clip = Clip::new(cid, mid, Ticks(start), Ticks(length))?
                .with_name("MIDI pattern")
                .with_passthrough(Passthrough::from_json(data.to_string()));
            let mut tracks = staged.tracks().to_vec();
            let track = tracks
                .iter_mut()
                .find(|t| t.id() == id)
                .context("Track removed")?;
            *track = Arc::new((**track).clone().with_clip(Arc::new(clip)));
            let next = Arc::new(bind(
                (*staged)
                    .clone()
                    .with_tracks(tracks)
                    .with_media(Arc::new(media.clone())),
                id,
            )?);
            let limit = pending.admission(&next, rate, self.source())?;
            VerifiedSnapshot::capture(pending.path(), &media, limit)?.import(ImportOptions {
                engine_rate: Some(rate),
                cache: Some(self.audio.cache.clone()),
                ..options
            })?;
            // Compile against the verified provisional cache entry while the
            // WAV is still private. A public hard link is never ours to undo.
            self.preflight_midi(&next)?;
            pending.publish(&media, || self.commit_midi(next, label))?;
            self.import_remaining -= cost;
            Ok(cid)
        }
    }
}

struct Phrase {
    bars: i64,
    start: i64,
    notes: Vec<Note>,
    label: &'static str,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    pub(super) struct Folder(pub(super) PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn tempo_changes_preserve_backings_and_export_both_late_attacks() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("tempo-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Tempo.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        for bars in [1, 2] {
            let id = ctl.append_midi_bars(track, bars)?;
            let clip = ctl
                .project()
                .track(track)
                .unwrap()
                .clip(id)
                .unwrap()
                .clone();
            ctl.add_note(&clip, bars * BAR - 48, 67, 110)?;
        }
        let original = ctl.project().clone();
        let old_save = ctl.save_copy()?;
        let backing = |doc: &Document| -> Result<Vec<_>> {
            doc.tracks()[0]
                .clips()
                .iter()
                .map(|clip| {
                    let media = &doc.media()[&clip.media()];
                    Ok((media.length_frames(), fs::read(media.path_absolute())?))
                })
                .collect()
        };
        let before = backing(&original)?;
        assert_eq!((before[0].0, before[1].0), (96_000, 192_000));
        for bpm in [118., 180., 60., 120., 118.] {
            ctl.set_tempo(bpm)?;
            assert_eq!(ctl.project().tempo().get(), bpm);
            assert_eq!(ctl.project().tracks(), original.tracks());
            assert_eq!(ctl.project().media(), original.media());
            if bpm == 180. {
                let fast = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
                assert_eq!(fast.frames(), 192_000);
                for on in [63_200, 191_200] {
                    assert!(
                        fast.channel(0)[on..on + 800]
                            .iter()
                            .any(|x| x.abs() > 0.001)
                    );
                }
            }
        }
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().tempo().get(), 120.);
        assert!(ctl.redo()?);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.project().tempo().get(), 118.);
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert_eq!(reopened.project().tracks(), original.tracks());
        assert_eq!(backing(reopened.project())?, before);
        let previous = project::load(&old_save)?;
        assert_eq!(previous.document.tempo().get(), 120.);
        assert_eq!(backing(&previous.document)?, before);

        // 118 BPM, 48 kHz: both attacks start *past* the old PCM ends
        // (96,000 and 97,627 + 192,000). Check the actual reopened mix.
        let mix = rizz_media::decode_file(&reopened.export_wav()?)?.buffer;
        assert_eq!(mix.frames(), 292_881);
        let left = mix.channel(0);
        for (on, end) in [(96_407, 97_627), (291_661, 292_881)] {
            assert!(left[on - 400..on].iter().all(|x| *x == 0.));
            assert!(left[on..end].iter().any(|x| x.abs() > 0.001));
        }
        Ok(())
    }

    #[test]
    fn live_forge_rejects_inaudible_clip_gain_and_fades() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("live-level-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Direct.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Floor Pillow")?;
        let before = ctl.project().clone();
        let clip = &before.track(id).unwrap().clips()[0];
        assert!(ctl.set_clip_gain(clip.id(), f32::NEG_INFINITY).is_err());
        assert!(ctl.set_fade(clip.id(), 480, 0, clip.fade_shape()).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        ctl.add_note(clip, 120, 57, 110)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(reopened.warnings().is_empty());
        Ok(())
    }

    #[test]
    fn disabled_live_forge_refuses_audio_before_history() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("disabled-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Disabled.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let source = ctl.project().tracks()[0].id();
        let track = ctl.add_forge_track("Floor Pillow")?;
        let clip = ctl.project().track(track).unwrap().clips()[0].clone();
        ctl.add_note(&clip, 120, 57, 110)?;
        let wave = ctl.export_wav()?;
        let id = ctl.import_audio(&wave, source, 0)?;
        let audio = ctl.copy_clip(id)?;
        // Reproduce a disabled live slot saved before the PRINT guard.
        let mut slot = ctl
            .project()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap()
            .clone();
        slot.enabled = false;
        ctl.edit(rizz_core::edit::EditCommand::SetNativeInstrument {
            track,
            slot: Some(slot),
        })?;
        let before = ctl.project().clone();
        assert!(ctl.paste_clip(&audio, track, 18_000).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        reopened.set_forge_enabled(track, true)?;
        assert!(
            reopened
                .project()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        assert!(reopened.undo()?);
        assert!(
            !reopened
                .project()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        assert!(reopened.redo()?);
        assert!(ctl.undo()?);
        assert!(
            ctl.project()
                .track(track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        Ok(())
    }

    #[test]
    fn live_forge_assignment_cannot_unmute_a_clip() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("assign-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Assign.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let clip = ctl.project().track(track).unwrap().clips()[0].clone();
        ctl.add_note(&clip, 120, 57, 110)?;
        ctl.set_clip_gain(id, f32::NEG_INFINITY)?;
        let before = ctl.project().clone();
        assert!(ctl.assign_live_preset(track, "Floor Pillow").is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let other = ctl.add_forge_track("Floor Pillow")?;
        let muted = ctl.copy_clip(id)?;
        assert!(ctl.paste_clip(&muted, other, 18_000).is_err());
        ctl.set_clip_gain(id, 0.)?;
        ctl.set_fade(id, 480, 0, clip.fade_shape())?;
        assert!(ctl.assign_live_preset(track, "Floor Pillow").is_err());
        ctl.set_fade(id, 0, 0, clip.fade_shape())?;
        ctl.assign_live_preset(track, "Floor Pillow")?;
        DocumentController::open(ctl.save_copy()?, true)?;
        Ok(())
    }

    #[test]
    fn slower_live_midi_reopens_and_sounds_past_the_original_starter() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("live-tempo-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Live.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Floor Pillow")?;
        let clip = ctl.project().track(id).unwrap().clips()[0].clone();
        ctl.add_note(&clip, 15_200, 57, 110)?;
        ctl.set_tempo(118.)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        let mix = rizz_media::decode_file(&reopened.export_wav()?)?.buffer;
        assert_eq!(mix.frames(), 390_508);
        assert!(mix.channel(0)[384_000..].iter().any(|x| x.abs() > 0.001));
        Ok(())
    }

    #[test]
    fn tempo_cannot_invalidate_a_verified_retained_forge_print() -> Result<()> {
        use crate::controller::forge::ForgeEditPoll;
        use std::time::{Duration, Instant};

        let dir = Folder(std::env::temp_dir().join(format!("retained-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Printed.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.append_midi(track)?;
        let clip = ctl.project().track(track).unwrap().clips()[0].clone();
        ctl.add_note(&clip, 120, 57, 110)?;
        ctl.start_forge_assignment(track, "Floor Pillow")?;
        let deadline = Instant::now() + Duration::from_secs(30);
        loop {
            match ctl.poll_forge_edit() {
                ForgeEditPoll::Finished(result) => {
                    result.map_err(anyhow::Error::msg)?;
                    break;
                }
                ForgeEditPoll::Running if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(5))
                }
                _ => anyhow::bail!("Missing or timed out Forge print"),
            }
        }
        let before = ctl.project().clone();
        let wrapper = &before.track(track).unwrap().clips()[0];
        let id = wrapper.id();
        assert!(ctl.print_stretch(id, 1.5, Default::default()).is_err());
        assert!(ctl.set_clip_gain(id, -1.).is_err());
        assert!(ctl.set_fade(id, 480, 0, wrapper.fade_shape()).is_err());
        assert!(ctl.move_clip(id, 480).is_err());
        assert!(ctl.duplicate_clip(id).is_err());
        assert!(ctl.delete_clip(id).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        ctl.set_forge_enabled(track, false)?;
        let disabled = ctl.project().clone();
        assert!(ctl.print_stretch(id, 1.5, Default::default()).is_err());
        assert!(ctl.delete_clip(id).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &disabled));
        DocumentController::open(ctl.save_copy()?, true)?;
        assert!(ctl.undo()?);
        ctl.set_tempo(120.)?;
        assert!(
            ctl.set_tempo(118.)
                .unwrap_err()
                .to_string()
                .contains("Forge print")
        );
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.forge_midi_sources(track)?.len(), 1);
        Ok(())
    }

    #[test]
    fn repeated_midi_and_forge_keep_the_last_attack_after_two_tempo_changes() -> Result<()> {
        for forge in [false, true] {
            let dir = Folder(std::env::temp_dir().join(format!("repeat-{}", ClipId::new())));
            fs::create_dir(&dir.0)?;
            let path = DocumentController::create(&dir.0.join("Repeat.rizz"))?;
            let mut ctl = DocumentController::open(path, true)?;
            let track = if forge {
                ctl.add_forge_track("Floor Pillow")?
            } else {
                let track = ctl.project().tracks()[0].id();
                ctl.append_midi_bars(track, 4)?;
                track
            };
            let clip = ctl.project().track(track).unwrap().clips()[0].clone();
            ctl.add_note(&clip, 15_200, 57, 110)?;
            ctl.duplicate_clip(clip.id())?;
            let original = ctl.project().clone();
            assert_eq!(original.media()[&clip.media()].length_frames(), 384_000);
            ctl.set_tempo(118.)?;
            let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
            assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
            reopened.set_tempo(114.)?;
            let slower = DocumentController::open(reopened.save_copy()?, true)?;
            assert!(slower.warnings().is_empty(), "{:?}", slower.warnings());
            assert_eq!(slower.project().media(), original.media());
            assert!(
                slower
                    .project()
                    .track(track)
                    .unwrap()
                    .clips()
                    .iter()
                    .all(|c| c.media() == clip.media())
            );
            let mix = rizz_media::decode_file(&slower.export_wav()?)?.buffer;
            assert_eq!(mix.frames(), 808_421);
            for (on, end) in [(400_000, 404_211), (804_211, 808_421)] {
                assert!(mix.channel(0)[on..end].iter().any(|x| x.abs() > 0.001));
            }
        }
        Ok(())
    }

    #[test]
    fn take_fills_empty_starter_once_and_rejects_uneditable_timing() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("take-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let before = ctl.project().clone();
        let source = &before.track(id).unwrap().clips()[0];
        let note = Note {
            key: 65,
            start: 3853,
            duration: 211,
            velocity: 95,
        };
        assert_eq!(ctl.record_midi(id, 0, vec![note])?, source.id());
        let placed = ctl.project().clone();
        assert_eq!(
            DocumentController::midi_grid(&placed.track(id).unwrap().clips()[0])?.notes,
            [note]
        );
        assert!(ctl.record_midi(id, 0, vec![note]).is_err());
        for bad in [
            Note {
                start: 16 * BAR,
                ..note
            },
            Note {
                duration: i64::MAX,
                ..note
            },
            Note {
                velocity: 0,
                ..note
            },
        ] {
            assert!(ctl.record_midi(id, 4 * BAR, vec![bad]).is_err());
        }
        assert!(Arc::ptr_eq(&placed, ctl.project()));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn smf_import_is_atomic_and_export_never_clobbers() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("smf-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let input = dir.0.join("phrase.mid");
        let output = dir.0.join("export.mid");
        // Type 1, 480 PPQ, two bars including silence, running status zero-off.
        let raw = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0";
        let before = ctl.project().clone();
        fs::write(&input, &raw[..raw.len() - 1])?;
        assert!(ctl.import_midi(track, &input).is_err());
        fs::File::create(&input)?.set_len((2 << 20) + 1)?;
        assert!(ctl.import_midi(track, &input).is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        fs::write(&input, raw)?;
        ctl.set_track_locked(track, true)?;
        assert!(ctl.import_midi(track, &input).is_err());
        assert!(ctl.undo()?);
        let id = ctl.import_midi(track, &input)?;
        let source = ctl.project().tracks()[0].clip(id).unwrap().clone();
        assert_eq!(source.end().get(), 7680);
        let expected = Note {
            start: 480,
            duration: 960,
            key: 64,
            velocity: 96,
        };
        assert_eq!(DocumentController::midi_grid(&source)?.notes, [expected]);
        assert!(ctl.export_midi(&source, &input).is_err());
        assert_eq!(fs::read(&input)?, raw);
        ctl.export_midi(&source, &output)?;
        assert_eq!(smf::load(&output)?, (2, vec![expected]));
        assert!(ctl.undo()?);
        assert!(ctl.project().media().is_empty());
        assert!(ctl.export_midi(&source, &dir.0.join("stale.mid")).is_err());
        Ok(())
    }

    #[test]
    fn native_notes_survive_history_and_reopen() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("notes-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("MIDI.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let clip = |ctl: &DocumentController| ctl.project().tracks()[0].clip(id).unwrap().clone();
        let empty = clip(&ctl);
        assert!(ctl.add_note(&empty, 3840, 60, 96).is_err());
        ctl.add_note(&empty, 73, 60, 96)?;
        assert!(ctl.remove_note(&empty, 0).is_err());
        let before = clip(&ctl);
        assert!(ctl.set_note_velocity(&before, 0, 0).is_err());
        ctl.set_note_velocity(&before, 0, 127)?;
        let revised = clip(&ctl);
        let rendered = freeze::render_native(&revised, &ctl.audio.map, 1_000_000)
            .map_err(anyhow::Error::msg)?;
        assert!(rendered.iter().any(|v| v[0] != 0.));
        ctl.remove_note(&revised, 0)?;
        assert!(DocumentController::midi_grid(&clip(&ctl))?.notes.is_empty());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&clip(&ctl), &revised));
        ctl.set_note_velocity(&revised, 0, 127)?;
        assert!(ctl.undo_stack().can_redo());
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let note = DocumentController::midi_grid(&clip(&reopened))?.notes[0];
        assert_eq!(
            (note.start, note.duration, note.key, note.velocity),
            (73, 240, 60, 127)
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&clip(&ctl), &before));
        assert!(ctl.undo()?);
        assert!(ctl.undo()?);
        assert!(ctl.project().media().is_empty());
        Ok(())
    }

    #[test]
    fn paste_and_group_removal_preserve_order_and_undo_as_batches() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("notes-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Paste.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let clip = |c: &DocumentController| c.project().tracks()[0].clip(id).unwrap().clone();
        ctl.add_note(&clip(&ctl), 3400, 60, 91)?;
        let before = clip(&ctl);
        // Later bar from another clip, unsorted, with a doubled attack and a chord.
        let early = Note {
            start: 4000,
            duration: 117,
            key: 60,
            velocity: 1,
        };
        let late = Note {
            start: 4200,
            duration: 140,
            key: 70,
            velocity: 127,
        };
        let chord = Note { key: 67, ..early };
        let notes = [late, early, early, chord];
        assert_eq!(ctl.paste_notes(&before, &notes, 3500)?, 1..5);
        let pasted = clip(&ctl);
        let expected = [
            Note {
                start: 3400,
                duration: 240,
                key: 60,
                velocity: 91,
            },
            Note {
                start: 3700,
                ..late
            },
            Note {
                start: 3500,
                ..early
            },
            Note {
                start: 3500,
                ..early
            },
            Note {
                start: 3500,
                ..chord
            },
        ];
        assert_eq!(DocumentController::midi_grid(&pasted)?.notes, expected);
        assert!(ctl.paste_notes(&before, &notes, 0).is_err());
        assert!(ctl.remove_notes(&before, &[0]).is_err());
        ctl.remove_notes(&pasted, &[3, 1])?;
        assert_eq!(
            DocumentController::midi_grid(&clip(&ctl))?.notes,
            [expected[0], expected[2], expected[4]]
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&pasted, &clip(&ctl)));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, &clip(&ctl)));
        Ok(())
    }

    #[test]
    fn rejected_note_batches_leave_snapshot_and_redo_intact() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("notes-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Reject.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let clip = |c: &DocumentController| c.project().tracks()[0].clip(id).unwrap().clone();
        let a = Note {
            start: 100,
            duration: 100,
            key: 60,
            velocity: 80,
        };
        let b = Note {
            start: 500,
            key: 62,
            ..a
        };
        ctl.paste_notes(&clip(&ctl), &[a, b], 100)?;
        let source = clip(&ctl);
        ctl.set_track_locked(track, true)?;
        assert!(ctl.remove_notes(&source, &[0, 1]).is_err());
        assert!(ctl.paste_notes(&source, &[a], 0).is_err());
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        for indices in [&[][..], &[0, 0], &[1, usize::MAX], &[0, 1, 2]] {
            assert!(ctl.remove_notes(&source, indices).is_err());
        }
        assert!(ctl.paste_notes(&source, &[], 0).is_err());
        assert!(ctl.paste_notes(&source, &vec![a; 4095], 0).is_err());
        for at in [i64::MIN, -1, 3341, 3840, i64::MAX] {
            assert!(ctl.paste_notes(&source, &[a, b], at).is_err());
        }
        // Only the second shifted attack collides, even with a different length.
        let collision = Note {
            start: 300,
            duration: 1,
            ..b
        };
        assert!(ctl.paste_notes(&source, &[a, collision], 300).is_err());
        for bad in [
            Note { start: -1, ..b },
            Note {
                start: i64::MIN,
                ..b
            },
            Note {
                start: i64::MAX,
                ..b
            },
            Note {
                duration: i64::MAX,
                ..b
            },
            Note { duration: 0, ..b },
            Note { key: 128, ..b },
            Note { velocity: 0, ..b },
            Note { velocity: 128, ..b },
        ] {
            assert!(ctl.paste_notes(&source, &[a, bad], 0).is_err());
        }
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        assert!(ctl.track_locked(track)?);
        Ok(())
    }

    #[test]
    fn grid_and_note_edits_are_bounded_atomic_and_persistent() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("notes-{}", ClipId::new())));
        fs::create_dir(&dir.0)?;
        let path = DocumentController::create(&dir.0.join("Edit.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        let id = ctl.append_midi(track)?;
        let clip = |c: &DocumentController| c.project().tracks()[0].clip(id).unwrap().clone();
        ctl.add_note(&clip(&ctl), 73, 60, 91)?;
        let before = clip(&ctl);
        assert!(ctl.set_midi_step(&before, 0).is_err());
        assert!(ctl.move_note(&before, 0, i64::MAX, 60).is_err());
        assert!(ctl.move_note(&before, 0, -1, 60).is_err());
        assert!(ctl.move_note(&before, 0, 0, 128).is_err());
        assert!(ctl.resize_note(&before, 0, 0).is_err());
        assert!(ctl.resize_note(&before, 0, 3768).is_err());
        assert!(ctl.resize_note(&before, 1, 10).is_err());
        ctl.set_midi_step(&before, 320)?;
        assert!(ctl.move_note(&before, 0, 0, 42).is_err());
        let unchanged = DocumentController::midi_grid(&clip(&ctl))?.notes[0];
        assert_eq!((unchanged.start, unchanged.duration), (73, 240));
        ctl.move_note(&clip(&ctl), 0, 3360, 71)?;
        ctl.resize_note(&clip(&ctl), 0, 480)?;
        ctl.add_note(&clip(&ctl), 16, 127, 39)?;
        let chord = clip(&ctl);
        assert!(ctl.transpose_midi(&chord, 1).is_err());
        assert!(ctl.set_note_velocities(&chord, &[(0, 22), (1, 0)]).is_err());
        assert!(
            ctl.set_note_velocities(&chord, &[(0, 22), (0, 23)])
                .is_err()
        );
        assert!(Arc::ptr_eq(&chord, &clip(&ctl)));
        ctl.set_note_velocities(&chord, &[(0, 127), (1, 1)])?;
        let painted = DocumentController::midi_grid(&clip(&ctl))?;
        assert_eq!(
            (painted.notes[0].velocity, painted.notes[1].velocity),
            (127, 1)
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&chord, &clip(&ctl)));
        ctl.transpose_midi(&chord, -12)?;
        let transposed = clip(&ctl);
        ctl.quantize_midi(&transposed)?;
        let quantized = clip(&ctl);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&transposed, &clip(&ctl)));
        ctl.move_note(&transposed, 0, 3360, 59)?;
        ctl.resize_note(&transposed, 0, 480)?;
        ctl.set_midi_step(&transposed, 320)?;
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&quantized, &clip(&ctl)));
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let grid = DocumentController::midi_grid(&clip(&reopened))?;
        assert_eq!(grid.step, 320);
        let a = grid.notes[0];
        let b = grid.notes[1];
        // The nearest later triplet would cut 160 ticks from the release.
        assert_eq!(
            (a.start, a.duration, a.key, a.velocity),
            (3200, 480, 59, 91)
        );
        assert_eq!((b.start, b.duration, b.key, b.velocity), (0, 320, 115, 39));
        Ok(())
    }

    #[test]
    fn midi_parity_generated_v1_preserves_patch_order_and_sibling_fields() -> Result<()> {
        // Same generator and envelope as CLI new-song; a subsequent notes
        // action can supply any order, including attacks sharing a tick.
        let mut midi = rizz_engine::compose::generate(&json!({
            "style":"arp", "tone":"Prism", "bars":64, "swing":31, "scale":"minor"
        }))
        .map_err(anyhow::Error::msg)?;
        let preset = Tone::presets().nth(3).unwrap();
        midi["tone"] = json!({"preset":preset.name(), "patch":{"attack":137}});
        let rows = midi["notes"].as_array_mut().unwrap();
        rows.drain(1..117);
        rows.swap(0, 395);
        let mut fields = json!({"future":{"id":9007199254740993_u64},
            "org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":midi}});
        let clip = Clip::new(ClipId::new(), MediaId::new(), Ticks::ZERO, Ticks(64 * BAR))?
            .with_passthrough(Passthrough::from_json(fields.to_string()));
        let mut grid = DocumentController::midi_grid(&clip)?;
        assert_eq!((grid.bars, grid.notes.len()), (64, 396));
        assert!(grid.notes[0].start > 63 * BAR);
        grid.notes[0].velocity = 101;
        let edited = grid.write(&clip)?;
        fields[PATTERN]["midi"]["notes"][0]["velocity"] = json!(101);
        assert_eq!(DocumentController::midi_grid(&edited)?.fields, fields);
        assert_eq!((edited.id(), edited.media()), (clip.id(), clip.media()));
        Ok(())
    }

    #[test]
    fn midi_parity_display_does_not_authorize_rewriting_unknown_data() -> Result<()> {
        let midi = rizz_engine::compose::generate(&json!({"style":"hook", "bars":64}))
            .map_err(anyhow::Error::msg)?;
        let data = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":midi}});
        let clip = Clip::new(ClipId::new(), MediaId::new(), Ticks::ZERO, Ticks(64 * BAR))?;
        for field in 0..6 {
            let mut fields = data.clone();
            match field {
                0 => fields[PATTERN]["midi"]["notes"][0]["expression"] = json!(true),
                1 => fields[PATTERN]["midi"]["scale"] = json!("unreleased"),
                2 => fields[PATTERN]["version"] = json!(2),
                3 => fields[rizz_engine::forge_score::KEY] = json!({}),
                4 => fields[PATTERN]["midi"]["step"] = json!(123),
                _ => fields[PATTERN]["midi"]["notes"][383]["duration"] = json!(i64::MAX),
            }
            let c = clip
                .clone()
                .with_passthrough(Passthrough::from_json(fields.to_string()));
            assert!(DocumentController::midi_grid(&c).is_err());
            let shown = DocumentController::midi_overview(&c);
            assert_eq!(
                shown.map(|(b, n)| (b, n.len())),
                (field != 5).then_some((64, 384))
            );
        }
        Ok(())
    }

    #[test]
    fn existing_song_length_recipe_keeps_the_last_attack_and_refuses_overflow() {
        let notes: Vec<_> = (0..396)
            .map(|i| json!({"start":i * 600, "duration":120, "key":60, "velocity":90}))
            .collect();
        let mut data = json!({"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
            "version":1,"bars":64,"root":0,"scale":"Chromatic","step":240,"tone":"Silk","notes":notes
        }}});
        data[PATTERN]["midi"]["notes"][395]["start"] = json!(64 * BAR - 120);
        let grid = decode(data.clone()).unwrap();
        assert_eq!(grid.notes.len(), 396);
        assert_eq!(grid.notes[395].start, 64 * BAR - 120);
        data[PATTERN]["midi"]["notes"][395]["duration"] = json!(121);
        assert!(decode(data).is_none());
    }

    #[test]
    fn unknown_fields_are_preserved_or_refused() {
        let mut data = json!({"other": 9007199254740993_u64,"org.rizzdaw.pattern":{"version":1,"instrument":"synth","midi":{
            "version":1,"bars":2,"root":0,"scale":"Chromatic","step":240,"tone":"Silk",
            "notes":[{"key":70,"start":10,"duration":410,"velocity":23}]
        }}});
        assert_eq!(decode(data.clone()).unwrap().fields, data);
        data[PATTERN]["midi"]["notes"][0]["future"] = json!(true);
        assert!(decode(data).is_none());
    }
}
