//! Expressive Strings excitation strip (UIW11): exactly the seven saved
//! controls of the instrument contract — decay, brightness, pickPosition,
//! stiffness, bowPressure, stereoWidth, level — with their exact ranges,
//! defaults and steps. No invented parameters: freqHz/trigger are runtime
//! controls and never appear. Articulation labeling follows the verified
//! adapter semantics: at exactly zero pressure bowed notes are silent
//! (pluck only); above zero the instrument is hybrid. Self-contained
//! behind `StringsHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::{S1, S2};
use rune::{Cx, El, Key, Phase, Shape, canvas, col, row, text};

/// The seven contract controls, in display order, with exact ranges,
/// defaults and steps from the instrument descriptor.
pub const STRING_PARAMS: [(&str, &str, f32, f32, f32, f32); 7] = [
    // key, label, min, max, default, step
    ("decay", "Decay", 0.05, 20.0, 2.5, 0.1),
    ("brightness", "Brightness", 0.0, 1.0, 0.72, 0.01),
    ("pickPosition", "Pick position", 0.05, 0.95, 0.22, 0.01),
    ("stiffness", "Stiffness", 0.0, 0.95, 0.12, 0.01),
    ("bowPressure", "Bow pressure", 0.0, 1.0, 0.0, 0.01),
    ("stereoWidth", "Stereo width", 0.0, 1.0, 0.35, 0.01),
    ("level", "Level", 0.0, 2.0, 0.85, 0.01),
];

#[derive(Clone, Debug, PartialEq)]
pub struct StringsModel {
    pub key: String,
    /// Proposed/draft values in STRING_PARAMS order; length must be exactly 7.
    pub values: [f32; 7],
    /// Currently applied/saved values in STRING_PARAMS order.
    pub saved: [f32; 7],
    /// Current preset display name supplied by the host, if any.
    pub preset: Option<String>,
    pub revision: u64,
}

