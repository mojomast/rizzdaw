//! Rune UI view for the dockable plugin parameter knob panel (AWK01).
//!
//! Renders a non-scrolling header (track/effect title, status, search,
//! last-tweaked readout + pin button, hint line, optional native editor button)
//! above a virtualized, responsive grid of rotary knobs and two-step toggles.
//! Never mutates state or queues intents while rendering.

use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use rune::tok::space::{S1, S2, S3};
use rune::{
    Cx, Drag, El, GrowthSpec, Key, KeyEvent, LineCap, Phase, PointerPress, ScrollSpec, Shape, Tx,
    VirtualFill, canvas, col, el, row, text, text_input,
};

use crate::design::{CAPTION, CONTROL_H, HAIRLINE, LABEL, NUMBER, SECTION, Tokens};

use super::interaction::{
    DisplayPlan, DisplayRow, EffectSnapshot, EffectStatus, InspectorState, ParamLabel,
    ParamSnapshot, StepKey, build_display_rows, compute_disambiguation, knob_key,
};

const CELL_MIN_W: f32 = 108.0;
const CELL_MAX_W: f32 = 148.0;
const CELL_GAP: f32 = 8.0;
const LIST_PAD_X: f32 = 8.0;
const KNOB_SIZE: f32 = 42.0;
const WIDE_HEADER_THRESHOLD: f32 = 680.0;
/// Centres one line of text in a field.
const FIELD_TEXT_INSET: f32 = 5.0;
const CONTEXT_MENU_W: f32 = 216.0;
const CONTEXT_MENU_ITEM_H: f32 = 28.0;

#[derive(Clone)]
struct CachedDisplay {
    params: Arc<[ParamSnapshot]>,
    target: u128,
    instance: u128,
    generation: u64,
    query: String,
    pins: Vec<u32>,
    cols: usize,
    labels: Rc<HashMap<u32, ParamLabel>>,
    rows: Rc<[DisplayRow]>,
    ordered_params: Rc<[u32]>,
    param_row_key: Rc<HashMap<u32, String>>,
    param_index: Rc<HashMap<u32, usize>>,
    structure_hash: u64,
}

thread_local! {
    static DISPLAY_CACHE: RefCell<Option<CachedDisplay>> = const { RefCell::new(None) };
}

fn cached_display(
    sn: &EffectSnapshot,
    query: &str,
    pinned_ids: &[u32],
    cols: usize,
) -> CachedDisplay {
    DISPLAY_CACHE.with(|cell| {
        if let Some(hit) = cell.borrow().as_ref()
            && Arc::ptr_eq(&hit.params, &sn.params)
            && hit.target == sn.target
            && hit.instance == sn.instance
            && hit.generation == sn.generation
            && hit.query == query
            && hit.pins.as_slice() == pinned_ids
            && hit.cols == cols
        {
            return hit.clone();
        }
        let labels = Rc::new(compute_disambiguation(&sn.params));
        let plan: DisplayPlan = build_display_rows(sn, query, pinned_ids, cols);
        let built = CachedDisplay {
            params: Arc::clone(&sn.params),
            target: sn.target,
            instance: sn.instance,
            generation: sn.generation,
            query: query.to_owned(),
            pins: pinned_ids.to_vec(),
            cols,
            labels,
            rows: Rc::from(plan.rows),
            ordered_params: Rc::from(plan.ordered_params),
            param_row_key: Rc::new(plan.param_row_key),
            param_index: Rc::new(plan.param_index),
            structure_hash: plan.structure_hash,
        };
        *cell.borrow_mut() = Some(built.clone());
        built
    })
}

/// Host seam implemented by any Rune application embedding the knob inspector.
pub trait InspectorHost: 'static {
    fn inspector(&self) -> &InspectorState;
    fn inspector_mut(&mut self) -> &mut InspectorState;
    fn effect_snapshot(&self) -> Option<&EffectSnapshot>;
    fn inspector_parts_mut(&mut self) -> (&mut InspectorState, Option<&EffectSnapshot>);
    /// Invoked by input handlers after mutating [`InspectorState`] so the host
    /// can drain queued [`super::interaction::Intent`] values immediately.
    /// Never called while rendering.
    fn on_inspector_intents(&mut self);
}

fn act<S: InspectorHost, R>(
    s: &mut S,
    f: impl FnOnce(&mut InspectorState, Option<&EffectSnapshot>) -> R,
) -> R {
    let out = {
        let (ui, snap) = s.inspector_parts_mut();
        f(ui, snap)
    };
    s.on_inspector_intents();
    out
}

/// Computes the responsive column count and per-cell width for a given panel width.
pub fn grid_columns_for_width(panel_w: f32) -> (usize, f32) {
    let inner = (panel_w - LIST_PAD_X * 2.0).max(CELL_MIN_W);
    let cols = (((inner + CELL_GAP) / (CELL_MIN_W + CELL_GAP)).floor() as usize).max(1);
    let cell_w = ((inner - CELL_GAP * (cols.saturating_sub(1) as f32)) / cols as f32)
        .floor()
        .clamp(CELL_MIN_W.min(inner), CELL_MAX_W);
    (cols, cell_w)
}

