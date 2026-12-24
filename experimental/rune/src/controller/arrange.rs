//! Arrangement commands. Only the document travels through undo.

use anyhow::{Context, Result, ensure};
use rizz_core::edit::{EditCommand, TrimEdge};
use rizz_core::{
    Clip, ClipId, ConstantTempoMap, FadeShape, Passthrough, Rgb, Samples, Ticks, TimeMap, Track,
    TrackId,
};
use serde_json::{Map, Value};
use std::sync::Arc;

use super::DocumentController;

/// All quantities in render-rate frames. `offset` is in the converted
/// source. `silent` counts only the portion past the decoded file end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioWindow {
    pub offset: i64,
    pub played: i64,
    pub silent: i64,
}

impl AudioWindow {
    /// Positive skips source frames, negative repeats them. A silent side
    /// has no adjacent audio at the cut and therefore no audible splice.
    pub fn splice_delta(self, right: Self) -> Option<i64> {
        if self.played == 0 || self.silent != 0 || right.played == 0 {
            return None;
        }
        right
            .offset
            .checked_sub(self.offset.checked_add(self.played)?)
    }
}

/// The first incompatible clock at the requested cut, device first. A
/// missing delta means one side has no adjacent PCM at this rate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SplitConflict {
    pub rate: u32,
    pub delta: Option<i64>,
}

#[derive(Default)]
pub struct SplitOptions {
    pub candidates: [Option<i64>; 4],
    /// Nearest strictly earlier and later shared cuts retaining both fades.
    pub safe_sides: [Option<i64>; 2],
    pub conflict: Option<SplitConflict>,
    /// First rate and lost fade-out frames at a shared, aligned playhead.
    pub release_loss: Option<(u32, i64)>,
}

// A split advances the native offset by a rounded *duration*, while the
// arrangement rounds two absolute positions. The two clocks need not agree.
struct SplitClock {
    map: ConstantTempoMap,
    origin: i64,
    end: i64,
    last_intact: i64,
    offset: i128,
    frames: i128,
}

fn converted_offset(native_frame: i64, native_rate: u32, rate: u32) -> i128 {
    let denominator = i128::from(native_rate);
    (i128::from(native_frame) * i128::from(rate) + denominator / 2) / denominator
}

impl SplitClock {
    // On an aligned cut every frame before the cut is real. last_intact
    // already excludes any fade frames unavailable before splitting.
    fn release_loss(&self, at: Ticks) -> i64 {
        (self.map.ticks_to_samples(at).get() - self.last_intact).max(0)
    }

    fn delta(&self, at: Ticks, right: i64, native_rate: u32) -> Option<i64> {
        let boundary = self.map.ticks_to_samples(at).get();
        if boundary <= self.origin || boundary >= self.end {
            return None;
        }
        let expected = self.offset + i128::from(boundary - self.origin);
        let next = converted_offset(right, native_rate, self.map.sample_rate());
        if next >= self.frames || expected > self.frames {
            return None;
        }
        i64::try_from(next - expected).ok()
    }
}

enum Change {
    Fades,
    Rename,
    Placement,
    // Split, duplicate and delete change the set of IDs.
    Membership,
}

fn unlocked(data: &Passthrough) -> Result<Map<String, Value>> {
    let fields: Map<String, Value> = serde_json::from_str(data.as_json().unwrap_or("{}"))
        .context("invalid arrangement metadata")?;
    ensure!(
        !["locked", "org.rizzdaw.locked"]
            .iter()
            .any(|key| fields.get(*key) == Some(&Value::Bool(true))),
        "track or clip is locked"
    );
    Ok(fields)
}

fn editable(track: &Track) -> Result<()> {
    rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
    unlocked(track.passthrough())?;
    Ok(())
}

fn has_pair_marker(clip: &Clip, legacy: Option<&Map<String, Value>>) -> bool {
    const KEYS: [&str; 2] = ["org.rizzdaw.comp.v1", "org.rizzdaw.crossfade.v1"];
    let paired = |map: &Map<String, Value>| KEYS.iter().any(|key| map.contains_key(*key));
    legacy.is_some_and(paired)
        || clip.passthrough().as_json().is_some_and(|s| {
            // Escaped marker keys are still markers. Fail closed on opaque data.
            serde_json::from_str::<Map<String, Value>>(s).map_or(true, |map| paired(&map))
        })
}

impl DocumentController {
    fn track_has_pairs(&self, track: &Track) -> bool {
        track
            .clips()
            .iter()
            .any(|c| has_pair_marker(c, self.extensions.clips.get(&c.id())))
    }

    pub(super) fn gain_target(&self, clip: ClipId) -> Result<&Clip> {
        self.arrange_clip(clip, Change::Fades)
    }
    pub fn copy_clip(&self, id: ClipId) -> Result<rizz_core::edit::ClipboardContents> {
        self.copy_selection(&[id])
    }
    pub fn copy_selection(&self, ids: &[ClipId]) -> Result<rizz_core::edit::ClipboardContents> {
        for &id in ids {
            self.arrange_clip(id, Change::Membership)?;
        }
        Ok(rizz_core::edit::copy(self.project(), ids)?)
    }

    pub fn paste_clip(
        &mut self,
        contents: &rizz_core::edit::ClipboardContents,
        track: TrackId,
        at: i64,
    ) -> Result<ClipId> {
        let target = self.project().track(track).context("select a track")?;
        editable(target)?;
        ensure!(
            !self.track_has_pairs(target),
            "resolve track comps and crossfades first"
        );
        ensure!(!contents.is_empty() && at >= 0, "copy clips first");
        for clip in contents.clips() {
            if super::forge::live_midi(target) {
                super::forge::check_source_levels(clip)?;
            }
            let fields = unlocked(clip.passthrough())?;
            ensure!(
                !fields.contains_key("org.rizzdaw.link") && !has_pair_marker(clip, None),
                "paired clip"
            );
            self.check_end(clip, at)?;
        }
        ensure!(
            contents
                .media()
                .iter()
                .all(|m| self.project().media().get(&m.id()) == Some(m)),
            "clipboard source is no longer in this project"
        );
        let new_ids: Vec<_> = (0..contents.len()).map(|_| ClipId::new()).collect();
        let id = new_ids[0];
        self.edit(EditCommand::PasteClips {
            track,
            at: Ticks(at),
            contents: contents.clone(),
            new_ids,
        })?;
        Ok(id)
    }

    fn check_arrange_clip(&self, track: &Track, clip: &Clip, change: Change) -> Result<()> {
        editable(track)?;
        let fields = unlocked(clip.passthrough())?;
        // CR-002: the embedded recipe (including MIDI/rack data) is cloned by
        // core. A legacy-only field would be missing on a new ID and in undo.
        if let Some(legacy) = self.extensions.clips.get(&clip.id()) {
            ensure!(
                legacy.keys().all(|key| fields.contains_key(key)),
                "clip has metadata outside the undo snapshot"
            );
        }
        if matches!(change, Change::Membership) {
            ensure!(
                !fields.contains_key("org.rizzdaw.link"),
                "unlink the clip before splitting, duplicating or deleting it"
            );
        }
        if !matches!(change, Change::Fades | Change::Rename) {
            // The OTHER clip may own the pair marker. Even inserting a third
            // clip in the overlap can invalidate a comp or crossfade.
            ensure!(
                !self.track_has_pairs(track),
                "resolve track comps and crossfades before changing clip placement"
            );
        }
        Ok(())
    }

    fn arrange_clip(&self, id: ClipId, change: Change) -> Result<&Clip> {
        let (track, clip) = self
            .project()
            .tracks()
            .iter()
            .find_map(|t| t.clip(id).map(|c| (t, c)))
            .context("clip not found")?;
        self.check_arrange_clip(track, clip, change)?;
        Ok(clip)
    }

