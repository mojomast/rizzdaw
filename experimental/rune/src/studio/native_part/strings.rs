//! Compose is another presentation of the native editor, including its draft,
//! replacement guard and single Apply batch. UIW11 never owns a second patch.
use super::{Attack, Studio, draft_pending, patch_attack, selected, sync_panel, ui};
use crate::workspace_ui::strings::{
    self as strip, StringsHost, StringsIntent, StringsModel, StringsUi,
};
use rizzdaw_rune::design::{CAPTION, LABEL, Tokens};
use rune::{Cx, El, Phase, el, text};

#[path = "strings/hints.rs"]
mod hints;
#[path = "strings/status.rs"]
mod status;

#[cfg(test)]
#[path = "strings/parity.rs"]
mod parity;

#[derive(Default)]
pub(super) struct State {
    status: Option<status::Binding>,
    ui: StringsUi,
    epoch: u64,
    model: Option<StringsModel>,
    bound: Option<(super::TrackId, super::DeviceId, u64)>,
    handle: Option<ui::InstanceId>,
    attack: Attack,
    browser: bool,
}

fn target(s: &Studio) -> Option<(&ui::State, &ui::Editor)> {
    let (id, _, revision) = s.native.bound?;
    let track = s.song.doc().tracks().get(s.track)?;
    if id != track.id()
        || revision != s.song.ctl.document_revision()
        || !track.clips().is_empty()
        || !crate::typing::native_candidate(track)
        || s.native.job.is_some()
    {
        return None;
    }
    let panel = s.native.panel.as_ref()?;
    let e = panel.editor.as_ref()?;
    let instance = panel.instance(e.instance)?;
    (instance.health.ready() && !e.descriptor_mismatch).then_some((panel, e))
}

fn editable(e: &ui::Editor) -> bool {
    !e.stale && e.pending_switch.is_none() && e.entry.is_none()
}

/// A host replacement, preset choice or Apply invalidates old events. Within
/// one pick drag UIW11 sends every absolute position with the down revision.
pub(super) fn project(s: &mut Studio, same_gesture: bool) -> bool {
    let Some((panel, e)) = target(s) else {
        return s.native.strings.model.take().is_some();
    };
    let state = &s.native.strings;
    let values = e.draft;
    let handle = e.instance;
    let saved = panel.instance(handle).map(|i| i.applied).unwrap_or(values);
    if !same_gesture
        && state.handle == Some(handle)
        && state
            .model
            .as_ref()
            .is_some_and(|m| m.values == values && m.saved == saved && m.revision == state.epoch)
    {
        return false;
    }
    let preset = panel
        .presets
        .iter()
        .find(|p| p.values == values)
        .map(|p| p.name.clone());
    let state = &mut s.native.strings;
    if !same_gesture {
        state.epoch = state.epoch.wrapping_add(1);
        state.browser = false;
    }
    state.handle = Some(handle);
    state.model = Some(StringsModel {
        key: format!("part-{}", handle.0),
        values,
        saved,
        preset,
        revision: state.epoch,
    });
    true
}

pub(crate) fn workspace_sync(s: &mut Studio) -> bool {
    let status_changed = status::sync(s);
    let track = s.song.doc().tracks().get(s.track);
    // An unrelated selection must not discard the shared Notes draft.
    let guarded = draft_pending(s)
        && s.native.bound.is_some_and(|(id, _, _)| {
            track.is_none_or(|t| t.id() != id) && s.song.doc().track(id).is_some()
        });
    if guarded
        || status::printed(s)
        || track.is_none_or(|t| !t.clips().is_empty() || !crate::typing::native_candidate(t))
    {
        return s.native.strings.model.take().is_some() || status_changed;
    }
    let changed = sync_panel(s, true);
    if s.native.strings.bound != s.native.bound || s.native.strings.model.is_none() {
        s.native.strings.bound = s.native.bound;
        s.native.strings.model = None;
        if let Some((_, part)) = selected(s) {
            s.native.strings.attack = part.attack();
        }
    }
    project(s, false) || changed || status_changed
}

