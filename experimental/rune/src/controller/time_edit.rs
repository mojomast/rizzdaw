//! Whole-timeline insert, delete and duplicate edits (U18 #148).
//!
//! One immutable candidate is built, validated and committed through
//! `audio.rebuild` followed by a single `history.push`. A plan cannot be
//! applied against a different revision because `apply_time_op` builds a fresh
//! candidate from the current snapshot before touching audio or history.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Context, Error, Result, bail, ensure};
use rizz_core::{
    Clip, ClipId, ConstantTempoMap, Document, Passthrough, Samples, Ticks, TimeMap, Track, TrackId,
};
use rizz_engine::automation::Lanes as EffectLanes;
use rizz_engine::forge_node::lanes::{
    KEY as FORGE_KEY, Lane as ForgeLane, Lanes as ForgeLanes, depth_slot,
};
use rizz_engine::mix::v2;
use rizz_engine::rack::macro_lanes::{self, Lanes as MacroLanes};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::DocumentController;

const EFFECT_KEY: &str = "org.rizzdaw.effect-lanes";
const MIX_KEY: &str = "org.rizzdaw.mix";
const MODULATORS_KEY: &str = "org.rizzdaw.modulators";
const SECTIONS_KEY: &str = "org.rizzdaw.sections";
const LINK_KEY: &str = "org.rizzdaw.link";
const COMP_KEY: &str = "org.rizzdaw.comp.v1";
const XFADE_KEY: &str = "org.rizzdaw.crossfade.v1";
const LOCK_KEYS: [&str; 2] = ["locked", "org.rizzdaw.locked"];
const LAST_SECTION_TICK: i64 = 1_000_000 * 3840;
const MAX_SECTION_CUES: usize = 2048;
const SECTION_LABEL_LIMIT: usize = 64;
const SECTION_COLORS: usize = 12;

/// Whole-timeline edit shared by clips, automation, cues/sections and loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeOp {
    /// Insert `len` empty ticks at `at`, shifting later content.
    Insert { at: i64, len: i64 },
    /// Delete `[at, at + len)`, closing the gap and trimming crossing content.
    Delete { at: i64, len: i64 },
    /// Duplicate `[start, end)` immediately after `end`.
    Duplicate { start: i64, end: i64 },
}

impl TimeOp {
    /// Undo label for the single history entry.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Insert { .. } => "Insert bars",
            Self::Delete { .. } => "Delete bars",
            Self::Duplicate { .. } => "Duplicate section",
        }
    }

    /// Validate pure range arguments before any planning work.
    ///
    /// # Errors
    /// Returns a reason for negative starts, non-positive lengths, empty or
    /// reversed duplicate ranges and overflowing ends.
    pub fn validate(self) -> std::result::Result<(), String> {
        match self {
            Self::Insert { at, len } | Self::Delete { at, len } => {
                if at < 0 {
                    return Err("Start tick must be nonnegative".into());
                }
                if len <= 0 {
                    return Err("Time length must be positive".into());
                }
                if at.checked_add(len).is_none() {
                    return Err("Timeline range out of range".into());
                }
            }
            Self::Duplicate { start, end } => {
                if start < 0 {
                    return Err("Start tick must be nonnegative".into());
                }
                if end <= start {
                    return Err("Duplicate range must end after its start".into());
                }
            }
        }
        Ok(())
    }
}

/// Read-only result of planning a [`TimeOp`] against one document revision.
#[derive(Debug)]
pub struct TimeOpPlan {
    op: TimeOp,
    revision: u64,
    changed: bool,
    next: Arc<Document>,
    retire_macro_mirrors: Vec<TrackId>,
}

impl TimeOpPlan {
    /// The planned operation.
    #[must_use]
    pub fn op(&self) -> TimeOp {
        self.op
    }

    /// Undo label for the operation.
    #[must_use]
    pub fn label(&self) -> &'static str {
        self.op.label()
    }

    /// Document revision the plan was built against.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Whether the operation would alter the document.
    #[must_use]
    pub fn is_noop(&self) -> bool {
        !self.changed
    }
}