    // Core computes Clip::end and the split source offset with plain addition.
    // Check these before applying UI deltas or compiling a replacement plan.
    fn check_end(&self, clip: &Clip, delta: i64) -> Result<()> {
        let end = clip
            .start()
            .get()
            .checked_add(clip.length().get())
            .and_then(|end| end.checked_add(delta))
            .context("clip end out of range")?;
        ensure!(
            end > 0 && self.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
            "clip end out of range"
        );
        Ok(())
    }

    fn check_offset(&self, clip: &Clip, delta: i64) -> Result<()> {
        let doc = self.project();
        let media = doc.media().get(&clip.media()).context("missing media")?;
        let map = ConstantTempoMap::new(doc.tempo(), media.native_rate())?;
        let shift = map.ticks_to_samples(Ticks(delta)).get();
        ensure!(
            clip.source_offset()
                .get()
                .checked_add(shift)
                .is_some_and(|n| n >= 0),
            "source offset out of range"
        );
        Ok(())
    }

    /// Shift a clip on its current track by a signed number of ticks.
    pub fn move_clip(&mut self, clip: ClipId, delta: i64) -> Result<()> {
        self.move_clip_to(clip, delta, None)
    }

    pub fn move_clip_to(
        &mut self,
        clip: ClipId,
        delta: i64,
        to_track: Option<TrackId>,
    ) -> Result<()> {
        self.check_move(clip, delta, to_track)?;
        if delta == 0 && to_track.is_none() {
            return self.audio.ensure_ready();
        }
        let command = EditCommand::MoveClip {
            clip,
            dx: Ticks(delta),
            to_track,
        };
        let next = super::apply(self.project(), &command)?;
        self.commit_placement(next, &[clip].into(), command.label())
    }

    fn check_move(&self, clip: ClipId, delta: i64, to_track: Option<TrackId>) -> Result<()> {
        let current = self.arrange_clip(clip, Change::Placement)?;
        if let Some(id) = to_track {
            let destination = self
                .project()
                .track(id)
                .context("Missing destination track")?;
            editable(destination)?;
            if super::forge::live_midi(destination) && destination.clip(clip).is_none() {
                super::forge::check_source_levels(current)?;
            }
            ensure!(
                !self.track_has_pairs(destination),
                "Resolve destination comp or crossfade first"
            );
            ensure!(
                !unlocked(current.passthrough())?.contains_key("org.rizzdaw.link"),
                "Unlink before changing tracks"
            );
        }
        self.check_end(current, delta)
    }

    /// Resolve all lanes against the original snapshot. Intermediate placements
    /// stay private even when a later member fails validation or plan admission.
    pub fn move_selection(
        &mut self,
        ids: &std::collections::BTreeSet<ClipId>,
        delta: i64,
        rows: isize,
    ) -> Result<()> {
        ensure!(!ids.is_empty(), "Select clips first");
        let tracks = self.project().tracks();
        let mut next = self.project().clone();
        let mut found = 0;
        for (row, source) in tracks.iter().enumerate() {
            for clip in source.clips().iter().filter(|c| ids.contains(&c.id())) {
                let target = row
                    .checked_add_signed(rows)
                    .and_then(|i| tracks.get(i))
                    .context("Missing destination track")?;
                let to_track = (rows != 0).then_some(target.id());
                self.check_move(clip.id(), delta, to_track)?;
                found += 1;
                if rows != 0 || delta != 0 {
                    next = super::apply(
                        &next,
                        &EditCommand::MoveClip {
                            clip: clip.id(),
                            dx: Ticks(delta),
                            to_track,
                        },
                    )?;
                }
            }
        }
        ensure!(found == ids.len(), "Selection changed");
        if rows == 0 && delta == 0 {
            return self.audio.ensure_ready();
        }
        self.commit_placement(next, ids, "Move Clips")
    }

    /// Move one edge by `delta` ticks. Positive moves right on either edge.
    pub fn trim_clip(&mut self, clip: ClipId, edge: TrimEdge, delta: i64) -> Result<()> {
        let current = self.arrange_clip(clip, Change::Placement)?;
        if delta == 0 {
            return self.audio.ensure_ready();
        }
        match edge {
            TrimEdge::Start => self.check_offset(current, delta)?,
            TrimEdge::End => self.check_end(current, delta)?,
        }
        let command = EditCommand::TrimClip {
            clip,
            edge,
            delta: Ticks(delta),
        };
        let next = super::apply(self.project(), &command)?;
        self.commit_placement(next, &[clip].into(), command.label())
    }

    /// Slip the source window inside the media by `delta` ticks without
    /// moving the clip on the timeline: positive hears later material. The
    /// window stops at the material bounds — the offset never goes negative
    /// and the window never extends past the end of the recording. Core has
    /// no offset-only command, so the replacement document is built directly
    /// and travels as one undo entry with the clip's identity intact.
    pub fn slip_clip(&mut self, clip: ClipId, delta: i64) -> Result<()> {
        let current = self.arrange_clip(clip, Change::Placement)?;
        if delta == 0 {
            return self.audio.ensure_ready();
        }
        let (media_id, length, offset) =
            (current.media(), current.length(), current.source_offset());
        let doc = self.project();
        let media = doc.media().get(&media_id).context("missing media")?;
        let map = ConstantTempoMap::new(doc.tempo(), media.native_rate())?;
        let shift = map.ticks_to_samples(Ticks(delta)).get();
        let length_frames = map.ticks_to_samples(length).get();
        let frames = i64::try_from(media.length_frames()).unwrap_or(i64::MAX);
        let slipped = offset
            .get()
            .checked_add(shift)
            .context("source offset out of range")?;
        ensure!(
            slipped >= 0
                && slipped
                    .checked_add(length_frames)
                    .is_some_and(|end| end <= frames),
            "slip stops at the material bounds"
        );
        let mut tracks = doc.tracks().to_vec();
        let lane = tracks
            .iter()
            .position(|t| t.clip(clip).is_some())
            .context("clip not found")?;
        let mut clips = Vec::with_capacity(tracks[lane].clips().len());
        for c in tracks[lane].clips() {
            if c.id() == clip {
                clips.push(std::sync::Arc::new(
                    (**c).clone().with_source_offset(Samples(slipped))?,
                ));
            } else {
                clips.push(c.clone());
            }
        }
        tracks[lane] = std::sync::Arc::new((*tracks[lane]).clone().with_clips(clips));
        let next = std::sync::Arc::new((**doc).clone().with_tracks(tracks));
        self.commit_placement(next, &[clip].into(), "Slip Clip")
    }

    /// WI-RELABEL-77. A name is not a placement edit: in particular, running
    /// commit_placement here could add crossfades to an existing overlap.
    pub fn rename_clip(&mut self, clip: ClipId, name: &str) -> Result<()> {
        self.ensure_midi_batch_ready()?;
        ensure!(
            !name.trim().is_empty()
                && !name.contains(char::is_control)
                && !name.contains(['\u{2028}', '\u{2029}']),
            "Enter a single-line clip name"
        );
        let name = name.trim();
        let current = self.arrange_clip(clip, Change::Rename)?;
        if current.name() == name {
            return self.audio.ensure_ready();
        }
        let doc = self.project();
        let mut tracks = doc.tracks().to_vec();
        let owner = tracks
            .iter_mut()
            .find(|t| t.clip(clip).is_some())
            .context("Missing clip owner")?;
        let mut clips = owner.clips().to_vec();
        let target = clips
            .iter_mut()
            .find(|c| c.id() == clip)
            .context("Missing clip")?;
        *target = current.clone().with_name(name).into();
        *owner = owner.as_ref().clone().with_clips(clips).into();
        let next = doc.as_ref().clone().with_tracks(tracks);
        self.audio.rebuild(&next)?;
        self.history.push("Rename Clip", next.into());
        Ok(())
    }

