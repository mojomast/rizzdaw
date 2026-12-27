//! Compose is another presentation of the native editor, including its draft,
//! replacement guard and single Apply batch. UIW11 never owns a second patch.
use super::{Attack, Studio, draft_pending, patch_attack, selected, sync_panel, ui};
use crate::workspace_ui::strings::{
    self as strip, StringsHost, StringsIntent, StringsModel, StringsUi,
};
use rizzdaw_rune::design::{CAPTION, SECTION, Tokens};
use rune::{Cx, El, TextStyle, el, text};

#[path = "strings/controls.rs"]
mod controls;
pub(super) use controls::readout;
#[path = "strings/hints.rs"]
mod hints;
#[path = "strings/instrument.rs"]
mod instrument;
#[path = "strings/status.rs"]
mod status;

const BODY: TextStyle = TextStyle::new(14., 500.).lh(16.);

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
    score_available: bool,
    browser: bool,
    drag: Option<(usize, f32)>,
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
        // SetParam intents carry a sequence but no model revision. Retire
        // even the last queued intent if a replacement reused the same key.
        state.ui.gesture_seq = state.ui.gesture_seq.wrapping_add(1);
        state.drag = None;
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
        // The slot check decodes track extensions. Cache it with this binding;
        // expand_strings_score checks it again when the shortcut is pressed.
        s.native.strings.score_available = super::score_companion(s);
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
                self.native.strings.drag = None;
                ui::dispatch(self, ui::Action::SetExact { param, value });
                project(self, true);
            }
            StringsIntent::OpenPresetBrowser {
                strings,
                gesture_id,
            } => {
                if self.strings_model(&strings).is_some()
                    && self.strings_ui().gesture_seq == gesture_id
                {
                    self.native.strings.drag = None;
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

fn score_shortcut(s: &Studio) -> bool {
    use crate::workspace::{self, Panel};
    s.native.strings.score_available
        && workspace::maximized(s)
        && workspace::mounted(s, Panel::Strings)
}

fn edit_score(s: &mut Studio, revision: u64, tx: &mut rune::Tx) {
    let Some((model, _, editor)) = current(s) else {
        return;
    };
    if model.revision != revision || !editable(editor) || draft_pending(s) || !score_shortcut(s) {
        return;
    }
    crate::workspace::expand_strings_score(s);
    if crate::workspace::mounted(s, crate::workspace::Panel::Notes) {
        tx.focus_when_shown("part-score", true);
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
    enabled: bool,
) -> El {
    let primary = matches!(action, ui::Action::Apply);
    button_face(t, key, caption, width, enabled, primary)
        .on_press(move |s: &mut Studio| perform(s, revision, action.clone()))
}

fn button_face(
    t: Tokens,
    key: &str,
    caption: &str,
    width: f32,
    enabled: bool,
    primary: bool,
) -> El {
    let (fill, ink) = if !enabled {
        (t.panel, t.secondary)
    } else if primary {
        (t.accent, t.background)
    } else {
        (t.raised, t.text)
    };
    el().key(key.to_owned())
        .role("button")
        .label(caption.to_owned())
        .size(width, 28.)
        .center()
        .radius(4.)
        .fill(fill)
        .border(1., t.stroke)
        .hover_border(t.accent)
        .focus_ring(2., 1., t.accent)
        .focusable(true)
        .press_on_return()
        .disabled(!enabled)
        .child(text(caption.to_owned()).font(BODY).color(ink))
}

#[derive(Clone, Copy)]
enum Surface {
    Pick,
    Pressure,
    Parameter { rail: [f32; 3] },
}

/// Every surface exposes display units. Only the reducer takes factory values.
fn slider(
    face: El,
    m: &StringsModel,
    param: usize,
    id: String,
    width: f32,
    surface: Surface,
) -> El {
    use rune::Phase;
    let strings = m.key.clone();
    let revision = m.revision;
    let saved = m.saved[param];
    let (_, _, min, max, default, step) = strip::STRING_PARAMS[param];
    let factor = controls::units(param).0;
    let display = move |v: f32| f64::from(v * factor);
    let nudge = {
        let strings = strings.clone();
        move |delta| strip::StringsAction::Nudge {
            strings: strings.clone(),
            param,
            delta,
            revision,
        }
    };
    let set = move |value| strip::StringsAction::Set {
        strings: strings.clone(),
        param,
        value,
        revision,
    };
    let step_action = nudge.clone();
    let set_action = set.clone();
    let drag_action = set.clone();
    let face = if matches!(surface, Surface::Parameter { .. }) {
        let recall = set.clone();
        face.on_double_press(move |s: &mut Studio, _: &mut rune::Tx| {
            strip::dispatch_strings(s, recall(saved));
        })
    } else {
        face
    };
    let limit = set.clone();
    face.key(id.clone())
        .role("slider")
        .range_value(display(m.values[param]), display(min), display(max))
        .range_step(display(step))
        .focusable(true)
        .on_step_limit(move |s: &mut Studio, end, _| {
            strip::dispatch_strings(s, limit(if end { max } else { min }));
        })
        .on_step(move |s: &mut Studio, delta, _| {
            strip::dispatch_strings(s, step_action(delta as f32 * step));
        })
        .on_set_value(move |s: &mut Studio, v, _| {
            if (display(min)..=display(max)).contains(&v) {
                strip::dispatch_strings(s, set_action((v / f64::from(factor)) as f32));
            }
        })
        .on_key_preview(move |s: &mut Studio, ev, _tx| {
            use rune::Key;
            if ev.mods.ctrl || ev.mods.cmd || ev.mods.alt || ev.mods.logo {
                return false;
            }
            // Let the shared reducer read the current draft on key repeat.
            let delta = if ev.mods.shift { step / 10. } else { step };
            let action = match ev.key {
                Key::Home => set(min),
                Key::End => set(max),
                Key::Enter => set(saved),
                Key::Escape => {
                    let Some((active, start)) = s.native.strings.drag else {
                        return false;
                    };
                    if active != param {
                        return false;
                    }
                    set(start)
                }
                Key::Right | Key::Up => nudge(delta),
                Key::Left | Key::Down => nudge(-delta),
                Key::Delete | Key::Backspace => set(default),
                _ => return false,
            };
            strip::dispatch_strings(s, action);
            true
        })
        .on_drag(move |s: &mut Studio, d: &mut rune::Drag, tx| {
            // Rune may deliver Move to a rebuilt handler with the same key.
            // A replacement, another edit or Escape disarms the old press.
            let Some((model, _, editor)) = current(s) else {
                return;
            };
            if model.revision != revision || !editable(editor) {
                return;
            }
            let start = if d.phase == Phase::Down {
                tx.focus(id.clone(), false);
                model.values[param]
            } else if let Some((active, start)) = s.native.strings.drag {
                if active != param {
                    return;
                }
                start
            } else {
                return;
            };
            let next = if d.cancelled() {
                start
            } else {
                let fine = d.press_mods().shift;
                match surface {
                    Surface::Parameter { rail }
                        if fine || param == 4 || d.x - d.dx < rail[0] || d.y - d.dy < rail[1] =>
                    {
                        // Clicking a caption just focuses it. Drag relative
                        // to the starting value so the sound never jumps.
                        let scale = if fine { 0.1 } else { 1. };
                        start + (max - min) * scale * d.dx / width
                    }
                    Surface::Parameter { rail } => {
                        controls::value_at(param, (d.x - rail[0] - 4.) / (rail[2] - 8.))
                    }
                    Surface::Pressure | Surface::Pick if fine => {
                        start + (max - min) * d.dx / (10. * width)
                    }
                    _ => controls::value_at(param, d.x / width),
                }
            };
            if next.is_finite() && next.clamp(min, max) != model.values[param] {
                strip::dispatch_strings(s, drag_action(next));
            }
            s.native.strings.drag =
                (d.phase != Phase::Up && !d.cancelled()).then_some((param, start));
            tx.instant();
        })
}

/// Below this size Compose supplies scrolling for the whole editor.
pub(crate) fn workspace_minimum(_width: f32) -> (f32, f32) {
    (544., 208.)
}

/// UIW11 describes the pressure setting. The adjacent readout names the
/// actual applied attack and the one that Apply will use, independently.
pub(crate) fn workspace_view(s: &Studio, cx: &mut Cx<Studio>, w: f32, h: f32) -> El {
    let t = super::Palette::new(s.style, w, h, cx.env().scale)
        .preview()
        .tokens;
    let mut root = el()
        .key("strings-workspace")
        .role("group")
        .label("Expressive Strings")
        .size(w, h)
        .fill(t.panel);
    let Some((model, panel, editor)) = current(s) else {
        if let Some(summary) = status::summary(s, cx, t, w - 32.) {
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
                .font(BODY)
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
                    true,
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
                text(instance.name.clone())
                    .font(SECTION)
                    .color(t.text)
                    .absolute(12., 12.),
            )
            .child(
                text(message)
                    .font(BODY)
                    .color(t.warning)
                    .w(w - 24.)
                    .wrap()
                    .absolute(12., 48.),
            )
            .child(
                button(t, "strings-resolve", caption, 112., revision, action, true)
                    .absolute(12., 96.),
            );
    }

    let short = h < 336.;
    let compact = w < 760. || short;
    let bank_w = ((w / 16.).round() * 4.).clamp(if short { 228. } else { 212. }, 352.);
    let x = bank_w + 20.;
    let width = w - x - 8.;
    let extra = (h - 336.).max(0.);
    // In a short split prioritize picking, preview and the commit row.
    // Taller splits gain a full octave and room for keyboard instructions.
    let guidance = if compact {
        ((extra * 0.15).round() * 4.).min(72.)
    } else {
        0.
    };
    let growth = extra - guidance;
    // Reserve the keyboard, actions and at least one line of feedback even
    // in the 212-point split. Never move a gesture target when a draft starts.
    let lift = if compact { (32. - extra).max(0.) } else { 0. };
    let details = if h >= 248. {
        3
    } else if h >= 228. {
        2
    } else {
        1
    };
    // Size the keyboard upwards from the commit row. Keep at least 24 points
    // of pick travel in the shallowest split and 60 in a full editor.
    let (keys_y, bed_h) = if short {
        let budget = (h - 68. - 20. * details as f32).min(176.);
        let bed = (budget - 88.).min(40.);
        (budget - bed, bed)
    } else {
        let budget = 208. + growth - lift;
        let bed = (budget - 140.).min(76. + growth * 0.25).min(144.);
        (budget - bed, bed)
    };
    let after_keys = keys_y + 36. + bed_h;
    let actions_y = if compact { after_keys } else { h - 48. };
    let actions_w = if compact { width } else { (w - 520.).min(384.) };
    let actions_x = width - actions_w;
    let detail_y = after_keys + if compact { 32. } else { 4. };
    let hints = hints::load();
    let open = s.native.strings.browser;
    let bank_y = if short { 36. } else { 40. };
    let bank_h = if short {
        h - bank_y - if h >= 228. { 24. } else { 4. }
    } else {
        (h - if compact { 172. } else { 64. }).max(284.)
    };
    let mut strip = el()
        .key(format!("strings-strip-{revision}"))
        .size(w, h)
        .child(controls::presets(t, model, open, bank_w).absolute(8., bank_y - 32.))
        .child(if open {
            controls::browser(t, panel, model, bank_w, bank_h).absolute(8., bank_y)
        } else {
            controls::bank(t, model, editor, bank_w, bank_h).absolute(8., bank_y)
        });
    if h >= 228.
        && let Some(summary) = status::compact(s, t, bank_w)
    {
        let summary_y = if short { h - 20. } else { (h - 20.).max(320.) };
        strip = strip.child(summary.absolute(8., summary_y));
    }
    if compact && h >= 392. && !open {
        strip = strip
            .child(
                text("While holding a key")
                    .font(BODY)
                    .color(t.accent)
                    .absolute(12., bank_h + 44.),
            )
            .child(
                text("1–7 raise · Shift lowers")
                    .font(BODY)
                    .color(t.secondary)
                    .absolute(12., bank_h + 64.),
            );
    }
    let mut side = el().size(width, h).absolute(x, 0.);
    let attack = s.native.strings.attack;
    let saved = articulation(attack, instance.applied[4]);
    let proposed = if dirty {
        patch_attack(panel, model.values, attack)
    } else {
        attack
    };
    let next = articulation(proposed, model.values[4]);
    let silent = proposed == Attack::Bow && model.values[4] == 0.;
    let saved_silent = attack == Attack::Bow && instance.applied[4] == 0.;
    let route = if dirty {
        if s.native.audition == Some((editor.draft, true)) && crate::typing::ready(s) {
            "Dry preview uses the draft"
        } else if proposed != attack {
            "Apply to hear the draft attack"
        } else {
            "Apply to hear the draft in a print"
        }
    } else if saved_silent {
        "Silent bow · Raise bow pressure"
    } else {
        "Print for playback + track FX"
    };
    let mut excitation = instrument::excitation(model);
    if silent {
        excitation.push_str(" · silent Bow");
    } else if saved_silent {
        excitation.push_str(" · applied silent Bow");
    }
    let header_h = if short { 36. } else { 44. };
    let mut header = el()
        .key(format!("wui-strings-{}-articulation", model.key))
        .size(width, header_h);
    let shortcut = width >= 412. && score_shortcut(s);
    let ax = if width >= 504. || shortcut {
        width - 300.
    } else {
        0.
    };
    let title_w = ax - if shortcut { 112. } else { 8. };
    if title_w >= 80. {
        header = header.child(
            text(instance.name.clone())
                .font(SECTION)
                .color(t.text)
                .w(title_w)
                .truncate_fade()
                .absolute(4., 12.),
        );
    }
    if shortcut {
        header = header.child(
            button_face(t, "strings-edit-score", "Edit score", 96., !dirty, false)
                .help(if dirty {
                    "Apply or cancel the Strings draft before editing notes."
                } else {
                    "Open this Strings score in Piano Roll. Arrows move; Enter toggles a note."
                })
                .on_press(move |s: &mut Studio, tx: &mut rune::Tx| edit_score(s, revision, tx))
                .absolute(ax - 108., (header_h - 28.) * 0.5),
        );
    }
    let different = next != saved;
    let diagram_h = keys_y - header_h - 4.;
    let header_damping = !different && diagram_h < instrument::DAMPING_HEIGHT;
    let ay = if different || header_damping {
        2.
    } else {
        (header_h - 16.) * 0.5
    };
    let state_ink = if dirty { t.warning } else { t.accent };
    header = header
        .child(
            el().size(58., 18.)
                .fill(state_ink.alpha(0.12))
                .radius(4.)
                .center()
                .child(
                    text(if dirty { "Draft" } else { "Applied" })
                        .key("strings-state")
                        .font(TextStyle::new(12., 650.).lh(16.))
                        .color(state_ink),
                )
                .absolute(ax, ay - 1.),
        )
        .child(
            text(next)
                .key("strings-draft-attack")
                .role("note")
                .label(format!(
                    "{}: {next}",
                    if dirty { "On Apply" } else { "Applied" }
                ))
                .font(TextStyle::new(14., 650.).lh(16.))
                .color(if silent { t.warning } else { t.text })
                .absolute(ax + 64., ay),
        );
    // Preserve the applied-state accessibility target even when both attacks
    // share one visual readout. Only differing articulations need comparison.
    let applied = text(saved)
        .key("strings-applied-attack")
        .role("note")
        .label(format!("Applied attack: {saved}"))
        .font(CAPTION)
        .color(if saved_silent { t.warning } else { t.secondary });
    header = if different {
        header
            .child(
                text("Applied")
                    .key("strings-applied-state")
                    .font(CAPTION)
                    .color(t.secondary)
                    .absolute(ax + 7., header_h - 18.),
            )
            .child(applied.absolute(ax + 64., header_h - 18.))
    } else {
        header.child(applied.opacity(0.).absolute(ax + 64., ay))
    };
    // Shallow panes leave the pick travel intact. An attack comparison
    // takes priority over repeating the two controls from the bank.
    if header_damping {
        header =
            header.child(instrument::damping(t, model, width - ax).absolute(ax, header_h - 18.));
    }
    side = side
        .child(header.absolute(0., 0.))
        .child(instrument::diagram(t, model, proposed, width, diagram_h).absolute(0., header_h))
        .child(instrument::keyboard(s, t, width, bed_h).absolute(0., keys_y + 32.));
    let refusal = super::print_offer(s).err();
    if details == 3 {
        side = side.child(
            text(excitation.clone())
                .key("strings-excitation-readout")
                .role("note")
                .label(excitation.clone())
                .help(excitation)
                .font(if width < 440. { CAPTION } else { BODY })
                .color(t.secondary)
                .w(width)
                .truncate_fade()
                .absolute(0., detail_y),
        );
    }
    if details >= 2 || refusal.is_none() {
        side = side.child(
            text(route)
                .key("strings-route")
                .font(BODY)
                .color(t.secondary)
                .absolute(0., detail_y + if details == 3 { 20. } else { 0. }),
        );
    }
    if guidance + lift >= 32. && detail_y + 88. <= h {
        side = side.child(
            text("Sliders: arrows · Shift for fine steps")
                .font(BODY)
                .color(t.secondary)
                .absolute(0., detail_y + 68.),
        );
    } else if !compact && width >= 680. {
        side = side.child(
            text("Hold a note · 1–7 raise settings · Shift lowers")
                .font(BODY)
                .color(t.secondary)
                .absolute(width - 312., detail_y + 20.),
        );
    }
    let cell = (actions_w - 16.) / 3.;
    let help = refusal.as_ref().map_or_else(
        || "Print the applied Strings part to this track".to_owned(),
        |reason| format!("Print unavailable: {reason}"),
    );
    if let Some(reason) = &refusal {
        let reason_w = if compact { width } else { actions_x - 8. };
        let caption = if shortcut && dirty && reason.starts_with("Apply or cancel") {
            "Apply or cancel draft to edit notes or print"
        } else if reason_w < 352. && reason.starts_with("Apply or cancel") {
            "Apply or cancel draft before printing"
        } else {
            reason.as_str()
        };
        side = side.child(
            text(caption.to_owned())
                .key("strings-print-reason")
                .role("note")
                .label(help.clone())
                .help(help.clone())
                .font(if reason_w < 304. { CAPTION } else { BODY })
                .color(if dirty { t.secondary } else { t.warning })
                .w(reason_w)
                .truncate_fade()
                .absolute(
                    0.,
                    if compact {
                        detail_y + 20. * (details - 1) as f32
                    } else {
                        actions_y + 4.
                    },
                ),
        );
    }
    let print = button_face(t, "strings-print", "Print", cell, refusal.is_none(), false)
        .label("Print to track")
        .help(help);
    let print = if refusal.is_some() {
        print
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
                dirty,
            )
            .help("Discard the draft and return to the applied sound")
            .absolute(actions_x, actions_y),
        )
        .child(
            button(
                t,
                "strings-apply",
                "Apply",
                cell,
                revision,
                ui::Action::Apply,
                dirty,
            )
            .help("Use the draft on this track. Print separately for playback and track FX.")
            .absolute(actions_x + cell + 8., actions_y),
        )
        .child(print.absolute(actions_x + 2. * (cell + 8.), actions_y));
    let mut part = el()
        .key(format!("wui-strings-{}", model.key))
        .role("group")
        .label(format!("{} · {next}", instance.name))
        .size(w, h);
    if let Some(hints) = hints {
        part = part.help(format!("{} · {}", hints.title, hints.summary));
    }
    // Keep the focus owner outside the revision-scoped controls. A digit
    // edits the draft during audition and must not drop a held letter.
    root.child(
        part.child(strip.child(side))
            .child(super::preview_keys(s, t, "strings-keys", width).absolute(x, keys_y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score, native_part};
    use rune::{Env, Key, KeyEvent, Runtime};

    fn press(rt: &mut Runtime<Studio>, key: Key, shift: bool) {
        let mut event = KeyEvent::from(key);
        event.mods.shift = shift;
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    }

    #[test]
    fn diagram_scales_without_changing_pick_travel_or_owning_a_second_draft() -> anyhow::Result<()>
    {
        for (w, h) in [(560., 336.), (720., 432.), (1024., 372.), (1440., 696.)] {
            let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let path = Controller::create(&dir.path().join("Geometry.rizz"))?;
            let mut s = Studio::new(Score::load(&path, true)?);
            capture_strings(&mut s);
            let before = s.song.doc().clone();
            let pick = format!("wui-strings-{}-strip", current(&s).unwrap().0.key);
            let mut rt = Runtime::new(
                s,
                |s, cx: &mut Cx<Studio>| {
                    let (width, height) = cx.window_size();
                    workspace_view(s, cx, width, height)
                },
                (w, h),
                Env::new(true, 1.),
            );
            rt.frame(0.);
            let [x, y, width, height] = rt.presented(&pick).unwrap().0;
            let [_, ky, _, kh] = rt.presented("strings-keys").unwrap().0;
            let [_, by, _, bh] = rt.presented("strings-keybed").unwrap().0;
            let [_, ay, _, ah] = rt.presented("strings-apply").unwrap().0;
            assert!(width >= w * 0.45 && height >= 60.);
            assert!(y + height <= ky && ky + kh <= by && by + bh <= ay && ay + ah <= h);
            if h == 336. {
                assert!(by + bh <= 212.);
            } else {
                assert!(bh >= 80., "keyboard too shallow at {w}×{h}");
                let [_, sharp_y, _, sharp_h] = rt.presented("strings-key-61").unwrap().0;
                let [_, natural_y, _, _] = rt.presented("strings-letter-60").unwrap().0;
                assert!(sharp_h >= 40. && sharp_y + sharp_h <= natural_y);
            }
            let [px, _, pw, _] = rt.presented("strings-position").unwrap().0;
            let [ix, _, iw, _] = rt.presented("strings-pick-hint").unwrap().0;
            let [bx, _, bw, _] = rt.presented("strings-bow-pressure").unwrap().0;
            assert!(px + pw < ix && ix + iw < bx && bx + bw <= w);
            let px = x + width * 0.75;
            let py = y + height * 0.5;
            rt.pointer_down(px, py);
            rt.pointer_up(px, py);
            rt.frame(0.016);
            let (m, _, e) = current(&rt.state).unwrap();
            assert!((e.draft[2] - 0.725).abs() < 0.002);
            assert_eq!(m.saved[2], 0.22);
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        Ok(())
    }

    #[test]
    fn mounted_strings_recall_one_parameter_then_apply_once_in_both_layouts() -> anyhow::Result<()>
    {
        for (width, height) in [(560., 456.), (760., 340.)] {
            let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
            let path = Controller::create(&dir.path().join("Compose.rizz"))?;
            let mut s = Studio::new(Score::load(&path, true)?);
            capture_strings(&mut s);
            let model = current(&s).unwrap().0.clone();
            let before = s.song.doc().clone();
            let history = s.song.ctl.undo_stack().undo_len();
            let mut rt = Runtime::new(
                s,
                |s, cx: &mut Cx<Studio>| {
                    let (w, h) = cx.window_size();
                    workspace_view(s, cx, w, h)
                },
                (width, height),
                Env::new(true, 1.),
            );
            rt.frame(0.);
            let id = |key: &str| format!("wui-strings-{}-param-{key}", model.key);
            let tree = rt.accessibility_tree();
            for (key, value, unit) in [
                ("decay", 2.5, "2.5 s"),
                ("brightness", 72., "72 %"),
                ("pickPosition", 22., "22 %"),
                ("stiffness", 12., "12 %"),
                ("bowPressure", 0., "0 %"),
                ("stereoWidth", 35., "35 %"),
                ("level", 0.85, "0.85 x"),
            ] {
                let key = id(key);
                let [x, y, w, h] = rt.presented(&key).unwrap().0;
                assert!(
                    x >= 0. && x + w <= 230. && y + h <= 322.,
                    "{key}: {x} {y} {w} {h}"
                );
                let (_, slider) = tree
                    .nodes
                    .iter()
                    .find(|(_, n)| n.author_id() == Some(key.as_str()))
                    .unwrap();
                assert!((slider.numeric_value().unwrap() - value).abs() < 1e-5);
                assert!(slider.description().unwrap().contains(unit), "{key}");
            }
            let [_, y, _, h] = rt.presented("strings-pressure").unwrap().0;
            let [x, ay, w, ah] = rt.presented("strings-apply").unwrap().0;
            assert!(x >= 230. && x + w <= width && ay >= y + h && ay + ah <= 324.);
            rt.update(|_, tx| tx.focus(id("brightness"), true));
            rt.frame(0.016);
            press(&mut rt, Key::Right, true);
            assert!((current(&rt.state).unwrap().2.draft[1] - 0.721).abs() < 1e-6);
            rt.update(|_, tx| tx.focus(id("decay"), true));
            rt.frame(0.016);
            press(&mut rt, Key::End, false);
            assert_eq!(current(&rt.state).unwrap().2.draft[0], 20.);
            press(&mut rt, Key::Enter, false);
            let draft = current(&rt.state).unwrap().2.draft;
            assert_eq!(draft[0], 2.5);
            assert!((draft[1] - 0.721).abs() < 1e-6);
            assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.click("strings-apply");
            rt.frame(0.016);
            assert_eq!(current(&rt.state).unwrap().0.saved, draft);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        }
        Ok(())
    }

    #[test]
    fn mounted_pressure_cancel_and_replacement_retire_held_pointer_and_queued_intent()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = Controller::create(&dir.path().join("Compose.rizz"))?;
        let mut s = Studio::new(Score::load(&path, true)?);
        capture_strings(&mut s);
        let before = s.song.doc().clone();
        let mut rt = Runtime::new(
            s,
            |s, cx| workspace_view(s, cx, 760., 340.),
            (760., 340.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        let [x, y, w, h] = rt.presented("strings-pressure").unwrap().0;
        let y = y + h * 0.5;
        rt.pointer_down(x + w * 0.25, y);
        rt.frame(0.016);
        assert!((current(&rt.state).unwrap().2.draft[4] - 0.25).abs() < 0.01);
        press(&mut rt, Key::Escape, false);
        rt.pointer_move(x + w * 0.75, y);
        rt.pointer_up(x + w * 0.75, y);
        rt.frame(0.016);
        assert!(!draft_pending(&rt.state));
        rt.pointer_down(x + w * 0.45, y);
        rt.frame(0.016);
        let model = current(&rt.state).unwrap().0.clone();
        assert!(draft_pending(&rt.state));
        let queued = strip::reduce(
            &mut rt.state,
            strip::StringsAction::Set {
                strings: model.key.clone(),
                param: 1,
                value: 0.12,
                revision: model.revision,
            },
        )
        .pop()
        .unwrap();
        rt.update(|s, tx| {
            perform(s, model.revision, ui::Action::Cancel);
            tx.instant();
        });
        rt.frame(0.016);
        assert_ne!(current(&rt.state).unwrap().0.revision, model.revision);
        rt.state.emit_strings(queued);
        rt.pointer_move(x + w * 0.9, y);
        rt.pointer_up(x + w * 0.9, y);
        rt.frame(0.016);
        assert_eq!(current(&rt.state).unwrap().2.draft, model.saved);
        let strip = format!("wui-strings-{}-strip", model.key);
        let [x, y, w, h] = rt.presented(&strip).unwrap().0;
        let y = y + h * 0.5;
        rt.pointer_down(x + w * 0.5, y);
        rt.frame(0.016);
        assert!(draft_pending(&rt.state));
        rt.update(|s, tx| {
            let revision = current(s).unwrap().0.revision;
            perform(s, revision, ui::Action::Cancel);
            tx.instant();
        });
        rt.frame(0.016);
        rt.pointer_move(x + w * 0.8, y);
        rt.pointer_up(x + w * 0.8, y);
        rt.frame(0.016);
        assert_eq!(current(&rt.state).unwrap().2.draft, model.saved);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    }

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
