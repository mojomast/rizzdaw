//! Precision slider/rotary controls (UIW08): extends the UIW02 value
//! control with rotary rendering, bipolar center-detente geometry,
//! begin/value/end/cancel gesture sequences with revision pinning, stale
//! echo suppression and exactly-once commit. Unit entry, fine stepping,
//! reset and keyboard contracts carry over unchanged. Self-contained
//! behind its own `PrecisionHost` — the chrome `Host` is untouched.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::{S1, S2};
use rune::{Color, Cx, El, Key, Phase, Shape, canvas, col, row, text, text_input};

/// Host-owned control truth. `revision` must increase on every host write;
/// gestures pin it so stale echoes die before they commit.
#[derive(Clone, Debug, PartialEq)]
pub struct PrecisionControl {
    pub key: String,
    pub label: String,
    pub unit: Option<String>,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub step: f32,
    pub value: f32,
    /// Bipolar controls center on zero with a visible detent; the range
    /// must be symmetric for the detent to be honest — asymmetric supply
    /// renders without one rather than lying about center.
    pub bipolar: bool,
    pub rotary: bool,
    pub revision: u64,
}

/// Module interaction state — everything the reducer owns.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrecisionUi {
    pub drag: Option<PrecisionDrag>,
    pub gesture_seq: u64,
    pub entry: Option<String>,
    pub entry_edit: rune::TextEdit,
    pub entry_error: Option<String>,
    /// Revision of the target captured at BeginEntry (UIW16). A commit
    /// whose target has changed underneath the edit is invalid — it emits
    /// nothing rather than writing a value authored against older truth.
    pub entry_revision: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PrecisionDrag {
    pub control: String,
    pub revision: u64,
    pub gesture_id: u64,
    pub start_value: f32,
    motion: crate::precision::Drag,
    pub current: f32,
    /// True once End has committed: a second Up for the same gesture is
    /// inert — exactly-once commit is structural, not a counter check.
    pub committed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PrecisionAction {
    Begin {
        control: String,
        revision: u64,
    },
    /// Live preview: updates reducer state only, never emits.
    Update {
        control: String,
        value: f32,
    },
    /// Emits the commit exactly once for the gesture.
    End {
        control: String,
    },
    /// Escape/focus-loss cancellation: no commit, host truth untouched.
    Cancel {
        control: String,
    },
    Nudge {
        control: String,
        delta: f32,
        revision: u64,
    },
    BeginEntry {
        control: String,
        seed: String,
    },
    CommitEntry,
    CancelEntry,
    /// The entry text input lost focus (UIW16) — cancels, never commits.
    EntryFocusLost,
    Reset {
        control: String,
        revision: u64,
    },
}

/// Typed intents: the full begin/value/end sequence is visible to hosts
/// that need it — Begin/End bracket the gesture with the same stable id,
/// Value carries the single commit. Cancel emits nothing at all.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum PrecisionIntent {
    BeginGesture {
        control: String,
        gesture_id: u64,
    },
    SetValue {
        control: String,
        value: f32,
        gesture_id: u64,
    },
    EndGesture {
        control: String,
        gesture_id: u64,
    },
}

pub trait PrecisionHost {
    fn precision_ui(&self) -> &PrecisionUi;
    fn precision_ui_mut(&mut self) -> &mut PrecisionUi;
    fn precision_model(&self, key: &str) -> Option<&PrecisionControl>;
    fn emit_precision(&mut self, intent: PrecisionIntent);
}

fn clamp_range(c: &PrecisionControl, v: f32) -> f32 {
    if v.is_finite() { v.clamp(c.min, c.max) } else { c.default }
}

/// Exact-entry parse shared with the UIW02 contract: trims, strips the
/// unit suffix once, refuses empty/non-finite/out-of-range.
pub fn parse_entry(control: &PrecisionControl, text: &str) -> Result<f32, String> {
    let mut t = text.trim().to_owned();
    if let Some(unit) = &control.unit {
        if let Some(stripped) = t.strip_suffix(unit.as_str()) {
            t = stripped.trim_end().to_owned();
        }
    }
    if t.is_empty() {
        return Err("empty entry".to_owned());
    }
    let value: f32 = t
        .parse()
        .map_err(|_| format!("\"{t}\" is not a number"))?;
    if !value.is_finite() {
        return Err("value must be finite".to_owned());
    }
    if value < control.min || value > control.max {
        return Err(format!(
            "{} out of range {}..={}",
            value, control.min, control.max
        ));
    }
    Ok(value)
}

