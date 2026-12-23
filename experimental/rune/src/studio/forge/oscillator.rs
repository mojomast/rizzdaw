//! UIW20 host. Mount as a child of `forge::viz` to share the open editor's
//! two worker-built frame banks. Only the visible poll and edit handlers
//! project samples. These are recipe cycles, before warp or modulation.

use crate::forge::{self, Studio, viz};
use crate::workspace_ui::oscillator::{
    self as ui, OscillatorHost, OscillatorIntent, OscillatorModel, OscillatorUi,
};
use rizz_core::ProjectId;
use rizz_dsp::forge::{recipes, tables::CYCLE};
use rizz_vm::forge::{
    Target,
    analysis::Frames,
    control::{Gesture, ScalarControl},
    oscillator::oscillator_key,
};
use rizzdaw_rune::design::{CAPTION, LABEL};
use rune::{Cx, El, Tx, col, el, row, text};
use std::time::Duration;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Binding {
    session: ProjectId,
    target: Target,
    edit: u64,
    compare: u64,
    index: usize,
}

fn binding(s: &Studio) -> Option<Binding> {
    let editor = s.forge.editor.as_ref()?;
    let target = editor.draft.target();
    let c = &s.forge.controls;
    if s.song.doc().tracks().get(s.track)?.id() != target.track
        || !editor.writable(s, target)
        || editor.compare.comparing()
        || s.forge.picker.is_some()
        || s.forge.precision.active()
        || c.entry.is_some()
        || c.transaction.is_some()
        || c.env_drag.is_some()
        || c.filter_drag.is_some()
    {
        return None;
    }
    Some(Binding {
        session: s.session_id,
        target,
        edit: editor.draft.edit_revision(),
        compare: editor.compare.compare_revision(),
        index: s.forge.oscillator.index,
    })
}

#[derive(Default)]
pub(crate) struct State {
    ui: OscillatorUi,
    index: usize,
    bound: Option<Binding>,
    revision: u64,
    consumed: u64,
    recipe: Option<recipes::RecipeIdentity>,
    model: Option<OscillatorModel>,
}

/// Invalidate captured callbacks on hide, focus loss and editor replacement.
pub(crate) fn interrupt(s: &mut Studio) {
    let state = &mut s.forge.oscillator;
    state.bound = None;
    state.model = None;
    state.recipe = None;
    state.ui.drag = false;
    state.consumed = state.ui.gesture_seq;
    state.revision = state.revision.wrapping_add(1);
}

/// Opening the shelf may open a clean draft, never replace a different one.
pub(crate) fn reveal(s: &mut Studio) {
    interrupt(s);
    if s.forge.editor.is_none()
        && let Some(track) = s.song.doc().tracks().get(s.track)
        && let Ok(Some(slot)) = forge::model::read_forge_slot(track)
        && slot.enabled
        && !slot.opaque
    {
        let target = Target {
            track: track.id(),
            slot: slot.id,
            revision: s.song.ctl.document_revision(),
        };
        forge::editor::open(s, target, None);
    }
    refresh(s, false);
}

fn cycle(frames: &Frames, position: f32) -> Option<Vec<f32>> {
    if !(0.0..=1.0).contains(&position) || frames.frame_count() == 0 {
        return None;
    }
    let samples = frames.samples(position);
    (samples.len() == CYCLE && samples.iter().all(|x| x.is_finite())).then_some(samples)
}

fn project(frames: &Frames, key: String, position: f32, revision: u64) -> Option<OscillatorModel> {
    // Three fixed landmarks make scrubbing comparable. Never resample or
    // normalize the current cycle, including at fractional frame positions.
    let mut stack = Vec::with_capacity(3);
    for at in [0., 0.5, 1.] {
        stack.push((at, cycle(frames, at)?));
    }
    Some(OscillatorModel {
        key,
        position,
        slice: cycle(frames, position)?,
        stack,
        revision,
    })
}

