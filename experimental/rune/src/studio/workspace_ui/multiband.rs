//! Draggable multiband crossovers (UIW12): two crossover frequencies on a
//! log axis dividing three bands, each band carrying exactly the host's
//! supplied signed gain-reduction reading in dB. No reading is ever
//! fabricated — bands without supplied data render the honest no-data
//! state. Crossovers drag in log frequency with strict ordering (low
//! never crosses high) and real per-crossover bounds with a Nyquist guard.
//! Keyboard octave/semitone steps and exact Hz entry are exact alternatives.
//!
//! Pointer drags are bracketed: one BeginGesture at press, live SetCrossover
//! intents under that gesture id while dragging, and EndGesture (commit) or
//! CancelGesture (restore) on release. Hosts that write live must keep the
//! whole drag inside one undo gesture. Self-contained behind
//! `MultibandHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::{S1, S2};
use rune::{Cx, El, Key, Phase, Shape, canvas, col, row, text, text_input};

pub const MB_MIN_HZ: f32 = 20.0;
pub const MB_MAX_HZ: f32 = 20000.0;
pub const MB_WIDTH: f32 = 480.0;
pub const MB_HEIGHT: f32 = 120.0;

#[derive(Clone, Debug, PartialEq)]
pub struct MultibandModel {
    pub key: String,
    /// Two crossover frequencies, low < high enforced by the reducer.
    pub crossover_low: f32,
    pub crossover_high: f32,
    /// Exactly three signed gain-reduction readings in dB — `None` is the
    /// honest no-data state, never zero-filled.
    pub gain_reduction: [Option<f32>; 3],
    pub sample_rate: f32,
    pub revision: u64,
    /// Real processor/descriptor bounds for each crossover in Hz. They are
    /// tightened by the model-wide 20 Hz..Nyquist range and by ordering.
    pub low_min_hz: f32,
    pub low_max_hz: f32,
    pub high_min_hz: f32,
    pub high_max_hz: f32,
}

fn finite(v: f32, fallback: f32) -> f32 {
    if v.is_finite() { v } else { fallback }
}

impl MultibandModel {
    /// Effective low-crossover range before ordering: descriptor bounds
    /// intersected with the model-wide 20 Hz..Nyquist floor.
    pub fn low_range(&self) -> (f32, f32) {
        let nyq = nyquist(self).max(MB_MIN_HZ);
        let lo = finite(self.low_min_hz, MB_MIN_HZ).clamp(MB_MIN_HZ, nyq);
        let hi = finite(self.low_max_hz, MB_MAX_HZ).clamp(lo, nyq.max(lo));
        (lo, hi)
    }

    /// Effective high-crossover range before ordering: descriptor bounds
    /// intersected with the model-wide 20 Hz..Nyquist floor.
    pub fn high_range(&self) -> (f32, f32) {
        let nyq = nyquist(self).max(MB_MIN_HZ);
        let lo = finite(self.high_min_hz, MB_MIN_HZ).clamp(MB_MIN_HZ, nyq);
        let hi = finite(self.high_max_hz, MB_MAX_HZ).clamp(lo, nyq.max(lo));
        (lo, hi)
    }

