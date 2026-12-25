//! One editable rhythm draft. A preview owns the exact take shown in the
//! event list; commit consumes that take without running the generator again.
#![cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]

use crate::{
    Studio,
    design::{CAPTION, LABEL, NUMBER, SECTION},
    workspace_ui::{
        arp_lane::{
            self, ArpLaneAction, ArpLaneHost, ArpLaneIntent, ArpLaneModel, ArpLaneUi, ArpStep,
        },
        patterns::{
            self, PatternAction, PatternHost, PatternIntent, PatternModel, PatternParam, PatternUi,
        },
    },
};
use rizz_core::{ClipId, Document, TrackId, time::TICKS_PER_BAR};
use rizzdaw_rune::controller::manifold::pattern::{
    Rhythm, Take, TargetRefusal, append_midi_variation, clip_has_rack, target_refusal,
};
use rune::{Cx, El, Key, ScrollSpec, col, el, text};
use std::sync::{Arc, Weak};

const KEY: &str = "rhythm";
const EMPTY: &str = "No hits · Click the ring or Reset to enable Preview and Commit.";
const PREVIEW_FIRST: &str = "Preview first";
const NO_HITS: &str = "Enable a step";
const NO_TARGET: &str = "Select a track";
const STALE_STATUS: &str =
    "Stale target · Project or track changed. Preview again before committing.";
const TYPING_BLOCK: (&str, &str) = (
    "Finish text entry",
    "Finish or cancel the active text entry before editing patterns.",
);

type Block = (&'static str, String);

#[derive(Default)]
pub(crate) struct State {
    ui: PatternUi,
    model: Option<PatternModel>,
    arp_ui: ArpLaneUi,
    arp_model: Option<ArpLaneModel>,
    document: Weak<Document>,
    revision: u64,
    target: Option<TrackId>,
    refusal: Option<TargetRefusal>,
    preview: Option<Take>,
    status: String,
    // Temporary write blockers must not replace the timing summary of the
    // displayed take. UIW43 has room for a short reason beside Preview.
    block_detail: Option<String>,
}

fn rhythm(model: &PatternModel) -> Rhythm {
    Rhythm {
        steps: model.steps,
        pulses: model.pulses,
        rotation: model.rotation,
        bars: model.bars,
        swing_percent: model.swing_percent,
        gate_percent: model.gate_percent,
        key: model.note_key,
        velocity: model.velocity,
        accent: model.accent,
    }
}

fn selected(s: &Studio) -> Option<TrackId> {
    s.song.doc().tracks().get(s.track).map(|track| track.id())
}

fn current(s: &Studio) -> bool {
    let state = &s.pattern_panel;
    state.target == selected(s)
        && state.revision == s.song.ctl.document_revision()
        && std::ptr::eq(state.document.as_ptr(), Arc::as_ptr(s.song.doc()))
}

/// Unlike UIW10's generator rotation, these operations move the actual edited
/// steps. Swing and downbeat accent stay on the grid; pitch follows each step.
#[derive(Clone, Copy)]
enum Transform {
    Earlier,
    Later,
    Reverse,
    Clear,
    Reset,
}

impl Transform {
    fn enabled(self, model: &PatternModel) -> bool {
        match self {
            Self::Reset => true,
            Self::Clear => model.hits.contains(&true),
            _ => model.hits.len() > 1 && model.hits.contains(&true),
        }
    }

    fn reorder<T>(self, lane: &mut [T]) {
        match self {
            Self::Earlier => lane.rotate_left(1),
            Self::Later => lane.rotate_right(1),
            Self::Reverse => lane.reverse(),
            Self::Clear | Self::Reset => {}
        }
    }

    fn apply(self, s: &mut Studio, revision: u64) {
        if typing_active(s) {
            s.pattern_panel.status = TYPING_BLOCK.1.into();
            return;
        }
        if sync_destination(s) {
            s.pattern_panel.status = STALE_STATUS.into();
            return;
        }
        let state = &mut s.pattern_panel;
        let Some(model) = &mut state.model else {
            return;
        };
        if revision != model.revision || !self.enabled(model) {
            return;
        }
        let mut hits = model.hits.clone();
        let mut arp = model.arp.clone();
        match self {
            Self::Clear => {
                hits.fill(false);
                arp.clear();
            }
            Self::Reset => {
                hits = match rhythm(model).hit_mask() {
                    Ok(generated) => generated,
                    Err(e) => {
                        state.status = e.to_string();
                        return;
                    }
                };
                arp.clear();
            }
            _ => {
                self.reorder(&mut hits);
                if !arp.is_empty() {
                    // UIW10 permits a short lane: omitted steps use the base note.
                    arp.resize(hits.len(), None);
                    self.reorder(&mut arp);
                }
            }
        }
        if hits == model.hits && arp == model.arp {
            return;
        }
        model.hits = hits;
        model.arp = arp;
        state.changed();
    }
}

impl State {
    fn set_block(&mut self, blocked: Option<Block>) -> bool {
        let Some(model) = &mut self.model else {
            return false;
        };
        let reason = blocked.as_ref().map(|(reason, _)| *reason);
        let detail = blocked.map(|(_, detail)| detail);
        if model.commit_block_reason.as_deref() == reason && self.block_detail == detail {
            return false;
        }
        model.commit_block_reason = reason.map(str::to_owned);
        self.block_detail = detail;
        model.revision += 1;
        self.refresh_arp();
        true
    }

    fn invalidate_take(&mut self) {
        self.preview = None;
        self.block_detail = self.refusal.map(|r| r.detail().to_owned());
        if let Some(model) = &mut self.model {
            model.revision += 1;
            model.commit_block_reason = Some(
                if let Some(refusal) = self.refusal {
                    refusal.short()
                } else if self.target.is_none() {
                    NO_TARGET
                } else if !model.hits.contains(&true) {
                    NO_HITS
                } else {
                    PREVIEW_FIRST
                }
                .into(),
            );
        }
        self.refresh_arp();
    }

    /// Rebuild the host-supplied arp lane truth from the current draft and
    /// keep its cursor and stale pointer gesture in valid bounds. The lane
    /// never owns musical state - this is a projection of `PatternModel`.
    fn refresh_arp(&mut self) {
        let next = self.model.as_ref().map(build_arp_model);
        let len = next.as_ref().map_or(0, |model| model.steps.len());
        if len == 0 {
            self.arp_ui.cursor = None;
        } else {
            self.arp_ui.cursor = Some(self.arp_ui.cursor.unwrap_or(0).min(len - 1));
        }
        let stale_drag = self.arp_ui.drag.as_ref().is_some_and(|drag| {
            next.as_ref().is_none_or(|model| {
                model.revision != drag.revision || drag.step >= model.steps.len()
            })
        });
        if stale_drag {
            self.arp_ui.drag = None;
        }
        self.arp_model = next;
    }

    fn changed(&mut self) {
        self.invalidate_take();
        if let Some(refusal) = self.refusal {
            self.status = refusal.detail().into();
        } else if let Some(model) = &self.model {
            self.status = if model.hits.contains(&true) {
                "Draft changed · Preview to check MIDI timing before committing."
            } else {
                EMPTY
            }
            .into();
        }
    }
}

/// Project the editable Pattern draft into the graphical arp lane's host
/// truth. Pattern keeps one global Gate %, so per-step gate editing is
/// explicitly unsupported (`gates_supported: false`) while pitch offsets
/// map onto the existing `arp` lane. Missing entries mean the base key (0).
fn build_arp_model(model: &PatternModel) -> ArpLaneModel {
    let base = i32::from(model.note_key);
    let min_offset = (-24_i32).max(-base).clamp(-24, 24);
    let max_offset = 24_i32.min(127 - base).clamp(-24, 24);
    let steps = (0..usize::from(model.steps))
        .map(|index| {
            let hit = model.hits.get(index).copied().unwrap_or(false);
            let offset = model
                .arp
                .get(index)
                .copied()
                .flatten()
                .map(i32::from)
                .unwrap_or(0);
            ArpStep {
                offset: hit.then_some(offset),
                gate: f32::from(model.gate_percent) / 100.0,
            }
        })
        .collect();
    ArpLaneModel {
        key: model.key.clone(),
        steps,
        offsets_supported: base <= 127,
        gates_supported: false,
        base_key: Some(model.note_key),
        min_offset,
        max_offset,
        playback_step: None,
        revision: model.revision,
    }
}

fn typing_active(s: &Studio) -> bool {
    s.prompt.is_some() || s.project_path.active()
}

fn inspect_target(s: &Studio, target: Option<TrackId>) -> Option<TargetRefusal> {
    target.and_then(|id| target_refusal(&s.song.ctl, id))
}

fn selected_editable_midi(s: &Studio) -> Option<(ClipId, i64, usize)> {
    let track = s.song.doc().tracks().get(s.track)?;
    let clip = track.clips().get(s.clip)?;
    let grid = crate::Controller::editable_midi_grid(track, clip).ok()?;
    Some((
        clip.id(),
        clip.start().get() / TICKS_PER_BAR + 1,
        grid.notes.len(),
    ))
}

/// The visible poll also observes temporary guards (e.g. exact entry) that
/// don't change the document. Only changing destination discards the take.
pub(crate) fn sync(s: &mut Studio) -> bool {
    sync_destination(s) || refresh_block(s)
}

fn sync_destination(s: &mut Studio) -> bool {
    if current(s) {
        return false;
    }
    let target = selected(s);
    let refusal = inspect_target(s, target);
    let state = &mut s.pattern_panel;
    state.target = target;
    state.refusal = refusal;
    state.document = Arc::downgrade(s.song.doc());
    state.revision = s.song.ctl.document_revision();
    state.status = if target.is_none() {
        "Select a destination track."
    } else if let Some(refusal) = refusal {
        refusal.detail()
    } else if state.model.is_some() {
        "Project or track changed · Preview again before committing."
    } else {
        "Click the ring to toggle hits. Changing steps, pulses or rotation rebuilds the ring."
    }
    .into();
    if state.model.is_none() {
        let mut model = PatternModel {
            key: KEY.into(),
            steps: 8,
            pulses: 3,
            rotation: 1,
            hits: Vec::new(),
            bars: 1,
            swing_percent: 60,
            gate_percent: 50,
            note_key: 48,
            velocity: 96,
            accent: 20,
            arp: Vec::new(),
            commit_block_reason: Some(refusal.map_or(PREVIEW_FIRST, TargetRefusal::short).into()),
            revision: 0,
        };
        match rhythm(&model).hit_mask() {
            Ok(mask) => model.hits = mask,
            Err(e) => state.status = e.to_string(),
        }
        state.model = Some(model);
    }
    state.invalidate_take();
    true
}

// The very same admission runs for the visible projection and again at
// submission. Never store a Forge binding in UI state or infer permission
// from draft dirtiness: a verified dirty patch can survive the MIDI edit.
fn admit(s: &Studio) -> Result<impl FnOnce(&mut Studio) -> bool + use<>, Block> {
    if typing_active(s) {
        return Err((TYPING_BLOCK.0, TYPING_BLOCK.1.into()));
    }
    if let Some(refusal) = inspect_target(s, selected(s)) {
        return Err((refusal.short(), refusal.detail().into()));
    }
    if s.lost {
        return Err(("Restore audio", "Restore audio before committing.".into()));
    }
    if s.record.active() || s.midiin.active() {
        return Err((
            "Finish recording",
            "Finish recording before committing.".into(),
        ));
    }
    if s.automation.active() {
        return Err((
            "Finish automation",
            "Finish or discard the automation pass first.".into(),
        ));
    }
    let binding = crate::forge::prepare_pattern(s).map_err(|detail| {
        let short = if s.song.ctl.forge_edit_active() {
            "Forge printing"
        } else if let Some((reason, _)) = detail.split_once(" · ") {
            reason
        } else {
            "Finish Forge edit"
        };
        (short, detail.to_owned())
    })?;
    s.song
        .ctl
        .ensure_midi_batch_ready()
        .map_err(|e| ("Finish pending edits", e.to_string()))?;
    Ok(move |s: &mut Studio| binding.is_none_or(|binding| binding.finish(s)))
}

fn refresh_block(s: &mut Studio) -> bool {
    let refusal = inspect_target(s, selected(s));
    let mut changed = false;
    if s.pattern_panel.refusal != refusal {
        s.pattern_panel.refusal = refusal;
        if refusal.is_some() {
            s.pattern_panel.invalidate_take();
        }
        changed = true;
    }
    if s.pattern_panel.preview.is_none() {
        if let Some(refusal) = refusal {
            changed |= s
                .pattern_panel
                .set_block(Some((refusal.short(), refusal.detail().into())));
        }
        return changed;
    }
    let blocked = admit(s).err();
    changed | s.pattern_panel.set_block(blocked)
}

fn create_variation_track(
    s: &mut Studio,
    doc: Weak<Document>,
    revision: u64,
    expected_target: Option<TrackId>,
) {
    if typing_active(s) {
        s.pattern_panel.status = TYPING_BLOCK.1.into();
        return;
    }
    if revision != s.song.ctl.document_revision()
        || !doc.ptr_eq(&Arc::downgrade(s.song.doc()))
        || expected_target != selected(s)
    {
        sync_destination(s);
        s.pattern_panel.status = STALE_STATUS.into();
        return;
    }
    if s.lost {
        s.pattern_panel.status = "Restore audio before creating a variation track.".into();
        return;
    }
    if s.record.active() || s.midiin.active() {
        s.pattern_panel.status = "Finish recording before creating a variation track.".into();
        return;
    }
    if !crate::tracks::can_create(s) {
        s.pattern_panel.status = s.notice.clone();
        return;
    }
    if let Err(e) = s.song.ctl.ensure_midi_batch_ready() {
        s.pattern_panel.status = e.to_string();
        return;
    }
    let mut created = None;
    s.run(|ctl| {
        created = Some(ctl.add_forge_track("Gold Finch")?);
        Ok(())
    });
    if let Some(id) = created
        && let Some(lane) = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|track| track.id() == id)
    {
        crate::forge::track_added(s);
        s.select_track(lane);
        s.reveal_track();
        sync_destination(s);
        s.pattern_panel.status =
            "Independent live MIDI track ready · Original target untouched. Preview and Commit your variation."
                .into();
    } else if !s.notice.is_empty() {
        s.pattern_panel.status = s.notice.clone();
    }
}