    /// Scheduled PCM frames for the audio inspector. Use the same resident
    /// buffer as MediaCacheProvider; an unavailable clip isn't scheduled.
    pub fn audio_clip_frames(&self, clip: &Clip) -> i64 {
        self.audio_window(clip).map_or(0, |w| w.played)
    }

    pub fn audio_window(&self, clip: &Clip) -> Option<AudioWindow> {
        let map = self.audio.plan.time_map();
        let rate = map.sample_rate();
        let media = self.project().media().get(&clip.media())?;
        let pcm = self.audio.cache.get(clip.media(), rate)?;
        // schedule_clip rescales the native offset (half away), not the
        // remaining duration. The two differ at half-frame boundaries.
        let offset = converted_offset(clip.source_offset().get(), media.native_rate(), rate);
        let src = i64::try_from(offset).unwrap_or(i64::MAX);
        let frames = i64::try_from(pcm.frames()).unwrap_or(i64::MAX);
        let span =
            map.ticks_to_samples(clip.end()).get() - map.ticks_to_samples(clip.start()).get();
        let played = span.min((frames - src).max(0));
        Some(AudioWindow {
            offset: src,
            played,
            silent: span - played,
        })
    }

    // Use the actual resident extent on the device. For the other clocks
    // predict the converter's exact ceiled length without decoding audio.
    fn split_clocks(&self, clip: &Clip) -> Option<(ConstantTempoMap, [SplitClock; 4])> {
        let doc = self.project();
        let media = doc.media().get(&clip.media())?;
        let native = ConstantTempoMap::new(doc.tempo(), media.native_rate()).ok()?;
        let rate = self.render_rate();
        let pcm = self.audio.cache.get(clip.media(), rate)?;
        let clock = |hz| {
            let map = ConstantTempoMap::new(doc.tempo(), hz).ok()?;
            let frames = if hz == rate {
                i128::try_from(pcm.frames()).ok()?
            } else {
                let n = u128::from(media.length_frames()) * u128::from(hz);
                i128::try_from(n.div_ceil(u128::from(media.native_rate()))).ok()?
            };
            let origin = map.ticks_to_samples(clip.start()).get();
            let end = map.ticks_to_samples(clip.end()).get();
            let offset = converted_offset(clip.source_offset().get(), media.native_rate(), hz);
            // The engine applies the fade at the end of *playable* PCM,
            // including when the written clip extends into silence. An
            // aligned cut must leave that entire envelope on the right.
            let played = (frames - offset).clamp(0, i128::from(end - origin)) as i64;
            let fade = end - map.ticks_to_samples(clip.end() - clip.fade_out()).get();
            Some(SplitClock {
                map,
                origin,
                end,
                last_intact: origin + (played - fade).max(0),
                offset,
                frames,
            })
        };
        Some((
            native,
            [clock(rate)?, clock(44_100)?, clock(48_000)?, clock(96_000)?],
        ))
    }

    /// Earlier/later device cuts, nearest shared cut, and nearest shared
    /// cut retaining both written and audible fades. Shared cuts include 44.1/48/96 kHz
    /// and may be the playhead itself. Prefer earlier on a tie.
    pub fn split_candidates(&self, clip: &Clip, at: i64) -> [Option<i64>; 4] {
        self.split_options(clip, at).candidates
    }

    /// Explain the playhead conflict using the same clocks and rounding as
    /// the candidate search. A nearby repair must not hide the original gap.
    pub fn split_options(&self, clip: &Clip, at: i64) -> SplitOptions {
        let mut options = SplitOptions::default();
        if at <= clip.start().get() || at >= clip.end().get() {
            return options;
        }
        let Some((native, clocks)) = self.split_clocks(clip) else {
            return options;
        };
        let found = &mut options.candidates;
        let span = (at - clip.start().get()).max(clip.end().get() - at);
        for distance in 0..=rizz_core::PPQ.min(span - 1) {
            for (side, delta) in [-distance, distance].into_iter().enumerate() {
                if (distance == 0 && side == 1) || options.safe_sides[side].is_some() {
                    continue;
                }
                let Some(tick) = at.checked_add(delta) else {
                    continue;
                };
                if tick <= clip.start().get() || tick >= clip.end().get() {
                    continue;
                }
                let shift = native
                    .ticks_to_samples(Ticks(tick - clip.start().get()))
                    .get();
                let Some(right) = clip.source_offset().get().checked_add(shift) else {
                    continue;
                };
                let gap =
                    |clock: &SplitClock| clock.delta(Ticks(tick), right, native.sample_rate());
                let device = gap(&clocks[0]);
                if distance == 0 {
                    options.conflict = clocks.iter().find_map(|clock| {
                        let delta = gap(clock);
                        (delta != Some(0)).then_some(SplitConflict {
                            rate: clock.map.sample_rate(),
                            delta,
                        })
                    });
                }
                if device != Some(0) {
                    continue;
                }
                if distance != 0 {
                    found[side].get_or_insert(tick);
                }
                let intact = tick - clip.start().get() >= clip.fade_in().get()
                    && clip.end().get() - tick >= clip.fade_out().get();
                if (found[2].is_none() || intact)
                    && clocks[1..].iter().all(|clock| gap(clock) == Some(0))
                {
                    found[2].get_or_insert(tick);
                    // At an aligned cut all left-hand frames play, so the
                    // written fade-in test already guarantees its PCM span.
                    let loss = clocks.iter().find_map(|c| {
                        let lost = c.release_loss(Ticks(tick));
                        (lost != 0).then_some((c.map.sample_rate(), lost))
                    });
                    if distance == 0 {
                        options.release_loss = loss;
                    }
                    if intact && loss.is_none() {
                        found[3].get_or_insert(tick);
                        if distance != 0 {
                            options.safe_sides[side] = Some(tick);
                        }
                    }
                }
            }
            if options.safe_sides.iter().all(Option::is_some) {
                break;
            }
        }
        options
    }

    /// Set both fade lengths in ticks and their shared shape.
    pub fn set_fade(
        &mut self,
        clip: ClipId,
        fade_in: i64,
        fade_out: i64,
        shape: FadeShape,
    ) -> Result<()> {
        let current = self.arrange_clip(clip, Change::Fades)?;
        let (fade_in, fade_out) = (Ticks(fade_in), Ticks(fade_out));
        if (current.fade_in(), current.fade_out(), current.fade_shape())
            == (fade_in, fade_out, shape)
        {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetFade {
            clip,
            fade_in,
            fade_out,
            shape,
        })
    }

    fn check_split(&self, clip: ClipId, at: i64) -> Result<()> {
        let current = self.arrange_clip(clip, Change::Membership)?;
        self.check_end(current, 0)?;
        ensure!(
            current.start() < Ticks(at) && Ticks(at) < current.end(),
            "split must be inside the clip"
        );
        self.check_offset(current, at - current.start().get())
    }

    /// Run the canonical split against a disposable document once when the
    /// menu opens. The preview never enters history or the live plan.
    pub fn preview_split(&self, clip: ClipId, at: i64) -> Result<(Clip, Clip)> {
        self.check_split(clip, at)?;
        let new_id = ClipId::new();
        let preview = rizz_core::edit::apply(
            self.project(),
            &EditCommand::SplitClip {
                clip,
                at: Ticks(at),
                new_id,
            },
        )?;
        let track = preview
            .tracks()
            .iter()
            .find(|t| t.clip(clip).is_some())
            .context("missing split track")?;
        let left = track.clip(clip).context("missing left clip")?;
        let right = track.clip(new_id).context("missing right clip")?;
        Ok((left.as_ref().clone(), right.as_ref().clone()))
    }

    /// Split at an absolute project tick, returning the right-hand clip ID.
    pub fn split_clip(&mut self, clip: ClipId, at: i64) -> Result<ClipId> {
        self.check_split(clip, at)?;
        let new_id = ClipId::new();
        self.edit(EditCommand::SplitClip {
            clip,
            at: Ticks(at),
            new_id,
        })?;
        Ok(new_id)
    }