pub fn reduce<S: PrecisionHost>(s: &mut S, action: PrecisionAction) -> Vec<PrecisionIntent> {
    match action {
        PrecisionAction::Begin { control, revision } => {
            if s.precision_model(&control).map(|m| m.revision) != Some(revision) {
                return vec![]; // stale echo never begins
            }
            let Some(model) = s.precision_model(&control) else {
                return vec![];
            };
            let start = model.value;
            let motion = crate::precision::Drag::new(
                fraction(model, start).into(),
                crate::precision::ROTARY,
            );
            let ui = s.precision_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            ui.drag = Some(PrecisionDrag {
                control: control.clone(),
                revision,
                gesture_id: id,
                start_value: start,
                motion,
                current: start,
                committed: false,
            });
            vec![PrecisionIntent::BeginGesture {
                control,
                gesture_id: id,
            }]
        }
        PrecisionAction::Update { control, value } => {
            let revision_now = s.precision_model(&control).map(|m| m.revision);
            let ui = s.precision_ui_mut();
            let Some(drag) = ui.drag.as_mut() else {
                return vec![];
            };
            if drag.control != control {
                return vec![];
            }
            if revision_now != Some(drag.revision) {
                // Host re-supplied newer truth mid-gesture: the drag dies
                // rather than writing against unseen state.
                ui.drag = None;
                return vec![];
            }
            drag.current = value;
            vec![]
        }
        PrecisionAction::End { control } => {
            // Exactly-once: only an uncommitted drag for this control can
            // commit, and taking it out makes any repeat structurally inert.
            let drag = s.precision_ui_mut().drag.take();
            let Some(drag) = drag else {
                return vec![];
            };
            if drag.control != control || drag.committed {
                return vec![];
            }
            if s.precision_model(&control).map(|m| m.revision) != Some(drag.revision) {
                return vec![]; // invalidated mid-gesture
            }
            let Some(model) = s.precision_model(&control) else {
                return vec![];
            };
            let value = clamp_range(model, drag.current);
            let id = drag.gesture_id;
            vec![
                PrecisionIntent::SetValue {
                    control: control.clone(),
                    value,
                    gesture_id: id,
                },
                PrecisionIntent::EndGesture {
                    control,
                    gesture_id: id,
                },
            ]
        }
        PrecisionAction::Cancel { control } => {
            if s.precision_ui().drag.as_ref().is_some_and(|d| d.control == control) {
                s.precision_ui_mut().drag = None;
            }
            vec![] // cancellation emits nothing — exact rollback by construction
        }
        PrecisionAction::Nudge {
            control,
            delta,
            revision,
        } => {
            let Some(model) = s.precision_model(&control) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let value = clamp_range(model, model.value + delta);
            let ui = s.precision_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![
                PrecisionIntent::BeginGesture {
                    control: control.clone(),
                    gesture_id: id,
                },
                PrecisionIntent::SetValue {
                    control: control.clone(),
                    value,
                    gesture_id: id,
                },
                PrecisionIntent::EndGesture {
                    control,
                    gesture_id: id,
                },
            ]
        }
        PrecisionAction::BeginEntry { control, seed } => {
            let revision = s.precision_model(&control).map(|m| m.revision);
            let ui = s.precision_ui_mut();
            ui.entry = Some(control);
            ui.entry_revision = revision;
            ui.entry_error = None;
            ui.entry_edit.replace_text(&seed);
            vec![]
        }
        PrecisionAction::CommitEntry => {
            let control = match s.precision_ui().entry.clone() {
                Some(c) => c,
                None => return vec![],
            };
            let text = s.precision_ui().entry_edit.text.clone();
            let captured = s.precision_ui().entry_revision;
            let Some(model) = s.precision_model(&control) else {
                return vec![];
            };
            // UIW16 invalidation: the target changed underneath the edit.
            // The entry closes honestly and NOTHING is written — a late
            // submit can never land a value authored against older truth.
            if captured != Some(model.revision) {
                let ui = s.precision_ui_mut();
                ui.entry = None;
                ui.entry_revision = None;
                ui.entry_error = Some("target changed while editing — entry discarded".to_owned());
                return vec![];
            }
            match parse_entry(model, &text) {
                Ok(value) => {
                    let ui = s.precision_ui_mut();
                    ui.entry = None;
                    ui.entry_revision = None;
                    ui.entry_error = None;
                    ui.gesture_seq += 1;
                    let id = ui.gesture_seq;
                    vec![
                        PrecisionIntent::BeginGesture {
                            control: control.clone(),
                            gesture_id: id,
                        },
                        PrecisionIntent::SetValue {
                            control: control.clone(),
                            value,
                            gesture_id: id,
                        },
                        PrecisionIntent::EndGesture {
                            control,
                            gesture_id: id,
                        },
                    ]
                }
                Err(error) => {
                    s.precision_ui_mut().entry_error = Some(error);
                    vec![] // refusal is nonmutating; entry stays open
                }
            }
        }
        PrecisionAction::CancelEntry => {
            let ui = s.precision_ui_mut();
            ui.entry = None;
            ui.entry_revision = None;
            ui.entry_error = None;
            vec![]
        }
        PrecisionAction::EntryFocusLost => {
            // Focus loss is a cancel, never a commit (UIW16): an edit the
            // operator walked away from must not half-apply.
            reduce(s, PrecisionAction::CancelEntry)
        }
        PrecisionAction::Reset { control, revision } => {
            let Some(model) = s.precision_model(&control) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let default = model.default;
            let ui = s.precision_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![
                PrecisionIntent::BeginGesture {
                    control: control.clone(),
                    gesture_id: id,
                },
                PrecisionIntent::SetValue {
                    control: control.clone(),
                    value: default,
                    gesture_id: id,
                },
                PrecisionIntent::EndGesture {
                    control,
                    gesture_id: id,
                },
            ]
        }
    }
}