fn copy_selected_variation(s: &mut Studio, doc: Weak<Document>, revision: u64, source: ClipId) {
    if typing_active(s) {
        s.pattern_panel.status = TYPING_BLOCK.1.into();
        return;
    }
    let Some(expected_doc) = doc.upgrade() else {
        sync_destination(s);
        s.pattern_panel.status = STALE_STATUS.into();
        return;
    };
    if revision != s.song.ctl.document_revision()
        || !Arc::ptr_eq(&expected_doc, s.song.doc())
        || selected_editable_midi(s).is_none_or(|(clip, _, _)| clip != source)
    {
        sync_destination(s);
        s.pattern_panel.status = STALE_STATUS.into();
        return;
    }
    let finish = match admit(s) {
        Ok(finish) => finish,
        Err(blocked) => {
            s.pattern_panel.set_block(Some(blocked));
            return;
        }
    };
    let mut created = None;
    s.run(|ctl| {
        created = Some(append_midi_variation(ctl, source, revision, &expected_doc)?);
        Ok(())
    });
    sync_destination(s);
    if let Some(id) = created {
        let _ = finish(s);
        if let Some(index) = s
            .song
            .doc()
            .tracks()
            .get(s.track)
            .and_then(|track| track.clips().iter().position(|clip| clip.id() == id))
        {
            s.select_clip(s.track, index);
            let bar =
                s.song.doc().tracks()[s.track].clips()[index].start().get() / TICKS_PER_BAR + 1;
            s.pattern_panel.status = format!(
                "Independent MIDI variation copied to bar {bar} · Original clip untouched. Undo removes this copy."
            );
        }
    } else if !s.notice.is_empty() {
        s.pattern_panel.status = s.notice.clone();
    }
}

fn open_refusal_editor(
    s: &mut Studio,
    doc: Weak<Document>,
    revision: u64,
    expected_target: Option<TrackId>,
    refusal: TargetRefusal,
) {
    if typing_active(s) {
        s.pattern_panel.status = TYPING_BLOCK.1.into();
        return;
    }
    if revision != s.song.ctl.document_revision()
        || !doc.ptr_eq(&Arc::downgrade(s.song.doc()))
        || expected_target != selected(s)
    {
        sync_destination(s);
        s.pattern_panel.status = STALE_STATUS.into();
        return;
    }
    match refusal {
        TargetRefusal::DrumRackPrint => {
            if let Some(track) = s.song.doc().tracks().get(s.track)
                && !track.clips().get(s.clip).is_some_and(|c| clip_has_rack(c))
                && let Some(rack_idx) = track.clips().iter().position(|c| clip_has_rack(c))
            {
                s.clip = rack_idx;
            }
            s.switch(crate::Page::Drums);
        }
        TargetRefusal::StringsTrack => s.switch(crate::Page::Notes),
        _ => {}
    }
}

impl PatternHost for Studio {
    fn pattern_ui(&self) -> &PatternUi {
        &self.pattern_panel.ui
    }
    fn pattern_ui_mut(&mut self) -> &mut PatternUi {
        &mut self.pattern_panel.ui
    }

    fn pattern_model(&self, key: &str) -> Option<&PatternModel> {
        self.pattern_panel
            .model
            .as_ref()
            .filter(|m| m.key == key && current(self))
    }

    fn emit_pattern(&mut self, intent: PatternIntent) {
        use PatternIntent::*;
        if typing_active(self) {
            self.pattern_panel.status = TYPING_BLOCK.1.into();
            return;
        }
        if sync_destination(self) {
            self.pattern_panel.status = STALE_STATUS.into();
            return;
        }
        let state = &mut self.pattern_panel;
        let Some(model) = &mut state.model else {
            return;
        };
        if !model.hits.contains(&true)
            && matches!(&intent, PreviewPattern { .. } | CommitPattern { .. })
        {
            state.status = EMPTY.into();
            return;
        }
        let rebuild = matches!(
            &intent,
            SetSteps { .. } | SetPulses { .. } | SetRotation { .. }
        );
        // UIW10 reduces and emits each adjustment synchronously. Preview and
        // commit additionally carry the revision of the rendered controls.
        match intent {
            PreviewPattern {
                pattern, revision, ..
            } if pattern == model.key && revision == model.revision => {
                model.revision += 1;
                let Some(target) = state.target else {
                    state.status = "Select a destination track.".into();
                    state.refresh_arp();
                    return;
                };
                match rhythm(model).preview_append(&self.song.ctl, target, &model.hits, &model.arp)
                {
                    Ok(take) => {
                        state.status = format!(
                            "{} notes · MIDI preview starts at bar {}.",
                            take.notes().len(),
                            take.start() / TICKS_PER_BAR + 1
                        );
                        state.preview = Some(take);
                    }
                    // A pending gesture can temporarily refuse a new preview.
                    // Keep the exact prior take if its inputs are unchanged.
                    Err(e) if state.preview.is_none() => state.status = e.to_string(),
                    Err(_) => {}
                }
                // Preview bumps the draft revision before admission. Keep the
                // arp projection on that exact revision even when the preview
                // fails or refresh_block finds the block reason unchanged, so
                // Reset/next key action can never be refused against a stale
                // ArpLaneModel.
                state.refresh_arp();
                refresh_block(self);
                return;
            }
            CommitPattern {
                pattern, revision, ..
            } if pattern == model.key && revision == model.revision => {
                commit(self);
                return;
            }
            SetSteps { pattern, value, .. } if pattern == model.key => {
                model.steps = value;
                model.arp.truncate(usize::from(value));
            }
            SetPulses { pattern, value, .. } if pattern == model.key => model.pulses = value,
            SetRotation { pattern, value, .. } if pattern == model.key => {
                let old = usize::from(model.rotation);
                let new = usize::from(value);
                let steps = usize::from(model.steps);
                // Rotation shifts every generated hit by (new - old) mod
                // steps. Move the pitch lane with it so edits stay attached
                // to their notes instead of silently voicing other steps.
                if old != new && steps > 0 && !model.arp.is_empty() {
                    model.arp.resize(steps, None);
                    let delta = (new + steps - old) % steps;
                    if delta != 0 {
                        model.arp.rotate_right(delta);
                    }
                }
                model.rotation = value;
            }
            SetSwing {
                pattern, percent, ..
            } if pattern == model.key => model.swing_percent = percent,
            SetGate {
                pattern, percent, ..
            } if pattern == model.key => model.gate_percent = percent,
            SetAccent { pattern, value, .. } if pattern == model.key => model.accent = value,
            SetHit {
                pattern, step, hit, ..
            } if pattern == model.key && step < model.hits.len() => model.hits[step] = hit,
            SetArpStep {
                pattern,
                step,
                offset,
                ..
            } if pattern == model.key && step < usize::from(model.steps) => {
                model.arp.resize(usize::from(model.steps), None);
                model.arp[step] = offset;
            }
            _ => return,
        }
        if rebuild {
            match rhythm(model).hit_mask() {
                Ok(mask) => model.hits = mask,
                Err(e) => {
                    model.hits.clear();
                    state.changed();
                    state.status = e.to_string();
                    return;
                }
            }
        }
        state.changed();
    }
}

fn can_reset_arp(s: &Studio, model: &PatternModel) -> bool {
    s.pattern_panel.arp_ui.cursor.is_some_and(|cursor| {
        model.hits.get(cursor).copied().unwrap_or(false)
            && model
                .arp
                .get(cursor)
                .copied()
                .flatten()
                .is_some_and(|offset| offset != 0)
    })
}

impl ArpLaneHost for Studio {
    fn arp_lane_ui(&self) -> &ArpLaneUi {
        &self.pattern_panel.arp_ui
    }

    fn arp_lane_ui_mut(&mut self) -> &mut ArpLaneUi {
        &mut self.pattern_panel.arp_ui
    }

    fn arp_lane_model(&self, key: &str) -> Option<&ArpLaneModel> {
        if key != KEY || self.pattern_model(KEY).is_none() {
            return None;
        }
        self.pattern_panel
            .arp_model
            .as_ref()
            .filter(|model| model.key == key)
    }