fn refresh(s: &mut Studio, capture: bool) -> bool {
    let current = binding(s);
    let changed = s.forge.oscillator.bound != current;
    if changed {
        interrupt(s);
        s.forge.oscillator.bound = current;
    }
    let Some(bound) = current else { return changed };
    let state = &mut s.forge.oscillator;
    if state.model.is_some() {
        return changed;
    }
    let Some(editor) = &mut s.forge.editor else {
        return changed;
    };
    let i = bound.index;
    let group = ["osc1", "osc2"][i];
    let Some(recipe) = oscillator_key(i + 1, "table")
        .and_then(|k| editor.draft.value(k))
        .and_then(|name| recipes::find(name.as_str()?))
    else {
        return changed;
    };
    state.recipe = Some(recipe.identity());

    // A previously queued table may belong to an older draft. Never use it
    // as a placeholder. Only capture setup may wait for this or the next bake.
    let cache = &mut editor.viz;
    for _ in 0..2 {
        viz::maintain(cache, &editor.draft, group);
        if !capture {
            break;
        }
        let Some(worker) = cache.workers[i].take() else {
            break;
        };
        cache.frames[i] = worker.join().ok();
    }
    let Some(frames) = cache.frames[i].as_ref().filter(|f| f.name == recipe.name) else {
        return changed;
    };
    let Some(key) = oscillator_key(i + 1, "pos") else {
        return changed;
    };
    let Some(position) = editor.draft.plain(key) else {
        return changed;
    };
    // UIW20 reads the live revision on each drag tick. Rotate its lookup key
    // on external changes so a captured pointer cannot retarget a new draft.
    state.model = project(
        frames,
        format!(
            "{key}-{}-{}-{}",
            bound.session, bound.target.slot, state.revision
        ),
        position as f32,
        state.revision,
    );
    changed || state.model.is_some()
}

pub(crate) fn sync(s: &mut Studio, tx: &mut Tx) -> bool {
    let changed = refresh(s, false);
    if s.forge.editor.as_ref().is_some_and(|e| e.viz.waiting()) {
        tx.wake_after(Duration::from_millis(16));
    }
    if changed {
        tx.invalidate_memos_by_prefix("forge-oscillator");
        tx.instant();
    }
    changed
}

/// Blocking scene preparation only, before building the first view.
pub(crate) fn prepare_capture(s: &mut Studio) {
    refresh(s, true);
}

/// Oscillator numbers are musician-facing (1 or 2).
pub(crate) fn select(s: &mut Studio, number: usize) {
    if (1..=2).contains(&number) && s.forge.oscillator.index != number - 1 {
        s.forge.oscillator.index = number - 1;
        refresh(s, false);
    }
}

impl OscillatorHost for Studio {
    fn oscillator_ui(&self) -> &OscillatorUi {
        &self.forge.oscillator.ui
    }
    fn oscillator_ui_mut(&mut self) -> &mut OscillatorUi {
        &mut self.forge.oscillator.ui
    }

    fn oscillator_model(&self, key: &str) -> Option<&OscillatorModel> {
        let state = &self.forge.oscillator;
        let model = state.model.as_ref()?;
        (model.key == key && state.bound == binding(self)).then_some(model)
    }