fn step_key_from_key(key: &Key) -> Option<StepKey> {
    match key {
        Key::Up => Some(StepKey::Up),
        Key::Right => Some(StepKey::Right),
        Key::Down => Some(StepKey::Down),
        Key::Left => Some(StepKey::Left),
        Key::PageUp => Some(StepKey::PageUp),
        Key::PageDown => Some(StepKey::PageDown),
        _ => None,
    }
}

fn small_button<S: InspectorHost>(
    t: Tokens,
    key: &'static str,
    label: &'static str,
    active: bool,
    on_press: impl Fn(&mut S, &mut Tx) + 'static,
) -> El {
    let face = row()
        .key(key)
        .role("button")
        .label(label)
        .center()
        .h(24.0)
        .px(S2)
        .radius(t.control_radius)
        .border(HAIRLINE, if active { t.accent } else { t.stroke })
        .fill(if active { t.raised } else { t.panel })
        .child(
            text(label)
                .font(CAPTION)
                .color(if active { t.accent } else { t.text }),
        );
    t.interactive(face)
        .press_on_return()
        .instant_changes()
        .on_press(on_press)
}

fn status_badge(t: Tokens, status: &EffectStatus) -> El {
    let color = match status {
        EffectStatus::Live => t.ok,
        EffectStatus::Bypassed | EffectStatus::Restarting => t.warning,
        EffectStatus::Offline(_) => t.danger,
    };
    row()
        .key("awk-status-badge")
        .center_y()
        .h(22.0)
        .px(S2)
        .gap(S1)
        .radius(t.control_radius)
        .border(HAIRLINE, color)
        .fill(t.panel)
        .child(el().size(6.0, 6.0).radius(3.0).fill(color).a11y_hidden())
        .child(text(status.badge_label()).font(CAPTION).color(color))
}

fn rotary_knob_shape(
    param: &ParamSnapshot,
    value: f64,
    editable: bool,
    active: bool,
    t: Tokens,
) -> Shape {
    let mut shape = Shape::new();
    let size = KNOB_SIZE;
    let center = size / 2.0;
    let radius = center - 4.0;
    let frac = value.clamp(0.0, 1.0) as f32;

    // 270° clockwise sweep from -135° (lower-left) to +135° (lower-right).
    let angle_of = |f: f32| -> f32 { (-135.0 + 270.0 * f).to_radians() };
    let point =
        |angle: f32, r: f32| -> [f32; 2] { [center + r * angle.sin(), center - r * angle.cos()] };

    // Full background arc.
    let segs = 28;
    let mut track_pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        track_pts.push(point(angle_of(i as f32 / segs as f32), radius));
    }
    shape = shape.stroke_with(track_pts, false, 3.0, LineCap::Round, t.stroke);

    // Step tick marks for multi-step knobs.
    if let Some(steps) = param.discrete_steps()
        && (3..=16).contains(&steps)
    {
        for k in 0..steps {
            let f = k as f32 / (steps - 1) as f32;
            let a = angle_of(f);
            shape = shape.line(
                point(a, radius + 1.5),
                point(a, radius + 3.5),
                1.0,
                LineCap::Round,
                t.secondary,
            );
        }
    }

    // Active value arc.
    if frac > 0.002 {
        let vsegs = ((28.0 * frac).ceil() as usize).max(2);
        let mut val_pts = Vec::with_capacity(vsegs + 1);
        for i in 0..=vsegs {
            let f = frac * (i as f32 / vsegs as f32);
            val_pts.push(point(angle_of(f), radius));
        }
        let arc_color = if editable { t.accent } else { t.secondary };
        shape = shape.stroke_with(val_pts, false, 3.2, LineCap::Round, arc_color);
    }

    // Default-value detent notch.
    if let Some(default_val) = param.default.filter(|v| v.is_finite()) {
        let def_a = angle_of(default_val.clamp(0.0, 1.0) as f32);
        shape = shape.line(
            point(def_a, radius - 4.0),
            point(def_a, radius + 1.5),
            1.5,
            LineCap::Round,
            t.secondary,
        );
    }

    // Indicator pointer.
    let val_a = angle_of(frac);
    let pointer_color = if active {
        t.accent
    } else if editable {
        t.text
    } else {
        t.secondary
    };
    shape = shape.line(
        point(val_a, 4.5),
        point(val_a, radius - 4.5),
        2.2,
        LineCap::Round,
        pointer_color,
    );

    shape
}