    /// Allowed interval for one crossover with the one-semitone minimum gap
    /// and strict ordering applied. This is what drag, keyboard and exact
    /// entry all clamp or validate against.
    pub fn bounds(&self, which: Crossover) -> (f32, f32) {
        let gap = 2.0_f32.powf(1.0 / 12.0);
        match which {
            Crossover::Low => {
                let (lo, hi) = self.low_range();
                let hi = hi.min(finite(self.crossover_high, hi) / gap);
                if hi < lo { (lo, lo) } else { (lo, hi) }
            }
            Crossover::High => {
                let (lo, hi) = self.high_range();
                let lo = lo.max(finite(self.crossover_low, lo) * gap);
                if lo > hi { (hi, hi) } else { (lo, hi) }
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MultibandDrag {
    pub multiband: String,
    pub crossover: Crossover,
    pub gesture_id: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MultibandEntryTarget {
    pub multiband: String,
    pub crossover: Crossover,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MultibandUi {
    pub gesture_seq: u64,
    /// Crossover captured at drag Down. The hit window must NOT re-evaluate
    /// per move — the line moves with the commit, so re-testing the press
    /// position against it would eject the gesture mid-drag.
    pub active_crossover: Option<Crossover>,
    pub drag: Option<MultibandDrag>,
    pub entry: Option<MultibandEntryTarget>,
    entry_edit: rune::TextEdit,
    pub entry_error: Option<String>,
    pub entry_revision: Option<u64>,
}

impl MultibandUi {
    pub fn entry_edit_mut(&mut self) -> &mut rune::TextEdit {
        &mut self.entry_edit
    }
    pub fn entry_edit(&self) -> &rune::TextEdit {
        &self.entry_edit
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crossover {
    Low,
    High,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MultibandAction {
    /// Pointer drag pressed on a crossover; opens one gesture.
    Begin {
        multiband: String,
        crossover: Crossover,
        revision: u64,
    },
    /// Live pointer drag update in Hz under the open gesture.
    Drag {
        multiband: String,
        crossover: Crossover,
        hz: f32,
        revision: u64,
    },
    /// Drag release: `cancelled` emits CancelGesture instead of EndGesture.
    End {
        multiband: String,
        cancelled: bool,
    },
    /// Absolute one-shot set in Hz — the view converts pixels; ordering and
    /// real processor bounds are enforced. Bracketed as one transaction.
    SetCrossover {
        multiband: String,
        crossover: Crossover,
        hz: f32,
        revision: u64,
    },
    /// Ratio move for keyboard (octave ×2, semitone 2^(1/12)).
    MoveCrossover {
        multiband: String,
        crossover: Crossover,
        ratio: f32,
        revision: u64,
    },
    BeginEntry {
        multiband: String,
        crossover: Crossover,
        seed: String,
    },
    CommitEntry,
    CancelEntry,
    EntryFocusLost,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MultibandIntent {
    BeginGesture {
        multiband: String,
        crossover: Crossover,
        gesture_id: u64,
    },
    SetCrossover {
        multiband: String,
        crossover: Crossover,
        hz: f32,
        gesture_id: u64,
    },
    EndGesture {
        multiband: String,
        gesture_id: u64,
    },
    CancelGesture {
        multiband: String,
        gesture_id: u64,
    },
}

pub trait MultibandHost {
    fn multiband_ui(&self) -> &MultibandUi;
    fn multiband_ui_mut(&mut self) -> &mut MultibandUi;
    fn multiband_model(&self, key: &str) -> Option<MultibandModel>;
    fn emit_multiband(&mut self, intent: MultibandIntent);
}

fn nyquist(model: &MultibandModel) -> f32 {
    (model.sample_rate / 2.0).min(MB_MAX_HZ)
}

/// Strict ordering with a one-semitone minimum gap: crossovers never
/// cross, and never merge into a zero-width band. Each crossover also
/// clamps to its real processor bounds and the model-wide Nyquist limit.
pub fn clamp_crossover(model: &MultibandModel, which: Crossover, hz: f32) -> f32 {
    let (lo, hi) = model.bounds(which);
    if hz.is_finite() { hz.clamp(lo, hi) } else { lo }
}

fn one_shot(
    multiband: String,
    crossover: Crossover,
    hz: f32,
    gesture_id: u64,
) -> Vec<MultibandIntent> {
    vec![
        MultibandIntent::BeginGesture {
            multiband: multiband.clone(),
            crossover,
            gesture_id,
        },
        MultibandIntent::SetCrossover {
            multiband: multiband.clone(),
            crossover,
            hz,
            gesture_id,
        },
        MultibandIntent::EndGesture {
            multiband,
            gesture_id,
        },
    ]
}

pub fn reduce<S: MultibandHost>(s: &mut S, action: MultibandAction) -> Vec<MultibandIntent> {
    match action {
        MultibandAction::Begin {
            multiband,
            crossover,
            revision,
        } => {
            let Some(model) = s.multiband_model(&multiband) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let ui = s.multiband_ui_mut();
            ui.gesture_seq += 1;
            let gesture_id = ui.gesture_seq;
            ui.active_crossover = Some(crossover);
            ui.drag = Some(MultibandDrag {
                multiband: multiband.clone(),
                crossover,
                gesture_id,
            });
            ui.entry = None;
            ui.entry_revision = None;
            ui.entry_error = None;
            vec![MultibandIntent::BeginGesture {
                multiband,
                crossover,
                gesture_id,
            }]
        }
        MultibandAction::Drag {
            multiband,
            crossover,
            hz,
            revision,
        } => {
            let Some(model) = s.multiband_model(&multiband) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let Some(gesture_id) = s
                .multiband_ui()
                .drag
                .as_ref()
                .filter(|d| d.multiband == multiband && d.crossover == crossover)
                .map(|d| d.gesture_id)
            else {
                return vec![];
            };
            let hz = clamp_crossover(&model, crossover, hz);
            vec![MultibandIntent::SetCrossover {
                multiband,
                crossover,
                hz,
                gesture_id,
            }]
        }
        MultibandAction::End {
            multiband,
            cancelled,
        } => {
            let Some(gesture_id) = s
                .multiband_ui()
                .drag
                .as_ref()
                .filter(|d| d.multiband == multiband)
                .map(|d| d.gesture_id)
            else {
                return vec![];
            };
            let ui = s.multiband_ui_mut();
            ui.drag = None;
            ui.active_crossover = None;
            if cancelled {
                vec![MultibandIntent::CancelGesture {
                    multiband,
                    gesture_id,
                }]
            } else {
                vec![MultibandIntent::EndGesture {
                    multiband,
                    gesture_id,
                }]
            }
        }
        MultibandAction::SetCrossover {
            multiband,
            crossover,
            hz,
            revision,
        } => {
            let Some(model) = s.multiband_model(&multiband) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let hz = clamp_crossover(&model, crossover, hz);
            let ui = s.multiband_ui_mut();
            ui.gesture_seq += 1;
            let gesture_id = ui.gesture_seq;
            one_shot(multiband, crossover, hz, gesture_id)
        }
        MultibandAction::MoveCrossover {
            multiband,
            crossover,
            ratio,
            revision,
        } => {
            let Some(model) = s.multiband_model(&multiband) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            let current = match crossover {
                Crossover::Low => model.crossover_low,
                Crossover::High => model.crossover_high,
            };
            let hz = clamp_crossover(&model, crossover, current * ratio);
            let ui = s.multiband_ui_mut();
            ui.gesture_seq += 1;
            let gesture_id = ui.gesture_seq;
            one_shot(multiband, crossover, hz, gesture_id)
        }
        MultibandAction::BeginEntry {
            multiband,
            crossover,
            seed,
        } => {
            let Some(model) = s.multiband_model(&multiband) else {
                return vec![];
            };
            let revision = model.revision;
            let ui = s.multiband_ui_mut();
            ui.entry = Some(MultibandEntryTarget {
                multiband,
                crossover,
            });
            ui.entry_revision = Some(revision);
            ui.entry_error = None;
            ui.entry_edit.replace_text(&seed);
            vec![]
        }
        MultibandAction::CommitEntry => {
            let Some(target) = s.multiband_ui().entry.clone() else {
                return vec![];
            };
            let text = s.multiband_ui().entry_edit.text.clone();
            let captured = s.multiband_ui().entry_revision;
            let Some(model) = s.multiband_model(&target.multiband) else {
                let ui = s.multiband_ui_mut();
                ui.entry = None;
                ui.entry_revision = None;
                ui.entry_error = Some("target changed while editing — entry discarded".to_owned());
                return vec![];
            };
            if captured != Some(model.revision) {
                let ui = s.multiband_ui_mut();
                ui.entry = None;
                ui.entry_revision = None;
                ui.entry_error = Some("target changed while editing — entry discarded".to_owned());
                return vec![];
            }
            let trimmed = text.trim();
            let trimmed = trimmed
                .strip_suffix("Hz")
                .or_else(|| trimmed.strip_suffix("hz"))
                .or_else(|| trimmed.strip_suffix("HZ"))
                .unwrap_or(trimmed)
                .trim();
            let value: Result<f32, _> = trimmed.parse();
            let (lo, hi) = model.bounds(target.crossover);
            match value {
                Ok(v) if v.is_finite() && v >= lo && v <= hi => {
                    let ui = s.multiband_ui_mut();
                    ui.entry = None;
                    ui.entry_revision = None;
                    ui.entry_error = None;
                    ui.gesture_seq += 1;
                    let gesture_id = ui.gesture_seq;
                    let multiband = target.multiband.clone();
                    one_shot(multiband, target.crossover, v, gesture_id)
                }
                _ => {
                    let msg = match value {
                        Ok(v) => format!("{v} Hz out of range {lo:.1}..={hi:.1} Hz"),
                        Err(_) => format!("\"{trimmed}\" is not a frequency in Hz"),
                    };
                    s.multiband_ui_mut().entry_error = Some(msg);
                    vec![]
                }
            }
        }
        MultibandAction::CancelEntry | MultibandAction::EntryFocusLost => {
            let ui = s.multiband_ui_mut();
            ui.entry = None;
            ui.entry_revision = None;
            ui.entry_error = None;
            vec![]
        }
    }
}

pub fn dispatch_multiband<S: MultibandHost>(s: &mut S, action: MultibandAction) {
    for intent in reduce(s, action) {
        s.emit_multiband(intent);
    }
}

/// Log axis shared with the EQ contract.
pub fn freq_to_x(model: &MultibandModel, hz: f32) -> f32 {
    let lo = MB_MIN_HZ.ln();
    let hi = nyquist(model).max(MB_MIN_HZ * 2.0).ln();
    ((hz.max(MB_MIN_HZ).ln() - lo) / (hi - lo)).clamp(0.0, 1.0)
}

pub fn x_to_freq(model: &MultibandModel, x: f32) -> f32 {
    let lo = MB_MIN_HZ.ln();
    let hi = nyquist(model).max(MB_MIN_HZ * 2.0).ln();
    (lo + x.clamp(0.0, 1.0) * (hi - lo)).exp()
}

fn mb_shape(model: &MultibandModel, t: Tokens) -> Shape {
    let mut shape = Shape::new();
    let lx = freq_to_x(model, model.crossover_low) * MB_WIDTH;
    let hx = freq_to_x(model, model.crossover_high) * MB_WIDTH;
    // Three band regions, tinted distinctly but neutrally.
    shape = shape.rect([0.0, 0.0, lx, MB_HEIGHT], t.accent.alpha(0.06));
    shape = shape.rect([lx, 0.0, hx - lx, MB_HEIGHT], t.accent.alpha(0.10));
    shape = shape.rect([hx, 0.0, MB_WIDTH - hx, MB_HEIGHT], t.accent.alpha(0.14));
    // Crossover lines.
    shape = shape.rect([lx - 1.0, 0.0, 2.0, MB_HEIGHT], t.accent);
    shape = shape.rect([hx - 1.0, 0.0, 2.0, MB_HEIGHT], t.accent);
    // GR bars: exactly the supplied signed readings, downward for negative
    // (compression). No reading draws nothing — never zero-filled.
    let regions = [(0.0, lx), (lx, hx), (hx, MB_WIDTH)];
    for (band, reading) in model.gain_reduction.iter().enumerate() {
        if let Some(gr) = reading {
            let (rx0, rx1) = regions[band];
            let cx = (rx0 + rx1) / 2.0;
            let mid = MB_HEIGHT / 2.0;
            // ±24 dB display range.
            let h = (gr / 24.0).clamp(-1.0, 1.0) * mid;
            let (y, hh) = if h >= 0.0 { (mid - h, h) } else { (mid, -h) };
            let color = if *gr < 0.0 { t.accent } else { t.secondary };
            shape = shape.rect([cx - 8.0, y, 16.0, hh.max(1.0)], color);
        }
    }
    shape
}

pub fn view<S: MultibandHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &MultibandModel,
) -> El {
    view_embedded(s, t, model)
}

/// Same view for hosts whose surrounding view function has no `Cx` (for
/// example the Devices rack). The component itself never needs the context.
pub fn view_embedded<S: MultibandHost + 'static>(s: &S, t: Tokens, model: &MultibandModel) -> El {
    let key = format!("wui-mb-{}", model.key);
    if model.sample_rate <= 0.0 || !model.sample_rate.is_finite() {
        return col()
            .key(format!("{key}-invalid"))
            .role("alert")
            .label("Invalid sample rate")
            .child(
                text("Invalid sample rate supplied — crossover editing is unavailable.")
                    .font(CAPTION)
                    .color(t.danger),
            );
    }
    let state = s.multiband_ui();
    let entry = state.entry.clone();
    let entry_error = state.entry_error.clone();
    let mkey = model.key.clone();
    let mkey2 = model.key.clone();
    let (low_lo, low_hi) = model.bounds(Crossover::Low);
    let stale_error = if entry.is_none() {
        entry_error.clone()
    } else {
        None
    };
    let shape = mb_shape(model, t);

    let surface = canvas(shape.view_box(MB_WIDTH, MB_HEIGHT))
        .key(format!("{key}-surface"))
        .w(MB_WIDTH)
        .h(MB_HEIGHT)
        .focusable(true)
        .role("slider")
        .label("multiband crossovers")
        .a11y_value(format!(
            "low {:.1} Hz, high {:.1} Hz",
            model.crossover_low, model.crossover_high
        ))
        .range_value(model.crossover_low as f64, low_lo as f64, low_hi as f64)
        .help(
            "Drag either crossover line. Focused Left/Right move the low crossover; \
             [ and ] move the high crossover; hold Shift for semitone steps. \
             Enter on a frequency readout types an exact value in Hz.",
        )
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| match d.phase {
            Phase::Down => {
                let Some(model) = s.multiband_model(&mkey) else {
                    return;
                };
                let lx = freq_to_x(&model, model.crossover_low) * MB_WIDTH;
                let hx = freq_to_x(&model, model.crossover_high) * MB_WIDTH;
                if (d.start_x - lx).abs().min((d.start_x - hx).abs()) > 12.0 {
                    return; // press too far from either line: inert
                }
                let which = if (d.start_x - lx).abs() <= (d.start_x - hx).abs() {
                    Crossover::Low
                } else {
                    Crossover::High
                };
                // Preserve the press-to-line offset so grabbing a line a few
                // pixels off-centre does not jump it on the first move.
                let line_x = match which {
                    Crossover::Low => lx,
                    Crossover::High => hx,
                };
                d.set_data_xy([d.start_x - line_x, 0.0]);
                let revision = model.revision;
                dispatch_multiband(
                    s,
                    MultibandAction::Begin {
                        multiband: mkey.clone(),
                        crossover: which,
                        revision,
                    },
                );
            }
            Phase::Move => {
                let Some(which) = s.multiband_ui().active_crossover else {
                    return;
                };
                if s.multiband_ui().drag.is_none() {
                    return;
                }
                let [offset, _] = d.data_xy();
                let fx = ((d.x - offset) / MB_WIDTH).clamp(0.0, 1.0);
                let Some(model) = s.multiband_model(&mkey) else {
                    return;
                };
                let hz = x_to_freq(&model, fx);
                // Live revision, not the render-time capture: each drag move
                // is an intentional immediate commit that bumps the revision,
                // and the NEXT move must not be dropped as its own stale echo.
                let revision = model.revision;
                dispatch_multiband(
                    s,
                    MultibandAction::Drag {
                        multiband: mkey.clone(),
                        crossover: which,
                        hz,
                        revision,
                    },
                );
            }
            Phase::Up => {
                dispatch_multiband(
                    s,
                    MultibandAction::End {
                        multiband: mkey.clone(),
                        cancelled: d.cancelled(),
                    },
                );
            }
            _ => {}
        })
        .on_key_preview(move |s: &mut S, ev, _tx| {
            if s.multiband_ui().entry.is_some() {
                return false;
            }
            let semitone = ev.mods.shift;
            let ratio_up = if semitone {
                2.0_f32.powf(1.0 / 12.0)
            } else {
                2.0
            };
            let (which, up) = match ev.key {
                Key::Left => (Crossover::Low, false),
                Key::Right => (Crossover::Low, true),
                Key::Text(ref ch) if ch == "[" => (Crossover::High, false),
                Key::Text(ref ch) if ch == "]" => (Crossover::High, true),
                _ => return false,
            };
            let Some(model) = s.multiband_model(&mkey2) else {
                return false;
            };
            let revision = model.revision;
            dispatch_multiband(
                s,
                MultibandAction::MoveCrossover {
                    multiband: mkey2.clone(),
                    crossover: which,
                    ratio: if up { ratio_up } else { 1.0 / ratio_up },
                    revision,
                },
            );
            true
        });

    let mut freqs = row().key(format!("{key}-freqs")).gap(S2);
    for (which, name, hz) in [
        (Crossover::Low, "low", model.crossover_low),
        (Crossover::High, "high", model.crossover_high),
    ] {
        let (lo, hi) = model.bounds(which);
        let mkey_freq = model.key.clone();
        let entry_key = format!("{key}-entry-{name}");
        let focus_key = entry_key.clone();
        let entering = entry
            .as_ref()
            .is_some_and(|e| e.multiband == model.key && e.crossover == which);
        let mut crossover_col = col()
            .key(format!("{key}-{name}"))
            .role("slider")
            .label(format!("{name} crossover frequency"))
            .a11y_value(format!("{hz:.1} Hz"))
            .range_value(hz as f64, lo as f64, hi as f64)
            .focusable(true)
            .help(format!(
                "{name} crossover. Left/Right or Up/Down step an octave \
                 (Shift = semitone). Enter types an exact frequency in Hz \
                 ({lo:.1}..={hi:.1} Hz)."
            ))
            .on_key_preview(move |s: &mut S, ev, tx| {
                if s.multiband_ui().entry.is_some() {
                    return false;
                }
                let ratio_up = if ev.mods.shift {
                    2.0_f32.powf(1.0 / 12.0)
                } else {
                    2.0
                };
                match ev.key {
                    Key::Left | Key::Down => {
                        let Some(model) = s.multiband_model(&mkey_freq) else {
                            return false;
                        };
                        let revision = model.revision;
                        dispatch_multiband(
                            s,
                            MultibandAction::MoveCrossover {
                                multiband: mkey_freq.clone(),
                                crossover: which,
                                ratio: 1.0 / ratio_up,
                                revision,
                            },
                        );
                        true
                    }
                    Key::Right | Key::Up => {
                        let Some(model) = s.multiband_model(&mkey_freq) else {
                            return false;
                        };
                        let revision = model.revision;
                        dispatch_multiband(
                            s,
                            MultibandAction::MoveCrossover {
                                multiband: mkey_freq.clone(),
                                crossover: which,
                                ratio: ratio_up,
                                revision,
                            },
                        );
                        true
                    }
                    Key::Enter => {
                        let Some(model) = s.multiband_model(&mkey_freq) else {
                            return false;
                        };
                        let current = match which {
                            Crossover::Low => model.crossover_low,
                            Crossover::High => model.crossover_high,
                        };
                        dispatch_multiband(
                            s,
                            MultibandAction::BeginEntry {
                                multiband: mkey_freq.clone(),
                                crossover: which,
                                seed: format!("{current:.1}"),
                            },
                        );
                        tx.focus(focus_key.clone(), true);
                        tx.instant();
                        true
                    }
                    _ => false,
                }
            })
            .child(
                text(format!("{name} {hz:.1} Hz"))
                    .font(CAPTION)
                    .color(t.text),
            );
        if entering {
            let ui = s.multiband_ui();
            let field = text_input(ui.entry_edit(), CAPTION)
                .key(entry_key)
                .label(format!("exact {name} crossover frequency Hz"))
                .single_line()
                .autofocus()
                .h(24.0)
                .on_edit(|s: &mut S| s.multiband_ui_mut().entry_edit_mut())
                .on_submit(move |s: &mut S, _tx| {
                    dispatch_multiband(s, MultibandAction::CommitEntry);
                })
                .on_input_key(move |s: &mut S, event, _tx| match event.key {
                    Key::Escape => {
                        dispatch_multiband(s, MultibandAction::CancelEntry);
                        true
                    }
                    _ => false,
                })
                .on_focus_change(move |s: &mut S, focused, _tx| {
                    if !focused {
                        dispatch_multiband(s, MultibandAction::EntryFocusLost);
                    }
                });
            crossover_col = crossover_col.child(field);
            if let Some(error) = &entry_error {
                crossover_col = crossover_col.child(
                    text(error.clone())
                        .font(CAPTION)
                        .color(t.danger)
                        .key(format!("{key}-error-{name}"))
                        .role("alert"),
                );
            }
        }
        freqs = freqs.child(crossover_col);
    }

    let mut root = col()
        .key(key.clone())
        .role("group")
        .label("Multiband crossover editor")
        .gap(S1)
        .child(surface)
        .child(freqs);
    // A stale target closes the entry field; keep its exact explanation
    // visible outside the field so the disappearance is never silent.
    if let Some(error) = stale_error {
        root = root.child(
            text(error)
                .font(CAPTION)
                .color(t.danger)
                .key(format!("{key}-error-stale"))
                .role("alert"),
        );
    }

    // Reading row: exactly the three supplied signed readings, with the
    // honest no-data state where unsupplied.
    let mut readings = row().key(format!("{key}-readings")).gap(S2);
    for (band, name) in ["low", "mid", "high"].iter().enumerate() {
        let (text_content, color) = match model.gain_reduction[band] {
            Some(gr) => (format!("{name} {gr:+.1} dB"), t.text),
            None => (format!("{name} no data"), t.secondary),
        };
        readings = readings.child(
            text(text_content)
                .font(CAPTION)
                .color(color)
                .key(format!("{key}-gr-{band}")),
        );
    }
    root = root.child(readings);
    root = root.child(
        text(format!(
            "crossovers {:.1} Hz · {:.1} Hz",
            model.crossover_low, model.crossover_high
        ))
        .font(CAPTION)
        .color(t.secondary)
        .key(format!("{key}-readout")),
    );
    root = root.child(
        text("drag lines · ←/→ low, [/] high (Shift semitone) · Enter on a frequency for exact Hz")
            .font(CAPTION)
            .color(t.secondary),
    );
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Host {
        ui: MultibandUi,
        model: MultibandModel,
    }

    impl MultibandHost for Host {
        fn multiband_ui(&self) -> &MultibandUi {
            &self.ui
        }
        fn multiband_ui_mut(&mut self) -> &mut MultibandUi {
            &mut self.ui
        }
        fn multiband_model(&self, key: &str) -> Option<MultibandModel> {
            (self.model.key == key).then(|| self.model.clone())
        }
        fn emit_multiband(&mut self, _intent: MultibandIntent) {}
    }

    fn model(sample_rate: f32) -> MultibandModel {
        MultibandModel {
            key: "mb".into(),
            crossover_low: 160.,
            crossover_high: 3200.,
            gain_reduction: [None; 3],
            sample_rate,
            revision: 1,
            low_min_hz: 40.,
            low_max_hz: 800.,
            high_min_hz: 1000.,
            high_max_hz: 12000.,
        }
    }

    #[test]
    fn processor_bounds_nyquist_and_ordering_limit_crossovers() {
        let m = model(48000.);
        assert_eq!(clamp_crossover(&m, Crossover::Low, 20000.), 800.);
        assert_eq!(clamp_crossover(&m, Crossover::Low, 10.), 40.);
        assert_eq!(clamp_crossover(&m, Crossover::High, 50.), 1000.);
        assert_eq!(clamp_crossover(&m, Crossover::High, 20000.), 12000.);
        // 16 kHz audio has an 8 kHz Nyquist: the high crossover cannot be set
        // above it even though the descriptor allows 12 kHz at full rate.
        let low_rate = model(16000.);
        assert_eq!(clamp_crossover(&low_rate, Crossover::High, 12000.), 8000.);
        assert_eq!(low_rate.bounds(Crossover::High), (1000., 8000.));
        assert!(
            clamp_crossover(&low_rate, Crossover::Low, 50_000.)
                < clamp_crossover(&low_rate, Crossover::High, 0.)
        );
    }

    #[test]
    fn drag_is_one_bracketed_gesture_and_cancel_never_writes_a_value() {
        let mut host = Host {
            ui: MultibandUi::default(),
            model: model(48000.),
        };
        let begin = reduce(
            &mut host,
            MultibandAction::Begin {
                multiband: "mb".into(),
                crossover: Crossover::Low,
                revision: 1,
            },
        );
        assert!(matches!(
            begin.as_slice(),
            [MultibandIntent::BeginGesture { gesture_id: 1, .. }]
        ));
        let drag = reduce(
            &mut host,
            MultibandAction::Drag {
                multiband: "mb".into(),
                crossover: Crossover::Low,
                hz: 400.,
                revision: 1,
            },
        );
        assert!(matches!(
            drag.as_slice(),
            [MultibandIntent::SetCrossover { hz, gesture_id: 1, .. }] if (*hz - 400.).abs() < 0.001
        ));
        let cancel = reduce(
            &mut host,
            MultibandAction::End {
                multiband: "mb".into(),
                cancelled: true,
            },
        );
        assert!(matches!(
            cancel.as_slice(),
            [MultibandIntent::CancelGesture { gesture_id: 1, .. }]
        ));
        assert!(host.ui.drag.is_none() && host.ui.active_crossover.is_none());
        let stale = reduce(
            &mut host,
            MultibandAction::SetCrossover {
                multiband: "mb".into(),
                crossover: Crossover::Low,
                hz: 300.,
                revision: 9,
            },
        );
        assert!(stale.is_empty());
    }

    #[test]
    fn exact_entry_validates_processor_range_and_cancels_on_stale_revision() {
        let mut host = Host {
            ui: MultibandUi::default(),
            model: model(48000.),
        };
        reduce(
            &mut host,
            MultibandAction::BeginEntry {
                multiband: "mb".into(),
                crossover: Crossover::High,
                seed: "3200.0".into(),
            },
        );
        host.ui.entry_edit_mut().replace_text("500");
        let invalid = reduce(&mut host, MultibandAction::CommitEntry);
        assert!(invalid.is_empty());
        assert!(
            host.ui
                .entry_error
                .as_deref()
                .unwrap_or("")
                .contains("out of range")
        );
        host.ui.entry_edit_mut().replace_text("5000 Hz");
        let intents = reduce(&mut host, MultibandAction::CommitEntry);
        assert!(matches!(
            intents.as_slice(),
            [
                MultibandIntent::BeginGesture { .. },
                MultibandIntent::SetCrossover { hz, .. },
                MultibandIntent::EndGesture { .. }
            ] if (*hz - 5000.).abs() < 0.001
        ));
        reduce(
            &mut host,
            MultibandAction::BeginEntry {
                multiband: "mb".into(),
                crossover: Crossover::Low,
                seed: "160.0".into(),
            },
        );
        host.model.revision = 2;
        host.ui.entry_edit_mut().replace_text("500");
        let stale = reduce(&mut host, MultibandAction::CommitEntry);
        assert!(stale.is_empty());
        assert!(host.ui.entry.is_none());
        assert!(
            host.ui
                .entry_error
                .as_deref()
                .unwrap_or("")
                .contains("target changed")
        );
    }
}
