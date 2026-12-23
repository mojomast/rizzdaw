//! One editable rhythm draft. A preview owns the exact take shown in the
//! event list; commit consumes that take without running the generator again.
#![cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]

use crate::{
    Studio,
    design::{CAPTION, LABEL, NUMBER, SECTION},
    workspace_ui::patterns::{
        self, PatternAction, PatternHost, PatternIntent, PatternModel, PatternParam, PatternUi,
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
    if revision != s.song.ctl.document_revision() || !Arc::ptr_eq(&expected_doc, s.song.doc()) {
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
            SetRotation { pattern, value, .. } if pattern == model.key => model.rotation = value,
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

const MIN_W: f32 = 760.;
const MIN_H: f32 = 280.;

/// UIW10's six keyboard spinbuttons share their reducer with these pointer
/// steppers. The ring, Preview and Commit are the original UIW10 controls.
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
        .on_key_preview(move |s: &mut Studio, ev, _tx| match ev.key {
            Key::Enter => {
                run_key(s);
                true
            }
            _ => false,
        })
}

fn panel_view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let state = &s.pattern_panel;
    let mut panel = el().key("pattern-panel").size(w, h).fill(t.background);
    let Some(model) = s.pattern_model(KEY) else {
        return panel.child(
            text("Refreshing MIDI destination…")
                .font(LABEL)
                .color(t.secondary)
                .absolute(16., 12.),
        );
    };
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
    panel = panel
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
        .child(patterns::view(s, cx, t, model).w(396.).absolute(16., 32.));

    for (index, (param, label, value)) in [
        (PatternParam::Steps, "Steps", model.steps),
        (PatternParam::Pulses, "Pulses", model.pulses),
        (PatternParam::Rotation, "Rotation", model.rotation),
        (PatternParam::Swing, "Swing %", model.swing_percent),
        (PatternParam::Gate, "Gate %", model.gate_percent),
        (PatternParam::Accent, "Accent", model.accent),
    ]
    .into_iter()
    .enumerate()
    {
        let y = 38. + index as f32 * 26.;
        panel = panel
            .child(
                text(label)
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(188., y + 3.),
            )
            .child(
                text(value.to_string())
                    .font(NUMBER)
                    .color(t.text)
                    .absolute(298., y + 3.),
            );
        for (delta, symbol, x, verb) in [(-1, "−", 260., "decrease"), (1, "+", 334., "increase")]
        {
            panel = panel.child(
                el().key(format!("pattern-{verb}-{index}"))
                    .role("button")
                    .label(format!("{verb} {label}"))
                    .focusable(true)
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

    let x = 420.;
    let width = w - x - 14.;
    let mut edits = el()
        .key("pattern-transforms")
        .role("group")
        .label("Edit current rhythm")
        .size(width, 60.)
        .fill(t.panel)
        .radius(t.panel_radius)
        .child(
            text("Edit hits  ·  Earlier / Later wrap by one step")
                .font(LABEL)
                .color(t.text)
                .absolute(10., 6.),
        );
    for (key, title, left, size, action) in [
        ("pattern-earlier", "Earlier", 8., 56., Transform::Earlier),
        ("pattern-later", "Later", 68., 48., Transform::Later),
        ("pattern-reverse", "Reverse", 120., 66., Transform::Reverse),
        ("pattern-clear", "Clear", 204., 52., Transform::Clear),
        ("pattern-reset", "Reset", 260., 56., Transform::Reset),
    ] {
        let enabled = action.enabled(model);
        edits = edits.child(
            el().key(key)
                .role("button")
                .label(title)
                .focusable(true)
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
                .absolute(left, 27.),
        );
    }
    panel = panel.child(edits.absolute(x, 10.));
    let mut events = el()
        .key("pattern-events")
        .role("group")
        .label("MIDI event preview")
        .disabled(count == 0)
        .size(width, h - 120.)
        .radius(t.panel_radius)
        .fill(t.panel)
        .child(
            text("MIDI preview · non-audio")
                .font(SECTION)
                .color(t.text)
                .absolute(12., 10.),
        )
        .child(
            text(format!("Destination: {name}"))
                .key("pattern-target")
                .font(LABEL)
                .color(t.secondary)
                .absolute(12., 34.),
        );
    let doc = Arc::downgrade(s.song.doc());
    let doc_rev = s.song.ctl.document_revision();
    let target_id = selected(s);
    let selected_midi = selected_editable_midi(s);
    if let Some(refusal) = state.refusal {
        events = events.child(
            text(refusal.detail())
                .key("pattern-refusal")
                .role("alert")
                .label(refusal.detail())
                .font(CAPTION)
                .color(t.text)
                .size(width - 24., 42.)
                .absolute(12., 56.),
        );
        if refusal.can_create_variation_track() {
            let d = doc.clone();
            events = events.child(
                action_button(
                    t,
                    "pattern-new-variation-track",
                    "New variation track",
                    "Create independent live MIDI variation track",
                    156.,
                    move |s| create_variation_track(s, d.clone(), doc_rev, target_id),
                )
                .absolute(12., 104.),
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
                    action_button(t, key, title, label, 108., move |s| {
                        open_refusal_editor(s, d2.clone(), doc_rev, target_id, refusal)
                    })
                    .absolute(176., 104.),
                );
            }
        }
    } else if let Some(take) = &state.preview {
        let mut header_y = 56.;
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
                .size(width - 24., 18.)
                .truncate()
                .absolute(12., 54.),
            );
            header_y = 74.;
        }
        events = events.child(
            text("Start tick   Length    Key    Velocity")
                .font(NUMBER)
                .color(t.secondary)
                .absolute(12., header_y),
        );
        let list_y = header_y + 22.;
        let mut rows = col()
            .size(width - 24., (h - 120. - list_y - 8.).max(40.))
            .scroll(ScrollSpec::default());
        for (i, note) in take.notes().iter().enumerate() {
            let start = take.start() + note.start;
            rows = rows.child(
                text(format!(
                    "{start:>10}   {:>6}    {:>3}    {:>8}",
                    note.duration, note.key, note.velocity
                ))
                .key(format!("pattern-event-{i}"))
                .font(NUMBER)
                .color(t.accent)
                .min_h(20.),
            );
        }
        events = events.child(rows.absolute(12., list_y));
    } else if count == 0 {
        events = events
            .child(
                text("Empty ring · Preview and Commit unavailable")
                    .key("pattern-empty")
                    .font(LABEL)
                    .color(t.secondary)
                    .absolute(12., 62.),
            )
            .child(
                text("Click a step or Reset to the generated rhythm.")
                    .font(CAPTION)
                    .color(t.text)
                    .absolute(12., 84.),
            );
        if let Some((clip_id, orig_bar, orig_notes)) = selected_midi
            && orig_notes > 0
        {
            let d = doc.clone();
            events = events
                .child(
                    text(format!(
                        "Original bar {orig_bar}: {orig_notes} notes stays untouched."
                    ))
                    .key("pattern-compare")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., 108.),
                )
                .child(
                    action_button(
                        t,
                        "pattern-copy-variation",
                        "Copy variation",
                        "Append independent MIDI copy variation of selected clip",
                        136.,
                        move |s| copy_selected_variation(s, d.clone(), doc_rev, clip_id),
                    )
                    .absolute(12., 130.),
                );
        }
    } else if let Some((clip_id, orig_bar, orig_notes)) = selected_midi
        && orig_notes > 0
    {
        let d = doc.clone();
        events = events
            .child(
                text(format!(
                    "Original bar {orig_bar}: {orig_notes} notes stays untouched."
                ))
                .key("pattern-compare")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(12., 62.),
            )
            .child(
                text("Preview & Commit appends an edited variation, or copy now:")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., 84.),
            )
            .child(
                action_button(
                    t,
                    "pattern-copy-variation",
                    "Copy variation",
                    "Append independent MIDI copy variation of selected clip",
                    136.,
                    move |s| copy_selected_variation(s, d.clone(), doc_rev, clip_id),
                )
                .absolute(12., 112.),
            );
    } else {
        events = events
            .child(
                text("Preview lists each note in project ticks.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., 74.),
            )
            .child(
                text("Commit writes the preview to Piano Roll.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., 98.),
            )
            .child(
                text("Existing notes stay in place.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(12., 122.),
            );
    }
    panel.child(events.absolute(x, 78.)).child(
        text(state.block_detail.as_ref().unwrap_or(&state.status).clone())
            .key("pattern-status")
            .font(LABEL)
            .color(t.text)
            .size(w - 32., 22.)
            .truncate()
            .absolute(16., h - 28.),
    )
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
            assert!(x >= 420. && x + w <= 746. && y >= 10. && y + h <= 70.);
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