fn toggle_visual(on: bool, editable: bool, t: Tokens) -> El {
    let track_border = if on && editable { t.accent } else { t.stroke };
    let thumb_color = if on && editable {
        t.accent
    } else {
        t.secondary
    };
    let mut track = row()
        .size(44.0, 22.0)
        .px(3.0)
        .center_y()
        .radius(11.0)
        .border(HAIRLINE, track_border)
        .fill(t.raised)
        .a11y_hidden();
    if on {
        track = track.justify_end();
    } else {
        track = track.justify_start();
    }
    let thumb = el()
        .size(14.0, 14.0)
        .radius(7.0)
        .fill(thumb_color)
        .a11y_hidden();
    col()
        .size(KNOB_SIZE, KNOB_SIZE)
        .center()
        .a11y_hidden()
        .child(track.child(thumb))
}

fn param_cell<S: InspectorHost>(
    s: &S,
    t: Tokens,
    snap: &EffectSnapshot,
    param: &ParamSnapshot,
    label: &ParamLabel,
    cell_w: f32,
) -> El {
    let ui = s.inspector();
    let pid = param.id;
    let editable = snap.status.is_live() && param.is_editable();
    let pinned = ui.is_pinned(snap.instance, pid);
    let active = ui
        .active_gesture()
        .is_some_and(|g| g.at == snap.address(pid));
    let shown = ui.displayed_normalized(snap, param).unwrap_or(0.0);
    let value_str = ui.displayed_value_text(snap, param);
    let is_toggle = param.is_toggle();
    let is_on = shown >= 0.5;

    let mut top_row = row().w_full().min_w(0.0).center_y().gap(S1).child(
        text(label.screen.clone())
            .font(CAPTION)
            .color(if editable { t.text } else { t.secondary })
            .grow(1.0)
            .min_w(0.0)
            .truncate(),
    );
    if pinned {
        top_row = top_row.child(
            el().key(format!("awk-pin-dot-{pid}"))
                .size(5.0, 5.0)
                .radius(2.5)
                .fill(t.accent)
                .a11y_hidden(),
        );
    }
    if param.automated {
        top_row = top_row.child(
            el().size(5.0, 5.0)
                .radius(2.5)
                .fill(t.warning)
                .a11y_hidden(),
        );
    }
    if param.read_only {
        top_row = top_row.child(
            text("RO")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("awk-ro-{pid}")),
        );
    }

    let dial: El = if is_toggle {
        toggle_visual(is_on, editable, t)
    } else {
        let shape = rotary_knob_shape(param, shown, editable, active, t);
        canvas(shape.view_box(KNOB_SIZE, KNOB_SIZE))
            .size(KNOB_SIZE, KNOB_SIZE)
            .a11y_hidden()
    };

    let readout = text(value_str.clone())
        .font(NUMBER)
        .color(if active || (is_toggle && is_on && editable) {
            t.accent
        } else {
            t.secondary
        })
        .w_full()
        .min_w(0.0)
        .truncate()
        .key(format!("awk-val-{pid}"));

    let border_color = if active { t.accent } else { t.stroke };

    let mut face = col()
        .key(knob_key(pid))
        .w(cell_w)
        .h(DisplayRow::KNOB_ROW_HEIGHT - 8.0)
        .px(S2)
        .py(S1)
        .gap(2.0)
        .items_center()
        .radius(t.control_radius)
        .border(HAIRLINE, border_color)
        .fill(if active { t.raised } else { t.panel })
        .label(label.accessible.clone())
        .a11y_value(value_str)
        .aria_disabled(!editable)
        .child(top_row)
        .child(dial)
        .child(readout);

    if is_toggle {
        face = face.role("switch").checked(is_on);
    } else {
        let step = param.step_delta().unwrap_or(0.01);
        face = face
            .role("slider")
            .range_value(shown, 0.0, 1.0)
            .range_step(step);
    }

    let mut control = t
        .interactive(face)
        .instant_changes()
        .on_hover_change(move |s: &mut S, hovering, tx| {
            let ui = s.inspector_mut();
            if hovering {
                ui.hovered_param = Some(pid);
            } else if ui.hovered_param == Some(pid) {
                ui.hovered_param = None;
            }
            tx.instant();
        })
        .on_focus_change(move |s: &mut S, focused, tx| {
            if focused {
                s.inspector_mut().focused_param = Some(pid);
            } else {
                act(s, |ui, snap| {
                    ui.commit_keyboard_gesture_if_for(snap, pid);
                    if ui.focused_param == Some(pid) {
                        ui.focused_param = None;
                    }
                });
            }
            tx.instant();
        })
        .on_middle_press(move |s: &mut S, tx: &mut Tx| {
            act(s, |ui, snap| ui.reset_to_default(snap, pid));
            tx.instant();
        })
        .on_secondary_press(move |s: &mut S, p: PointerPress, tx: &mut Tx| {
            let opened = act(s, |ui, snap| ui.open_context_menu(snap, pid, [p.x, p.y]));
            if opened {
                tx.focus("awk-ctx-menu", true);
            }
            tx.instant();
        })
        .on_key_preview(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.mods.alt || ev.mods.cmd || ev.mods.logo {
                return false;
            }
            if ev.key == Key::Escape {
                let cancelled = act(s, |ui, snap| ui.cancel_active_gesture(snap));
                if cancelled {
                    tx.instant();
                }
                return cancelled;
            }
            if ev.key == Key::Enter && !ev.mods.ctrl && !ev.mods.shift {
                let opened = act(s, |ui, snap| ui.open_type_entry(snap, pid));
                if opened {
                    tx.focus("awk-type-input", true);
                    tx.instant();
                    return true;
                }
                return false;
            }
            if is_toggle
                && !ev.mods.ctrl
                && !ev.mods.shift
                && matches!(&ev.key, Key::Text(ch) if ch == " ")
            {
                act(s, |ui, snap| ui.toggle_param(snap, pid));
                tx.instant();
                return true;
            }
            if let Some(step_key) = step_key_from_key(&ev.key) {
                act(s, |ui, snap| {
                    ui.key_step_down(snap, pid, step_key, ev.mods.ctrl)
                });
                tx.instant();
                return true;
            }
            false
        })
        .on_key_up(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if let Some(step_key) = step_key_from_key(&ev.key) {
                let committed = act(s, |ui, snap| ui.key_step_up(snap, step_key));
                if committed {
                    tx.instant();
                }
                return committed;
            }
            false
        });

    if is_toggle {
        control = control.on_press(move |s: &mut S, tx: &mut Tx| {
            if tx.mods().alt {
                act(s, |ui, snap| ui.reset_to_default(snap, pid));
            } else {
                act(s, |ui, snap| ui.toggle_param(snap, pid));
            }
            tx.instant();
        });
    } else {
        control = control.on_drag(move |s: &mut S, d: &mut Drag, tx: &mut Tx| {
            tx.instant();
            match d.phase {
                Phase::Down => {
                    let alt = d.press_mods().alt || tx.mods().alt;
                    act(s, |ui, snap| ui.pointer_down(snap, pid, alt));
                }
                Phase::Move => {
                    let mods = tx.mods();
                    act(s, |ui, snap| {
                        ui.pointer_move(snap, pid, d.dy, mods.ctrl, mods.shift)
                    });
                }
                Phase::Up => {
                    act(s, |ui, snap| ui.pointer_up(snap, pid, d.cancelled()));
                }
            }
        });
    }

    control
}