pub fn dispatch_precision<S: PrecisionHost>(s: &mut S, action: PrecisionAction) {
    for intent in reduce(s, action) {
        s.emit_precision(intent);
    }
}

/// Bipolar detent honesty: only symmetric ranges centered on zero get one.
pub fn has_center_detent(control: &PrecisionControl) -> bool {
    control.bipolar && (control.min + control.max).abs() < f32::EPSILON && control.min < 0.0
}

fn fraction(c: &PrecisionControl, v: f32) -> f32 {
    ((v - c.min) / (c.max - c.min)).clamp(0.0, 1.0)
}

fn rotary_shape(control: &PrecisionControl, value: f32, t: Tokens, size: f32) -> Shape {
    // 270-degree arc from -225° to +45° (12-o'clock zero at top for bipolar).
    let mut shape = Shape::new();
    let center = size / 2.0;
    let radius = center - 3.0;
    let frac = fraction(control, value);
    // Sweep: -135°..+135° measured clockwise from 12 o'clock.
    let angle_of = |f: f32| -> f32 { (-135.0 + 270.0 * f).to_radians() };
    let point = |angle: f32, r: f32| -> [f32; 2] {
        [
            center + r * angle.sin(),
            center - r * angle.cos(),
        ]
    };
    // Track arc: 24 segments.
    let segs = 24;
    let mut pts = Vec::with_capacity(segs + 1);
    for i in 0..=segs {
        pts.push(point(angle_of(i as f32 / segs as f32), radius));
    }
    shape = shape.stroke(pts, 2.0, t.secondary);
    // Value arc from the bipolar center or the minimum end.
    let origin_f = if has_center_detent(control) {
        fraction(control, 0.0)
    } else {
        0.0
    };
    let (a, b) = if frac >= origin_f { (origin_f, frac) } else { (frac, origin_f) };
    if (b - a) > 1e-6 {
        let vsegs = 16;
        let mut vpts = Vec::with_capacity(vsegs + 1);
        for i in 0..=vsegs {
            let f = a + (b - a) * i as f32 / vsegs as f32;
            vpts.push(point(angle_of(f), radius));
        }
        shape = shape.stroke(vpts, 2.5, t.accent);
    }
    // Center detent tick for honest bipolar controls.
    if has_center_detent(control) {
        let zero_a = angle_of(fraction(control, 0.0));
        shape = shape.line(point(zero_a, radius - 4.0), point(zero_a, radius + 2.0), 1.5, rune::LineCap::Round, t.text);
    }
    // Pointer dot at value angle.
    let dot = point(angle_of(frac), radius - 7.0);
    shape = shape.rect([dot[0] - 2.0, dot[1] - 2.0, 4.0, 4.0], t.accent);
    shape
}