    fn emit_arp_lane(&mut self, intent: ArpLaneIntent) {
        if typing_active(self) {
            self.pattern_panel.status = TYPING_BLOCK.1.into();
            return;
        }
        match intent {
            ArpLaneIntent::PitchSet {
                lane, step, offset, ..
            } => {
                if lane != KEY {
                    return;
                }
                let Some(model) = self.pattern_model(KEY) else {
                    return;
                };
                let revision = model.revision;
                let base = i32::from(model.note_key);
                let min = (-24_i32).max(-base).clamp(-24, 24);
                let max = 24_i32.min(127 - base).clamp(-24, 24);
                let offset = offset.clamp(min, max);
                // Offset 0 is the base key; storing None keeps the lane
                // compact and matches the controller's missing/zero default.
                let offset = (offset != 0).then_some(offset as i8);
                patterns::dispatch_pattern(
                    self,
                    PatternAction::SetArp {
                        pattern: KEY.into(),
                        step,
                        offset,
                        revision,
                    },
                );
            }
            // Pattern owns one global Gate %; per-step gate edits are refused
            // rather than pretending to change a value the model cannot store.
            ArpLaneIntent::GateSet { .. } => {}
        }
    }
}

const MIN_W: f32 = 640.;
const MIN_H: f32 = 300.;

/// Pattern editor: rhythm ring and exact +/- controls top-left, the real
/// graphical arp pitch lane top-right, Preview/Commit and hit transforms
/// under the ring, and the MIDI event preview under the lane. Fits the
/// 640x300 minimum Compose pane without hiding the pitch lane; taller panes
/// give the event list more rows.
pub(crate) fn view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    if w >= MIN_W && h >= MIN_H {
        return panel_view(s, cx, w, h);
    }
    let (width, height) = (w.max(MIN_W), h.max(MIN_H));
    let mut body = panel_view(s, cx, width, height).min_w(width).min_h(height);
    if width > w {
        body = rune::row()
            .size(w, height)
            .min_h(height)
            .scroll_x()
            .child(body);
    }
    if height > h {
        body = col().size(w, h).scroll(ScrollSpec::default()).child(body);
    }
    body
}

fn action_button(
    t: crate::design::Tokens,
    key: &str,
    title: &str,
    label: &str,
    width: f32,
    run: impl Fn(&mut Studio) + Clone + 'static,
) -> El {
    let run_key = run.clone();
    el().key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .size(width, 26.)
        .radius(t.control_radius)
        .fill(t.raised)
        .hover_fill(t.stroke)
        .center()
        .child(text(title).font(LABEL).color(t.accent))
        .on_press(move |s: &mut Studio| run(s))
        .on_key_preview(move |s: &mut Studio, ev, tx| match ev.key {
            Key::Enter if ev.mods.is_empty() => {
                if !tx.key_repeat() && !tx.text_focused() {
                    run_key(s);
                }
                true
            }
            _ => false,
        })
}