    /// Copy after the original span, moving the whole selection forward as
    /// one group until every lane is clear. Exact contact remains legal.
    pub fn duplicate_clip(&mut self, clip: ClipId) -> Result<ClipId> {
        self.duplicate_selection(&[clip])
    }
    pub fn duplicate_selection(&mut self, ids: &[ClipId]) -> Result<ClipId> {
        Ok(self.duplicate_selection_ids(ids)?[0])
    }
    /// Same order as `ids`, including when the selection spans tracks.
    pub fn duplicate_selection_ids(&mut self, ids: &[ClipId]) -> Result<Vec<ClipId>> {
        ensure!(!ids.is_empty(), "the selection is empty");
        let mut locations = std::collections::HashMap::new();
        for (lane, track) in self.project().tracks().iter().enumerate() {
            for clip in track.clips() {
                locations.insert(clip.id(), (lane, track, clip));
            }
        }
        let mut seen = std::collections::HashSet::new();
        let mut selected = Vec::with_capacity(ids.len());
        let mut selected_ids = std::collections::HashSet::new();
        let mut min_start = i64::MAX;
        let mut max_end = i64::MIN;
        for &id in ids {
            ensure!(seen.insert(id), "Choose distinct clips");
            let &(lane, track, clip) = locations.get(&id).context("clip not found")?;
            self.check_arrange_clip(track, clip, Change::Membership)?;
            min_start = min_start.min(clip.start().get());
            max_end = max_end.max(clip.end().get());
            selected_ids.insert(id);
            selected.push((lane, clip));
        }
        let span = max_end - min_start;

        let mut lanes: std::collections::BTreeMap<usize, (Vec<&Clip>, Vec<&Clip>)> =
            std::collections::BTreeMap::new();
        for &(lane, clip) in &selected {
            lanes.entry(lane).or_default().0.push(clip);
        }
        for (lane, track) in self.project().tracks().iter().enumerate() {
            if let std::collections::btree_map::Entry::Occupied(mut entry) = lanes.entry(lane) {
                let first_possible = entry
                    .get()
                    .0
                    .iter()
                    .map(|clip| clip.start().get())
                    .min()
                    .unwrap_or_default()
                    .saturating_add(span);
                entry.get_mut().1.extend(
                    track
                        .clips()
                        .iter()
                        .filter(|clip| {
                            !selected_ids.contains(&clip.id()) && clip.end().get() > first_possible
                        })
                        .map(std::convert::AsRef::as_ref),
                );
            }
        }

        // Every obstacle in the way imposes a half-open forbidden shift
        // interval. Jump to the end of the earliest blocking interval and
        // re-check; exact contact at an obstacle edge is a legal placement.
        // The jump strictly increases and is bounded by finite clip ends, so
        // this terminates unless the timeline arithmetic overflows.
        let mut shift = span;
        loop {
            let mut required = shift;
            for (copies, obstacles) in lanes.values() {
                for copy in copies {
                    let copy_start = copy
                        .start()
                        .get()
                        .checked_add(shift)
                        .context("duplicating selection has no legal placement")?;
                    let copy_end = copy
                        .end()
                        .get()
                        .checked_add(shift)
                        .context("duplicating selection has no legal placement")?;
                    for obstacle in obstacles {
                        if obstacle.start().get() >= copy_end {
                            break;
                        }
                        if obstacle.end().get() <= copy_start {
                            continue;
                        }
                        required = required.max(obstacle.end().get() - copy.start().get());
                    }
                }
            }
            if required == shift {
                break;
            }
            shift = required;
        }

        for (_, clip) in &selected {
            self.check_end(clip, shift)?;
        }
        let new_ids: Vec<_> = ids.iter().map(|_| ClipId::new()).collect();
        ensure!(
            new_ids.iter().all(|id| !locations.contains_key(id))
                && new_ids
                    .iter()
                    .collect::<std::collections::HashSet<_>>()
                    .len()
                    == new_ids.len(),
            "generated duplicate id collision"
        );

        // Core's frozen DuplicateClips command always shifts by exactly the
        // selection span. Build the same replacement document shape here so
        // next-free placement remains one atomic undo entry without changing
        // the integrator-owned public command contract.
        let mut track_clips: std::collections::BTreeMap<usize, Vec<Arc<Clip>>> = self
            .project()
            .tracks()
            .iter()
            .enumerate()
            .map(|(lane, track)| (lane, track.clips().to_vec()))
            .collect();
        for ((lane, clip), new_id) in selected.iter().zip(&new_ids) {
            let start = clip
                .start()
                .get()
                .checked_add(shift)
                .context("duplicating selection has no legal placement")?;
            let copy = Clip::clone(*clip)
                .with_id(*new_id)
                .with_start(Ticks(start))?;
            track_clips
                .get_mut(lane)
                .context("clip not found")?
                .push(Arc::new(copy));
        }
        let copied_lanes: std::collections::HashSet<_> =
            selected.iter().map(|(lane, _)| *lane).collect();
        let tracks = self
            .project()
            .tracks()
            .iter()
            .enumerate()
            .map(|(lane, track)| {
                if copied_lanes.contains(&lane) {
                    Arc::new(
                        (**track)
                            .clone()
                            .with_clips(track_clips.remove(&lane).unwrap_or_default()),
                    )
                } else {
                    // Studio draft ownership depends on unmodified tracks keeping
                    // the same immutable allocation across unrelated history steps.
                    Arc::clone(track)
                }
            })
            .collect();
        let next = Arc::new((**self.project()).clone().with_tracks(tracks));
        self.audio.rebuild(&next)?;
        self.history.push("Duplicate", next);
        Ok(new_ids)
    }

    pub fn delete_clip(&mut self, clip: ClipId) -> Result<()> {
        self.delete_selection(&[clip])
    }
    pub fn delete_selection(&mut self, ids: &[ClipId]) -> Result<()> {
        for &id in ids {
            self.arrange_clip(id, Change::Membership)?;
        }
        self.edit(EditCommand::DeleteClips {
            clips: ids.to_vec(),
        })
    }

    /// Append an empty audio track and return its stable ID.
    pub fn add_track(&mut self, name: &str) -> Result<TrackId> {
        let name = name.trim();
        ensure!(
            !name.is_empty() && !name.contains(char::is_control),
            "invalid track name"
        );
        let id = TrackId::new();
        self.edit(EditCommand::AddTrack {
            id,
            name: name.to_owned(),
            color: Rgb::new(84, 196, 180),
            index: None,
        })?;
        Ok(id)
    }