impl DocumentController {
    /// Validate and build one candidate without touching audio, history,
    /// revision or dirty state.
    ///
    /// # Errors
    /// Rejects unsupported ranges, read-only projects, open gestures, pending
    /// plugin or Forge work, locked/frozen/incompatible material, malformed
    /// managed banks and any transform that would overflow or invalidate the
    /// document.
    pub fn plan_time_op(&self, op: TimeOp) -> Result<TimeOpPlan> {
        op.validate().map_err(Error::msg)?;
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.history.in_gesture(),
            "Finish the current gesture first"
        );
        ensure!(
            !self.plugin_changes_pending(),
            "Finish pending plugin edits first"
        );
        ensure!(
            self.forge_job.is_none(),
            "Another Forge print is still rendering"
        );
        let current = self.project().clone();
        self.preflight_time_op(&current)?;
        let (candidate, retire_macro_mirrors) = self.build_time_op(&current, op)?;
        let (next, changed, retire_macro_mirrors) = if candidate.as_ref() == current.as_ref() {
            (Arc::clone(&current), false, Vec::new())
        } else {
            (candidate, true, retire_macro_mirrors)
        };
        Ok(TimeOpPlan {
            op,
            revision: self.document_revision(),
            changed,
            next,
            retire_macro_mirrors,
        })
    }

    /// Apply a [`TimeOp`] as one validated engine rebuild and one history entry.
    ///
    /// # Errors
    /// Any rejection or failed rebuild leaves the document, undo/redo and
    /// loaded extensions untouched. A no-op succeeds without pushing history.
    pub fn apply_time_op(&mut self, op: TimeOp) -> Result<()> {
        let plan = self.plan_time_op(op)?;
        if !plan.changed {
            return self.audio.ensure_ready();
        }
        ensure!(
            plan.revision == self.document_revision(),
            "Project changed during time edit"
        );
        self.audio.rebuild(&plan.next)?;
        // Loaded extensions are a fallback for fields outside the snapshot.
        // Macro lanes remove their key when the final lane becomes empty, so
        // retire the loaded mirror only after engine admission. Undo restores
        // the full track payload.
        for id in &plan.retire_macro_mirrors {
            if let Some(fields) = self.extensions.tracks.get_mut(id) {
                fields.remove(macro_lanes::KEY);
            }
        }
        self.history.push(plan.op.label(), Arc::clone(&plan.next));
        Ok(())
    }

    fn preflight_time_op(&self, doc: &Document) -> Result<()> {
        for track in doc.tracks() {
            rizz_engine::freeze::ensure_editable(track).map_err(Error::msg)?;
            let fields = parse_fields(track.passthrough(), "track")?;
            let legacy = self.extensions.tracks.get(&track.id());
            check_legacy_metadata(&fields, legacy)?;
            check_locked(&fields, legacy, "Track")?;
            if fields.contains_key(MODULATORS_KEY)
                || legacy.is_some_and(|map| map.contains_key(MODULATORS_KEY))
            {
                bail!("Modulator timing is read-only for time edits");
            }
            if has_pair_marker(&fields) || legacy.is_some_and(has_pair_marker) {
                bail!("Resolve comps and crossfades before time edit");
            }
            for clip in track.clips() {
                let clip_fields = parse_fields(clip.passthrough(), "clip")?;
                let clip_legacy = self.extensions.clips.get(&clip.id());
                check_legacy_metadata(&clip_fields, clip_legacy)?;
                check_locked(&clip_fields, clip_legacy, "Clip")?;
                if clip_fields.contains_key(LINK_KEY)
                    || clip_legacy.is_some_and(|map| map.contains_key(LINK_KEY))
                {
                    bail!("Unlink clips before time edit");
                }
                if has_pair_marker(&clip_fields) || clip_legacy.is_some_and(has_pair_marker) {
                    bail!("Resolve comps and crossfades before time edit");
                }
            }
        }
        Ok(())
    }

    fn build_time_op(
        &self,
        doc: &Arc<Document>,
        op: TimeOp,
    ) -> Result<(Arc<Document>, Vec<TrackId>)> {
        let mut retire_macro_mirrors = Vec::new();
        let mut tracks = Vec::with_capacity(doc.tracks().len());
        for track in doc.tracks() {
            tracks.push(transform_track(doc, track, op, &mut retire_macro_mirrors)?);
        }
        let next = Arc::new(doc.as_ref().clone().with_tracks(tracks));
        let next = transform_loop(&next, op)?;
        let next = transform_sections(&next, op)?;
        let issues = rizz_core::validate::validate(&next);
        if let Some(issue) = issues
            .iter()
            .find(|issue| issue.severity == rizz_core::validate::Severity::Error)
        {
            bail!("Time edit would make the project invalid: {issue}");
        }
        if let Some((_, end)) = next.loop_range() {
            ensure!(
                self.audio.map.ticks_to_samples(end) < Samples(i64::MAX / 2),
                "Loop end out of range"
            );
        }
        for track in next.tracks() {
            for clip in track.clips() {
                self.validate_clip_bounds(next.as_ref(), clip)?;
            }
        }
        if next.as_ref() == doc.as_ref() {
            Ok((Arc::clone(doc), Vec::new()))
        } else {
            Ok((next, retire_macro_mirrors))
        }
    }

    fn validate_clip_bounds(&self, doc: &Document, clip: &Clip) -> Result<()> {
        let media = doc
            .media()
            .get(&clip.media())
            .context("Clip media is missing")?;
        let start = clip.start().get();
        let length = clip.length().get();
        let offset = clip.source_offset().get();
        ensure!(
            start >= 0 && length > 0 && offset >= 0,
            "Clip position out of range"
        );
        let end = start.checked_add(length).context("Clip end out of range")?;
        ensure!(
            self.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
            "Clip end out of range"
        );
        let native = ConstantTempoMap::new(doc.tempo(), media.native_rate()).map_err(Error::msg)?;
        let span = native.ticks_to_samples(clip.length()).get();
        ensure!(
            span >= 0 && offset.checked_add(span).is_some(),
            "Clip source range out of range"
        );
        let fade_in = clip.fade_in().get();
        let fade_out = clip.fade_out().get();
        ensure!(
            fade_in >= 0
                && fade_out >= 0
                && fade_in
                    .checked_add(fade_out)
                    .is_some_and(|sum| sum <= length),
            "Clip fades out of range"
        );
        Ok(())
    }
}