fn panel_view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let content_w = w.max(640.);
    let content_h = h.max(300.);
    let panel = el().key("pattern-panel").size(w, h).fill(t.background);
    let Some(model) = s.pattern_model(KEY) else {
        return panel.child(
            text("Refreshing MIDI destination.")
                .font(LABEL)
                .color(t.secondary)
                .absolute(16., 12.),
        );
    };
    if !patterns::supply_valid(model) {
        return panel.child(patterns::invalid_supply(t, model).absolute(16., 32.));
    }
    let name = s
        .song
        .doc()
        .tracks()
        .get(s.track)
        .map_or("Select a track", |track| track.name())
        .chars()
        .take(23)
        .collect::<String>();
    let revision = model.revision;
    let count = model.hits.iter().filter(|&&hit| hit).count();
    let right_x = 384.0_f32;
    let right_w = (content_w - right_x - 16.).max(220.);
    let narrow = right_w < 320.;
    let events_y = 194.0_f32;
    let events_h = (content_h - events_y - 30.).max(56.);
    let mut content = el()
        .key("pattern-panel-content")
        .size(content_w, content_h)
        .fill(t.background);

    content = content
        .child(
            text("Euclidean rhythm")
                .font(SECTION)
                .color(t.text)
                .absolute(16., 10.),
        )
        .child(
            text(format!(
                "{count} hits  ·  key {}  ·  velocity {}",
                model.note_key, model.velocity
            ))
            .font(LABEL)
            .color(t.accent)
            .absolute(188., 12.),
        )
        .child(patterns::ring(s, cx, t, model).absolute(16., 32.));

    // Row 1 middle: six exact +/- steppers share the reducer with keyboard
    // spinbuttons on each value (preserving the UIW10 keys/role/arrows).
    for (index, (param, key_name, label, value)) in [
        (PatternParam::Steps, "steps", "Steps", model.steps),
        (PatternParam::Pulses, "pulses", "Pulses", model.pulses),
        (
            PatternParam::Rotation,
            "rotation",
            "Rotation",
            model.rotation,
        ),
        (PatternParam::Swing, "swing", "Swing %", model.swing_percent),
        (PatternParam::Gate, "gate", "Gate %", model.gate_percent),
        (PatternParam::Accent, "accent", "Accent", model.accent),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 38. + index as f32 * 26.;
        content = content
            .child(
                text(label)
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(188., y + 3.),
            )
            .child(
                col()
                    .key(format!("wui-pattern-{KEY}-ctl-{key_name}"))
                    .role("spinbutton")
                    .label(format!("{KEY} {key_name} {value}"))
                    .a11y_value(value.to_string())
                    .focusable(true)
                    .size(34., 22.)
                    .radius(t.control_radius)
                    .fill(t.panel)
                    .center()
                    .child(text(value.to_string()).font(NUMBER).color(t.text))
                    .on_key_preview(move |s: &mut Studio, ev, _tx| {
                        if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || ev.mods.logo {
                            return false;
                        }
                        let delta = match ev.key {
                            Key::Right | Key::Up => 1,
                            Key::Left | Key::Down => -1,
                            _ => return false,
                        };
                        let Some(revision) = s.pattern_model(KEY).map(|m| m.revision) else {
                            return false;
                        };
                        patterns::dispatch_pattern(
                            s,
                            PatternAction::Adjust {
                                pattern: KEY.into(),
                                param,
                                delta,
                                revision,
                            },
                        );
                        true
                    })
                    .absolute(296., y),
            );
        for (delta, symbol, x, verb) in [(-1, "-", 260., "decrease"), (1, "+", 334., "increase")] {
            content = content.child(
                el().key(format!("pattern-{verb}-{index}"))
                    .role("button")
                    .label(format!("{verb} {label}"))
                    .focusable(true)
                    .press_on_return()
                    .size(30., 22.)
                    .radius(t.control_radius)
                    .fill(t.raised)
                    .hover_fill(t.stroke)
                    .center()
                    .child(text(symbol).font(SECTION).color(t.accent))
                    .on_press(move |s: &mut Studio| {
                        patterns::dispatch_pattern(
                            s,
                            PatternAction::Adjust {
                                pattern: KEY.into(),
                                param,
                                delta,
                                revision,
                            },
                        )
                    })
                    .absolute(x, y),
            );
        }
    }

    // Row 2 left: Preview/Commit and hit transforms.
    content = content.child(patterns::actions(s, cx, t, model).absolute(16., events_y));
    let mut transforms = el()
        .key("pattern-transforms")
        .role("group")
        .label("Edit current rhythm")
        .help("Earlier / Later wrap by one step and keep pitches on their notes; Clear/Reset rebuild the ring and clear pitch offsets.")
        .size((right_x - 16. - 8.).max(1.), 28.)
        .fill(t.panel)
        .radius(t.panel_radius);
    for (key, title, left, size, action) in [
        ("pattern-earlier", "Earlier", 6., 56., Transform::Earlier),
        ("pattern-later", "Later", 64., 48., Transform::Later),
        ("pattern-reverse", "Reverse", 114., 66., Transform::Reverse),
        ("pattern-clear", "Clear", 194., 52., Transform::Clear),
        ("pattern-reset", "Reset", 248., 56., Transform::Reset),
    ] {
        let enabled = action.enabled(model);
        transforms = transforms.child(
            el().key(key)
                .role("button")
                .label(title)
                .focusable(true)
                .press_on_return()
                .size(size, 26.)
                .radius(t.control_radius)
                .fill(t.raised)
                .hover_fill(t.stroke)
                .center()
                .child(
                    text(title)
                        .font(LABEL)
                        .color(if enabled { t.accent } else { t.secondary }),
                )
                .on_press(move |s: &mut Studio| action.apply(s, revision))
                .disabled(!enabled)
                .absolute(left, 1.),
        );
    }
    content = content.child(transforms.absolute(16., 232.));

    // Row 1 right: the recovered graphical arp pitch lane. Pattern exposes
    // only a global gate, so the lane is bound with gates_supported: false.
    content = content.child(
        text("Arp pitch")
            .font(SECTION)
            .color(t.text)
            .absolute(right_x, 28.),
    );
    if !narrow {
        content = content.child(
            text("drag ↕ · ↑↓ pitch · Shift ±12")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(right_x + 78., 31.),
        );
    }
    let can_reset = can_reset_arp(s, model);
    content = content.child(
        el().key("pattern-arp-reset")
            .role("button")
            .label("Reset selected arp pitch to base key")
            .focusable(true)
            .press_on_return()
            .size(96., 22.)
            .radius(t.control_radius)
            .fill(t.raised)
            .hover_fill(t.stroke)
            .center()
            .disabled(!can_reset)
            .on_press(|s: &mut Studio| {
                let Some(revision) = s.pattern_model(KEY).map(|m| m.revision) else {
                    return;
                };
                arp_lane::dispatch_arp_lane(
                    s,
                    ArpLaneAction::ResetPitch {
                        lane: KEY.into(),
                        revision,
                    },
                );
            })
            .child(text("Reset pitch").font(CAPTION).color(if can_reset {
                t.accent
            } else {
                t.secondary
            }))
            .absolute(content_w - 16. - 96., 28.),
    );
    if let Some(arp) = s.pattern_panel.arp_model.as_ref() {
        content =
            content.child(arp_lane::view_sized(s, cx, t, arp, right_w).absolute(right_x, 50.));
    }

    // Row 2 right: compact MIDI event preview. On the 300pt minimum pane
    // three 16pt rows fit; taller panes show the column legend and more rows.
    let mut events = el()
        .key("pattern-events")
        .role("group")
        .label("MIDI event preview")
        .help("Rows list project start tick, duration, MIDI key and velocity.")
        .disabled(count == 0 && s.pattern_panel.refusal.is_none())
        .size(right_w, events_h)
        .radius(t.panel_radius)
        .fill(t.panel)
        .child(
            text("MIDI preview")
                .font(SECTION)
                .color(t.text)
                .absolute(10., 2.),
        )
        .child(
            text(if narrow {
                name.clone()
            } else {
                format!("Destination: {name}")
            })
            .key("pattern-target")
            .font(CAPTION)
            .color(t.secondary)
            .size((right_w - if narrow { 108. } else { 122. }).max(60.), 16.)
            .truncate()
            .absolute(if narrow { 104. } else { 118. }, 5.),
        );
    let doc = Arc::downgrade(s.song.doc());
    let doc_rev = s.song.ctl.document_revision();
    let target_id = selected(s);
    let selected_midi = selected_editable_midi(s);
    if let Some(refusal) = s.pattern_panel.refusal {
        events = events.child(
            text(refusal.detail())
                .key("pattern-refusal")
                .role("alert")
                .label(refusal.detail())
                .font(CAPTION)
                .color(t.text)
                .size(right_w - 16., 18.)
                .truncate()
                .help(refusal.detail())
                .absolute(8., 23.),
        );
        if refusal.can_create_variation_track() {
            let d = doc.clone();
            events = events.child(
                action_button(
                    t,
                    "pattern-new-variation-track",
                    "New variation track",
                    "Create independent live MIDI variation track",
                    132.,
                    move |s| create_variation_track(s, d.clone(), doc_rev, target_id),
                )
                .absolute(4., 46.),
            );
            if matches!(
                refusal,
                TargetRefusal::DrumRackPrint | TargetRefusal::StringsTrack
            ) {
                let (key, title, label) = if refusal == TargetRefusal::DrumRackPrint {
                    (
                        "pattern-open-drums",
                        "Open Drums",
                        "Open Drum Rack editor to edit or create a drum variation",
                    )
                } else {
                    (
                        "pattern-open-strings",
                        "Open Notes",
                        "Open Strings step grid in Notes",
                    )
                };
                let d2 = doc.clone();
                events = events.child(
                    action_button(t, key, title, label, 96., move |s| {
                        open_refusal_editor(s, d2.clone(), doc_rev, target_id, refusal)
                    })
                    .absolute(140., 46.),
                );
            }
        }
    } else if let Some(take) = &s.pattern_panel.preview {
        let mut rows_top = 24.;
        if let Some((_, orig_bar, orig_notes)) = selected_midi
            && orig_notes > 0
        {
            let var_bar = take.start() / TICKS_PER_BAR + 1;
            events = events.child(
                text(format!(
                    "Original bar {orig_bar}: {orig_notes} notes · Draft bar {var_bar}: {} notes",
                    take.notes().len()
                ))
                .key("pattern-compare")
                .font(CAPTION)
                .color(t.secondary)
                .size(right_w - 16., 18.)
                .truncate()
                .absolute(8., 24.),
            );
            rows_top += 18.;
        }
        if events_h >= 130. {
            events = events.child(
                text("Start tick   Length    Key    Velocity")
                    .font(NUMBER)
                    .color(t.secondary)
                    .absolute(10., rows_top),
            );
            rows_top += 16.;
        }
        let mut rows = col()
            .size(right_w - 20., (events_h - rows_top - 4.).max(16.))
            .scroll(ScrollSpec::default());
        for (i, note) in take.notes().iter().enumerate() {
            let start = take.start() + note.start;
            let row = if narrow {
                format!(
                    "{start}  {}  {}  {}",
                    note.duration, note.key, note.velocity
                )
            } else {
                format!(
                    "{start:>10}   {:>6}    {:>3}    {:>8}",
                    note.duration, note.key, note.velocity
                )
            };
            rows = rows.child(
                text(row)
                    .key(format!("pattern-event-{i}"))
                    .font(NUMBER)
                    .color(t.accent)
                    .min_h(16.),
            );
        }
        events = events.child(rows.absolute(10., rows_top));
    } else if let Some((_, orig_bar, orig_notes)) = selected_midi
        && orig_notes > 0
    {
        events = events.child(
            text(format!(
                "Original bar {orig_bar}: {orig_notes} notes · unchanged"
            ))
            .key("pattern-compare")
            .font(CAPTION)
            .color(t.secondary)
            .size(right_w - 16., 18.)
            .truncate()
            .absolute(8., 24.),
        );
        if count == 0 {
            events = events.child(
                text("Empty ring")
                    .key("pattern-empty")
                    .help("Click a step or Reset to enable Preview and Commit.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(8., 50.),
            );
        }
    } else if count == 0 {
        events = events
            .child(
                text("Empty ring - Preview and Commit unavailable")
                    .key("pattern-empty")
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(10., 26.),
            )
            .child(
                text("Click a step or Reset to enable.")
                    .font(CAPTION)
                    .color(t.text)
                    .absolute(10., 44.),
            );
    } else {
        events = events
            .child(
                text("Preview lists each note in project ticks.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(10., 26.),
            )
            .child(
                text("Commit writes the preview to Piano Roll; existing notes stay.")
                    .font(CAPTION)
                    .color(t.text)
                    .absolute(10., 44.),
            );
    }
    content = content.child(events.absolute(right_x, events_y));
    // Clearing the ring disables the event list, not the selected clip.
    if s.pattern_panel.refusal.is_none()
        && s.pattern_panel.preview.is_none()
        && let Some((clip_id, _, notes)) = selected_midi
        && notes > 0
    {
        content = content.child(
            action_button(
                t,
                "pattern-copy-variation",
                "Copy variation",
                "Append independent MIDI copy variation of selected clip",
                136.,
                move |s| copy_selected_variation(s, doc.clone(), doc_rev, clip_id),
            )
            .absolute(right_x + right_w - 144., events_y + 46.),
        );
    }

    content = content.child(
        text(
            s.pattern_panel
                .block_detail
                .as_ref()
                .unwrap_or(&s.pattern_panel.status)
                .clone(),
        )
        .key("pattern-status")
        .font(LABEL)
        .color(t.text)
        .size(content_w - 32., 22.)
        .truncate()
        .absolute(16., content_h - 28.),
    );

    if content_h > h + 0.5 {
        panel.child(
            col()
                .size(w, h)
                .scroll(ScrollSpec::default())
                .child(content),
        )
    } else {
        panel.child(content)
    }
}

fn commit(s: &mut Studio) {
    let state = &mut s.pattern_panel;
    if state.preview.is_none() {
        state.status = "Preview the current ring before committing.".into();
        return;
    }
    // Admission precedes consumption: finishing an active Forge gesture can
    // leave this exact take valid for retry, with no extra history entry.
    let finish = match admit(s) {
        Ok(finish) => finish,
        Err(blocked) => {
            s.pattern_panel.set_block(Some(blocked));
            return;
        }
    };
    let Some(take) = s.pattern_panel.preview.take() else {
        return;
    };
    let mut placed = None;
    s.run(|ctl| {
        placed = Some(take.commit(ctl)?);
        Ok(())
    });
    if !sync_destination(s) {
        // Even a refused controller write consumes Take::commit's input.
        s.pattern_panel.invalidate_take();
    }
    if let Some(id) = placed {
        let kept_editor = finish(s);
        if let Some(index) = s
            .song
            .doc()
            .tracks()
            .get(s.track)
            .and_then(|track| track.clips().iter().position(|clip| clip.id() == id))
        {
            s.select_clip(s.track, index);
        }
        s.pattern_panel.status = if kept_editor {
            "MIDI committed · Edit the selected clip in Piano Roll. Undo removes this take."
        } else {
            "MIDI committed · Forge source changed. Review the draft before editing further."
        }
        .into();
    } else {
        s.pattern_panel.status = s.notice.clone();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};
    use rune::{Env, Runtime};

    fn mounted(folder: &rizzdaw_cli::Staging) -> anyhow::Result<(Runtime<Studio>, TrackId)> {
        let path = Controller::create(&folder.path().join("Rhythm.rizz"))?;
        let mut score = Score::load(&path, true)?;
        let track = score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut studio = Studio::new(score);
        studio.select_track(
            studio
                .song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == track)
                .unwrap(),
        );
        assert!(sync(&mut studio));
        assert!(!sync(&mut studio));
        let mut rt = Runtime::new(
            studio,
            |s: &Studio, cx: &mut Cx<Studio>| view(s, cx, 760., 300.),
            (760., 300.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        Ok((rt, track))
    }

    fn blocked(rt: &mut Runtime<Studio>, expected: &str) {
        rt.frame(0.016);
        rt.settle_all();
        let scene = rt.elements();
        let find = |key: &str| {
            scene
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        };
        let note = find("wui-pattern-rhythm-commit").unwrap();
        assert!(note.focusable);
        assert!(find("wui-pattern-rhythm-commit-label").is_none());
        let reason = find("wui-pattern-rhythm-commit-block-reason").unwrap();
        assert_eq!(
            reason.text.as_deref().unwrap(),
            format!("Commit — unavailable: {expected}")
        );
        let preview = find("wui-pattern-rhythm-preview").unwrap();
        assert!(preview.focusable && !preview.disabled);
        for e in [note, reason] {
            let [x, y, w, h] = e.rect;
            assert!(x >= preview.rect[0] + preview.rect[2]);
            assert!(
                x + w <= find("pattern-events").unwrap().rect[0],
                "{:?}",
                e.rect
            );
            assert!(y + h <= find("pattern-status").unwrap().rect[1]);
        }
        let revision = rt.state.pattern_model(KEY).unwrap().revision;
        let seq = rt.state.pattern_ui().gesture_seq;
        assert!(
            patterns::reduce(
                &mut rt.state,
                PatternAction::Commit {
                    pattern: KEY.into(),
                    revision
                }
            )
            .is_empty()
        );
        assert_eq!(rt.state.pattern_ui().gesture_seq, seq);
    }

    #[test]
    fn uiw43_busy_poll_preserves_take_and_rejects_pre_block_commit() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        blocked(&mut rt, PREVIEW_FIRST);
        rt.click("wui-pattern-rhythm-preview");
        let before = rt.state.song.doc().clone();
        let expected = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .to_vec();
        let revision = rt.state.pattern_model(KEY).unwrap().revision;
        rt.update(|s, _| {
            s.song.ctl.begin_gesture("Controller edit");
            assert!(sync(s));
            assert!(!sync(s));
        });
        blocked(&mut rt, "Finish pending edits");
        // Re-preview can itself be refused by the controller. It must not
        // consume the previously displayed take on an unchanged snapshot.
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(
            rt.state.pattern_panel.preview.as_ref().unwrap().notes(),
            expected
        );
        rt.update(|s, _| {
            s.song.ctl.end_gesture();
            assert!(sync(s));
            patterns::dispatch_pattern(
                s,
                PatternAction::Commit {
                    pattern: KEY.into(),
                    revision,
                },
            );
        });
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.frame(0.016);
        rt.click("wui-pattern-rhythm-commit");
        let clip = &rt.state.song.doc().track(track).unwrap().clips()[rt.state.clip];
        assert_eq!(Controller::midi_grid(clip)?.notes, expected);
        blocked(&mut rt, PREVIEW_FIRST);
        Ok(())
    }

    #[test]
    fn uiw43_dirty_forge_allows_verified_take_but_conflict_only_lists_midi() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        rt.update(|s, _| {
            crate::forge::open_first_editor(s);
            crate::forge::stop_audition(s);
            assert!(crate::forge::select_for_editor(s, track, "Ballast"));
            assert!(crate::forge::pending(s));
        });
        rt.click("wui-pattern-rhythm-preview");
        assert!(
            rt.state
                .pattern_model(KEY)
                .unwrap()
                .commit_block_reason
                .is_none()
        );
        rt.click("wui-pattern-rhythm-commit");
        assert!(crate::forge::pending(&rt.state));
        rt.state.song.ctl.assign_live_preset(track, "Ballast")?;
        rt.update(|s, _| assert!(sync(s)));
        rt.frame(0.016);
        let changed = rt.state.song.doc().clone();
        rt.click("wui-pattern-rhythm-preview");
        blocked(&mut rt, "Forge source changed");
        assert!(rt.find("pattern-event-0").is_some());
        rt.update(|_, tx| tx.focus("wui-pattern-rhythm-preview", true));
        rt.frame(0.016);
        let rev = rt.state.pattern_model(KEY).unwrap().revision;
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        blocked(&mut rt, "Forge source changed");
        assert!(rt.state.pattern_model(KEY).unwrap().revision > rev);
        assert!(Arc::ptr_eq(&changed, rt.state.song.doc()));
        assert!(crate::forge::pending(&rt.state));
        Ok(())
    }

    #[test]
    fn edited_phase_wraps_with_pitch_but_accent_and_swing_follow_destination() -> anyhow::Result<()>
    {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        // Add a pitched pickup outside the generator's three hits.
        rt.update(|s, _| {
            let revision = s.pattern_model(KEY).unwrap().revision;
            patterns::dispatch_pattern(
                s,
                PatternAction::ToggleHit {
                    pattern: KEY.into(),
                    step: 7,
                    revision,
                },
            );
            let revision = s.pattern_model(KEY).unwrap().revision;
            patterns::dispatch_pattern(
                s,
                PatternAction::SetArp {
                    pattern: KEY.into(),
                    step: 7,
                    offset: Some(7),
                    revision,
                },
            );
        });
        rt.frame(0.016);
        rt.click("wui-pattern-rhythm-preview");
        let old = rt.state.pattern_model(KEY).unwrap().revision;
        assert_eq!(
            rt.state.pattern_panel.preview.as_ref().unwrap().notes()[3].start,
            3456
        );
        rt.click("pattern-earlier");
        assert!(rt.state.pattern_panel.preview.is_none());
        let shifted = rt.state.pattern_model(KEY).unwrap();
        assert_eq!(
            shifted.hits,
            [false, false, true, false, false, true, true, true]
        );
        assert_eq!(shifted.arp[6], Some(7));
        rt.click("pattern-later");
        rt.click("pattern-later");
        rt.click("wui-pattern-rhythm-preview");
        let take = rt.state.pattern_panel.preview.as_ref().unwrap();
        assert_eq!(
            take.notes()
                .iter()
                .map(|n| (n.start, n.duration, n.key, n.velocity))
                .collect::<Vec<_>>(),
            [
                (0, 288, 55, 116),
                (576, 192, 48, 96),
                (1920, 288, 48, 96),
                (3456, 192, 48, 96)
            ]
        );
        let expected = take.notes().to_vec();
        // Neither a stale transform nor an earlier Commit may consume this take.
        Transform::Clear.apply(&mut rt.state, old);
        patterns::dispatch_pattern(
            &mut rt.state,
            PatternAction::Commit {
                pattern: KEY.into(),
                revision: old,
            },
        );
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(
            rt.state.pattern_panel.preview.as_ref().unwrap().notes(),
            expected
        );
        rt.click("wui-pattern-rhythm-commit");
        let clip = &rt.state.song.doc().track(track).unwrap().clips()[rt.state.clip];
        assert_eq!(Controller::midi_grid(clip)?.notes, expected);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.song.ctl.undo()?);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn reverse_clear_and_reset_keep_the_empty_ring_recoverable() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        let before = rt.state.song.doc().clone();
        rt.click("pattern-increase-4");
        rt.click("pattern-reverse");
        assert_eq!(
            rt.state.pattern_model(KEY).unwrap().hits,
            [false, true, false, false, true, false, false, true]
        );
        rt.click("wui-pattern-rhythm-preview");
        assert!(rt.state.pattern_panel.preview.is_some());
        rt.click("pattern-clear");
        rt.settle_all();
        rt.frame(0.016);
        let scene = rt.elements();
        for key in [
            "pattern-earlier",
            "pattern-later",
            "pattern-reverse",
            "pattern-clear",
            "pattern-reset",
        ] {
            let button = scene
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap();
            assert_eq!(button.disabled, key != "pattern-reset");
            let [x, y, w, h] = button.rect;
            assert!(x >= 16. && x + w <= 376. && y >= 194. && y + h <= 268.);
        }
        assert!(
            scene
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("pattern-empty"))
        );
        assert!(
            scene
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some("pattern-events") && e.disabled)
        );
        rt.click("wui-pattern-rhythm-preview");
        blocked(&mut rt, NO_HITS);
        assert!(rt.state.pattern_panel.preview.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        rt.click("pattern-reset");
        let model = rt.state.pattern_model(KEY).unwrap();
        assert_eq!(
            model.hits,
            [true, false, false, true, false, false, true, false]
        );
        assert_eq!((model.rotation, model.gate_percent), (1, 51));
        assert!(rt.state.pattern_panel.preview.is_none());
        Ok(())
    }

    #[test]
    fn mounted_ring_edits_survive_feel_changes_and_commit_only_the_listed_notes()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        let initial = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(
            rt.state
                .pattern_panel
                .preview
                .as_ref()
                .unwrap()
                .notes()
                .len(),
            3
        );
        let revision = rt.state.pattern_model(KEY).unwrap().revision;
        let (x, y) = rt.find("wui-pattern-rhythm-ring").unwrap();
        // Toggle step 2, at three o'clock. Gate changes must not regenerate it.
        rt.pointer_down(x + 68., y);
        rt.pointer_up(x + 68., y);
        rt.frame(0.016);
        assert!(rt.state.pattern_panel.preview.is_none());
        assert!(rt.state.pattern_model(KEY).unwrap().hits[2]);
        rt.click("pattern-increase-4");
        assert_eq!(rt.state.pattern_model(KEY).unwrap().gate_percent, 51);
        blocked(&mut rt, PREVIEW_FIRST);
        assert!(Arc::ptr_eq(&initial, rt.state.song.doc()));
        rt.click("wui-pattern-rhythm-preview");
        rt.settle_all();
        rt.frame(0.016);
        let scene = rt.elements();
        let events: Vec<_> = (0..4)
            .map(|i| {
                let key = format!("pattern-event-{i}");
                scene
                    .iter()
                    .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
                    .unwrap()
                    .text
                    .as_deref()
                    .unwrap()
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        assert_eq!(
            events,
            [
                "0 293 48 116",
                "960 293 48 96",
                "1536 195 48 96",
                "2880 293 48 96"
            ]
        );
        let expected = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .to_vec();
        patterns::dispatch_pattern(
            &mut rt.state,
            PatternAction::Commit {
                pattern: KEY.into(),
                revision,
            },
        );
        assert!(Arc::ptr_eq(&initial, rt.state.song.doc()));
        rt.click("wui-pattern-rhythm-commit");
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        let clip = &rt.state.song.doc().track(track).unwrap().clips()[rt.state.clip];
        assert_eq!(Controller::midi_grid(clip)?.notes, expected);
        assert!(rt.state.pattern_panel.preview.is_none());
        rt.click("wui-pattern-rhythm-preview");
        assert!(rt.state.pattern_panel.preview.is_some());
        assert!(rt.state.song.ctl.undo()?);
        assert!(sync(&mut rt.state));
        assert!(rt.state.pattern_panel.preview.is_none());
        assert!(Arc::ptr_eq(&initial, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn track_change_rejects_old_ring_and_commit_even_before_poll() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&folder.path().join("Targets.rizz"))?;
        let mut score = Score::load(&path, true)?;
        score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        s.select_track(s.song.doc().tracks().len() - 1);
        assert_ne!(s.track, 0);
        sync(&mut s);
        let before = s.song.doc().clone();
        let rev = s.pattern_model(KEY).unwrap().revision;
        patterns::dispatch_pattern(
            &mut s,
            PatternAction::Preview {
                pattern: KEY.into(),
                revision: rev,
            },
        );
        assert!(s.pattern_panel.preview.is_some());
        let revision = s.pattern_model(KEY).unwrap().revision;
        s.select_track(0);
        let stale = PatternAction::Commit {
            pattern: KEY.into(),
            revision,
        };
        patterns::dispatch_pattern(&mut s, stale.clone());
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        assert!(sync(&mut s));
        assert!(s.pattern_panel.preview.is_none());
        patterns::dispatch_pattern(&mut s, stale);
        patterns::dispatch_pattern(
            &mut s,
            PatternAction::ToggleHit {
                pattern: KEY.into(),
                step: 0,
                revision,
            },
        );
        assert!(s.pattern_model(KEY).unwrap().hits[0]);
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        Ok(())
    }

    fn text_of(rt: &Runtime<Studio>, key: &str) -> String {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap_or_default()
    }

    fn rect_of(rt: &Runtime<Studio>, key: &str) -> [f32; 4] {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .map(|e| e.rect)
            .unwrap_or_else(|| panic!("missing element {key}"))
    }

    fn press_key(rt: &mut Runtime<Studio>, key: rune::Key, ctrl: bool, shift: bool) {
        let mut event = rune::KeyEvent::from(key);
        event.mods.ctrl = ctrl;
        event.mods.shift = shift;
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    fn focus_lane(rt: &mut Runtime<Studio>) {
        rt.update(|_, tx| tx.focus("wui-arp-rhythm-canvas", true));
        rt.frame(0.016);
    }

    fn lane_point(
        rt: &Runtime<Studio>,
        step: usize,
        steps: usize,
        semitones: i32,
    ) -> (f32, f32, f32) {
        let [left, top, width, height] = rect_of(rt, "wui-arp-rhythm-canvas");
        let step_w = width / steps as f32;
        let x = left + (step as f32 + 0.5) * step_w;
        let mid_y = top + height * 0.5;
        let semitone_h = height / 2.0 / 24.0;
        (x, mid_y, mid_y - semitones as f32 * semitone_h)
    }

    fn lane_drag(rt: &mut Runtime<Studio>, step: usize, steps: usize, semitones: i32) {
        let (x, from_y, to_y) = lane_point(rt, step, steps, semitones);
        rt.pointer_move(x, from_y);
        rt.pointer_down(x, from_y);
        rt.frame(0.016);
        for i in 1..=4 {
            let f = i as f32 / 4.0;
            rt.pointer_move(x, from_y + (to_y - from_y) * f);
            rt.frame(0.016);
        }
        rt.pointer_up(x, to_y);
        rt.frame(0.016);
    }

    #[test]
    fn ui01_pointer_drag_edits_pitch_once_and_rest_keeps_honest_readout() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        let before = rt.state.pattern_model(KEY).unwrap().clone();
        assert!(before.arp.is_empty());
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(0));
        let readout = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(readout.contains("step 1"), "{readout}");
        assert!(readout.contains("offset +0 st"), "{readout}");
        assert!(readout.contains("MIDI 48"), "{readout}");
        assert!(readout.contains("gate 50% global"), "{readout}");
        let canvas = rect_of(&rt, "wui-arp-rhythm-canvas");
        assert!((canvas[0] - 384.0).abs() < 0.5, "{canvas:?}");
        assert!((canvas[2] - 360.0).abs() < 0.5, "{canvas:?}");
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let rev = before.revision;

        // Step 0 is a hit (E(3,8) rotated one). Drag up seven semitones.
        let (x, mid_y, up_y) = lane_point(&rt, 0, 8, 7);
        rt.pointer_move(x, mid_y);
        rt.pointer_down(x, mid_y);
        rt.frame(0.016);
        rt.pointer_move(x, up_y);
        rt.frame(0.016);
        assert!(rt.state.pattern_panel.arp_ui.drag.is_some());
        assert_eq!(
            rt.state.pattern_model(KEY).unwrap().arp,
            before.arp,
            "no mid-gesture host write"
        );
        assert_eq!(rt.state.pattern_model(KEY).unwrap().revision, rev);
        let live = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(live.contains("offset +7 st"), "{live}");
        assert!(live.contains("MIDI 55"), "{live}");
        rt.pointer_up(x, up_y);
        rt.frame(0.016);
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.arp.len(), 8);
        assert_eq!(model.arp[0], Some(7));
        assert!(model.revision > rev);
        assert!(rt.state.pattern_panel.preview.is_none());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        let after = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(after.contains("offset +7 st"), "{after}");
        assert!(after.contains("MIDI 55"), "{after}");

        // Horizontal drag must not invent per-step gate changes.
        let (x, y, _) = lane_point(&rt, 0, 8, 0);
        let rev = rt.state.pattern_model(KEY).unwrap().revision;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_move(x + canvas[2] / 8.0, y);
        rt.frame(0.016);
        rt.pointer_up(x + canvas[2] / 8.0, y);
        rt.frame(0.016);
        let unchanged = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(unchanged.revision, rev, "horizontal gate drag is refused");
        assert_eq!(unchanged.arp[0], Some(7));
        assert_eq!(unchanged.gate_percent, 50);

        // Step 1 is a rest: press keys the cursor but edits nothing.
        let (x, mid_y, _) = lane_point(&rt, 1, 8, 0);
        rt.pointer_move(x, mid_y);
        rt.pointer_down(x, mid_y);
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(1));
        assert!(rt.state.pattern_panel.arp_ui.drag.is_none());
        rt.pointer_move(x + 20.0, mid_y - 20.0);
        rt.pointer_up(x + 20.0, mid_y - 20.0);
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp, unchanged.arp);
        let rest = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(rest.contains("step 2"), "{rest}");
        assert!(rest.contains("rest"), "{rest}");

        // Negative semitones and positive clamp are exact.
        lane_drag(&mut rt, 3, 8, -5);
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.arp[3], Some(-5));
        let negative = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(negative.contains("step 4"), "{negative}");
        assert!(negative.contains("offset -5 st"), "{negative}");
        assert!(negative.contains("MIDI 43"), "{negative}");
        lane_drag(&mut rt, 6, 8, 40);
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.arp[6], Some(24), "clamped at +24");
        let rev = model.revision;
        lane_drag(&mut rt, 6, 8, 1);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().revision, rev);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[6], Some(24));
        Ok(())
    }

    #[test]
    fn ui01_keyboard_pitch_reset_and_negative_offsets_are_exact() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        focus_lane(&mut rt);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(0));

        press_key(&mut rt, rune::Key::Right, false, false);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(1));
        press_key(&mut rt, rune::Key::Up, false, false);
        assert!(rt.state.pattern_model(KEY).unwrap().arp.is_empty());
        press_key(&mut rt, rune::Key::Left, false, false);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(0));

        press_key(&mut rt, rune::Key::Up, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(1));
        press_key(&mut rt, rune::Key::Down, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], None);
        press_key(&mut rt, rune::Key::Up, false, false);
        press_key(&mut rt, rune::Key::Down, false, true);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(-11));
        let negative = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(negative.contains("offset -11 st"), "{negative}");
        assert!(negative.contains("MIDI 37"), "{negative}");
        assert!(rt.state.pattern_panel.status.contains("Draft changed"));

        press_key(&mut rt, rune::Key::Home, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], None);
        assert!(rt.state.pattern_panel.arp_ui.cursor == Some(0));
        let reset = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(reset.contains("offset +0 st"), "{reset}");

        press_key(&mut rt, rune::Key::Up, false, true);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(12));
        press_key(&mut rt, rune::Key::Up, false, true);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(24));
        let rev = rt.state.pattern_model(KEY).unwrap().revision;
        press_key(&mut rt, rune::Key::Up, false, true);
        assert_eq!(
            rt.state.pattern_model(KEY).unwrap().revision,
            rev,
            "clamping at +24 is a no-op"
        );

        press_key(&mut rt, rune::Key::Delete, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], None);
        for _ in 0..3 {
            press_key(&mut rt, rune::Key::Up, false, false);
        }
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(3));
        rt.frame(0.016);
        rt.click("pattern-arp-reset");
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], None);
        let reset = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(reset.contains("offset +0 st"), "{reset}");
        rt.frame(0.016);
        let reset_button = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("pattern-arp-reset"))
            .unwrap();
        assert!(reset_button.disabled, "reset is unavailable at base pitch");
        Ok(())
    }

    #[test]
    fn ui01_pitch_preview_append_undo_redo_and_cold_reopen() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        let initial = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        focus_lane(&mut rt);
        for _ in 0..7 {
            press_key(&mut rt, rune::Key::Up, false, false);
        }
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(7));

        rt.click("wui-pattern-rhythm-preview");
        let first: Vec<_> = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .iter()
            .map(|n| (n.start, n.duration, n.key, n.velocity))
            .collect();
        assert_eq!(
            first,
            vec![(0, 288, 55, 116), (1536, 192, 48, 96), (2880, 288, 48, 96)]
        );
        let first_row = text_of(&rt, "pattern-event-0");
        assert_eq!(
            first_row.split_whitespace().collect::<Vec<_>>(),
            vec!["0", "288", "55", "116"]
        );
        let first_notes = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .to_vec();
        rt.click("wui-pattern-rhythm-commit");
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        assert!(rt.state.pattern_panel.preview.is_none());
        let starter_end = {
            let clips = rt.state.song.doc().track(track).unwrap().clips();
            assert_eq!(clips.len(), 1);
            assert_eq!(Controller::midi_grid(&clips[0])?.notes, first_notes);
            clips[0].end().get()
        };
        assert!(rt.state.song.ctl.undo()?);
        assert!(sync(&mut rt.state));
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&initial, rt.state.song.doc()));
        assert!(rt.state.pattern_panel.preview.is_none());
        assert!(rt.state.song.ctl.redo()?);
        let _ = sync(&mut rt.state);
        rt.frame(0.016);
        {
            let clips = rt.state.song.doc().track(track).unwrap().clips();
            assert_eq!(Controller::midi_grid(&clips[0])?.notes, first_notes);
        }
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

        // Edit a second hit (+5 on step 3) and append a fresh bar.
        let (x, y, _) = lane_point(&rt, 3, 8, 0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(3));
        focus_lane(&mut rt);
        for _ in 0..5 {
            press_key(&mut rt, rune::Key::Up, false, false);
        }
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[3], Some(5));
        rt.click("wui-pattern-rhythm-preview");
        let take = rt.state.pattern_panel.preview.as_ref().unwrap();
        assert_eq!(
            take.start(),
            starter_end,
            "append starts after the first clip's bar"
        );
        let second: Vec<_> = take
            .notes()
            .iter()
            .map(|n| (n.start, n.duration, n.key, n.velocity))
            .collect();
        assert_eq!(
            second,
            vec![(0, 288, 55, 116), (1536, 192, 53, 96), (2880, 288, 48, 96)]
        );
        let second_notes = take.notes().to_vec();
        rt.click("wui-pattern-rhythm-commit");
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        {
            let clips = rt.state.song.doc().track(track).unwrap().clips();
            assert_eq!(clips.len(), 2);
            assert_eq!(clips[0].start().get(), 0);
            assert_eq!(clips[1].start().get(), starter_end);
            assert_eq!(Controller::midi_grid(&clips[0])?.notes, first_notes);
            assert_eq!(Controller::midi_grid(&clips[1])?.notes, second_notes);
        }

        let saved = folder.path().join("Arp Committed.rizz");
        rt.state.song.ctl.save_as(&saved)?;
        drop(rt);
        let reopened = Controller::open(saved, true)?;
        let project = reopened.project();
        let track = project.track(track).unwrap();
        let clips = track.clips();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].start().get(), 0);
        assert_eq!(clips[1].start().get(), starter_end);
        assert_eq!(Controller::midi_grid(&clips[0])?.notes, first_notes);
        assert_eq!(Controller::midi_grid(&clips[1])?.notes, second_notes);
        Ok(())
    }

    #[test]
    fn ui01_rotation_transforms_and_step_count_keep_pitches_attached() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        focus_lane(&mut rt);
        for _ in 0..7 {
            press_key(&mut rt, rune::Key::Up, false, false);
        }
        let (x, y, _) = lane_point(&rt, 3, 8, 0);
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        focus_lane(&mut rt);
        for _ in 0..3 {
            press_key(&mut rt, rune::Key::Down, false, false);
        }
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(7));
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[3], Some(-3));

        // Rotation 1 -> 2 shifts hits right one step; pitches move with them.
        rt.click("pattern-increase-2");
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.rotation, 2);
        assert_eq!(
            model.hits,
            [false, true, false, false, true, false, false, true]
        );
        assert_eq!(model.arp[1], Some(7));
        assert_eq!(model.arp[4], Some(-3));
        assert_eq!(model.arp[0], None);
        rt.click("wui-pattern-rhythm-preview");
        let keys = |rt: &Runtime<Studio>| -> Vec<u8> {
            rt.state
                .pattern_panel
                .preview
                .as_ref()
                .unwrap()
                .notes()
                .iter()
                .map(|n| n.key)
                .collect()
        };
        assert_eq!(keys(&rt), vec![55, 45, 48]);

        // Reverse moves hits and pitches together.
        rt.click("pattern-reverse");
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(
            model.hits,
            [true, false, false, true, false, false, true, false]
        );
        assert_eq!(model.arp[3], Some(-3));
        assert_eq!(model.arp[6], Some(7));
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(keys(&rt), vec![48, 45, 55]);

        // Later wraps one step and keeps each pitch on its hit.
        rt.click("pattern-later");
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(
            model.hits,
            [false, true, false, false, true, false, false, true]
        );
        assert_eq!(model.arp[4], Some(-3));
        assert_eq!(model.arp[7], Some(7));
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(keys(&rt), vec![48, 45, 55]);

        // Growing steps keeps surviving offsets and lets new steps use base key.
        rt.click("pattern-increase-0");
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.steps, 9);
        assert_eq!(model.arp[4], Some(-3));
        assert_eq!(model.arp[7], Some(7));
        let arp = rt.state.pattern_panel.arp_model.as_ref().unwrap();
        assert_eq!(arp.steps.len(), 9);
        assert_eq!(arp.steps[4].offset, Some(-3));
        assert_eq!(arp.steps[7].offset, Some(7));
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(keys(&rt), vec![48, 45, 55]);
        // Shrinking truncates offsets beyond the visible steps, never panics.
        for _ in 0..5 {
            rt.click("pattern-decrease-0");
        }
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.steps, 4);
        assert!(model.arp.len() <= 4);
        assert!(model.arp.iter().flatten().next().is_none());
        assert_eq!(
            rt.state
                .pattern_panel
                .arp_model
                .as_ref()
                .unwrap()
                .steps
                .len(),
            4
        );
        // Growing again leaves removed offsets cleared, not misaligned.
        for _ in 0..4 {
            rt.click("pattern-increase-0");
        }
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.steps, 8);
        assert!(model.arp.iter().flatten().next().is_none());
        rt.click("wui-pattern-rhythm-preview");
        assert!(keys(&rt).iter().all(|&key| key == 48));
        Ok(())
    }

    #[test]
    fn ui01_stale_and_out_of_range_actions_are_refused_and_global_gate_stays_global()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        let rev = rt.state.pattern_model(KEY).unwrap().revision;
        let before = rt.state.pattern_model(KEY).unwrap().clone();
        let doc_before = rt.state.song.doc().clone();
        for offset in [Some(25), Some(-25), Some(127)] {
            assert!(
                patterns::reduce(
                    &mut rt.state,
                    PatternAction::SetArp {
                        pattern: KEY.into(),
                        step: 0,
                        offset,
                        revision: rev,
                    },
                )
                .is_empty()
            );
        }
        assert!(
            patterns::reduce(
                &mut rt.state,
                PatternAction::SetArp {
                    pattern: KEY.into(),
                    step: 0,
                    offset: Some(7),
                    revision: rev + 1,
                },
            )
            .is_empty()
        );
        assert!(Arc::ptr_eq(&rt.state.song.doc(), &doc_before));
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp, before.arp);

        // The existing global Gate % stays the one truthful gate control.
        focus_lane(&mut rt);
        rt.click("pattern-increase-4");
        let model = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(model.gate_percent, 51);
        let readout = text_of(&rt, "wui-arp-rhythm-readout");
        assert!(readout.contains("gate 51% global"), "{readout}");
        let arp = rt.state.pattern_panel.arp_model.as_ref().unwrap();
        assert!(!arp.gates_supported);
        assert!((arp.steps[0].gate - 0.51).abs() < 1e-6);

        // Per-step gate keyboard and direct intent paths are refused.
        let rev = model.revision;
        let seq = rt.state.pattern_panel.arp_ui.gesture_seq;
        // Clicking the Gate + button moved focus to it; return focus to the
        // lane so Ctrl+Up actually exercises the canvas refusal branch.
        focus_lane(&mut rt);
        press_key(&mut rt, rune::Key::Up, true, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().revision, rev);
        assert_eq!(rt.state.pattern_panel.arp_ui.gesture_seq, seq);
        rt.state.emit_arp_lane(ArpLaneIntent::GateSet {
            lane: KEY.into(),
            step: 0,
            gate: 0.2,
            gesture_id: 99,
        });
        assert_eq!(rt.state.pattern_model(KEY).unwrap().revision, rev);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().gate_percent, 51);
        Ok(())
    }

    #[test]
    fn ui01_cancelled_drag_discards_in_flight_pitch() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        let before = rt.state.pattern_model(KEY).unwrap().clone();
        let (x, mid_y, up_y) = lane_point(&rt, 0, 8, 7);
        rt.pointer_move(x, mid_y);
        rt.pointer_down(x, mid_y);
        rt.frame(0.016);
        rt.pointer_move(x, up_y);
        rt.frame(0.016);
        assert!(rt.state.pattern_panel.arp_ui.drag.is_some());
        assert!(text_of(&rt, "wui-arp-rhythm-readout").contains("offset +7 st"));
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(
            rt.state.pattern_panel.arp_ui.drag.is_none(),
            "cancelled drag must clear the in-flight gesture"
        );
        let after = rt.state.pattern_model(KEY).unwrap().clone();
        assert_eq!(after.arp, before.arp, "cancelled drag must not commit");
        assert_eq!(after.revision, before.revision);
        assert!(rt.state.pattern_panel.preview.is_none());
        Ok(())
    }

    #[test]
    fn ui01_reset_works_after_repeated_and_failed_preview() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        focus_lane(&mut rt);
        press_key(&mut rt, rune::Key::Up, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(1));
        rt.click("wui-pattern-rhythm-preview");
        assert!(rt.state.pattern_panel.preview.is_some());
        // A second Preview bumps the draft revision even though the commit
        // block reason does not change; the arp projection must stay current.
        rt.click("wui-pattern-rhythm-preview");
        assert_eq!(
            rt.state.pattern_panel.arp_model.as_ref().unwrap().revision,
            rt.state.pattern_model(KEY).unwrap().revision
        );
        rt.frame(0.016);
        rt.click("pattern-arp-reset");
        assert_eq!(
            rt.state.pattern_model(KEY).unwrap().arp[0],
            None,
            "Reset must work after a repeated Preview"
        );

        // A busy controller can refuse a preview while preview is None; the
        // revision bump still keeps Reset and keyboard editing alive.
        focus_lane(&mut rt);
        press_key(&mut rt, rune::Key::Up, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().arp[0], Some(1));
        rt.update(|s, _| s.song.ctl.begin_gesture("Busy preview"));
        rt.click("wui-pattern-rhythm-preview");
        assert!(rt.state.pattern_panel.preview.is_none());
        assert_eq!(
            rt.state.pattern_panel.arp_model.as_ref().unwrap().revision,
            rt.state.pattern_model(KEY).unwrap().revision
        );
        rt.frame(0.016);
        rt.click("pattern-arp-reset");
        assert_eq!(
            rt.state.pattern_model(KEY).unwrap().arp[0],
            None,
            "Reset must work after a failed Preview"
        );
        rt.update(|s, _| s.song.ctl.end_gesture());
        Ok(())
    }

    #[test]
    fn ui01_pattern_controls_keep_keyboard_spinbuttons() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _) = mounted(&folder)?;
        rt.update(|_, tx| tx.focus("wui-pattern-rhythm-ctl-steps", true));
        rt.frame(0.016);
        let steps = rt.state.pattern_model(KEY).unwrap().steps;
        press_key(&mut rt, rune::Key::Right, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().steps, steps + 1);
        press_key(&mut rt, rune::Key::Left, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().steps, steps);
        rt.update(|_, tx| tx.focus("wui-pattern-rhythm-ctl-gate", true));
        rt.frame(0.016);
        let gate = rt.state.pattern_model(KEY).unwrap().gate_percent;
        press_key(&mut rt, rune::Key::Up, false, false);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().gate_percent, gate + 1);
        let rev = rt.state.pattern_model(KEY).unwrap().revision;
        assert!(
            patterns::reduce(
                &mut rt.state,
                PatternAction::Adjust {
                    pattern: KEY.into(),
                    param: PatternParam::Steps,
                    delta: 1,
                    revision: rev + 1,
                },
            )
            .is_empty()
        );
        Ok(())
    }

    #[test]
    fn ui01_compose_pattern_at_1280x720_shows_full_lane() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&folder.path().join("Compose.rizz"))?;
        let mut score = Score::load(&path, true)?;
        let track = score.ctl.add_forge_track("Gold Finch")?;
        score.reindex();
        let mut s = Studio::new(score);
        s.select_track(
            s.song
                .doc()
                .tracks()
                .iter()
                .position(|t| t.id() == track)
                .unwrap(),
        );
        s.layout = Default::default();
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        s.layout.bottom_open = true;
        s.layout.float_editor = false;
        s.layout.bottom_height_editor = 360.;
        s.switch(crate::Page::Arrange);
        crate::workspace::open(&mut s);
        crate::workspace_ui::Host::emit(
            &mut s,
            crate::workspace_ui::Intent::ActivateTab {
                tab: crate::workspace::Panel::Pattern.key().into(),
            },
        );
        assert!(crate::workspace::mounted(
            &s,
            crate::workspace::Panel::Pattern
        ));
        let mut rt = Runtime::new(s, crate::view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        rt.settle_all();
        rt.frame(0.016);
        rt.settle_all();
        rt.frame(0.016);
        assert!(
            rt.try_click("pattern-arp-reset").is_ok(),
            "Reset pitch must be fully visible at 1280x720 Compose"
        );
        assert!(rt.try_click("wui-arp-rhythm-canvas").is_ok());
        assert!(rt.try_click("wui-pattern-rhythm-ctl-steps").is_ok());
        assert!(rt.try_click("pattern-earlier").is_ok());
        let canvas = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("wui-arp-rhythm-canvas"))
            .expect("arp canvas")
            .rect;
        assert!(
            (canvas[2] - 240.).abs() < 8.,
            "lane width in the 640pt Compose pane: {canvas:?}"
        );
        // Step 8 (index 7) must be reachable inside the visible pane.
        let x = canvas[0] + canvas[2] * (7.5 / 8.0);
        let y = canvas[1] + canvas[3] * 0.5;
        rt.pointer_move(x, y);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_panel.arp_ui.cursor, Some(7));
        Ok(())
    }

    #[test]
    fn p8_copy_rejects_selection_change_without_a_document_edit() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track) = mounted(&folder)?;
        rt.click("wui-pattern-rhythm-preview");
        rt.click("wui-pattern-rhythm-commit");
        rt.frame(0.016);
        let s = &mut rt.state;
        let source = selected_editable_midi(s).unwrap().0;
        let before = s.song.doc().clone();
        let rev = s.song.ctl.document_revision();
        let depth = s.song.ctl.undo_stack().undo_len();
        let other = before
            .tracks()
            .iter()
            .position(|t| t.id() != track)
            .unwrap();
        s.select_track(other);
        copy_selected_variation(s, Arc::downgrade(&before), rev, source);
        assert_eq!(s.pattern_panel.status, STALE_STATUS);
        assert!(Arc::ptr_eq(&before, s.song.doc()));
        assert_eq!(s.song.ctl.document_revision(), rev);
        assert_eq!(s.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    }

    #[test]
    fn p8_printed_drum_target_shows_accessible_refusal_and_valid_independent_variation_path()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, _initial_track) = mounted(&folder)?;
        let drum_clip = rt.state.song.ctl.add_drum_track()?;
        rt.state.song.reindex();
        let drum_track_idx = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.clip(drum_clip).is_some())
            .unwrap();
        let drum_track_id = rt.state.song.doc().tracks()[drum_track_idx].id();
        rt.update(|s, _| {
            s.select_track(drum_track_idx);
            assert!(sync(s));
        });
        rt.frame(0.016);
        rt.settle_all();

        // Precise accessible refusal for printed Drum Rack target
        let scene = rt.elements();
        let refusal = scene
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("pattern-refusal"))
            .unwrap();
        assert_eq!(refusal.role, "alert");
        assert!(
            refusal
                .text
                .as_deref()
                .unwrap()
                .contains("Drum Rack uses printed PCM clips")
        );
        blocked(&mut rt, "Drum Rack print");

        // Pointer path to open the Drum Rack's dedicated editor selects a rack clip on this track
        // even when a non-rack audio clip is currently selected.
        let wav_path = folder.path().join("Extra.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(&wav_path, spec)?;
        for _ in 0..4800 {
            writer.write_sample(0_i16)?;
            writer.write_sample(0_i16)?;
        }
        writer.finalize()?;
        let audio_clip =
            rt.state
                .song
                .ctl
                .import_audio(&wav_path, drum_track_id, 4 * TICKS_PER_BAR)?;
        rt.state.song.reindex();
        let audio_idx = rt
            .state
            .song
            .doc()
            .track(drum_track_id)
            .unwrap()
            .clips()
            .iter()
            .position(|c| c.id() == audio_clip)
            .unwrap();
        let rack_idx = rt
            .state
            .song
            .doc()
            .track(drum_track_id)
            .unwrap()
            .clips()
            .iter()
            .position(|c| c.id() == drum_clip)
            .unwrap();
        rt.update(|s, _| {
            s.clip = audio_idx;
            sync(s);
        });
        rt.frame(0.016);
        rt.settle_all();
        let drum_before = rt.state.song.doc().track(drum_track_id).unwrap().clone();
        rt.click("pattern-open-drums");
        rt.frame(0.016);
        assert!(matches!(rt.state.page, crate::Page::Drums));
        assert_eq!(rt.state.clip, rack_idx);
        rt.state.page = crate::Page::Arrange;
        rt.frame(0.016);

        // Edit draft before creating the variation track to verify draft survives
        rt.click("pattern-earlier");
        rt.frame(0.016);
        let expected_hits = rt.state.pattern_model(KEY).unwrap().hits.clone();

        // Keyboard Enter on New variation track creates an independent live MIDI track
        let before_tracks = rt.state.song.doc().tracks().len();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();
        rt.update(|_, tx| tx.focus("pattern-new-variation-track", true));
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert_eq!(rt.state.song.doc().tracks().len(), before_tracks + 1);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo + 1);
        assert!(rt.find("pattern-refusal").is_none());
        assert_eq!(rt.state.pattern_model(KEY).unwrap().hits, expected_hits);
        // Original Drum Rack track was never retargeted or mutated
        assert_eq!(
            rt.state.song.doc().track(drum_track_id).unwrap().clips(),
            drum_before.clips()
        );

        // Preview and Commit original notes at bar 1 on the new independent live track
        let live_track_id = rt.state.song.doc().tracks()[rt.state.track].id();
        rt.click("wui-pattern-rhythm-preview");
        rt.frame(0.016);
        let expected_orig = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .to_vec();
        rt.click("wui-pattern-rhythm-commit");
        rt.frame(0.016);
        let clips = rt.state.song.doc().track(live_track_id).unwrap().clips();
        assert_eq!(clips.len(), 1);
        let orig_clip_id = clips[0].id();
        assert_eq!(
            crate::Controller::midi_grid(&clips[0])?.notes,
            expected_orig
        );

        // Clearing all draft hits must keep Copy variation available for the selected MIDI clip
        rt.click("pattern-clear");
        rt.frame(0.016);
        assert!(rt.find("pattern-copy-variation").is_some());
        rt.click("pattern-copy-variation");
        rt.frame(0.016);
        let clips = rt.state.song.doc().track(live_track_id).unwrap().clips();
        assert_eq!(clips.len(), 2);
        assert_eq!(clips[0].id(), orig_clip_id);
        let copy_clip_id = clips[1].id();
        assert_ne!(copy_clip_id, orig_clip_id);
        assert_eq!(rt.state.clip, 1);
        rt.click("pattern-reset");
        rt.frame(0.016);

        // Edit draft (Reverse), Preview, check original-vs-draft comparison text, and Commit bar 3
        rt.click("pattern-reverse");
        rt.click("wui-pattern-rhythm-preview");
        rt.frame(0.016);
        let scene = rt.elements();
        let compare = scene
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("pattern-compare"))
            .unwrap();
        let compare_text = compare.text.as_deref().unwrap();
        assert!(compare_text.contains("Original bar 5"), "{compare_text}");
        assert!(compare_text.contains("Draft bar 9"), "{compare_text}");
        let expected_rev = rt
            .state
            .pattern_panel
            .preview
            .as_ref()
            .unwrap()
            .notes()
            .to_vec();
        rt.click("wui-pattern-rhythm-commit");
        rt.frame(0.016);
        let clips = rt.state.song.doc().track(live_track_id).unwrap().clips();
        assert_eq!(clips.len(), 3);
        let rev_clip_id = clips[2].id();
        assert_eq!(crate::Controller::midi_grid(&clips[2])?.notes, expected_rev);
        assert_eq!(
            crate::Controller::midi_grid(&clips[0])?.notes,
            expected_orig
        );

        // One undo removes bar 3; redo restores bar 3 with identical notes
        assert!(rt.state.song.ctl.undo()?);
        rt.state.song.reindex();
        sync(&mut rt.state);
        rt.frame(0.016);
        assert_eq!(
            rt.state
                .song
                .doc()
                .track(live_track_id)
                .unwrap()
                .clips()
                .len(),
            2
        );
        assert!(rt.state.song.ctl.redo()?);
        rt.state.song.reindex();
        sync(&mut rt.state);
        rt.frame(0.016);
        let clips = rt.state.song.doc().track(live_track_id).unwrap().clips();
        assert_eq!(clips.len(), 3);
        assert_eq!(clips[2].id(), rev_clip_id);
        assert_eq!(crate::Controller::midi_grid(&clips[2])?.notes, expected_rev);
        Ok(())
    }

    #[test]
    fn p8_stale_target_refusal_and_typing_precedence_preserve_document_and_redo()
    -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let (mut rt, track_id) = mounted(&folder)?;

        // Commit a pattern so Copy variation is mounted, then establish a non-empty redo stack
        rt.click("wui-pattern-rhythm-preview");
        rt.click("wui-pattern-rhythm-commit");
        rt.state.song.ctl.set_pan(track_id, 0.25)?;
        assert!(rt.state.song.ctl.undo()?);
        rt.state.song.reindex();
        sync(&mut rt.state);
        assert!(rt.state.song.ctl.undo_stack().redo_len() > 0);
        rt.frame(0.016);

        let before_doc = rt.state.song.doc().clone();
        let before_rev = rt.state.song.ctl.document_revision();
        let before_undo = rt.state.song.ctl.undo_stack().undo_len();
        let before_redo = rt.state.song.ctl.undo_stack().redo_len();
        let assert_unchanged = |rt: &Runtime<Studio>| {
            assert!(Arc::ptr_eq(&before_doc, rt.state.song.doc()));
            assert_eq!(rt.state.song.ctl.document_revision(), before_rev);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), before_undo);
            assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), before_redo);
        };

        // Typing precedence: active modal prompt blocks Copy variation, transforms, and Commit
        rt.update(|s, _| {
            s.prompt = Some(crate::session::Transition::Close);
            sync(s);
        });
        rt.frame(0.016);
        rt.settle_all();
        rt.click("pattern-copy-variation");
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_panel.status, TYPING_BLOCK.1);
        assert_unchanged(&rt);
        rt.update(|s, _| {
            s.prompt = None;
            sync(s);
        });
        rt.frame(0.016);
        rt.click("wui-pattern-rhythm-preview");
        rt.frame(0.016);
        rt.update(|s, _| {
            s.prompt = Some(crate::session::Transition::Close);
            sync(s);
        });
        rt.frame(0.016);
        rt.settle_all();
        blocked(&mut rt, TYPING_BLOCK.0);
        let hits_before = rt.state.pattern_model(KEY).unwrap().hits.clone();
        rt.click("pattern-earlier");
        rt.frame(0.016);
        assert_eq!(rt.state.pattern_model(KEY).unwrap().hits, hits_before);
        assert_eq!(rt.state.pattern_panel.status, TYPING_BLOCK.1);
        assert_unchanged(&rt);
        rt.update(|s, _| {
            s.prompt = None;
            sync(s);
        });
        rt.frame(0.016);
        rt.settle_all();

        // Stale target refusal: advance document revision via edit+undo, then fire stale copy
        let stale_doc = Arc::downgrade(rt.state.song.doc());
        let stale_rev = rt.state.song.ctl.document_revision();
        let orig_clip_id = rt.state.song.doc().track(track_id).unwrap().clips()[0].id();
        rt.state.song.ctl.set_pan(track_id, -0.15)?;
        assert!(rt.state.song.ctl.undo()?);
        rt.state.song.reindex();
        let after_doc = rt.state.song.doc().clone();
        let after_rev = rt.state.song.ctl.document_revision();
        let after_redo = rt.state.song.ctl.undo_stack().redo_len();
        assert!(after_redo > 0);
        // Dispatch stale copy before sync catches up
        copy_selected_variation(&mut rt.state, stale_doc, stale_rev, orig_clip_id);
        assert_eq!(rt.state.pattern_panel.status, STALE_STATUS);
        assert!(Arc::ptr_eq(&after_doc, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), after_rev);
        assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), after_redo);
        Ok(())
    }

    #[test]
    fn p8_compact_layout_keeps_refusal_and_variation_controls_operable() -> anyhow::Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&folder.path().join("Compact.rizz"))?;
        let mut score = Score::load(&path, true)?;
        let blank = score.ctl.project().clone();
        let strings_id = score.ctl.add_manifold_track(&blank)?;
        score.reindex();
        let mut studio = Studio::new(score);
        let strings_idx = studio
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == strings_id)
            .unwrap();
        studio.select_track(strings_idx);
        assert!(sync(&mut studio));
        let strings_before = studio.song.doc().track(strings_id).unwrap().clone();

        // Compact viewport smaller than MIN_W x MIN_H triggers scrollable wrapper
        let mut rt = Runtime::new(
            studio,
            |s: &Studio, cx: &mut Cx<Studio>| view(s, cx, 520., 220.),
            (520., 220.),
            Env::new(true, 1.),
        );
        rt.frame(0.);

        let scene = rt.elements();
        let find_el = |key: &str| {
            scene
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap()
        };
        let refusal = find_el("pattern-refusal");
        assert_eq!(refusal.role, "alert");
        assert!(
            refusal
                .text
                .as_deref()
                .unwrap()
                .contains("Strings owns a printed score")
        );
        let new_var = find_el("pattern-new-variation-track");
        let open_notes = find_el("pattern-open-strings");
        assert!(new_var.rect[2] > 0. && new_var.rect[3] > 0.);
        assert!(open_notes.rect[2] > 0. && open_notes.rect[3] > 0.);
        assert!(new_var.rect[0] + new_var.rect[2] <= open_notes.rect[0] + 0.5);

        // Keyboard Enter works in compact layout and leaves Strings track untouched
        rt.update(|_, tx| tx.focus("pattern-new-variation-track", true));
        rt.frame(0.016);
        let enter = rune::KeyEvent::from(rune::Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        rt.frame(0.016);
        assert!(rt.find("pattern-refusal").is_none());
        assert_ne!(
            rt.state.song.doc().tracks()[rt.state.track].id(),
            strings_id
        );
        assert_eq!(
            rt.state.song.doc().track(strings_id).unwrap().clips(),
            strings_before.clips()
        );
        Ok(())
    }
}