fn build_row<S: InspectorHost>(
    s: &S,
    t: Tokens,
    row_spec: &DisplayRow,
    labels: &HashMap<u32, ParamLabel>,
    param_index: &HashMap<u32, usize>,
    cell_w: f32,
) -> El {
    match row_spec {
        DisplayRow::SectionHeader { key, title, count } => row()
            .key(key.clone())
            .w_full()
            .h(DisplayRow::SECTION_HEIGHT)
            .px(LIST_PAD_X)
            .center_y()
            .gap(S2)
            .child(
                text(format!("{title} ({count})"))
                    .font(CAPTION)
                    .color(t.secondary)
                    .truncate(),
            )
            .child(el().grow(1.0).h(HAIRLINE).fill(t.stroke).a11y_hidden()),
        DisplayRow::KnobRow { key, param_ids } => {
            let mut line = row()
                .key(key.clone())
                .w_full()
                .h(DisplayRow::KNOB_ROW_HEIGHT)
                .px(LIST_PAD_X)
                .py(4.0)
                .gap(CELL_GAP)
                .items_start();
            if let Some(snap) = s.effect_snapshot() {
                for &pid in param_ids {
                    let param = param_index
                        .get(&pid)
                        .and_then(|&idx| snap.params.get(idx))
                        .filter(|p| p.id == pid)
                        .or_else(|| snap.param(pid));
                    if let Some(param) = param {
                        let fallback = ParamLabel {
                            screen: param.name.clone(),
                            accessible: param.name.clone(),
                        };
                        let label = labels.get(&pid).unwrap_or(&fallback);
                        line = line.child(param_cell::<S>(s, t, snap, param, label, cell_w));
                    }
                }
            }
            line
        }
    }
}