impl StringsModel {
    /// Articulation disclosure per the verified adapter semantics
    /// (adapter `4e2ba598`): bowed notes are silent at exactly zero
    /// pressure while plucks still sound.
    pub fn articulation(&self) -> &'static str {
        if self.values[4] == 0.0 {
            "Pluck only — bowed notes silent at zero pressure"
        } else {
            "Hybrid — plucked and bowed articulations"
        }
    }

    /// Compact saved-vs-proposed summary for pick position and bow pressure.
    pub fn excitation_summary(&self) -> String {
        let pick = if (self.saved[2] - self.values[2]).abs() > 1e-4 {
            format!("Pick {:.3} -> {:.3}", self.saved[2], self.values[2])
        } else {
            format!("Pick {:.3}", self.values[2])
        };
        let bow = if (self.saved[4] - self.values[4]).abs() > 1e-4 {
            format!("Bow {:.3} -> {:.3}", self.saved[4], self.values[4])
        } else {
            format!("Bow {:.3}", self.values[4])
        };
        format!("{pick} · {bow}")
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct StringsUi {
    pub gesture_seq: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StringsAction {
    /// Keyboard step, already sign-multiplied. Exact step/fine step.
    Nudge {
        strings: String,
        param: usize,
        delta: f32,
        revision: u64,
    },
    /// Absolute set — pick-position strip drags convert pixel position
    /// into the exact parameter domain before dispatching.
    Set {
        strings: String,
        param: usize,
        value: f32,
        revision: u64,
    },
    Reset {
        strings: String,
        param: usize,
        revision: u64,
    },
    /// Musician asks for the preset browser; host owns the catalog.
    RequestPresets { strings: String },
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum StringsIntent {
    SetParam {
        strings: String,
        param: usize,
        value: f32,
        gesture_id: u64,
    },
    OpenPresetBrowser {
        strings: String,
        gesture_id: u64,
    },
}

pub trait StringsHost {
    fn strings_ui(&self) -> &StringsUi;
    fn strings_ui_mut(&mut self) -> &mut StringsUi;
    fn strings_model(&self, key: &str) -> Option<&StringsModel>;
    fn emit_strings(&mut self, intent: StringsIntent);
}

fn clamp_param(index: usize, v: f32) -> f32 {
    let (_, _, min, max, _, _) = STRING_PARAMS[index];
    if v.is_finite() {
        v.clamp(min, max)
    } else {
        min
    }
}

fn seq(s: &mut impl StringsHost) -> u64 {
    let ui = s.strings_ui_mut();
    ui.gesture_seq += 1;
    ui.gesture_seq
}

pub fn reduce<S: StringsHost>(s: &mut S, action: StringsAction) -> Vec<StringsIntent> {
    match action {
        StringsAction::Nudge {
            strings,
            param,
            delta,
            revision,
        } => {
            if param >= 7 {
                return vec![];
            }
            let Some(model) = s.strings_model(&strings) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let value = clamp_param(param, model.values[param] + delta);
            let id = seq(s);
            vec![StringsIntent::SetParam {
                strings,
                param,
                value,
                gesture_id: id,
            }]
        }
        StringsAction::Set {
            strings,
            param,
            value,
            revision,
        } => {
            if param >= 7 {
                return vec![];
            }
            let Some(model) = s.strings_model(&strings) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let id = seq(s);
            vec![StringsIntent::SetParam {
                strings,
                param,
                value: clamp_param(param, value),
                gesture_id: id,
            }]
        }
        StringsAction::Reset {
            strings,
            param,
            revision,
        } => {
            if param >= 7 {
                return vec![];
            }
            let Some(model) = s.strings_model(&strings) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let (_, _, _, _, default, _) = STRING_PARAMS[param];
            let id = seq(s);
            vec![StringsIntent::SetParam {
                strings,
                param,
                value: default,
                gesture_id: id,
            }]
        }
        StringsAction::RequestPresets { strings } => {
            let id = seq(s);
            vec![StringsIntent::OpenPresetBrowser {
                strings,
                gesture_id: id,
            }]
        }
    }
}

pub fn dispatch_strings<S: StringsHost>(s: &mut S, action: StringsAction) {
    for intent in reduce(s, action) {
        s.emit_strings(intent);
    }
}

pub const STRIP_WIDTH: f32 = 480.0;
pub const STRIP_HEIGHT: f32 = 64.0;

fn strip_shape(model: &StringsModel, t: Tokens) -> Shape {
    let mut shape = Shape::new();
    // String line across the strip; saved vs proposed pick markers placed by
    // the exact parameter fraction within its own range, bow pressure as an
    // intensity wash — no invented visualization.
    let mid = STRIP_HEIGHT / 2.0;
    shape = shape.rect([0.0, mid - 0.5, STRIP_WIDTH, 1.0], t.secondary);
    let (_, _, pmin, pmax, _, _) = STRING_PARAMS[2];
    if (model.saved[2] - model.values[2]).abs() > 1e-4 {
        let sfrac = (model.saved[2] - pmin) / (pmax - pmin);
        let sx = sfrac.clamp(0.0, 1.0) * STRIP_WIDTH;
        shape = shape.rect(
            [sx - 1.0, 12.0, 2.0, STRIP_HEIGHT - 24.0],
            t.secondary.alpha(0.65),
        );
    }
    let frac = (model.values[2] - pmin) / (pmax - pmin);
    let px = frac.clamp(0.0, 1.0) * STRIP_WIDTH;
    shape = shape.rect([px - 1.5, 8.0, 3.0, STRIP_HEIGHT - 16.0], t.accent);
    // Saved vs proposed bow pressure wash: alpha matches pressure, so zero
    // pressure is visibly absent — matching the silent-bow truth.
    let saved_pressure = model.saved[4].clamp(0.0, 1.0);
    let pressure = model.values[4].clamp(0.0, 1.0);
    if saved_pressure > 0.0 && (saved_pressure - pressure).abs() > 1e-4 {
        shape = shape.rect(
            [0.0, mid - 8.0, STRIP_WIDTH, 4.0],
            t.secondary.alpha(saved_pressure * 0.45),
        );
    }
    if pressure > 0.0 {
        shape = shape.rect(
            [0.0, mid + 4.0, STRIP_WIDTH, 6.0],
            t.accent.alpha(pressure * 0.5),
        );
    }
    shape
}

pub fn view<S: StringsHost + 'static>(
    _s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &StringsModel,
) -> El {
    let key = format!("wui-strings-{}", model.key);
    let revision = model.revision;
    let skey = model.key.clone();

    let mut root = col()
        .key(key.clone())
        .role("group")
        .label(format!(
            "Strings · {} · {}",
            model.preset.as_deref().unwrap_or("no preset"),
            model.articulation()
        ))
        .gap(S1);

    // Preset row: honest display + browser request.
    let skey2 = skey.clone();
    root = root.child(
        row()
            .key(format!("{key}-preset-row"))
            .gap(S2)
            .child(
                text(format!(
                    "preset: {}",
                    model.preset.as_deref().unwrap_or("none loaded")
                ))
                .font(CAPTION)
                .color(t.secondary),
            )
            .child(
                col()
                    .key(format!("{key}-presets"))
                    .role("button")
                    .label("Open preset browser")
                    .focusable(true)
                    .padding(S2)
                    .radius(4.0)
                    .border(1.0, t.stroke)
                    .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                        dispatch_strings(
                            s,
                            StringsAction::RequestPresets {
                                strings: skey2.clone(),
                            },
                        );
                    })
                    .child(text("Presets").font(CAPTION).color(t.text)),
            ),
    );

    // Excitation strip: drags position the pick marker in exact parameter
    // units through the inverse range transform.
    let skey3 = skey.clone();
    let skey3b = skey.clone();
    let strip = canvas(strip_shape(model, t).view_box(STRIP_WIDTH, STRIP_HEIGHT))
        .key(format!("{key}-strip"))
        .w(STRIP_WIDTH)
        .h(STRIP_HEIGHT)
        .focusable(true)
        .label(format!(
            "excitation strip · {} · {}",
            model.excitation_summary(),
            model.articulation()
        ))
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
            if matches!(d.phase, Phase::Down | Phase::Move) {
                let frac = (d.x / STRIP_WIDTH).clamp(0.0, 1.0);
                let (_, _, pmin, pmax, _, _) = STRING_PARAMS[2];
                dispatch_strings(
                    s,
                    StringsAction::Set {
                        strings: skey3.clone(),
                        param: 2,
                        value: pmin + frac * (pmax - pmin),
                        revision,
                    },
                );
            }
        })
        .on_key_preview(move |s: &mut S, ev, _tx| {
            let fine = ev.mods.shift;
            let step = if fine { 0.001 } else { 0.01 };
            let delta = match ev.key {
                Key::Right => step,
                Key::Left => -step,
                _ => return false,
            };
            dispatch_strings(
                s,
                StringsAction::Nudge {
                    strings: skey3b.clone(),
                    param: 2,
                    delta,
                    revision,
                },
            );
            true
        });
    root = root.child(strip);
    // Articulation disclosure keyed — the bow/hybrid truth in text.
    root = root.child(
        text(model.articulation())
            .font(CAPTION)
            .color(t.secondary)
            .key(format!("{key}-articulation")),
    );

    // The seven exact parameter rows.
    let mut rows = col().key(format!("{key}-params")).gap(S1);
    for (index, &(pkey, label, min, max, _default, step)) in STRING_PARAMS.iter().enumerate() {
        let value = model.values[index];
        let skey4 = skey.clone();
        rows = rows.child(
            col()
                .key(format!("{key}-param-{pkey}"))
                .role("slider")
                .label(format!("Strings {label}"))
                .a11y_value(format!("{value:.3}"))
                .range_value(value as f64, min as f64, max as f64)
                .range_step(step as f64)
                .focusable(true)
                .on_key_preview(move |s: &mut S, ev, _tx| {
                    let fine = ev.mods.shift;
                    let delta = match ev.key {
                        Key::Right | Key::Up => {
                            if fine {
                                step / 10.0
                            } else {
                                step
                            }
                        }
                        Key::Left | Key::Down => {
                            if fine {
                                -step / 10.0
                            } else {
                                -step
                            }
                        }
                        Key::Delete | Key::Backspace => {
                            dispatch_strings(
                                s,
                                StringsAction::Reset {
                                    strings: skey4.clone(),
                                    param: index,
                                    revision,
                                },
                            );
                            return true;
                        }
                        _ => return false,
                    };
                    dispatch_strings(
                        s,
                        StringsAction::Nudge {
                            strings: skey4.clone(),
                            param: index,
                            delta,
                            revision,
                        },
                    );
                    true
                })
                .child(
                    row()
                        .center_y()
                        .gap(S2)
                        .child(text(label).font(CAPTION).color(t.text).w(110.0))
                        .child(text(format!("{value:.3}")).font(CAPTION).color(t.secondary)),
                ),
        );
    }
    root = root.child(rows);
    let _ = S1;
    root
}