    /// Move a track to a zero-based final display index.
    pub fn reorder_track(&mut self, track: TrackId, to_index: usize) -> Result<()> {
        let current = self.project().track(track).context("track not found")?;
        editable(current)?;
        if self
            .project()
            .tracks()
            .get(to_index)
            .is_some_and(|t| t.id() == track)
        {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::MoveTrack { track, to_index })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::{fs, path::PathBuf, sync::Arc};

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn open(configure: impl FnOnce(&mut Value)) -> Result<(Folder, DocumentController, ClipId)> {
        open_project(|project| configure(&mut project["tracks"][0]))
    }

    fn open_project(
        configure: impl FnOnce(&mut Value),
    ) -> Result<(Folder, DocumentController, ClipId)> {
        let folder = Folder(std::env::temp_dir().join(format!("arrange-{}", ClipId::new())));
        fs::create_dir(&folder.0)?;
        let mut file: Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        let project = &mut file["project"];
        project["media"] = json!([project["media"][0]]);
        project["tracks"] = json!([project["tracks"][0]]);
        project["extensions"]["future"] = json!([1, "opaque"]);
        configure(project);
        fs::write(
            folder.0.join("break.wav"),
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        let path = folder.0.join("song.rizz.json");
        fs::write(&path, serde_json::to_vec(&file)?)?;
        let ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].clips()[0].id();
        Ok((folder, ctl, id))
    }

    #[test]
    fn group_move_stages_lanes_and_preserves_redo_on_rejection() -> Result<()> {
        let (_folder, mut ctl, a) = open(|_| {})?;
        let b = ctl.project().tracks()[0].clips()[1].id();
        let second = ctl.add_track("Second")?;
        ctl.add_track("Third")?;
        ctl.move_clip_to(b, 0, Some(second))?;
        let original = ctl.project().clone();
        let ids = std::collections::BTreeSet::from([a, b]);
        ctl.move_selection(&ids, 240, 1)?;
        let moved = ctl.project().clone();
        assert_eq!(moved.tracks()[1].clip(a).unwrap().start(), Ticks(240));
        assert_eq!(moved.tracks()[2].clip(b).unwrap().start(), Ticks(7920));
        assert!(ctl.undo()?);
        ctl.move_selection(&ids, 0, 0)?;
        assert!(ctl.move_selection(&ids, 240, 2).is_err());
        assert!(ctl.move_selection(&ids, i64::MAX, 0).is_err());
        assert!(
            ctl.move_selection(&[a, ClipId::new()].into(), 240, 0)
                .is_err()
        );
        assert!(Arc::ptr_eq(ctl.project(), &original));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &moved));
        Ok(())
    }

    #[test]
    fn locked_second_member_rejects_entire_move() -> Result<()> {
        let (_folder, mut ctl, a) = open(|t| t["clips"][1]["locked"] = json!(true))?;
        let before = ctl.project().clone();
        let b = before.tracks()[0].clips()[1].id();
        assert!(ctl.move_selection(&[a, b].into(), 240, 0).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }

    #[test]
    fn inspector_fade_limit_uses_resampled_pcm_and_rounded_native_offset() -> Result<()> {
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};

        let (_folder, mut ctl, _) = open(|t| {
            let clip = &mut t["clips"][0];
            clip["start_ticks"] = json!(17);
            clip["length_ticks"] = json!(17);
            clip["source_offset_frames"] = json!(191575);
        })?;
        let backend = FakeBackend::new();
        let mut device = FakeDevice::new("fade", "Fade");
        device.rates = vec![44_100];
        device.current_rate = 44_100;
        backend.add_device(device);
        backend.set_default(Some("fade"));
        ctl.audio = crate::controller::Audio::with_backend(
            ctl.project(),
            ctl.source(),
            false,
            &mut vec![],
            Box::new(backend),
        )?;
        assert_eq!(ctl.render_rate(), 44_100);
        let clip = &ctl.project().tracks()[0].clips()[0];
        // [17, 34) spans frames [390, 781), but only 390 remain at EOF.
        assert_eq!(ctl.audio_clip_frames(clip), 390);
        let shifted = |offset| clip.as_ref().clone().with_source_offset(Samples(offset));
        assert_eq!(ctl.audio_clip_frames(&shifted(0)?), 391);
        // 191600 × 44100 / 48000 = 176032.5, rounded up to 176033.
        assert_eq!(ctl.audio_clip_frames(&shifted(191600)?), 367);
        let window = |clip: &Clip| ctl.audio_window(clip).unwrap();
        assert_eq!(
            window(clip),
            AudioWindow {
                offset: 176010,
                played: 390,
                silent: 1
            }
        );
        let (l, r) = ctl.preview_split(clip.id(), 19)?;
        assert_eq!(
            window(&l),
            AudioWindow {
                offset: 176010,
                played: 46,
                silent: 0
            }
        );
        assert_eq!(
            window(&r),
            AudioWindow {
                offset: 176055,
                played: 345,
                silent: 0
            }
        );
        assert_eq!(window(&l).splice_delta(window(&r)), Some(-1));
        // Only tick 18 is aligned. Later cuts would repeat a frame;
        // an aligned offset beyond the file cannot be offered either.
        let only = [Some(18), None, Some(18), Some(18)];
        assert_eq!(ctl.split_options(clip, 18).conflict, None);
        assert_eq!(
            ctl.split_options(clip, 19).conflict,
            Some(SplitConflict {
                rate: 44_100,
                delta: Some(-1)
            })
        );
        assert_eq!(
            ctl.split_options(&shifted(192000)?, 19).conflict,
            Some(SplitConflict {
                rate: 44_100,
                delta: None
            })
        );
        assert_eq!(ctl.split_candidates(clip, 19), only);
        assert_eq!(ctl.split_candidates(clip, 33), only);
        assert_eq!(ctl.split_candidates(&shifted(192000)?, 19), [None; 4]);
        let protected = shifted(191575)?.with_fades(Ticks(2), Ticks(1), FadeShape::Linear)?;
        assert_eq!(
            ctl.split_candidates(&protected, 19),
            [Some(18), None, Some(18), None]
        );
        assert_eq!(
            ctl.split_candidates(&shifted(0)?, 19),
            [Some(18), Some(20), Some(19), Some(19)]
        );
        let (l, r) = ctl.preview_split(clip.id(), 18)?;
        assert_eq!(window(&l).splice_delta(window(&r)), Some(0));
        assert_eq!(window(&r).silent, 1);
        assert_eq!(window(&l).splice_delta(window(&shifted(192000)?)), None);
        // At tick 17 the left half ends at 390. A 16-tick native
        // offset is 400 frames, which converts to 368 instead of 367.
        let left = shifted(0)?.with_start(Ticks(1))?.with_length(Ticks(16))?;
        assert_eq!(window(&left).splice_delta(window(&shifted(400)?)), Some(1));
        Ok(())
    }

    #[test]
    fn placement_fades_and_tracks_round_trip() -> Result<()> {
        let (_folder, mut ctl, id) = open(|_| {})?;
        let source = ctl.project().tracks()[0].id();
        ctl.move_clip(id, 480)?;
        ctl.trim_clip(id, TrimEdge::Start, 960)?;
        ctl.trim_clip(id, TrimEdge::End, -480)?;
        ctl.set_fade(id, 120, 240, FadeShape::EqualPower)?;
        let right = ctl.split_clip(id, 2400)?;
        let added = ctl.add_track(" New ")?;
        ctl.reorder_track(added, 0)?;
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().tracks()[0].id(), source);
        assert!(ctl.redo()?);
        let copy = DocumentController::open(ctl.save_copy()?, true)?;
        let tracks = copy.project().tracks();
        assert_eq!(tracks[0].id(), added);
        assert_eq!(tracks[0].name(), "New");
        assert_eq!(tracks[1].id(), source);
        let left = tracks[1].clip(id).unwrap();
        let right = tracks[1].clip(right).unwrap();
        assert_eq!((left.start(), left.end()), (Ticks(1440), Ticks(2400)));
        assert_eq!((right.start(), right.end()), (Ticks(2400), Ticks(7680)));
        assert_eq!(left.source_offset(), Samples(24_000));
        assert_eq!(right.source_offset(), Samples(48_000));
        assert_eq!((left.fade_in(), left.fade_out()), (Ticks(120), Ticks(0)));
        assert_eq!((right.fade_in(), right.fade_out()), (Ticks(0), Ticks(240)));
        assert_eq!(right.fade_shape(), FadeShape::EqualPower);
        Ok(())
    }

    #[test]
    fn slip_stays_inside_material_and_commits_one_undo() -> Result<()> {
        let (_folder, mut ctl, id) = open(|_| {})?;
        // The fixture clip exactly consumes its 192000-frame media: no room.
        assert!(ctl.slip_clip(id, 960).is_err(), "no later material");
        assert!(
            ctl.slip_clip(id, -960).is_err(),
            "already at the first frame"
        );
        assert!(!ctl.undo_stack().can_undo(), "rejected slips write nothing");

        // Trimming to half length opens exactly half the media as slip room.
        ctl.trim_clip(id, TrimEdge::End, -3840)?;
        let before_slips = ctl.undo_stack().undo_len();
        ctl.slip_clip(id, 1920)?;
        let clip = ctl.project().tracks()[0].clip(id).unwrap().clone();
        assert_eq!(clip.source_offset(), Samples(48_000));
        assert_eq!((clip.start(), clip.length()), (Ticks(0), Ticks(3840)));

        // The window end lands exactly on the last frame — inclusive bound —
        // and one tick further must fail rather than clamp silently.
        assert!(ctl.slip_clip(id, 1921).is_err());
        ctl.slip_clip(id, 1920)?;
        let clip = ctl.project().tracks()[0].clip(id).unwrap().clone();
        assert_eq!(clip.source_offset(), Samples(96_000));
        assert!(
            ctl.slip_clip(id, 1).is_err(),
            "the end of material stops the window"
        );

        // Slipping back lands exactly on the first frame and no further.
        ctl.slip_clip(id, -3840)?;
        assert_eq!(
            ctl.project().tracks()[0].clip(id).unwrap().source_offset(),
            Samples(0)
        );
        assert!(
            ctl.slip_clip(id, -1).is_err(),
            "the offset never goes negative"
        );
        assert_eq!(
            ctl.undo_stack().undo_len(),
            before_slips + 3,
            "each successful slip is exactly one undo entry"
        );
        assert!(ctl.undo()?);
        assert_eq!(
            ctl.project().tracks()[0].clip(id).unwrap().source_offset(),
            Samples(96_000),
            "one undo reverts exactly one slip"
        );
        Ok(())
    }

    #[test]
    fn duplicate_trimmed_faded_clip_uses_next_free_space_and_preserves_source() -> Result<()> {
        let (folder, mut ctl, id) = open(|_| {})?;
        let before = ctl.project().clone();
        let undo = ctl.undo_stack().undo_len();
        let source = before.tracks()[0].clip(id).unwrap().clone();
        let media = before.media()[&source.media()].clone();
        let digest = media.content_hash().clone();
        let media_path = folder.0.join(media.path_absolute());
        assert_eq!(
            rizz_media::to_hex(&rizz_media::hash_file(&media_path)?),
            digest.clone()
        );

        // The untrimmed copy cannot use the normal destination because the
        // adjacent clip occupies it exactly. It moves beyond that clip as one
        // atomic edit, then undo restores the fixture for the trimmed-copy
        // render oracle below.
        let shifted = ctl.duplicate_clip(id)?;
        let lane = ctl.project().tracks()[0].clone();
        let copy = lane.clip(shifted).unwrap();
        let adjacent = lane
            .clips()
            .iter()
            .find(|clip| clip.id() != id && clip.id() != shifted)
            .unwrap();
        assert_eq!(copy.start(), adjacent.end());
        assert_eq!((copy.start(), copy.end()), (Ticks(15360), Ticks(23040)));
        assert_eq!(ctl.undo_stack().undo_len(), undo + 1);
        assert_eq!(ctl.project().tracks()[0].clips().len(), 3);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let reopened_copy = reopened.project().tracks()[0].clip(shifted).unwrap();
        assert_eq!(
            (reopened_copy.start(), reopened_copy.end()),
            (Ticks(15360), Ticks(23040))
        );
        assert_eq!(reopened_copy.media(), copy.media());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.undo_stack().undo_len(), undo);
        assert_eq!(ctl.project().tracks()[0].clips().len(), 2);

        ctl.trim_clip(id, TrimEdge::End, -3840)?;
        ctl.set_fade(id, 120, 240, FadeShape::EqualPower)?;
        let ready = ctl.project().clone();
        let trimmed = ready.tracks()[0].clip(id).unwrap().clone();
        let reference = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
        let duplicate = ctl.duplicate_clip(id)?;
        let duplicated = ctl.project().clone();
        let lane = duplicated.tracks()[0].clone();
        let copy = lane.clip(duplicate).unwrap().clone();
        let original = lane.clip(id).unwrap().clone();
        let adjacent = lane
            .clips()
            .iter()
            .find(|c| c.id() != id && c.id() != duplicate)
            .unwrap();
        assert_eq!(copy.start(), Ticks(3840));
        assert_eq!(copy.end(), adjacent.start());
        assert_eq!(copy.media(), original.media());
        assert_eq!(copy.source_offset(), original.source_offset());
        assert_eq!(copy.fade_in(), original.fade_in());
        assert_eq!(copy.fade_out(), original.fade_out());
        assert_eq!(copy.fade_shape(), original.fade_shape());
        assert_eq!(trimmed.source_offset(), original.source_offset());
        assert_eq!(duplicated.media()[&copy.media()].content_hash(), &digest);
        assert_eq!(
            rizz_media::to_hex(&rizz_media::hash_file(&media_path)?),
            digest,
            "duplication must not rewrite shared source media"
        );

        assert!(ctl.undo()?);
        assert!(
            Arc::ptr_eq(ctl.project(), &ready),
            "one undo removes only the duplicate"
        );
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &duplicated));
        let rendered = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
        let segment = ctl.audio.map.ticks_to_samples(Ticks(3840)).get() as usize;
        assert_eq!(reference.sample_rate(), rendered.sample_rate());
        for ch in 0..reference.channels().len() {
            let before = reference.channel(ch);
            let after = rendered.channel(ch);
            assert_eq!(
                after[..segment],
                before[..segment],
                "original region changed"
            );
            assert_eq!(
                after[segment..segment * 2],
                before[..segment],
                "duplicate is not an exact aligned repeat, fades included"
            );
            assert_eq!(
                after[segment * 2..],
                before[segment * 2..],
                "adjacent clip changed"
            );
        }
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let lane = reopened.project().tracks()[0].clone();
        let copy = lane.clip(duplicate).unwrap();
        let original = lane.clip(id).unwrap();
        assert_eq!((copy.start(), copy.end()), (Ticks(3840), Ticks(7680)));
        assert_eq!(copy.source_offset(), original.source_offset());
        assert_eq!(
            (copy.fade_in(), copy.fade_out(), copy.fade_shape()),
            (
                original.fade_in(),
                original.fade_out(),
                original.fade_shape()
            )
        );

        // Metadata is independent despite sharing the same media digest.
        ctl.set_fade(duplicate, 40, 80, FadeShape::Linear)?;
        let lane = ctl.project().tracks()[0].clone();
        assert_eq!(
            (
                lane.clip(id).unwrap().fade_in(),
                lane.clip(id).unwrap().fade_out()
            ),
            (Ticks(120), Ticks(240))
        );
        assert_eq!(
            (
                lane.clip(duplicate).unwrap().fade_in(),
                lane.clip(duplicate).unwrap().fade_out(),
                lane.clip(duplicate).unwrap().fade_shape()
            ),
            (Ticks(40), Ticks(80), FadeShape::Linear)
        );
        Ok(())
    }

    #[test]
    fn duplicate_selection_moves_beyond_an_unselected_boundary_overlap_atomically() -> Result<()> {
        let third = ClipId::new();
        let (_folder, mut ctl, first) = open(move |track| {
            let mut clip = track["clips"][1].clone();
            clip["id"] = json!(third.to_string());
            clip["start_ticks"] = json!(15360);
            track["clips"].as_array_mut().unwrap().push(clip);
        })?;
        let before = ctl.project().clone();
        let second = before.tracks()[0].clips()[1].id();
        let undo = ctl.undo_stack().undo_len();
        let copies = ctl.duplicate_selection_ids(&[first, second])?;
        assert_eq!(copies.len(), 2);
        assert_eq!(ctl.undo_stack().undo_len(), undo + 1);
        let lane = ctl.project().tracks()[0].clone();
        assert_eq!(lane.clips().len(), 5);
        assert_eq!(
            (
                lane.clip(copies[0]).unwrap().start(),
                lane.clip(copies[0]).unwrap().end()
            ),
            (Ticks(23040), Ticks(30720))
        );
        assert_eq!(
            (
                lane.clip(copies[1]).unwrap().start(),
                lane.clip(copies[1]).unwrap().end()
            ),
            (Ticks(30720), Ticks(38400))
        );
        assert_eq!(lane.clip(third).unwrap().end(), Ticks(23040));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.undo_stack().undo_len(), undo);
        assert_eq!(ctl.project().tracks()[0].clips().len(), 3);
        Ok(())
    }

    #[test]
    fn duplicate_without_representable_free_space_refuses_atomically() -> Result<()> {
        let (_folder, mut ctl, _) = open(|track| {
            // The selected clip exactly contacts a blocker whose end leaves
            // fewer than 100 ticks of representable timeline after it.
            track["clips"][0]["start_ticks"] = json!(i64::MAX - 20_000);
            track["clips"][0]["length_ticks"] = json!(100);
            track["clips"][1]["start_ticks"] = json!(i64::MAX - 19_900);
            track["clips"][1]["length_ticks"] = json!(19_850);
        })?;
        let first = ctl.project().tracks()[0]
            .clips()
            .iter()
            .find(|clip| clip.start() == Ticks(i64::MAX - 20_000))
            .expect("upper timeline clip")
            .id();
        let before = ctl.project().clone();
        let lane = before.tracks()[0].clone();
        let clips: Vec<_> = lane.clips().to_vec();
        let undo = ctl.undo_stack().undo_len();
        let redo = ctl.undo_stack().redo_len();
        let revision = ctl.document_revision();

        let error = ctl
            .duplicate_clip(first)
            .expect_err("a copy past the representable timeline must refuse");
        assert!(
            error
                .to_string()
                .contains("duplicating selection has no legal placement"),
            "{error:#}"
        );
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.undo_stack().undo_len(), undo);
        assert_eq!(ctl.undo_stack().redo_len(), redo);
        assert_eq!(ctl.document_revision(), revision);
        let after = &ctl.project().tracks()[0];
        assert!(Arc::ptr_eq(&lane, after));
        assert_eq!(after.clips().len(), clips.len());
        for (before, after) in clips.iter().zip(after.clips()) {
            assert!(Arc::ptr_eq(before, after));
            assert_eq!(before.id(), after.id());
            assert_eq!(before.start(), after.start());
            assert_eq!(before.end(), after.end());
        }
        assert!(!ctl.undo()?);
        Ok(())
    }

    #[test]
    fn duplicate_preserves_untouched_track_allocations() -> Result<()> {
        let (_folder, mut ctl, first) = open(|_| {})?;
        let empty = ctl.add_track("Strings draft owner")?;
        assert_ne!(empty, ctl.project().tracks()[0].id());
        let untouched = ctl.project().tracks()[1].clone();
        let edited = ctl.project().tracks()[0].clone();

        ctl.duplicate_clip(first)?;

        assert!(
            Arc::ptr_eq(&untouched, &ctl.project().tracks()[1]),
            "duplicating another track must retain an empty draft owner's track allocation"
        );
        assert!(!Arc::ptr_eq(&edited, &ctl.project().tracks()[0]));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&edited, &ctl.project().tracks()[0]));
        Ok(())
    }

    #[test]
    fn duplicate_multitrack_selection_shifts_as_one_group_to_next_free_space() -> Result<()> {
        let (_folder, mut ctl, first) = open(|_| {})?;
        let second = ctl.project().tracks()[0].clips()[1].id();
        let lane = ctl.add_track("Second")?;
        ctl.move_clip_to(second, -7680, Some(lane))?;
        let blocker = ctl.append_midi(lane)?;
        assert_eq!(
            ctl.project().tracks()[1].clip(blocker).unwrap().start(),
            Ticks(7680)
        );

        let before = ctl.project().clone();
        let undo = ctl.undo_stack().undo_len();
        let copies = ctl.duplicate_selection_ids(&[first, second])?;
        assert_eq!(copies.len(), 2);
        assert_eq!(ctl.undo_stack().undo_len(), undo + 1);
        let first_copy = ctl.project().tracks()[0].clip(copies[0]).unwrap();
        let second_copy = ctl.project().tracks()[1].clip(copies[1]).unwrap();
        let blocker_end = ctl.project().tracks()[1].clip(blocker).unwrap().end();
        assert_eq!(first_copy.start(), second_copy.start());
        assert_eq!(first_copy.start(), blocker_end);
        assert_eq!(first_copy.end(), first_copy.start() + Ticks(7680));
        assert_eq!(second_copy.end(), second_copy.start() + Ticks(7680));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.undo_stack().undo_len(), undo);
        assert_eq!(ctl.project().tracks()[0].clips().len(), 1);
        assert_eq!(ctl.project().tracks()[1].clips().len(), 2);
        Ok(())
    }

    #[test]
    fn duplicate_dense_nested_selection_contacts_or_shifts_the_whole_group() -> Result<()> {
        let (_folder, mut ctl, _) = open_project(|project| {
            let template_track = project["tracks"][0].clone();
            let template_clip = template_track["clips"][0].clone();
            let lengths = [
                vec![480; 16],
                vec![960; 8],
                (0..8).flat_map(|_| [240, 720]).collect::<Vec<_>>(),
            ];
            let mut tracks = Vec::new();
            for (lane, lengths) in lengths.into_iter().enumerate() {
                let mut track = template_track.clone();
                track["id"] = json!(TrackId::new().to_string());
                track["name"] = json!(format!("Dense {lane}"));
                let mut clips = Vec::new();
                let mut start = 0;
                for length in lengths {
                    let mut clip = template_clip.clone();
                    clip["id"] = json!(ClipId::new().to_string());
                    clip["start_ticks"] = json!(start);
                    clip["length_ticks"] = json!(length);
                    clips.push(clip);
                    start += length;
                }
                assert_eq!(start, 7680);
                let mut witness = template_clip.clone();
                witness["id"] = json!(ClipId::new().to_string());
                witness["start_ticks"] = json!(15360);
                witness["length_ticks"] = json!(240);
                clips.push(witness);
                track["clips"] = json!(clips);
                tracks.push(track);
            }
            project["tracks"] = json!(tracks);
        })?;
        let before = ctl.project().clone();
        let mut witnesses = Vec::new();
        let mut ids = Vec::new();
        let mut original_starts = std::collections::HashMap::new();
        for track in before.tracks() {
            let split = track.clips().len() - 1;
            for clip in &track.clips()[..split] {
                ids.push(clip.id());
                original_starts.insert(clip.id(), clip.start().get());
            }
            witnesses.push(track.clips()[split].id());
        }
        assert_eq!(ids.len(), 40);
        let undo = ctl.undo_stack().undo_len();

        let copies = ctl.duplicate_selection_ids(&ids)?;
        assert_eq!(copies.len(), ids.len());
        assert_eq!(ctl.undo_stack().undo_len(), undo + 1);
        for (&id, &copy) in ids.iter().zip(&copies) {
            let clip = ctl
                .project()
                .tracks()
                .iter()
                .find_map(|track| track.clip(copy))
                .expect("dense copy");
            assert_eq!(clip.start().get(), original_starts[&id] + 7680);
        }
        for (lane, track) in ctl.project().tracks().iter().enumerate() {
            let witness = track.clip(witnesses[lane]).unwrap();
            assert_eq!(witness.start(), Ticks(15360));
            assert!(
                track
                    .clips()
                    .iter()
                    .any(|clip| clip.start() >= Ticks(7680) && clip.end() == witness.start()),
                "lane {lane} copy exactly contacts its witness"
            );
        }
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));

        ctl.move_clip(witnesses[2], -1)?;
        let moved = ctl.project().clone();
        let moved_undo = ctl.undo_stack().undo_len();
        let copies = ctl.duplicate_selection_ids(&ids)?;
        assert_eq!(copies.len(), ids.len());
        assert_eq!(ctl.undo_stack().undo_len(), moved_undo + 1);
        for (&id, &copy) in ids.iter().zip(&copies) {
            let clip = ctl
                .project()
                .tracks()
                .iter()
                .find_map(|track| track.clip(copy))
                .expect("shifted dense copy");
            assert_eq!(
                clip.start().get(),
                original_starts[&id] + 15600,
                "one tick on the final lane moves every lane as one group"
            );
        }
        for (lane, track) in ctl.project().tracks().iter().enumerate() {
            let witness = track.clip(witnesses[lane]).unwrap();
            for &copy in &copies {
                if let Some(clip) = track.clip(copy) {
                    assert!(
                        clip.end() <= witness.start() || clip.start() >= witness.end(),
                        "lane {lane} copy {:?} overlaps witness {:?}",
                        clip.start()..clip.end(),
                        witness.start()..witness.end()
                    );
                }
            }
            if lane < 2 {
                assert!(
                    track.clips().iter().any(|clip| {
                        clip.start() >= Ticks(7680) && clip.start() == witness.end()
                    }),
                    "unmoved lane {lane} has exact contact at the witness end"
                );
            } else {
                assert!(
                    track
                        .clips()
                        .iter()
                        .any(|clip| { clip.start() == witness.end() + Ticks(1) }),
                    "the moved final lane keeps only its one-tick clearance"
                );
            }
        }
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &moved));
        assert_eq!(ctl.undo_stack().undo_len(), moved_undo);
        Ok(())
    }

    #[test]
    fn duplicate_whole_adjacent_selection_copies_after_the_span() -> Result<()> {
        let (_folder, mut ctl, first) = open(|_| {})?;
        let second = ctl.project().tracks()[0].clips()[1].id();
        let before = ctl.undo_stack().undo_len();
        let copies = ctl.duplicate_selection_ids(&[first, second])?;
        assert_eq!(copies.len(), 2);
        let lane = ctl.project().tracks()[0].clone();
        assert_eq!(
            (
                lane.clip(copies[0]).unwrap().start(),
                lane.clip(copies[0]).unwrap().end()
            ),
            (Ticks(15360), Ticks(23040))
        );
        assert_eq!(
            (
                lane.clip(copies[1]).unwrap().start(),
                lane.clip(copies[1]).unwrap().end()
            ),
            (Ticks(23040), Ticks(30720))
        );
        assert_eq!(ctl.undo_stack().undo_len(), before + 1);
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().tracks()[0].clips().len(), 2);
        Ok(())
    }

    #[test]
    fn musical_copy_split_delete_and_undo_keep_embedded_recipes() -> Result<()> {
        let (_folder, mut ctl, id) = open(|track| {
            track["clips"] = json!([track["clips"][0]]);
            let clip = &mut track["clips"][0];
            clip["future"] = json!({"nested":[false, 7]});
            clip["org.rizzdaw.pattern"] = json!({
                "version": 1, "instrument": "synth",
                "midi": {"version":1,"bars":2,"root":0,"scale":"Major","step":240,
                    "tone":"Silk","notes":[{"start":0,"key":60,"duration":960,"velocity":88}]}
            });
        })?;
        let original = ctl.project().clone();
        let legacy = ctl.extensions().clone();
        let duplicate = ctl.duplicate_clip(id)?;
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &original));
        assert!(ctl.redo()?);
        let right = ctl.split_clip(duplicate, 8640)?;
        ctl.delete_clip(id)?;
        let deleted = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(!deleted.extensions().clips.contains_key(&id));
        assert!(ctl.undo()?);
        assert_eq!(ctl.extensions(), &legacy);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let track = &reopened.project().tracks()[0];
        assert_eq!(track.clip(duplicate).unwrap().start(), Ticks(7680));
        assert_eq!(track.clip(right).unwrap().source_offset(), Samples(24_000));
        for key in [id, duplicate, right] {
            assert_eq!(reopened.extensions().clips[&key], legacy.clips[&id]);
        }
        assert_eq!(reopened.project().passthrough(), original.passthrough());
        Ok(())
    }

    #[test]
    fn rejected_and_equal_requests_preserve_redo() -> Result<()> {
        let (_folder, mut ctl, id) = open(|_| {})?;
        let before = ctl.project().clone();
        let track = before.tracks()[0].id();
        ctl.move_clip(id, 240)?;
        assert!(ctl.undo()?);
        assert!(ctl.move_clip(id, -1).is_err());
        assert!(ctl.move_clip(id, i64::MAX).is_err());
        assert!(ctl.trim_clip(id, TrimEdge::End, i64::MAX).is_err());
        assert!(ctl.trim_clip(id, TrimEdge::Start, -1).is_err());
        assert!(ctl.split_clip(id, 7680).is_err());
        assert!(ctl.set_fade(id, 7680, 1, FadeShape::Linear).is_err());
        assert!(ctl.delete_clip(ClipId::new()).is_err());
        assert!(ctl.reorder_track(track, 1).is_err());
        assert!(ctl.add_track("  ").is_err());
        ctl.move_clip(id, 0)?;
        ctl.trim_clip(id, TrimEdge::End, 0)?;
        ctl.set_fade(id, 0, 0, FadeShape::Linear)?;
        ctl.reorder_track(track, 0)?;
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(ctl.redo()?);
        Ok(())
    }

    #[test]
    fn frozen_sibling_locks_the_track_even_for_equal_requests() -> Result<()> {
        let (_folder, mut ctl, id) = open(|t| t["clips"][1]["org.rizzdaw.freeze"] = json!({}))?;
        let track = ctl.project().tracks()[0].id();
        assert!(ctl.move_clip(id, 0).is_err());
        assert!(ctl.trim_clip(id, TrimEdge::Start, 0).is_err());
        assert!(ctl.set_fade(id, 0, 0, FadeShape::Linear).is_err());
        assert!(ctl.split_clip(id, 960).is_err());
        assert!(ctl.duplicate_clip(id).is_err());
        assert!(ctl.delete_clip(id).is_err());
        assert!(ctl.reorder_track(track, 0).is_err());
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }

    #[test]
    fn locked_clip_and_pair_owned_by_a_neighbor_are_protected() -> Result<()> {
        let (_folder, mut ctl, id) = open(|t| {
            t["clips"][1]["locked"] = json!(true);
            t["clips"][1]["org.rizzdaw.crossfade.v1"] = t["clips"][0]["id"].clone();
        })?;
        let other = ctl.project().tracks()[0].clips()[1].id();
        assert!(ctl.set_fade(other, 120, 120, FadeShape::Linear).is_err());
        assert!(ctl.move_clip(id, 120).is_err());
        assert!(ctl.move_selection(&[id, other].into(), 120, 0).is_err());
        assert!(ctl.delete_clip(id).is_err());
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }

    #[test]
    fn side_map_only_pair_blocks_moving_the_other_clip() -> Result<()> {
        let (_folder, mut ctl, a) = open(|_| {})?;
        let b = ctl.project().tracks()[0].clips()[1].id();
        ctl.extensions
            .clips
            .entry(b)
            .or_default()
            .insert("org.rizzdaw.crossfade.v1".into(), json!(a.to_string()));
        ctl.toggle_auto_crossfade();
        assert!(ctl.move_clip(a, 240).is_err());
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }

    #[test]
    fn linked_and_side_map_only_data_cannot_be_blindly_copied() -> Result<()> {
        let (_folder, mut ctl, id) = open(|track| {
            track["clips"][0]["org.rizzdaw.link"] = json!({"version":2});
        })?;
        assert!(ctl.duplicate_clip(id).is_err());
        assert!(ctl.split_clip(id, 960).is_err());
        let other = ctl.project().tracks()[0].clips()[1].id();
        ctl.extensions
            .clips
            .entry(other)
            .or_default()
            .insert("org.rizzdaw.pattern".into(), json!({"midi":{"notes":[]}}));
        assert!(ctl.duplicate_clip(other).is_err());
        assert!(ctl.delete_clip(other).is_err());
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }
}