    fn emit_oscillator(&mut self, intent: OscillatorIntent) {
        let OscillatorIntent::SetPosition {
            oscillator,
            position,
            gesture_id,
        } = intent;
        let state = &mut self.forge.oscillator;
        if gesture_id != state.ui.gesture_seq || gesture_id == state.consumed {
            return;
        }
        state.consumed = gesture_id;
        let Some(bound) = state.bound else { return };
        let Some(model) = self.oscillator_model(&oscillator) else {
            return;
        };
        if !(0.0..=1.0).contains(&position) || model.position == position {
            return;
        }
        let Some(key) = oscillator_key(bound.index + 1, "pos") else {
            return;
        };
        forge::edit(self, bound.target, |draft| {
            let scalar = ScalarControl::bind(draft, key).ok_or("Missing oscillator position")?;
            scalar
                .apply(draft, Gesture::SetPlain(f64::from(position)))
                .map(|_| ())
        });
        let Some(next) = binding(self) else {
            interrupt(self);
            return;
        };
        if next == bound {
            return;
        }
        // This edit only moved the cursor. Preserve the gesture's key and
        // stack, projecting one cycle at the actual value accepted by Draft.
        let state = &mut self.forge.oscillator;
        if let Some(editor) = &self.forge.editor
            && let Some(frames) = &editor.viz.frames[next.index]
            && state.recipe.is_some_and(|r| r.name == frames.name)
            && let Some(value) = editor.draft.plain(key).map(|v| v as f32)
            && let Some(slice) = cycle(frames, value)
            && let Some(model) = &mut state.model
        {
            state.bound = Some(next);
            state.revision = state.revision.wrapping_add(1);
            model.revision = state.revision;
            model.position = value;
            model.slice = slice;
        } else {
            interrupt(self);
        }
    }
}