/// Scene setup only. Prefer a real editable instance already in the song.
/// The normal tab activation path never inserts an instrument.
pub(crate) fn capture_strings(s: &mut Studio) {
    let found = s.song.doc().tracks().iter().position(|track| {
        track.clips().is_empty()
            && crate::typing::native_candidate(track)
            && matches!(
                super::inspect(s.song.doc(), track.id(), true),
                Ok(super::Source::Native(_))
            )
    });
    if let Some(index) = found {
        s.select_track(index);
    } else {
        if !crate::forge::can_add_track(s) {
            return;
        }
        let snapshot = s.song.doc().clone();
        let mut added = None;
        s.run(|c| {
            added = Some(c.add_manifold_track(&snapshot)?);
            Ok(())
        });
        let Some(index) = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| Some(t.id()) == added)
        else {
            return;
        };
        crate::forge::track_added(s);
        s.select_track(index);
    }
    workspace_sync(s);
}

fn current(s: &Studio) -> Option<(&StringsModel, &ui::State, &ui::Editor)> {
    let (panel, e) = target(s)?;
    let state = &s.native.strings;
    let model = state.model.as_ref()?;
    (state.bound == s.native.bound
        && state.handle == Some(e.instance)
        && model.values == e.draft
        && state.epoch == model.revision)
        .then_some((model, panel, e))
}

impl StringsHost for Studio {
    fn excitation_canvas(&self, model: &StringsModel, t: Tokens) -> El {
        crate::man_canvas::excitation_canvas(model, t)
    }
    fn strings_ui(&self) -> &StringsUi {
        &self.native.strings.ui
    }
    fn strings_ui_mut(&mut self) -> &mut StringsUi {
        &mut self.native.strings.ui
    }
    fn strings_model(&self, key: &str) -> Option<&StringsModel> {
        let (model, _, e) = current(self)?;
        (model.key == key && editable(e)).then_some(model)
    }
    fn emit_strings(&mut self, intent: StringsIntent) {
        match intent {
            StringsIntent::SetParam {
                strings,
                param,
                value,
                gesture_id,
            } => {
                if self.strings_model(&strings).is_none()
                    || self.strings_ui().gesture_seq != gesture_id
                {
                    return;
                }
                let Some(&(key, ..)) = strip::STRING_PARAMS.get(param) else {
                    return;
                };
                let Some(param) = ui::descriptor::position(key) else {
                    return;
                };
                ui::dispatch(self, ui::Action::SetExact { param, value });
                project(self, true);
            }
            StringsIntent::OpenPresetBrowser { strings, .. } => {
                if self.strings_model(&strings).is_some() {
                    self.native.strings.browser = !self.native.strings.browser;
                }
            }
        }
    }
}

fn perform(s: &mut Studio, revision: u64, action: ui::Action) {
    let Some((model, panel, e)) = current(s) else {
        return;
    };
    if model.revision != revision {
        return;
    }
    let allowed = match action {
        ui::Action::Cancel => true,
        ui::Action::CancelEntry => e.entry.is_some(),
        ui::Action::ConfirmSwitch | ui::Action::DeclineSwitch => {
            !e.stale && e.pending_switch.is_some()
        }
        ui::Action::SelectPreset(_) => editable(e),
        ui::Action::Apply => editable(e) && panel.instance(e.instance).is_some_and(|i| e.dirty(i)),
        _ => false,
    };
    if !allowed {
        return;
    }
    ui::dispatch(s, action);
    s.native.strings.model = None;
    workspace_sync(s);
    super::refresh_audition(s);
}

fn request_print(s: &mut Studio, revision: u64) {
    let Some((model, _, editor)) = current(s) else {
        return;
    };
    if model.revision != revision || !editable(editor) {
        return;
    }
    if let Some(target) = super::print_target(s) {
        super::request_print(s, target);
    }
}