fn parse_fields(passthrough: &Passthrough, what: &str) -> Result<Map<String, Value>> {
    let text = passthrough.as_json().unwrap_or("{}");
    serde_json::from_str(text).with_context(|| format!("Invalid {what} metadata"))
}

fn check_legacy_metadata(
    embedded: &Map<String, Value>,
    legacy: Option<&Map<String, Value>>,
) -> Result<()> {
    if let Some(legacy) = legacy {
        ensure!(
            legacy.keys().all(|key| embedded.contains_key(key)),
            "Metadata outside the undo snapshot"
        );
    }
    Ok(())
}

fn check_locked(
    embedded: &Map<String, Value>,
    legacy: Option<&Map<String, Value>>,
    what: &str,
) -> Result<()> {
    for fields in std::iter::once(embedded).chain(legacy) {
        for key in LOCK_KEYS {
            if let Some(value) = fields.get(key) {
                let locked = value
                    .as_bool()
                    .with_context(|| format!("Unsupported {what} lock metadata"))?;
                ensure!(!locked, "{what} is locked");
            }
        }
    }
    Ok(())
}

fn has_pair_marker(fields: &Map<String, Value>) -> bool {
    [COMP_KEY, XFADE_KEY]
        .iter()
        .any(|key| fields.contains_key(*key))
}

fn plus(a: i64, b: i64) -> Result<i64> {
    a.checked_add(b)
        .filter(|value| *value >= 0)
        .context("Timeline position out of range")
}

fn minus(a: i64, b: i64) -> Result<i64> {
    a.checked_sub(b)
        .filter(|value| *value >= 0)
        .context("Timeline position out of range")
}

fn fresh_clip_id(used: &mut HashSet<ClipId>) -> ClipId {
    loop {
        let id = ClipId::new();
        if used.insert(id) {
            return id;
        }
    }
}

fn retime_clip(
    clip: &Clip,
    id: ClipId,
    start: i64,
    length: i64,
    offset: i64,
    fade_in: i64,
    fade_out: i64,
) -> Result<Clip> {
    ensure!(start >= 0, "Clip start out of range");
    ensure!(length > 0, "Clip length out of range");
    ensure!(offset >= 0, "Clip source offset out of range");
    ensure!(
        fade_in >= 0
            && fade_out >= 0
            && fade_in
                .checked_add(fade_out)
                .is_some_and(|sum| sum <= length),
        "Clip fades out of range"
    );
    Ok(clip
        .clone()
        .with_id(id)
        .with_fades(Ticks::ZERO, Ticks::ZERO, clip.fade_shape())?
        .with_start(Ticks(start))?
        .with_length(Ticks(length))?
        .with_source_offset(Samples(offset))?
        .with_fades(Ticks(fade_in), Ticks(fade_out), clip.fade_shape())?)
}