fn header_view<S: InspectorHost>(
    s: &S,
    t: Tokens,
    snap: Option<&EffectSnapshot>,
    labels: &HashMap<u32, ParamLabel>,
    panel_w: f32,
) -> El {
    let ui = s.inspector();
    let title_str = match snap {
        Some(sn) => format!("{} · {}", sn.track_name, sn.effect_name),
        None => "No effect selected".to_owned(),
    };

    let mut title_row = row().w_full().min_w(0.0).center_y().gap(S2).child(
        text(title_str)
            .font(SECTION)
            .color(t.text)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
            .key("awk-title"),
    );

    if let Some(sn) = snap {
        title_row = title_row.child(status_badge(t, &sn.status));
        if let Some(open) = sn.editor {
            let offline = sn.status.is_offline();
            let btn_label = if open {
                "Close Window"
            } else {
                "Plugin Window"
            };
            let btn = small_button::<S>(
                t,
                "awk-open-editor",
                btn_label,
                open && !offline,
                |s, tx| {
                    act(s, |ui, snap| ui.request_toggle_editor(snap));
                    tx.instant();
                },
            )
            .aria_disabled(offline);
            title_row = title_row.child(btn);
        }
    }

    let search_box = {
        let mut field_row = row()
            .key("awk-search-box")
            .h(CONTROL_H)
            .px(S2)
            .gap(S1)
            .center_y()
            .radius(t.control_radius)
            .border(HAIRLINE, t.stroke)
            .fill(t.raised)
            .child(
                text_input(&ui.search_edit, CAPTION)
                    .key("awk-search")
                    .label("Search parameters")
                    .placeholder("Search name, module, or ID…", t.secondary)
                    .color(t.text)
                    .single_line()
                    .h(CONTROL_H - 6.0)
                    .py(FIELD_TEXT_INSET)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut S| &mut s.inspector_mut().search_edit)
                    .on_input_key(|s: &mut S, ev, tx| {
                        if ev.key == Key::Escape && !s.inspector().search_query().is_empty() {
                            s.inspector_mut().clear_search();
                            tx.instant();
                            return true;
                        }
                        false
                    }),
            );
        if !ui.search_query().is_empty() {
            field_row = field_row.child(small_button::<S>(
                t,
                "awk-search-clear",
                "Clear",
                false,
                |s, tx| {
                    s.inspector_mut().clear_search();
                    tx.instant();
                },
            ));
        }
        field_row
    };

    let last_tweaked_el = {
        let mut last_row = row().key("awk-last-tweaked").min_w(0.0).center_y().gap(S2);
        if let Some(sn) = snap
            && let Some(pid) = sn.last_touched
            && let Some(param) = sn.param(pid)
        {
            let name = labels
                .get(&pid)
                .map_or(param.name.as_str(), |l| l.screen.as_str());
            let val = ui.displayed_value_text(sn, param);
            let pinned = ui.is_pinned(sn.instance, pid);
            let instance = sn.instance;
            last_row = last_row
                .child(
                    text(format!("Last tweaked: {name} · {val}"))
                        .font(CAPTION)
                        .color(t.secondary)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate()
                        .key("awk-last-tweaked-text"),
                )
                .child(small_button::<S>(
                    t,
                    "awk-last-tweaked-pin",
                    if pinned { "Unpin" } else { "Pin" },
                    pinned,
                    move |s, tx| {
                        s.inspector_mut().toggle_pin(instance, pid);
                        tx.instant();
                    },
                ));
        } else {
            last_row = last_row.child(
                text("Last tweaked: —")
                    .font(CAPTION)
                    .color(t.secondary)
                    .grow(1.0)
                    .min_w(0.0)
                    .truncate()
                    .key("awk-last-tweaked-text"),
            );
        }
        last_row
    };

    let controls_band = if panel_w >= WIDE_HEADER_THRESHOLD {
        row()
            .w_full()
            .min_w(0.0)
            .center_y()
            .gap(S3)
            .child(search_box.w(260.0))
            .child(last_tweaked_el.grow(1.0))
    } else {
        col()
            .w_full()
            .min_w(0.0)
            .gap(S1)
            .child(search_box.w_full())
            .child(last_tweaked_el.w_full())
    };

    let hint_str = ui.hint_line(snap, labels);
    let hint_row = row().w_full().min_w(0.0).h(20.0).center_y().child(
        text(hint_str)
            .font(CAPTION)
            .color(t.secondary)
            .grow(1.0)
            .min_w(0.0)
            .truncate()
            .key("awk-hint-line"),
    );

    col()
        .key("awk-header")
        .w_full()
        .min_w(0.0)
        .px(LIST_PAD_X)
        .py(S2)
        .gap(S1)
        .fill(t.panel)
        .child(title_row)
        .child(controls_band)
        .child(hint_row)
        .child(el().w_full().h(HAIRLINE).fill(t.stroke).a11y_hidden())
}