fn articulation(attack: Attack, pressure: f32) -> &'static str {
    match (attack, pressure > 0.) {
        (Attack::Bow, false) => "Bow · silent at zero pressure",
        (Attack::Bow, true) => "Bow · velocity controls pressure",
        (Attack::Pluck, false) => "Pluck · no bow",
        (Attack::Pluck, true) => "Pluck + bow",
    }
}

fn button(
    t: Tokens,
    key: &str,
    caption: &str,
    width: f32,
    revision: u64,
    action: ui::Action,
) -> El {
    el().key(key.to_owned())
        .role("button")
        .label(caption.to_owned())
        .size(width, 28.)
        .center()
        .radius(4.)
        .fill(t.raised)
        .border(1., t.stroke)
        .hover_border(t.accent)
        .focus_ring(2., 1., t.accent)
        .focusable(true)
        .press_on_return()
        .on_press(move |s: &mut Studio| perform(s, revision, action.clone()))
        .child(text(caption.to_owned()).font(CAPTION).color(t.text))
}

fn pressure(t: Tokens, m: &StringsModel, width: f32, hint: Option<&hints::Hint>) -> El {
    let strings = m.key.clone();
    let keyboard = strings.clone();
    let revision = m.revision;
    let value = m.values[4];
    let saved = m.saved[4];
    let changed = (saved - value).abs() > 1e-4;
    let (_, _, min, max, _, step) = strip::STRING_PARAMS[4];
    let label = hint.map_or("Bow pressure", |h| h.label.as_str());
    let value_text = if changed {
        format!("{label}   {value:.3} (saved {saved:.3})")
    } else {
        format!("{label}   {value:.3}")
    };
    let a11y = if changed {
        format!("{value:.3} (saved {saved:.3})")
    } else {
        format!("{value:.3}")
    };
    // The factory's zero-pressure description assumes a pluck. Preserve the
    // host-specific silence warning even when presentation data is available.
    let help = "Drag or use arrows. Shift for fine steps. Home/End: minimum/maximum. Return: recall saved pressure. Delete: reset to default. At zero, Bow attacks are silent.";
    let mut slider = el()
        .key("strings-pressure")
        .role("slider")
        .label(label.to_owned())
        .range_value(value as f64, min as f64, max as f64)
        .range_step(step as f64)
        .a11y_value(a11y)
        .focusable(true)
        .focus_ring(2., 1., t.accent)
        .size(width, 28.)
        .radius(4.)
        .fill(t.background)
        .hover_border(t.accent)
        .help(help)
        .child(
            el().size(width, 3.)
                .fill(t.stroke)
                .absolute(0., 23.)
                .a11y_hidden(),
        )
        .child(
            el().size(width * value, 3.)
                .fill(t.accent)
                .absolute(0., 23.)
                .a11y_hidden(),
        )
        .child(
            el().size(8., 8.)
                .radius(4.)
                .fill(t.accent)
                .absolute((width * value - 4.).clamp(0., (width - 8.).max(0.)), 20.)
                .a11y_hidden(),
        );
    if changed {
        slider = slider.child(
            el().size(2., 8.)
                .fill(t.secondary)
                .absolute((width * saved - 1.).clamp(0., (width - 2.).max(0.)), 20.)
                .a11y_hidden(),
        );
    }
    slider
        .child(text(value_text).font(LABEL).color(t.text).absolute(8., 2.))
        .on_key_preview(move |s: &mut Studio, ev, _tx| {
            use rune::Key;
            if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt || ev.mods.logo {
                return false;
            }
            // Let the shared reducer read the current draft on key repeat.
            let delta = if ev.mods.shift { step / 10. } else { step };
            let nudge = |delta| strip::StringsAction::Nudge {
                strings: keyboard.clone(),
                param: 4,
                delta,
                revision,
            };
            let set = |value| strip::StringsAction::Set {
                strings: keyboard.clone(),
                param: 4,
                value,
                revision,
            };
            let action = match ev.key {
                Key::Home => set(min),
                Key::End => set(max),
                Key::Enter => set(saved),
                Key::Right | Key::Up => nudge(delta),
                Key::Left | Key::Down => nudge(-delta),
                Key::Delete | Key::Backspace => strip::StringsAction::Reset {
                    strings: keyboard.clone(),
                    param: 4,
                    revision,
                },
                _ => return false,
            };
            strip::dispatch_strings(s, action);
            true
        })
        .on_drag(move |s: &mut Studio, d: &mut rune::Drag, _tx| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                strip::dispatch_strings(
                    s,
                    strip::StringsAction::Set {
                        strings: strings.clone(),
                        param: 4,
                        value: d.x / width,
                        revision,
                    },
                );
            }
        })
}