fn slider_track(control: &PrecisionControl, frac: f32, t: Tokens) -> El {
    let mut shape = Shape::new().rect([0.0, 5.0, 240.0, 4.0], t.stroke);
    if has_center_detent(control) {
        shape = shape.rect([119.5, 2.0, 1.0, 10.0], t.text);
    }
    shape = shape.rect([(frac * 240.0 - 3.0).max(0.0), 1.0, 6.0, 12.0], t.accent);
    canvas(shape.view_box(240.0, 14.0)).w(240.0).h(14.0)
}

pub fn readout(control: &PrecisionControl, value: f32) -> String {
    match &control.unit {
        Some(unit) => format!("{value:.2} {unit}"),
        None => format!("{value:.2}"),
    }
}

/// One precision control row. Drag positions absolutely within travel;
/// vertical drags on rotary adjust relatively. Arrows step (Shift=fine),
/// Enter/typing opens exact entry, Delete resets, Escape cancels either.
pub fn view<S: PrecisionHost + 'static>(s: &S, _cx: &mut Cx<S>, t: Tokens, control: &PrecisionControl) -> El {
    let state = s.precision_ui();
    let key = format!("wui-prec-{}", control.key);
    let entering = state.entry.as_deref() == Some(control.key.as_str());
    let drag = state
        .drag
        .as_ref()
        .filter(|d| d.control == control.key);
    let shown = drag.map(|d| d.current).unwrap_or(control.value);

    if entering {
        let mut entry_col = col()
            .key(key)
            .gap(S1)
            .padding(S2)
            .radius(6.0)
            .border(1.0, t.accent)
            .fill(t.raised);
        let field = text_input(&state.entry_edit, CAPTION)
            .key(format!("wui-prec-entry-{}", control.key))
            .label(format!("{} exact value", control.label))
            .single_line()
            .autofocus()
            .h(28.0)
            .grow(1.0)
            .on_edit(|s: &mut S| &mut s.precision_ui_mut().entry_edit)
            .on_submit(move |s: &mut S, _tx| {
                dispatch_precision(s, PrecisionAction::CommitEntry);
            })
            .on_input_key(move |s: &mut S, event, _tx| match event.key {
                Key::Escape => {
                    dispatch_precision(s, PrecisionAction::CancelEntry);
                    true
                }
                _ => false,
            })
            .on_focus_change(move |s: &mut S, focused, _tx| {
                if !focused {
                    dispatch_precision(s, PrecisionAction::EntryFocusLost);
                }
            });
        entry_col = entry_col.child(field);
        if let Some(error) = &state.entry_error {
            entry_col = entry_col.child(
                text(error.clone())
                    .font(CAPTION)
                    .color(t.danger)
                    .key(format!("wui-prec-error-{}", control.key))
                    .role("alert"),
            );
        }
        return entry_col;
    }

    let control_key = control.key.clone();
    let control_key2 = control.key.clone();
    let control_key3 = control.key.clone();
    let revision = control.revision;
    let rotary = control.rotary;

    let face_content: El = if rotary {
        let shape = rotary_shape(control, shown, t, 56.0);
        canvas(shape.view_box(56.0, 56.0)).w(56.0).h(56.0)
    } else {
        slider_track(control, fraction(control, shown), t)
    };

    col()
        .key(key)
        .role("slider")
        .label(control.label.clone())
        .a11y_value(readout(control, shown))
        .range_value(shown as f64, control.min as f64, control.max as f64)
        .range_step(control.step as f64)
        .help(format!(
            "{} Arrows step {}, Shift+arrows fine step, drag positions. Enter types an exact value; Delete resets to {}.",
            control.label,
            readout(control, control.step),
            readout(control, control.default),
        ))
        .gap(S1)
        .padding(S2)
        .radius(6.0)
        .border(1.0, t.stroke)
        .fill(t.panel)
        .focusable(true)
        .child(
            row()
                .center_y()
                .gap(S2)
                .child(text(control.label.clone()).font(CAPTION).color(t.text).w(110.0))
                .child(face_content)
                .child(
                    text(readout(control, shown))
                        .font(CAPTION)
                        .color(t.secondary)
                        .w(76.0),
                ),
        )
        .on_drag(move |s: &mut S, d: &mut rune::Drag, tx| {
            match d.phase {
                Phase::Down => {
                    dispatch_precision(
                        s,
                        PrecisionAction::Begin {
                            control: control_key.clone(),
                            revision,
                        },
                    );
                    if rotary {
                        return;
                    }
                }
                Phase::Up if d.cancelled() => {
                    dispatch_precision(s, PrecisionAction::Cancel { control: control_key.clone() });
                    return;
                }
                _ => {}
            }
            let Some(model) = s.precision_model(&control_key) else { return };
            let (min, span) = (model.min, model.max - model.min);
            let value = if rotary {
                let Some(drag) = s.precision_ui_mut().drag.as_mut().filter(|g| g.control == control_key) else { return };
                let before = drag.motion.position();
                let Some(pos) = drag.motion.pointer(d.dx, d.dy, tx.mods()) else {
                    dispatch_precision(s, PrecisionAction::Cancel { control: control_key.clone() });
                    return;
                };
                if pos == before {
                    drag.current
                } else {
                    min + pos as f32 * span
                }
            } else {
                // Direct positioning on the 240 pt horizontal rail.
                min + ((d.x - 134.) / 240.).clamp(0., 1.) * span
            };
            dispatch_precision(s, PrecisionAction::Update { control: control_key.clone(), value });
            if d.phase == Phase::Up {
                dispatch_precision(s, PrecisionAction::End { control: control_key.clone() });
            }
        })
        .on_key_preview(move |s: &mut S, ev, tx| {
            if ev.mods.cmd || ev.mods.ctrl || ev.mods.alt || ev.mods.logo {
                return false;
            }
            let fine = ev.mods.shift;
            match ev.key {
                Key::Right | Key::Up => {
                    let step = s
                        .precision_model(&control_key2)
                        .map(|m| if fine { m.step / 10.0 } else { m.step })
                        .unwrap_or(0.0);
                    dispatch_precision(
                        s,
                        PrecisionAction::Nudge {
                            control: control_key2.clone(),
                            delta: step,
                            revision,
                        },
                    );
                    true
                }
                Key::Left | Key::Down => {
                    let step = s
                        .precision_model(&control_key2)
                        .map(|m| if fine { m.step / 10.0 } else { m.step })
                        .unwrap_or(0.0);
                    dispatch_precision(
                        s,
                        PrecisionAction::Nudge {
                            control: control_key2.clone(),
                            delta: -step,
                            revision,
                        },
                    );
                    true
                }
                Key::Enter => {
                    dispatch_precision(
                        s,
                        PrecisionAction::BeginEntry {
                            control: control_key2.clone(),
                            seed: String::new(),
                        },
                    );
                    tx.focus(format!("wui-prec-entry-{}", control_key2), true);
                    tx.instant();
                    true
                }
                Key::Text(ref typed)
                    if typed.chars().count() == 1 && !typed.contains(char::is_control) =>
                {
                    dispatch_precision(
                        s,
                        PrecisionAction::BeginEntry {
                            control: control_key2.clone(),
                            seed: typed.clone(),
                        },
                    );
                    tx.focus(format!("wui-prec-entry-{}", control_key2), true);
                    tx.instant();
                    true
                }
                Key::Escape => {
                    dispatch_precision(s, PrecisionAction::Cancel { control: control_key2.clone() });
                    true
                }
                Key::Delete | Key::Backspace => {
                    dispatch_precision(
                        s,
                        PrecisionAction::Reset {
                            control: control_key2.clone(),
                            revision,
                        },
                    );
                    true
                }
                _ => false,
            }
        })
        .on_press(move |_s: &mut S, _tx: &mut rune::Tx| {
            let _ = &control_key3;
        })
}

/// All precision controls the host supplies, in order.
pub fn view_all<S: PrecisionHost + 'static>(
    s: &S,
    cx: &mut Cx<S>,
    t: Tokens,
    controls: &[PrecisionControl],
) -> El {
    let mut root = col().key("wui-precision").gap(S2).padding(S2);
    for control in controls {
        root = root.child(view::<S>(s, cx, t, control));
    }
    let _ = Color::WHITE;
    root
}