fn fragment_clip(
    doc: &Document,
    clip: &Clip,
    from: i64,
    to: i64,
    id: ClipId,
    start: i64,
) -> Result<Clip> {
    let clip_start = clip.start().get();
    let clip_end = clip_start
        .checked_add(clip.length().get())
        .context("Clip end out of range")?;
    ensure!(
        clip_start <= from && from < to && to <= clip_end,
        "Clip boundary out of range"
    );
    let media = doc
        .media()
        .get(&clip.media())
        .context("Clip media is missing")?;
    let native = ConstantTempoMap::new(doc.tempo(), media.native_rate()).map_err(Error::msg)?;
    let prefix_ticks = from
        .checked_sub(clip_start)
        .context("Clip offset out of range")?;
    let shift = native.ticks_to_samples(Ticks(prefix_ticks)).get();
    let offset = clip
        .source_offset()
        .get()
        .checked_add(shift)
        .context("Clip source offset out of range")?;
    let length = to.checked_sub(from).context("Clip length out of range")?;
    let fade_in = if from > clip_start {
        0
    } else {
        clip.fade_in().get().min(length)
    };
    let fade_out = if to < clip_end {
        0
    } else {
        clip.fade_out().get().min(length)
    };
    retime_clip(clip, id, start, length, offset, fade_in, fade_out)
}

fn transform_clips(doc: &Document, track: &Track, op: TimeOp) -> Result<Option<Vec<Arc<Clip>>>> {
    let mut used_ids: HashSet<ClipId> = doc
        .tracks()
        .iter()
        .flat_map(|lane| lane.clips().iter())
        .map(|clip| clip.id())
        .collect();
    let mut out = Vec::with_capacity(track.clips().len());
    let mut changed = false;
    for clip in track.clips() {
        let start = clip.start().get();
        let length = clip.length().get();
        let end = start.checked_add(length).context("Clip end out of range")?;
        match op {
            TimeOp::Insert { at, len } => {
                if end <= at {
                    out.push(Arc::clone(clip));
                } else if start >= at {
                    let moved = retime_clip(
                        clip,
                        clip.id(),
                        plus(start, len)?,
                        length,
                        clip.source_offset().get(),
                        clip.fade_in().get(),
                        clip.fade_out().get(),
                    )?;
                    out.push(Arc::new(moved));
                    changed = true;
                } else {
                    let left = fragment_clip(doc, clip, start, at, clip.id(), start)?;
                    let right_id = fresh_clip_id(&mut used_ids);
                    let right = fragment_clip(doc, clip, at, end, right_id, plus(at, len)?)?;
                    out.push(Arc::new(left));
                    out.push(Arc::new(right));
                    changed = true;
                }
            }
            TimeOp::Delete { at, len } => {
                let range_end = plus(at, len)?;
                if end <= at {
                    out.push(Arc::clone(clip));
                } else if start >= range_end {
                    let moved = retime_clip(
                        clip,
                        clip.id(),
                        minus(start, len)?,
                        length,
                        clip.source_offset().get(),
                        clip.fade_in().get(),
                        clip.fade_out().get(),
                    )?;
                    out.push(Arc::new(moved));
                    changed = true;
                } else if start >= at && end <= range_end {
                    changed = true;
                } else if start < at && end <= range_end {
                    let left = fragment_clip(doc, clip, start, at, clip.id(), start)?;
                    out.push(Arc::new(left));
                    changed = true;
                } else if start >= at {
                    let right = fragment_clip(doc, clip, range_end, end, clip.id(), at)?;
                    out.push(Arc::new(right));
                    changed = true;
                } else {
                    let left = fragment_clip(doc, clip, start, at, clip.id(), start)?;
                    let right_id = fresh_clip_id(&mut used_ids);
                    let right = fragment_clip(doc, clip, range_end, end, right_id, at)?;
                    out.push(Arc::new(left));
                    out.push(Arc::new(right));
                    changed = true;
                }
            }
            TimeOp::Duplicate {
                start: range_start,
                end: range_end,
            } => {
                let len = range_end
                    .checked_sub(range_start)
                    .context("Invalid duplicate range")?;
                if end <= range_start {
                    out.push(Arc::clone(clip));
                } else if start >= range_end {
                    let moved = retime_clip(
                        clip,
                        clip.id(),
                        plus(start, len)?,
                        length,
                        clip.source_offset().get(),
                        clip.fade_in().get(),
                        clip.fade_out().get(),
                    )?;
                    out.push(Arc::new(moved));
                    changed = true;
                } else {
                    if end > range_end {
                        let left = fragment_clip(doc, clip, start, range_end, clip.id(), start)?;
                        let right_id = fresh_clip_id(&mut used_ids);
                        let right = fragment_clip(
                            doc,
                            clip,
                            range_end,
                            end,
                            right_id,
                            plus(range_end, len)?,
                        )?;
                        out.push(Arc::new(left));
                        out.push(Arc::new(right));
                    } else {
                        out.push(Arc::clone(clip));
                    }
                    let copy_from = start.max(range_start);
                    let copy_to = end.min(range_end);
                    if copy_from < copy_to {
                        let copy_id = fresh_clip_id(&mut used_ids);
                        let copy = fragment_clip(
                            doc,
                            clip,
                            copy_from,
                            copy_to,
                            copy_id,
                            plus(copy_from, len)?,
                        )?;
                        out.push(Arc::new(copy));
                    }
                    changed = true;
                }
            }
        }
    }
    Ok(changed.then_some(out))
}