const WIDE: f32 = 760.;
const COMPACT_OFFSET: f32 = 116.;

/// Keep the pick surface at its calibrated width. In the default split the
/// side controls fit beside the parameter values, below the pick surface;
/// Compose supplies its existing vertical scroller for the extra height.
pub(crate) fn workspace_minimum(width: f32) -> (f32, f32) {
    if width < WIDE {
        (560., 340. + COMPACT_OFFSET)
    } else {
        (WIDE, 340.)
    }
}

/// UIW11 describes the pressure setting. The adjacent readout names the
/// actual saved attack and the one that Apply will use, independently.
pub(crate) fn workspace_view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = s.direction().tokens();
    let mut root = el()
        .key("strings-workspace")
        .role("group")
        .label("Expressive Strings")
        .size(w, h)
        .fill(t.panel);
    let Some((model, panel, editor)) = current(s) else {
        if let Some(summary) = status::summary(s, cx, w - 32.) {
            return root.child(summary.absolute(16., 16.));
        }
        let message: String = if s.native.job.is_some() {
            "A Strings print is in progress.".into()
        } else if draft_pending(s) {
            status::draft_owner_hint(s, s.song.doc().tracks().get(s.track).map(|t| t.id()))
        } else if let Some((_, part)) = selected(s) {
            if part.has_backing() {
                "Open Piano Roll to inspect the Strings print and restore notes.".into()
            } else {
                "This track contains clips. Open Piano Roll to check them before editing Strings."
                    .into()
            }
        } else {
            "Select an editable Strings track. For printed parts, restore notes first.".into()
        };
        return root.child(
            text(message)
                .key("strings-status-hint")
                .font(LABEL)
                .color(t.secondary)
                .w((w - 32.).max(160.))
                .wrap()
                .absolute(16., 16.),
        );
    };
    let Some(instance) = panel.instance(editor.instance) else {
        return root;
    };
    let dirty = editor.dirty(instance);
    let revision = model.revision;
    let compact = w < WIDE;
    let (x, y) = if compact {
        (230., COMPACT_OFFSET)
    } else {
        (strip::STRIP_WIDTH + 32., 0.)
    };
    let h = h - y;
    let width = (w - x - 16.).max(200.);
    let mut side = el().size(width, h).absolute(x, y);
    let hints = hints::load();
    let title = hints.map_or("Strings", |h| h.title.as_str());
    let mut heading = text(format!("{title}   /   {}", instance.name))
        .font(LABEL)
        .color(t.accent)
        .w(if compact { 208. } else { strip::STRIP_WIDTH })
        .truncate_fade()
        .absolute(14., 10.);
    if let Some(h) = hints {
        heading = heading.help(h.summary.clone());
    }
    root = root.child(heading);
    if !editable(editor) {
        let (message, caption, action) = if editor.stale {
            (
                "The part changed. Reload its current values before editing.".into(),
                "Reload",
                ui::Action::Cancel,
            )
        } else if let Some(preset) = editor.pending_switch.and_then(|i| panel.presets.get(i)) {
            root = root.child(
                button(
                    t,
                    "strings-keep",
                    "Keep draft",
                    112.,
                    revision,
                    ui::Action::DeclineSwitch,
                )
                .absolute(144., 96.),
            );
            (
                format!("Replace your current draft with {}?", preset.name),
                "Replace",
                ui::Action::ConfirmSwitch,
            )
        } else {
            (
                "Finish numeric entry in Notes, or close it and keep the draft.".into(),
                "Close entry",
                ui::Action::CancelEntry,
            )
        };
        return root
            .child(
                text(message)
                    .font(LABEL)
                    .color(t.warning)
                    .absolute(14., 54.),
            )
            .child(
                button(t, "strings-resolve", caption, 112., revision, action).absolute(14., 96.),
            );
    }
    root = root.child(
        strip::view(s, cx, t, model)
            .w(strip::STRIP_WIDTH)
            .absolute(14., 36.),
    );
    let (sx, sy, sw) = if compact {
        (14., 384., 208.)
    } else {
        (230., 200., strip::STRIP_WIDTH - 216.)
    };
    if let Some(summary) = status::compact(s, cx, sw) {
        root = root.child(summary.absolute(sx, sy));
    }
    // The compact split scrolls vertically. Keep the playable stop above
    // the pick strip, clear of both the preset browser and the sliders.
    let (keys_y, route_y) = if compact { (4., 162.) } else { (248., 282.) };
    let attack = s.native.strings.attack;
    let sound = match (attack, instance.applied[4] > 0.) {
        (Attack::Bow, false) => "Silent bow",
        (Attack::Bow, true) => "Bow",
        (Attack::Pluck, false) => "Pluck",
        (Attack::Pluck, true) => "Pluck + bow",
    };
    let route = if dirty {
        if s.native.audition == Some((editor.draft, true)) && crate::typing::ready(s) {
            "Dry draft · Apply to save".into()
        } else {
            "Apply to hear the draft in a print".into()
        }
    } else {
        format!("{sound} · Print for playback + track FX")
    };
    root = root
        .child(super::preview_keys(s, "strings-keys", 264.).absolute(230., keys_y))
        .child(
            text(route)
                .key("strings-route")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(230., route_y),
        );
    let saved = articulation(attack, instance.applied[4]);
    let proposed = if dirty {
        patch_attack(panel, model.values, attack)
    } else {
        attack
    };
    let (ax, ay) = if compact { (14., 322.) } else { (x, 0.) };
    root = root
        .child(
            text("CURRENT ATTACK")
                .font(CAPTION)
                .color(t.secondary)
                .absolute(ax, ay + 10.),
        )
        .child(
            text(saved)
                .key("strings-applied-attack")
                .role("note")
                .label(format!("Current attack: {saved}"))
                .font(LABEL)
                .color(t.text)
                .absolute(ax, ay + 30.),
        );
    if s.native.strings.browser {
        side = side.child(
            text("Factory presets")
                .font(LABEL)
                .color(t.accent)
                .absolute(0., 64.),
        );
        let columns = if compact { 2 } else { 1 };
        let stride = (width + 6.) / columns as f32;
        for (i, p) in panel.presets.iter().enumerate() {
            side = side.child(
                button(
                    t,
                    &format!("strings-preset-{i}"),
                    &p.name,
                    stride - 6.,
                    revision,
                    ui::Action::SelectPreset(i),
                )
                .absolute(
                    stride * (i % columns) as f32,
                    88. + 32. * (i / columns) as f32,
                ),
            );
        }
    } else {
        let silent = proposed == Attack::Bow && model.values[4] == 0.;
        let saved_silent = attack == Attack::Bow && instance.applied[4] == 0.;
        let excitation_line = if silent {
            format!("{} · silent Bow", model.excitation_summary())
        } else if saved_silent {
            format!("{} · saved silent Bow", model.excitation_summary())
        } else {
            model.excitation_summary()
        };
        let mut pick = text(excitation_line.clone())
            .key("strings-excitation-readout")
            .role("note")
            .label(excitation_line)
            .w(width)
            .truncate_fade();
        if let Some(h) = hints {
            pick = pick.help(h.params[2].help.clone());
        }
        side = side
            .child(
                text(if dirty {
                    "DRAFT   /   ON APPLY"
                } else {
                    "APPLIED"
                })
                .font(CAPTION)
                .color(t.secondary)
                .absolute(0., 68.),
            )
            .child(
                text(articulation(proposed, model.values[4]))
                    .key("strings-draft-attack")
                    .role("note")
                    .label(format!(
                        "{}: {}",
                        if dirty { "On Apply" } else { "Applied" },
                        articulation(proposed, model.values[4])
                    ))
                    .font(LABEL)
                    .color(if silent { t.warning } else { t.accent })
                    .absolute(0., 88.),
            )
            .child(pressure(t, model, width, hints.map(|h| &h.params[4])).absolute(0., 118.))
            .child(pick.font(CAPTION).color(t.secondary).absolute(0., 168.))
            .child(
                text("Arrows step · Shift for fine steps")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(0., 190.),
            )
            .child(
                text("Delete resets a parameter.")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(0., 212.),
            );
        for (i, key) in ["decay", "brightness"].into_iter().enumerate() {
            if let Some(value) = editor.lanes.get(key).and_then(|lane| lane.supplied_value) {
                let lane = match hints {
                    Some(h) => text(format!("Lane · {}   {value:.3}", h.params[i].label))
                        .help(h.params[i].help.clone()),
                    None => text(format!("Lane · {key}   {value:.3}")),
                };
                side = side.child(
                    lane.font(CAPTION)
                        .color(t.warning)
                        .absolute(0., 236. + i as f32 * 18.),
                );
            }
        }
    }
    let cell = (width - 12.) / 3.;
    let refusal = super::print_offer(s).err();
    let help = refusal.as_ref().map_or_else(
        || "Print the applied Strings part to this track".to_owned(),
        |reason| format!("Print unavailable: {reason}"),
    );
    if let Some(reason) = &refusal {
        side = side.child(
            text(reason.clone())
                .key("strings-print-reason")
                .role("note")
                .label(help.clone())
                .help(help.clone())
                .font(CAPTION)
                .color(t.warning)
                .w(width)
                .truncate_fade()
                .absolute(0., h - 66.),
        );
    }
    let print = el()
        .key("strings-print")
        .role("button")
        .label("Print to track")
        .help(help)
        .size(cell, 28.)
        .center()
        .radius(4.)
        .fill(t.raised)
        .border(1., t.stroke)
        .hover_border(t.accent)
        .focus_ring(2., 1., t.accent)
        .focusable(true)
        .press_on_return()
        .child(text("Print").font(CAPTION).color(t.text));
    let print = if refusal.is_some() {
        print.disabled(true)
    } else {
        print.on_press(move |s: &mut Studio| request_print(s, revision))
    };
    side = side
        .child(
            button(
                t,
                "strings-cancel",
                "Cancel",
                cell,
                revision,
                ui::Action::Cancel,
            )
            .disabled(!dirty)
            .absolute(0., h - 44.),
        )
        .child(
            button(
                t,
                "strings-apply",
                "Apply",
                cell,
                revision,
                ui::Action::Apply,
            )
            .disabled(!dirty)
            .absolute(cell + 6., h - 44.),
        )
        .child(print.absolute(2. * (cell + 6.), h - 44.));
    root.child(side)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score, native_part};
    use rune::{Env, Runtime};

    #[test]
    fn compose_pick_and_pressure_share_the_native_draft_and_one_apply() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Compose.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        let initial = s.song.doc().tracks().len();
        assert!(!workspace_sync(&mut s));
        assert_eq!(s.song.doc().tracks().len(), initial);
        capture_strings(&mut s);
        capture_strings(&mut s);
        assert_eq!(s.song.doc().tracks().len(), initial + 1);
        let (id, before) = selected(&s).unwrap();
        let history = s.song.ctl.undo_stack().undo_len();
        let model = current(&s).unwrap().0.clone();
        for (index, &(key, _, min, max, default, _)) in strip::STRING_PARAMS.iter().enumerate() {
            let p = &ui::descriptor::PARAMS[index];
            assert_eq!((p.key, p.min, p.max, p.default), (key, min, max, default));
        }
        let mut rt = Runtime::new(
            s,
            |s, cx| workspace_view(s, cx, 760., 350.),
            (760., 350.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        assert!(
            rt.find(&format!("wui-strings-{}-strip", model.key))
                .is_some()
        );
        let set = |s: &mut Studio, param, value| {
            strip::dispatch_strings(
                s,
                strip::StringsAction::Set {
                    strings: model.key.clone(),
                    revision: model.revision,
                    param,
                    value,
                },
            )
        };
        set(&mut rt.state, 2, 0.4);
        set(&mut rt.state, 2, 0.8);
        set(&mut rt.state, 4, 0.6);
        assert_eq!(current(&rt.state).unwrap().2.draft[2], 0.8);
        assert_eq!(selected(&rt.state).unwrap().1, before);
        rt.frame(0.016);
        rt.click("strings-apply");
        rt.frame(0.016);
        let (_, applied) = selected(&rt.state).unwrap();
        assert_eq!(applied.attack(), Attack::Pluck);
        assert_eq!(applied.base().bow_pressure, 0.6);
        assert_eq!(applied.base().pick_position, 0.8);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        set(&mut rt.state, 2, 0.2); // old pointer move after Apply
        assert!(!native_part::draft_pending(&rt.state));
        let current_model = current(&rt.state).unwrap().0.clone();
        rt.state.song.ctl.set_mute(id, true)?;
        strip::dispatch_strings(
            &mut rt.state,
            strip::StringsAction::Reset {
                strings: current_model.key,
                revision: current_model.revision,
                param: 4,
            },
        );
        assert!(!native_part::draft_pending(&rt.state));
        Ok(())
    }

    #[test]
    fn bow_preset_is_guarded_and_zero_pressure_preserves_bow_attack() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Bowed.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        capture_strings(&mut s);
        let m = current(&s).unwrap().0.clone();
        strip::dispatch_strings(
            &mut s,
            strip::StringsAction::Set {
                strings: m.key,
                revision: m.revision,
                param: 1,
                value: 0.31,
            },
        );
        let act = |s: &mut Studio, action| {
            let revision = current(s).unwrap().0.revision;
            perform(s, revision, action);
        };
        act(&mut s, ui::Action::SelectPreset(3));
        assert_eq!(current(&s).unwrap().2.pending_switch, Some(3));
        assert_eq!(current(&s).unwrap().2.draft[1], 0.31);
        act(&mut s, ui::Action::ConfirmSwitch);
        assert_eq!(current(&s).unwrap().0.preset.as_deref(), Some("Glass Bow"));
        assert_eq!(selected(&s).unwrap().1.attack(), Attack::Pluck);
        act(&mut s, ui::Action::Apply);
        assert_eq!(selected(&s).unwrap().1.attack(), Attack::Bow);
        let m = current(&s).unwrap().0.clone();
        strip::dispatch_strings(
            &mut s,
            strip::StringsAction::Reset {
                strings: m.key,
                revision: m.revision,
                param: 4,
            },
        );
        act(&mut s, ui::Action::Apply);
        let part = selected(&s).unwrap().1;
        assert_eq!(part.attack(), Attack::Bow);
        assert_eq!(part.base().bow_pressure, 0.);
        assert!(articulation(part.attack(), part.base().bow_pressure).contains("silent"));
        Ok(())
    }
}