pub(crate) fn view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let state = &s.forge.oscillator;
    let t = s.direction().tokens();
    let mut tabs = row().gap(6.).h(28.);
    for n in 1..=2 {
        let active = state.index + 1 == n;
        let button = el()
            .key(format!("forge-oscillator-{n}"))
            .role("button")
            .label(format!("Oscillator {n}"))
            .checked(active)
            .size(72., 26.)
            .center()
            .radius(4.)
            .fill(if active {
                t.accent.alpha(0.16)
            } else {
                t.raised
            })
            .child(text(format!("OSC {n}")).font(LABEL).color(if active {
                t.accent
            } else {
                t.text
            }));
        tabs = tabs.child(
            t.interactive(button)
                .on_press(move |s: &mut Studio| select(s, n)),
        );
    }
    let current = state.bound.is_some() && state.bound == binding(s);
    let caption = match (current, state.recipe) {
        (true, Some(id)) => format!("{} · source cycle before warp", id.name),
        _ => "Oscillator source".into(),
    };
    tabs = tabs.child(
        text(caption)
            .font(CAPTION)
            .color(t.secondary)
            .w(310.)
            .truncate_fade(),
    );
    let body = if current && let Some(model) = &state.model {
        ui::view(s, cx, t, model)
    } else {
        let message = if current && state.recipe.is_some() {
            "Preparing wavetable…"
        } else if current {
            "Wavetable unavailable"
        } else {
            "Select an editable Forge draft to inspect its oscillator."
        };
        text(message).font(CAPTION).color(t.secondary)
    };
    let content = col()
        .min_w(ui::OSC_WIDTH)
        .min_h(ui::OSC_HEIGHT + 60.)
        .gap(6.)
        .child(tabs)
        .child(body);
    let content = if w < ui::OSC_WIDTH {
        row().w(w).scroll_x().child(content)
    } else {
        content
    };
    col()
        .key("forge-oscillator")
        .size(w, h)
        .scroll(rune::ScrollSpec::default())
        .child(content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use ui::{OscillatorAction, dispatch_oscillator};

    fn fixture() -> anyhow::Result<(rizzdaw_cli::Staging, Studio)> {
        let (dir, mut song) = crate::forge::staged_afterglow()?;
        let track = song.ctl.add_forge_track("Lip Slide")?;
        song.reindex();
        let mut s = Studio::new(song);
        s.track = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        reveal(&mut s);
        let draft = &mut s.forge.editor.as_mut().unwrap().draft;
        draft.set("osc1.table", serde_json::json!("Basic")).unwrap();
        draft
            .set("osc2.table", serde_json::json!("Quiet Nave"))
            .unwrap();
        draft.set_plain("osc1.pos", 0.6875).unwrap();
        draft.set_plain("osc2.pos", 0.5).unwrap();
        prepare_capture(&mut s);
        Ok((dir, s))
    }

    fn action(s: &Studio, position: f32) -> OscillatorAction {
        let model = s.forge.oscillator.model.as_ref().unwrap();
        OscillatorAction::SetPosition {
            oscillator: model.key.clone(),
            revision: model.revision,
            position,
        }
    }

    #[test]
    fn both_sources_match_fw2_cycles_and_scrub_only_the_selected_draft_value() -> anyhow::Result<()>
    {
        let (_dir, mut s) = fixture()?;
        let doc = s.song.doc().clone();
        let history = s.song.ctl.undo_stack().undo_len();
        let stale = action(&s, 0.25);
        for (number, name, position) in [(1, "Basic", 0.6875), (2, "Quiet Nave", 0.5)] {
            select(&mut s, number);
            prepare_capture(&mut s);
            let model = s.forge.oscillator.model.as_ref().unwrap();
            let bank = s.forge.editor.as_ref().unwrap().viz.frames[number - 1]
                .as_ref()
                .unwrap();
            assert_eq!(bank.name, name);
            assert_eq!(bank.frame_count(), 9);
            assert_eq!(model.position, position);
            assert_eq!(model.slice.len(), 2048);
            assert!(
                model
                    .slice
                    .iter()
                    .zip(bank.samples(position))
                    .all(|(x, y)| x.to_bits() == y.to_bits())
            );
            assert_eq!(model.stack.len(), 3);
            for (p, samples) in &model.stack {
                assert_eq!(*samples, bank.samples(*p));
            }
        }
        let revision = binding(&s).unwrap().edit;
        dispatch_oscillator(&mut s, stale);
        assert_eq!(binding(&s).unwrap().edit, revision);
        let model = s.forge.oscillator.model.as_ref().unwrap();
        let key = model.key.clone();
        let stack_ptr = model.stack.as_ptr();
        let change = action(&s, 0.6875);
        dispatch_oscillator(&mut s, change.clone());
        dispatch_oscillator(&mut s, change);
        let editor = s.forge.editor.as_ref().unwrap();
        assert_eq!(editor.draft.edit_revision(), revision + 1);
        assert_eq!(editor.draft.plain("osc1.pos"), Some(0.6875));
        assert_eq!(editor.draft.plain("osc2.pos"), Some(0.6875));
        let model = s.oscillator_model(&key).unwrap();
        assert_eq!(model.stack.as_ptr(), stack_ptr);
        assert_eq!(
            model.slice,
            editor.viz.frames[1].as_ref().unwrap().samples(0.6875)
        );
        assert!(Arc::ptr_eq(&doc, s.song.doc()));
        assert_eq!(s.song.ctl.undo_stack().undo_len(), history);
        Ok(())
    }

    #[test]
    fn external_edit_compare_selection_and_hide_reject_stale_input_before_poll()
    -> anyhow::Result<()> {
        let (_dir, mut s) = fixture()?;
        let stale = action(&s, 0.25);
        let editor = s.forge.editor.as_mut().unwrap();
        editor
            .draft
            .set("osc1.table", serde_json::json!("Steam Tunnel"))
            .unwrap();
        let revision = editor.draft.edit_revision();
        dispatch_oscillator(&mut s, stale.clone());
        prepare_capture(&mut s);
        assert_eq!(s.forge.oscillator.recipe.unwrap().name, "Steam Tunnel");
        dispatch_oscillator(&mut s, stale);
        let stale = action(&s, 0.375);
        let selected = s.track;
        s.track = 0;
        dispatch_oscillator(&mut s, stale.clone());
        s.track = selected;
        let editor = s.forge.editor.as_mut().unwrap();
        assert!(editor.compare.begin(&editor.draft).unwrap());
        dispatch_oscillator(&mut s, stale.clone());
        let editor = s.forge.editor.as_mut().unwrap();
        editor.compare.restore(&editor.draft).unwrap();
        dispatch_oscillator(&mut s, stale);
        prepare_capture(&mut s);
        let stale = action(&s, 0.875);
        interrupt(&mut s);
        prepare_capture(&mut s);
        dispatch_oscillator(&mut s, stale);
        assert_eq!(binding(&s).unwrap().edit, revision);
        Ok(())
    }
}