fn transform_track(
    doc: &Document,
    track: &Arc<Track>,
    op: TimeOp,
    retire_macro_mirrors: &mut Vec<TrackId>,
) -> Result<Arc<Track>> {
    let mut next = track.as_ref().clone();
    let mut changed = false;
    if let Some(clips) = transform_clips(doc, track.as_ref(), op)? {
        next = next.with_clips(clips);
        changed = true;
    }
    if let Some(payload) = transform_effect_lanes(&next, op)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    if let Some(payload) = transform_mix(&next, op)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    if let Some((payload, emptied)) = transform_macro_lanes(&next, op)? {
        next = next.with_passthrough(payload);
        changed = true;
        if emptied {
            retire_macro_mirrors.push(track.id());
        }
    }
    if let Some(payload) = transform_forge_lanes(&next, op)? {
        next = next.with_passthrough(payload);
        changed = true;
    }
    Ok(if changed {
        Arc::new(next)
    } else {
        Arc::clone(track)
    })
}

fn transform_points<T: Clone>(
    points: &[T],
    op: TimeOp,
    tick: impl Fn(&T) -> i64,
    mut set_tick: impl FnMut(&mut T, i64),
) -> Result<Vec<T>> {
    match op {
        TimeOp::Insert { at, len } => {
            let mut out = Vec::with_capacity(points.len());
            for point in points {
                let at_tick = tick(point);
                if at_tick >= at {
                    let mut next = point.clone();
                    set_tick(&mut next, plus(at_tick, len)?);
                    out.push(next);
                } else {
                    out.push(point.clone());
                }
            }
            Ok(out)
        }
        TimeOp::Delete { at, len } => {
            let range_end = plus(at, len)?;
            let mut out = Vec::with_capacity(points.len());
            for point in points {
                let at_tick = tick(point);
                if at_tick < at {
                    out.push(point.clone());
                } else if at_tick >= range_end {
                    let mut next = point.clone();
                    set_tick(&mut next, minus(at_tick, len)?);
                    out.push(next);
                }
            }
            Ok(out)
        }
        TimeOp::Duplicate { start, end } => {
            let len = end.checked_sub(start).context("Invalid duplicate range")?;
            let mut originals = Vec::with_capacity(points.len());
            let mut moved = Vec::with_capacity(points.len());
            for point in points {
                let at_tick = tick(point);
                if at_tick < end {
                    originals.push(point.clone());
                    if at_tick >= start {
                        let mut copy = point.clone();
                        set_tick(&mut copy, plus(at_tick, len)?);
                        moved.push(copy);
                    }
                } else {
                    let mut next = point.clone();
                    set_tick(&mut next, plus(at_tick, len)?);
                    moved.push(next);
                }
            }
            originals.extend(moved);
            Ok(originals)
        }
    }
}