/// Renders the dockable plugin knob inspector into `(panel_w, panel_h)`.
///
/// The header stays pinned at the top while only visible parameter rows are
/// constructed inside the scrolling viewport. Never mutates state or emits intents.
pub fn view<S: InspectorHost>(s: &S, _cx: &mut Cx<S>, t: Tokens, size: (f32, f32)) -> El {
    let (panel_w, panel_h) = size;
    let ui = s.inspector();
    let snap = s.effect_snapshot();
    let (cols, cell_w) = grid_columns_for_width(panel_w);
    let query = ui.search_query();
    let cached = snap.map(|sn| cached_display(sn, query, ui.pinned_for(sn.instance), cols));
    let empty_labels = HashMap::new();
    let labels_ref = cached.as_ref().map_or(&empty_labels, |c| c.labels.as_ref());

    let header = header_view::<S>(s, t, snap, labels_ref, panel_w);
    let mut root = col()
        .key("awk-inspector")
        .size(panel_w, panel_h)
        .min_w(0.0)
        .min_h(0.0)
        .fill(t.background)
        .clip_rounded(0.0)
        .on_key_preview(|s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if ev.key == Key::Escape
                && !ev.mods.ctrl
                && !ev.mods.alt
                && !ev.mods.cmd
                && !ev.mods.logo
                && s.inspector().active_gesture().is_some()
            {
                let cancelled = act(s, |ui, snap| ui.cancel_active_gesture(snap));
                if cancelled {
                    tx.instant();
                }
                return cancelled;
            }
            false
        })
        .on_key_up(|s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            if let Some(step_key) = step_key_from_key(&ev.key) {
                let committed = act(s, |ui, snap| ui.key_step_up(snap, step_key));
                if committed {
                    tx.instant();
                }
                return committed;
            }
            false
        })
        .child(header);

    if ui.active_gesture().is_some() {
        root = root.on_escape(|s: &mut S, tx: &mut Tx| {
            if act(s, |ui, snap| ui.cancel_active_gesture(snap)) {
                tx.instant();
            }
        });
    }

    let Some(sn) = snap else {
        return root.child(
            col()
                .key("awk-no-effect")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .padding(S3)
                .child(
                    text("No plugin effect selected.")
                        .font(LABEL)
                        .color(t.secondary),
                ),
        );
    };

    if let EffectStatus::Offline(reason) = &sn.status {
        let banner_text = format!("Offline — {reason}");
        root = root.child(
            row()
                .key("awk-offline-banner")
                .role("status")
                .label(banner_text.clone())
                .w_full()
                .min_w(0.0)
                .px(LIST_PAD_X)
                .py(S2)
                .gap(S2)
                .center_y()
                .fill(t.raised)
                .border(HAIRLINE, t.danger)
                .child(
                    text(banner_text)
                        .font(LABEL)
                        .color(t.danger)
                        .grow(1.0)
                        .min_w(0.0)
                        .truncate(),
                ),
        );
    }

    if sn.params.is_empty() {
        return root.child(
            col()
                .key("awk-empty-state")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .padding(S3)
                .child(
                    text("This effect has no parameters.")
                        .font(LABEL)
                        .color(t.secondary),
                ),
        );
    }

    let cached = cached.expect("snapshot checked above");
    if cached.rows.is_empty() {
        return root.child(
            col()
                .key("awk-search-empty")
                .grow(1.0)
                .min_h(0.0)
                .w_full()
                .center()
                .padding(S3)
                .child(
                    text(format!(
                        "No parameters match \"{}\".",
                        ui.search_query().trim()
                    ))
                    .font(LABEL)
                    .color(t.secondary),
                ),
        );
    }

    let row_count = cached.rows.len();
    let rows_rc = cached.rows;
    let labels_rc = cached.labels;
    let ordered_rc = cached.ordered_params;
    let row_key_rc = cached.param_row_key;
    let param_index_rc = cached.param_index;
    let rows_version = (
        sn.target,
        sn.instance,
        sn.generation,
        cached.structure_hash,
        cols,
    );

    let rows_for_key = Rc::clone(&rows_rc);
    let rows_for_height = Rc::clone(&rows_rc);
    let rows_for_build = Rc::clone(&rows_rc);
    let labels_for_build = Rc::clone(&labels_rc);
    let param_index_for_build = Rc::clone(&param_index_rc);

    let list = col()
        .key("awk-param-rows")
        .w_full()
        .growth(GrowthSpec::default())
        .no_scroll_anchor()
        .virtual_rows(
            row_count,
            DisplayRow::KNOB_ROW_HEIGHT,
            move |_s: &S, i: usize| Cow::Owned(rows_for_key[i].key().to_owned()),
            move |s: &S, i: usize| {
                build_row::<S>(
                    s,
                    t,
                    &rows_for_build[i],
                    &labels_for_build,
                    &param_index_for_build,
                    cell_w,
                )
            },
        )
        .virtual_row_heights(move |_s: &S, i: usize| rows_for_height[i].height())
        .virtual_rows_version(rows_version)
        .virtual_row_heights_version(rows_version)
        .virtual_overscan(0.25, 0.1)
        .virtual_fill(VirtualFill::Lazy);

    let scroll = col()
        .key("awk-param-scroll")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
        .no_scroll_anchor()
        .on_key_preview(move |s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
            let snap = s.effect_snapshot();
            if !s.inspector().context_menu_items(snap).is_empty()
                || s.inspector().is_type_entry_valid(snap)
            {
                return false;
            }
            if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || ev.mods.logo {
                return false;
            }
            if ordered_rc.is_empty() {
                return false;
            }
            let current_id = s.inspector().focused_param;
            let current_pos = current_id.and_then(|id| ordered_rc.iter().position(|&p| p == id));

            let target_id = match ev.key {
                Key::Tab if !ev.mods.shift => {
                    let Some(pos) = current_pos else {
                        return false;
                    };
                    if pos + 1 >= ordered_rc.len() {
                        return false;
                    }
                    ordered_rc[pos + 1]
                }
                Key::Tab if ev.mods.shift => {
                    let Some(pos) = current_pos else {
                        return false;
                    };
                    if pos == 0 {
                        return false;
                    }
                    ordered_rc[pos - 1]
                }
                Key::End if !ev.mods.shift => {
                    let Some(&last) = ordered_rc.last() else {
                        return false;
                    };
                    last
                }
                Key::Home if !ev.mods.shift => ordered_rc[0],
                _ => return false,
            };

            if let Some(prev_id) = current_id {
                act(s, |ui, snap| {
                    ui.commit_keyboard_gesture_if_for(snap, prev_id)
                });
            }
            s.inspector_mut().focused_param = Some(target_id);
            if let Some(rk) = row_key_rc.get(&target_id) {
                tx.scroll_into_view_in("awk-param-scroll", rk.clone());
            }
            tx.focus_when_shown(knob_key(target_id), true);
            tx.instant();
            true
        })
        .child(list);

    root.child(scroll)
}