fn transform_effect_lanes(track: &Track, op: TimeOp) -> Result<Option<Passthrough>> {
    let fields = parse_fields(track.passthrough(), "track")?;
    if !fields.contains_key(EFFECT_KEY) {
        return Ok(None);
    }
    let mut lanes = EffectLanes::read(track).map_err(Error::msg)?;
    let before = lanes.clone();
    for lane in &mut lanes.lanes {
        lane.points = transform_points(
            &lane.points,
            op,
            |point| point.tick,
            |point, tick| {
                point.tick = tick;
            },
        )?;
    }
    lanes.lanes.retain(|lane| !lane.points.is_empty());
    if lanes == before {
        return Ok(None);
    }
    let payload = lanes.apply(track).map_err(Error::msg)?;
    Ok(Some(payload))
}

fn transform_mix(track: &Track, op: TimeOp) -> Result<Option<Passthrough>> {
    let fields = parse_fields(track.passthrough(), "track")?;
    if !fields.contains_key(MIX_KEY) {
        return Ok(None);
    }
    let mut patch = v2::Patch::read(track).map_err(Error::msg)?;
    let before = patch.clone();
    patch.volume = transform_points(
        &patch.volume,
        op,
        |point| point.tick,
        |point, tick| {
            point.tick = tick;
        },
    )?;
    patch.pan = transform_points(
        &patch.pan,
        op,
        |point| point.tick,
        |point, tick| {
            point.tick = tick;
        },
    )?;
    patch.cutoff = transform_points(
        &patch.cutoff,
        op,
        |point| point.tick,
        |point, tick| {
            point.tick = tick;
        },
    )?;
    if patch == before {
        return Ok(None);
    }
    let next = patch.apply(track).map_err(Error::msg)?;
    Ok(Some(next.passthrough().clone()))
}

fn transform_macro_lanes(track: &Track, op: TimeOp) -> Result<Option<(Passthrough, bool)>> {
    let fields = parse_fields(track.passthrough(), "track")?;
    if !fields.contains_key(macro_lanes::KEY) {
        return Ok(None);
    }
    let mut lanes = MacroLanes::read(track).map_err(Error::msg)?;
    let before = lanes.clone();
    for lane in &mut lanes.lanes {
        lane.points = transform_points(
            &lane.points,
            op,
            |point| point.tick,
            |point, tick| {
                point.tick = tick;
            },
        )?;
    }
    lanes.lanes.retain(|lane| !lane.points.is_empty());
    if lanes == before {
        return Ok(None);
    }
    let emptied = lanes.lanes.is_empty();
    let payload = lanes.apply(track).map_err(Error::msg)?;
    Ok(Some((payload, emptied)))
}

fn transform_forge_lanes(track: &Track, op: TimeOp) -> Result<Option<Passthrough>> {
    let fields = parse_fields(track.passthrough(), "track")?;
    if !fields.contains_key(FORGE_KEY) {
        return Ok(None);
    }
    let mut lanes = ForgeLanes::read(track).map_err(Error::msg)?;
    let before = lanes.clone();
    let mut kept = Vec::with_capacity(before.lanes.len());
    let mut removed_depths = Vec::new();
    for lane in &before.lanes {
        let points = transform_points(
            &lane.points,
            op,
            |point| point.tick,
            |point, tick| point.tick = tick,
        )?;
        if points.is_empty() && depth_slot(&lane.target).is_some() {
            removed_depths.push(lane.target.clone());
        } else if !points.is_empty() {
            kept.push(ForgeLane {
                target: lane.target.clone(),
                points,
            });
        }
    }
    if !removed_depths.is_empty() {
        let instrument = track
            .native_instrument()
            .context("Matrix depth automation needs the Forge instrument")?;
        for target in &removed_depths {
            lanes
                .set_depth(instrument, target, Vec::new())
                .map_err(Error::msg)?;
        }
    }
    lanes.lanes = kept;
    if lanes == before {
        return Ok(None);
    }
    let payload = lanes.apply(track).map_err(Error::msg)?;
    Ok(Some(payload))
}

fn transform_loop(doc: &Arc<Document>, op: TimeOp) -> Result<Arc<Document>> {
    let Some((start, end)) = doc.loop_range() else {
        return Ok(Arc::clone(doc));
    };
    let (start, end) = (start.get(), end.get());
    let enabled = doc.loop_enabled();
    let (next_range, next_enabled) = match op {
        TimeOp::Insert { at, len } => {
            if end <= at {
                (Some((start, end)), enabled)
            } else if start >= at {
                (Some((plus(start, len)?, plus(end, len)?)), enabled)
            } else {
                (Some((start, plus(end, len)?)), enabled)
            }
        }
        TimeOp::Delete { at, len } => {
            let range_end = plus(at, len)?;
            if end <= at {
                (Some((start, end)), enabled)
            } else if start >= range_end {
                (Some((minus(start, len)?, minus(end, len)?)), enabled)
            } else if start >= at && end <= range_end {
                (None, false)
            } else {
                let next_start = if start >= at { at } else { start };
                let next_end = if end <= range_end {
                    at
                } else {
                    minus(end, len)?
                };
                ensure!(next_start < next_end, "Invalid loop after time edit");
                (Some((next_start, next_end)), enabled)
            }
        }
        TimeOp::Duplicate {
            start: range_start,
            end: range_end,
        } => {
            let len = range_end
                .checked_sub(range_start)
                .context("Invalid duplicate range")?;
            if end <= range_end {
                (Some((start, end)), enabled)
            } else if start >= range_end {
                (Some((plus(start, len)?, plus(end, len)?)), enabled)
            } else {
                (Some((start, plus(end, len)?)), enabled)
            }
        }
    };
    if next_range == Some((start, end)) && next_enabled == enabled {
        return Ok(Arc::clone(doc));
    }
    let range = next_range.map(|(start, end)| (Ticks(start), Ticks(end)));
    let updated = doc
        .as_ref()
        .clone()
        .with_loop(range, next_enabled)
        .map_err(|error| anyhow::anyhow!("Invalid loop after time edit: {error}"))?;
    Ok(Arc::new(updated))
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SectionCue {
    label: String,
    color: u8,
    start_ticks: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    end_ticks: Option<i64>,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SectionSheet {
    version: u32,
    cues: Vec<SectionCue>,
}

fn validate_section_cue(cue: &SectionCue) -> Result<()> {
    if cue.label.trim().is_empty()
        || cue.label.chars().any(char::is_control)
        || cue.label.chars().count() > SECTION_LABEL_LIMIT
    {
        bail!("Enter a label of 1–64 characters");
    }
    if usize::from(cue.color) >= SECTION_COLORS {
        bail!("Choose a palette color");
    }
    if !(0..=LAST_SECTION_TICK).contains(&cue.start_ticks) {
        bail!("Position outside the first million bars");
    }
    if let Some(end) = cue.end_ticks {
        ensure!(
            end <= LAST_SECTION_TICK,
            "Position outside the first million bars"
        );
        ensure!(end > cue.start_ticks, "End must be after start");
    }
    Ok(())
}

fn validate_sections(cues: &mut [SectionCue]) -> Result<()> {
    ensure!(
        cues.len() <= MAX_SECTION_CUES,
        "Limit of 2048 sections and markers reached"
    );
    cues.sort_by_key(|cue| (cue.start_ticks, cue.end_ticks));
    let mut last_end = 0_i64;
    let mut marker = None;
    for cue in &*cues {
        validate_section_cue(cue)?;
        if let Some(end) = cue.end_ticks {
            ensure!(cue.start_ticks >= last_end, "Sections cannot overlap");
            last_end = end;
        } else if marker == Some(cue.start_ticks) {
            bail!("There is already a marker here");
        } else {
            marker = Some(cue.start_ticks);
        }
    }
    Ok(())
}

fn transform_section_cues(cues: &[SectionCue], op: TimeOp) -> Result<Vec<SectionCue>> {
    let mut out = Vec::with_capacity(cues.len().saturating_mul(2));
    match op {
        TimeOp::Insert { at, len } => {
            for cue in cues {
                let mut next = cue.clone();
                match (next.end_ticks, next.start_ticks >= at) {
                    (Some(end), true) if end > at => {
                        next.start_ticks = plus(next.start_ticks, len)?;
                        next.end_ticks = Some(plus(end, len)?);
                    }
                    (Some(end), false) if end > at => {
                        next.end_ticks = Some(plus(end, len)?);
                    }
                    (None, true) => {
                        next.start_ticks = plus(next.start_ticks, len)?;
                    }
                    _ => {}
                }
                out.push(next);
            }
        }
        TimeOp::Delete { at, len } => {
            let range_end = plus(at, len)?;
            for cue in cues {
                if let Some(end) = cue.end_ticks {
                    let start = cue.start_ticks;
                    if end <= at {
                        out.push(cue.clone());
                    } else if start >= range_end {
                        out.push(SectionCue {
                            start_ticks: minus(start, len)?,
                            end_ticks: Some(minus(end, len)?),
                            ..cue.clone()
                        });
                    } else if start >= at && end <= range_end {
                        continue;
                    } else if start < at && end <= range_end {
                        out.push(SectionCue {
                            end_ticks: Some(at),
                            ..cue.clone()
                        });
                    } else if start >= at {
                        out.push(SectionCue {
                            start_ticks: at,
                            end_ticks: Some(minus(end, len)?),
                            ..cue.clone()
                        });
                    } else {
                        out.push(SectionCue {
                            end_ticks: Some(minus(end, len)?),
                            ..cue.clone()
                        });
                    }
                } else {
                    let start = cue.start_ticks;
                    if start < at {
                        out.push(cue.clone());
                    } else if start >= range_end {
                        out.push(SectionCue {
                            start_ticks: minus(start, len)?,
                            ..cue.clone()
                        });
                    }
                }
            }
        }
        TimeOp::Duplicate { start, end } => {
            let len = end.checked_sub(start).context("Invalid duplicate range")?;
            for cue in cues {
                if let Some(cue_end) = cue.end_ticks {
                    let (cue_start, cue_end) = (cue.start_ticks, cue_end);
                    if cue_end <= end {
                        out.push(cue.clone());
                    } else if cue_start >= end {
                        out.push(SectionCue {
                            start_ticks: plus(cue_start, len)?,
                            end_ticks: Some(plus(cue_end, len)?),
                            ..cue.clone()
                        });
                    } else {
                        out.push(SectionCue {
                            end_ticks: Some(end),
                            ..cue.clone()
                        });
                        out.push(SectionCue {
                            start_ticks: plus(end, len)?,
                            end_ticks: Some(plus(cue_end, len)?),
                            ..cue.clone()
                        });
                    }
                    let copy_from = cue_start.max(start);
                    let copy_to = cue_end.min(end);
                    if copy_from < copy_to {
                        out.push(SectionCue {
                            start_ticks: plus(copy_from, len)?,
                            end_ticks: Some(plus(copy_to, len)?),
                            ..cue.clone()
                        });
                    }
                } else {
                    let tick = cue.start_ticks;
                    if tick < start {
                        out.push(cue.clone());
                    } else if tick < end {
                        out.push(cue.clone());
                        out.push(SectionCue {
                            start_ticks: plus(tick, len)?,
                            ..cue.clone()
                        });
                    } else {
                        out.push(SectionCue {
                            start_ticks: plus(tick, len)?,
                            ..cue.clone()
                        });
                    }
                }
            }
        }
    }
    Ok(out)
}

fn transform_sections(doc: &Arc<Document>, op: TimeOp) -> Result<Arc<Document>> {
    let Some(text) = doc.passthrough().as_json() else {
        return Ok(Arc::clone(doc));
    };
    let mut envelope: Value = serde_json::from_str(text).context("Invalid project metadata")?;
    let Some(extensions) = envelope.get("extensions") else {
        return Ok(Arc::clone(doc));
    };
    let Some(extensions) = extensions.as_object() else {
        bail!("Invalid project extensions metadata");
    };
    let Some(raw) = extensions.get(SECTIONS_KEY) else {
        return Ok(Arc::clone(doc));
    };
    let sheet: SectionSheet = serde_json::from_value(raw.clone())
        .context("Unsupported section data · original preserved")?;
    ensure!(
        sheet.version == 1,
        "Unsupported section version · original preserved"
    );
    let mut cues = sheet.cues;
    validate_sections(&mut cues)?;
    let before = cues.clone();
    let mut next = transform_section_cues(&cues, op)?;
    if next == before {
        return Ok(Arc::clone(doc));
    }
    validate_sections(&mut next)?;
    let sheet = SectionSheet {
        version: 1,
        cues: next,
    };
    let Some(extensions) = envelope
        .get_mut("extensions")
        .and_then(Value::as_object_mut)
    else {
        bail!("Invalid project extensions metadata");
    };
    extensions.insert(SECTIONS_KEY.into(), serde_json::to_value(sheet)?);
    let updated = doc
        .as_ref()
        .clone()
        .with_passthrough(Passthrough::from_json(serde_json::to_string(&envelope)?));
    Ok(Arc::new(updated))
}