/// Renders the parameter context menu and "Type in value" dialog overlay.
/// Mount as the last child of the window root so it sits above all panes.
pub fn overlay<S: InspectorHost>(s: &S, cx: &mut Cx<S>, t: Tokens) -> El {
    let (win_w, win_h) = cx.window_size();
    let ui = s.inspector();
    let snap = s.effect_snapshot();

    if let Some(entry) = &ui.type_entry
        && ui.is_type_entry_valid(snap)
    {
        let dialog_w = (win_w - 24.0).clamp(220.0, 340.0);
        let dialog_h = if entry.error.is_some() { 166.0 } else { 132.0 };
        let dx = ((win_w - dialog_w) * 0.5).max(8.0);
        let dy = ((win_h - dialog_h) * 0.5).max(8.0);

        let backdrop = el()
            .key("awk-type-backdrop")
            .size(win_w, win_h)
            .absolute(0.0, 0.0)
            .fill(t.background.alpha(0.55))
            .on_background_press(|s: &mut S, tx: &mut Tx| {
                if let Some(target) = act(s, |ui, _| ui.cancel_type_entry()) {
                    tx.focus(target, true);
                }
                tx.instant();
            });

        let input_row = row()
            .w_full()
            .h(CONTROL_H)
            .px(S2)
            .center_y()
            .radius(t.control_radius)
            .border(HAIRLINE, t.accent)
            .fill(t.panel)
            .child(
                text_input(&ui.entry_edit, LABEL)
                    .key("awk-type-input")
                    .label(format!("{} value", entry.param_name))
                    .placeholder(entry.current_hint.clone(), t.secondary)
                    .color(t.text)
                    .single_line()
                    .autofocus()
                    .h(CONTROL_H - 6.0)
                    .py(FIELD_TEXT_INSET)
                    .grow(1.0)
                    .min_w(0.0)
                    .on_edit(|s: &mut S| &mut s.inspector_mut().entry_edit)
                    .on_submit(|s: &mut S, tx| {
                        if let Some(target) = act(s, |ui, snap| ui.submit_type_entry(snap)) {
                            tx.focus(target, true);
                        }
                        tx.instant();
                    })
                    .on_input_key(|s: &mut S, ev, tx| {
                        if ev.key == Key::Escape {
                            if let Some(target) = act(s, |ui, _| ui.cancel_type_entry()) {
                                tx.focus(target, true);
                            }
                            tx.instant();
                            return true;
                        }
                        false
                    }),
            );

        let mut dialog = col()
            .key("awk-type-dialog")
            .role("dialog")
            .label(format!("Type in value for {}", entry.param_name))
            .a11y_modal()
            .on_escape(|s: &mut S, tx: &mut Tx| {
                if let Some(target) = act(s, |ui, _| ui.cancel_type_entry()) {
                    tx.focus(target, true);
                }
                tx.instant();
            })
            .w(dialog_w)
            .absolute(dx, dy)
            .padding(S3)
            .gap(S2)
            .radius(t.panel_radius)
            .border(HAIRLINE, t.accent)
            .fill(t.raised)
            .child(
                text(format!("Type in value — {}", entry.param_name))
                    .font(LABEL)
                    .color(t.text)
                    .truncate(),
            )
            .child(
                text("Accepts a percentage (50%) or a 0 to 1 number (0.5).")
                    .font(CAPTION)
                    .color(t.secondary)
                    .wrap(),
            )
            .child(input_row);

        if let Some(error) = &entry.error {
            dialog = dialog.child(
                text(error.clone())
                    .font(CAPTION)
                    .color(t.danger)
                    .key("awk-type-error")
                    .role("alert")
                    .wrap(),
            );
        }

        let actions = row()
            .w_full()
            .justify_end()
            .gap(S2)
            .child(small_button::<S>(
                t,
                "awk-type-cancel",
                "Cancel",
                false,
                |s, tx| {
                    if let Some(target) = act(s, |ui, _| ui.cancel_type_entry()) {
                        tx.focus(target, true);
                    }
                    tx.instant();
                },
            ))
            .child(small_button::<S>(
                t,
                "awk-type-apply",
                "Apply",
                true,
                |s, tx| {
                    if let Some(target) = act(s, |ui, snap| ui.submit_type_entry(snap)) {
                        tx.focus(target, true);
                    }
                    tx.instant();
                },
            ));

        return el()
            .key("awk-overlay-layer")
            .size(win_w, win_h)
            .absolute(0.0, 0.0)
            .child(backdrop)
            .child(dialog.child(actions));
    }

    if let Some(menu) = &ui.context_menu {
        let items = ui.context_menu_items(snap);
        if items.is_empty() {
            return el().key("awk-overlay-layer");
        }
        let menu_w = CONTEXT_MENU_W.min((win_w - 16.0).max(160.0));
        let menu_h = items.len() as f32 * CONTEXT_MENU_ITEM_H + 16.0;
        let mx = menu.anchor[0].clamp(8.0, (win_w - menu_w - 8.0).max(8.0));
        let my = menu.anchor[1].clamp(8.0, (win_h - menu_h - 8.0).max(8.0));

        let backdrop = el()
            .key("awk-ctx-backdrop")
            .size(win_w, win_h)
            .absolute(0.0, 0.0)
            .on_background_press(|s: &mut S, tx: &mut Tx| {
                if let Some(target) = act(s, |ui, _| ui.close_context_menu()) {
                    tx.focus(target, false);
                }
                tx.instant();
            });

        let mut popup = col()
            .key("awk-ctx-menu")
            .role("menu")
            .label("Parameter menu")
            .a11y_modal()
            .on_escape(|s: &mut S, tx: &mut Tx| {
                if let Some(target) = act(s, |ui, _| ui.close_context_menu()) {
                    tx.focus(target, true);
                }
                tx.instant();
            })
            .focusable(true)
            .autofocus()
            .w(menu_w)
            .absolute(mx, my)
            .padding(S1)
            .gap(2.0)
            .radius(t.control_radius)
            .border(HAIRLINE, t.stroke)
            .fill(t.panel)
            .on_key_preview(|s: &mut S, ev: &KeyEvent, tx: &mut Tx| {
                if ev.mods.ctrl || ev.mods.alt || ev.mods.cmd || ev.mods.logo {
                    return false;
                }
                match &ev.key {
                    Key::Up => {
                        act(s, |ui, snap| ui.move_context_menu_cursor(-1, snap));
                        tx.instant();
                        true
                    }
                    Key::Down => {
                        act(s, |ui, snap| ui.move_context_menu_cursor(1, snap));
                        tx.instant();
                        true
                    }
                    Key::Enter => {
                        if let Some(target) =
                            act(s, |ui, snap| ui.activate_context_menu_cursor(snap))
                        {
                            tx.focus(target, true);
                        }
                        tx.instant();
                        true
                    }
                    Key::Text(ch) if ch == " " => {
                        if let Some(target) =
                            act(s, |ui, snap| ui.activate_context_menu_cursor(snap))
                        {
                            tx.focus(target, true);
                        }
                        tx.instant();
                        true
                    }
                    Key::Escape => {
                        if let Some(target) = act(s, |ui, _| ui.close_context_menu()) {
                            tx.focus(target, true);
                        }
                        tx.instant();
                        true
                    }
                    _ => false,
                }
            });

        let active_cursor = if items.get(menu.cursor).is_some_and(|i| i.enabled) {
            Some(menu.cursor)
        } else {
            items.iter().position(|i| i.enabled)
        };
        for (idx, item) in items.into_iter().enumerate() {
            let hot = active_cursor == Some(idx);
            let action = item.action;
            let mut row_el = row()
                .key(item.key)
                .role("menuitem")
                .label(item.label)
                .w_full()
                .h(CONTEXT_MENU_ITEM_H)
                .px(S2)
                .center_y()
                .radius(t.control_radius)
                .fill(if hot { t.raised } else { t.panel })
                .border(HAIRLINE, if hot { t.accent } else { t.panel })
                .aria_disabled(!item.enabled)
                .child(text(item.label).font(LABEL).color(if item.enabled {
                    t.text
                } else {
                    t.secondary
                }));
            // The accent border already marks the cursor; the menu itself holds focus, so
            // the per-item ring would outline every row at once.
            row_el = t
                .interactive_roving(row_el)
                .focus_ring(0.0, 0.0, t.panel)
                .focus_selected(hot);
            if item.enabled {
                row_el = row_el.on_press(move |s: &mut S, tx: &mut Tx| {
                    if let Some(target) = act(s, |ui, snap| ui.execute_menu_action(snap, action)) {
                        tx.focus(target, true);
                    }
                    tx.instant();
                });
            } else {
                row_el = row_el.on_press(|_: &mut S| {});
            }
            popup = popup.child(row_el);
        }

        return el()
            .key("awk-overlay-layer")
            .size(win_w, win_h)
            .absolute(0.0, 0.0)
            .child(backdrop)
            .child(popup);
    }

    el().key("awk-overlay-layer")
}
