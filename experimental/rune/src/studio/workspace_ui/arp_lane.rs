//! Arp pitch/gate lane (UIW30): steps are host-supplied truth - pitch
//! offsets in exact semitones, gate as exact fractions. Pitch offsets are
//! clamped to ±24 ONLY when the host says offsets are supported at all; an
//! engine without offset support renders steps without offsets and refuses
//! every pitch edit rather than implying transposition that will never
//! sound. Hosts may narrow the valid offset range (`min_offset`/`max_offset`)
//! to respect their own transposition limits, and may set
//! `gates_supported: false` when they expose only a global gate: per-step
//! gate edits are then refused and the lane draws full-step pitch bars with
//! a read-only global-gate note. Playback position renders ONLY when the
//! host supplies it - the lane never invents a playhead. Keyboard editing is
//! exact. Self-contained behind `ArpLaneHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Cx, El, Key, LineCap, Phase, Shape, canvas, col, text};

pub const LANE_WIDTH: f32 = 480.0;
pub const LANE_HEIGHT: f32 = 120.0;
pub const MAX_OFFSET: i32 = 24;

#[derive(Clone, Debug, PartialEq)]
pub struct ArpStep {
    /// Pitch offset in semitones - meaningful only when the host engine
    /// supports offsets. `None` is a rest (no note).
    pub offset: Option<i32>,
    /// Gate length as an exact fraction 0..=1 of the step.
    pub gate: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArpLaneModel {
    pub key: String,
    pub steps: Vec<ArpStep>,
    /// Host capability truth: pitch offsets supported at all.
    pub offsets_supported: bool,
    /// Host capability truth: per-step gate fractions supported. When
    /// false, horizontal drags and gate nudges are refused rather than
    /// pretending a per-step gate exists.
    pub gates_supported: bool,
    /// Optional base MIDI key for the exact readout.
    pub base_key: Option<u8>,
    /// Inclusive valid offset range. Hosts narrow ±MAX_OFFSET to respect
    /// their own transposition limits; the lane always clamps inside both
    /// this range and ±MAX_OFFSET.
    pub min_offset: i32,
    pub max_offset: i32,
    /// Playback position, host-supplied - `None` means no playback is
    /// happening or the host does not report it; either way NO playhead
    /// is drawn.
    pub playback_step: Option<usize>,
    pub revision: u64,
}

impl ArpLaneModel {
    /// Effective inclusive range, always inside ±MAX_OFFSET.
    pub fn offset_range(&self) -> (i32, i32) {
        let min = clamp_offset(self.min_offset);
        let max = clamp_offset(self.max_offset);
        if min <= max { (min, max) } else { (0, 0) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArpLaneUi {
    /// Keyboard-focused step.
    pub cursor: Option<usize>,
    pub gesture_seq: u64,
    /// In-flight pointer drag: the ONLY pointer state, host model owns truth.
    pub drag: Option<ArpDrag>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ArpDrag {
    pub step: usize,
    pub start_offset: i32,
    pub start_gate: f32,
    pub press_x: f32,
    pub press_y: f32,
    /// Lane width used to resolve the vertical step grid for this gesture.
    pub width: f32,
    pub revision: u64,
    /// In-flight exact values - rendered live, committed exactly once at
    /// release. Never written to the host mid-gesture: a mid-gesture write
    /// would bump the model revision and invalidate the very gesture that
    /// caused it.
    pub cur_offset: i32,
    pub cur_gate: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArpLaneAction {
    CursorKey {
        lane: String,
        dir: i32,
        revision: u64,
    },
    /// Pitch edit in exact semitone steps.
    NudgePitch {
        lane: String,
        delta: i32,
        revision: u64,
    },
    /// Gate edit in exact fractions (refused unless `gates_supported`).
    NudgeGate {
        lane: String,
        delta: f32,
        revision: u64,
    },
    /// Reset the focused step to the base pitch (offset 0).
    ResetPitch { lane: String, revision: u64 },
    /// Pointer press at lane-local coordinates: hit-tests the step and
    /// begins a graphical edit gesture.
    PointerDown {
        lane: String,
        x: f32,
        y: f32,
        width: f32,
        revision: u64,
    },
    /// Pointer drag to lane-local coordinates: vertical is pitch in
    /// semitones, horizontal is gate fraction when the host supports it -
    /// the graphical edit itself, distinct from the text readout.
    PointerMove {
        lane: String,
        x: f32,
        y: f32,
        revision: u64,
    },
    /// Pointer release or cancellation: the in-flight gesture ends.
    PointerEnd { lane: String },
}

#[derive(Clone, Debug, PartialEq)]
pub enum ArpLaneIntent {
    PitchSet {
        lane: String,
        step: usize,
        offset: i32,
        gesture_id: u64,
    },
    GateSet {
        lane: String,
        step: usize,
        gate: f32,
        gesture_id: u64,
    },
}

pub trait ArpLaneHost {
    fn arp_lane_ui(&self) -> &ArpLaneUi;
    fn arp_lane_ui_mut(&mut self) -> &mut ArpLaneUi;
    fn arp_lane_model(&self, key: &str) -> Option<&ArpLaneModel>;
    fn emit_arp_lane(&mut self, intent: ArpLaneIntent);
}

/// Exact offset clamp: ±24 when supported, otherwise offsets do not
/// exist - callers must refuse before this.
pub fn clamp_offset(offset: i32) -> i32 {
    offset.clamp(-MAX_OFFSET, MAX_OFFSET)
}

pub fn reduce<S: ArpLaneHost>(s: &mut S, action: ArpLaneAction) -> Vec<ArpLaneIntent> {
    match action {
        ArpLaneAction::CursorKey {
            lane,
            dir,
            revision,
        } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision || model.steps.is_empty() {
                return vec![];
            }
            let n = model.steps.len();
            let ui = s.arp_lane_ui_mut();
            let next = match ui.cursor {
                None => 0usize,
                Some(c) => (c as i32 + dir).clamp(0, n as i32 - 1) as usize,
            };
            ui.cursor = Some(next);
            vec![]
        }
        ArpLaneAction::NudgePitch {
            lane,
            delta,
            revision,
        } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            // Capability honesty: no offset support, no pitch edits - ever.
            if !model.offsets_supported {
                return vec![];
            }
            let cursor = s.arp_lane_ui().cursor;
            let Some(c) = cursor else { return vec![] };
            let Some(step) = model.steps.get(c) else {
                return vec![];
            };
            // Rests have no pitch to nudge.
            let Some(current) = step.offset else {
                return vec![];
            };
            let (min, max) = model.offset_range();
            let offset = (current + delta).clamp(min, max);
            if offset == current {
                return vec![]; // boundary is a no-op, not an edit
            }
            let ui = s.arp_lane_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ArpLaneIntent::PitchSet {
                lane,
                step: c,
                offset,
                gesture_id: id,
            }]
        }
        ArpLaneAction::NudgeGate {
            lane,
            delta,
            revision,
        } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision || !model.gates_supported {
                return vec![];
            }
            let cursor = s.arp_lane_ui().cursor;
            let Some(c) = cursor else { return vec![] };
            let Some(step) = model.steps.get(c) else {
                return vec![];
            };
            if step.offset.is_none() {
                return vec![]; // rests have no gate
            }
            let gate = (step.gate + delta).clamp(0.0, 1.0);
            if gate == step.gate {
                return vec![];
            }
            let ui = s.arp_lane_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ArpLaneIntent::GateSet {
                lane,
                step: c,
                gate,
                gesture_id: id,
            }]
        }
        ArpLaneAction::ResetPitch { lane, revision } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision || !model.offsets_supported {
                return vec![];
            }
            let Some(c) = s.arp_lane_ui().cursor else {
                return vec![];
            };
            let Some(step) = model.steps.get(c) else {
                return vec![];
            };
            let Some(current) = step.offset else {
                return vec![];
            };
            if current == 0 {
                return vec![];
            }
            let ui = s.arp_lane_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            vec![ArpLaneIntent::PitchSet {
                lane,
                step: c,
                offset: 0,
                gesture_id: id,
            }]
        }
        ArpLaneAction::PointerDown {
            lane,
            x,
            y,
            width,
            revision,
        } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision || model.steps.is_empty() {
                return vec![];
            }
            let width = width.max(1.0);
            let n = model.steps.len().max(1) as f32;
            let step_w = width / n;
            let step =
                ((x / step_w).floor() as i32).clamp(0, model.steps.len() as i32 - 1) as usize;
            // Pointer press keys the exact step - cursor follows the pointer.
            let drag = match model.steps[step].offset {
                Some(offset) if model.offsets_supported => Some(ArpDrag {
                    step,
                    start_offset: offset,
                    start_gate: model.steps[step].gate,
                    press_x: x,
                    press_y: y,
                    width,
                    revision,
                    cur_offset: offset,
                    cur_gate: model.steps[step].gate,
                }),
                // Rests and unsupported engines: cursor keys but no edit
                // gesture begins - there is nothing truthful to drag.
                _ => None,
            };
            let ui = s.arp_lane_ui_mut();
            ui.cursor = Some(step);
            ui.drag = drag;
            vec![]
        }
        ArpLaneAction::PointerMove {
            lane,
            x,
            y,
            revision,
        } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            if model.revision != revision {
                s.arp_lane_ui_mut().drag = None; // stale gesture dies
                return vec![];
            }
            let Some(drag) = s.arp_lane_ui().drag.clone() else {
                return vec![];
            };
            if drag.revision != revision {
                s.arp_lane_ui_mut().drag = None;
                return vec![];
            }
            let semitone_h = LANE_HEIGHT / 2.0 / MAX_OFFSET as f32;
            let n = model.steps.len().max(1) as f32;
            let step_w = drag.width.max(1.0) / n;
            let gates_supported = model.gates_supported;
            let (min, max) = model.offset_range();
            // Vertical: exact semitone rounding of the drag delta.
            let d_semi = (-(y - drag.press_y) / semitone_h).round() as i32;
            let offset = (drag.start_offset + d_semi).clamp(min, max);
            // Horizontal: exact gate fraction of a step width, only when
            // the host actually supports per-step gates.
            let gate = if gates_supported {
                (drag.start_gate + (x - drag.press_x) / step_w).clamp(0.0, 1.0)
            } else {
                drag.start_gate
            };
            // In-flight only - the host is never written mid-gesture.
            let ui = s.arp_lane_ui_mut();
            if let Some(d) = ui.drag.as_mut() {
                d.cur_offset = offset;
                d.cur_gate = gate;
            }
            vec![]
        }
        ArpLaneAction::PointerEnd { lane } => {
            let Some(model) = s.arp_lane_model(&lane) else {
                return vec![];
            };
            let Some(drag) = s.arp_lane_ui().drag.clone() else {
                return vec![];
            };
            if drag.revision != model.revision {
                s.arp_lane_ui_mut().drag = None;
                return vec![]; // stale gesture commits nothing
            }
            let Some(step) = model.steps.get(drag.step) else {
                s.arp_lane_ui_mut().drag = None;
                return vec![];
            };
            let base_offset = step.offset;
            let base_gate = step.gate;
            let gates_supported = model.gates_supported;
            let offsets_supported = model.offsets_supported;
            let ui = s.arp_lane_ui_mut();
            ui.drag = None;
            let mut out = vec![];
            // Exactly-once commit: one gesture id, changed fields only.
            if offsets_supported && Some(drag.cur_offset) != base_offset {
                ui.gesture_seq += 1;
                let pid = ui.gesture_seq;
                out.push(ArpLaneIntent::PitchSet {
                    lane: lane.clone(),
                    step: drag.step,
                    offset: drag.cur_offset,
                    gesture_id: pid,
                });
            }
            if gates_supported && drag.cur_gate != base_gate {
                ui.gesture_seq += 1;
                let gid = ui.gesture_seq;
                out.push(ArpLaneIntent::GateSet {
                    lane,
                    step: drag.step,
                    gate: drag.cur_gate,
                    gesture_id: gid,
                });
            }
            out
        }
    }
}

pub fn dispatch_arp_lane<S: ArpLaneHost>(s: &mut S, action: ArpLaneAction) {
    for intent in reduce(s, action) {
        s.emit_arp_lane(intent);
    }
}

fn lane_shape(
    model: &ArpLaneModel,
    cursor: Option<usize>,
    drag: Option<&ArpDrag>,
    t: Tokens,
    width: f32,
) -> Shape {
    let width = width.max(1.0);
    let mut shape = Shape::new();
    let n = model.steps.len().max(1) as f32;
    let step_w = width / n;
    let center_y = LANE_HEIGHT / 2.0;
    let semitone_h = LANE_HEIGHT / 2.0 / MAX_OFFSET as f32;
    // Selected step band is drawn first so bars and axes stay readable on it.
    if let Some(c) = cursor
        && c < model.steps.len()
    {
        let x = c as f32 * step_w;
        shape = shape.rect(
            [x + 1.0, 0.0, (step_w - 2.0).max(1.0), LANE_HEIGHT],
            t.accent.alpha(0.12),
        );
    }
    // Zero-semitone axis and step boundaries.
    shape = shape.line(
        [0.0, center_y],
        [width, center_y],
        1.0,
        LineCap::Round,
        t.secondary.alpha(0.35),
    );
    for i in 0..=model.steps.len() {
        let x = i as f32 * step_w;
        shape = shape.line(
            [x, 0.0],
            [x, LANE_HEIGHT],
            1.0,
            LineCap::Round,
            t.stroke.alpha(0.35),
        );
    }
    for (i, step) in model.steps.iter().enumerate() {
        let x0 = i as f32 * step_w;
        if let Some(offset) = step.offset {
            // In-flight drag values render live on the dragged step.
            let (offset, gate) = match drag {
                Some(d) if d.step == i => (d.cur_offset, d.cur_gate),
                _ => (offset, step.gate),
            };
            let yc = center_y - offset as f32 * semitone_h;
            let y = (yc - 3.0).clamp(0.0, LANE_HEIGHT - 6.0);
            let gate_w = if model.gates_supported {
                (step_w * gate.clamp(0.0, 1.0)).max(1.0)
            } else {
                // Per-step gate unsupported: a full step bar is the pitch
                // token; it must not imply a gate length it cannot honour.
                (step_w - 2.0).max(1.0)
            };
            let color = if cursor == Some(i) { t.accent } else { t.text };
            shape = shape.rect([x0 + 1.0, y, gate_w, 6.0], color);
        }
        // Rest steps render no bar - a rest is the absence of a note.
    }
    // Playback position: ONLY when host-supplied.
    if let Some(p) = model.playback_step {
        if (p as f32) < n {
            let x = p as f32 * step_w;
            shape = shape.line(
                [x, 0.0],
                [x, LANE_HEIGHT],
                1.0,
                LineCap::Round,
                t.accent.alpha(0.6),
            );
        }
    }
    shape
}

fn readout(
    model: &ArpLaneModel,
    cursor: Option<usize>,
    drag: Option<&ArpDrag>,
    width: f32,
) -> Option<String> {
    let c = cursor?;
    let step = model.steps.get(c)?;
    let (offset, gate) = match (drag, step.offset) {
        (Some(d), _) if d.step == c => (Some(d.cur_offset), d.cur_gate),
        (_, Some(o)) => (Some(o), step.gate),
        _ => (None, step.gate),
    };
    Some(match offset {
        Some(o) if model.gates_supported => {
            format!("step {} · offset {:+} st · gate {:.2}", c + 1, o, gate)
        }
        Some(o) => {
            let midi = model
                .base_key
                .map(|key| format!(" · MIDI {}", i32::from(key) + o))
                .unwrap_or_default();
            if width < 300.0 {
                // Narrow Pattern panes: keep step, sign, semitones and MIDI
                // key readable without clipping; Gate % is shown globally in
                // the surrounding Pattern controls.
                format!("step {} · {:+} st{}", c + 1, o, midi)
            } else {
                format!(
                    "step {} · offset {:+} st{} · gate {:.0}% global",
                    c + 1,
                    o,
                    midi,
                    gate * 100.0
                )
            }
        }
        None => format!("step {} · rest", c + 1),
    })
}

pub fn view<S: ArpLaneHost + 'static>(
    s: &S,
    cx: &mut Cx<S>,
    t: Tokens,
    model: &ArpLaneModel,
) -> El {
    view_sized(s, cx, t, model, LANE_WIDTH)
}

/// Same lane at an explicit width; the default [`view`] keeps `LANE_WIDTH`.
pub fn view_sized<S: ArpLaneHost + 'static>(
    _s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &ArpLaneModel,
    width: f32,
) -> El {
    let width = width.max(1.0);
    let key = format!("wui-arp-{}", model.key);
    let lkey = model.key.clone();
    let lkeyd = model.key.clone();
    let cursor = _s.arp_lane_ui().cursor;
    let drag = _s.arp_lane_ui().drag.as_ref();
    let gates_supported = model.gates_supported;
    let offsets_supported = model.offsets_supported;

    let mut panel = col()
        .key(key.clone())
        .role("group")
        .label("Arp lane")
        .gap(S1);

    if model.steps.is_empty() {
        return panel.child(
            text("No arp steps supplied.")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-empty")),
        );
    }

    panel = panel.child(
        canvas(lane_shape(model, cursor, drag, t, width).view_box(width, LANE_HEIGHT))
            .key(format!("{key}-canvas"))
            .w(width)
            .h(LANE_HEIGHT)
            .focusable(true)
            .label("arp lane steps")
            .help("Drag a step vertically for semitones; Left/Right picks, Up/Down edits, Shift is an octave, Home resets.")
            .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
                let live = match s.arp_lane_model(&lkeyd) {
                    Some(m) => m.revision,
                    None => return,
                };
                match d.phase {
                    Phase::Down => dispatch_arp_lane(
                        s,
                        ArpLaneAction::PointerDown { lane: lkeyd.clone(), x: d.x, y: d.y, width, revision: live },
                    ),
                    Phase::Move => dispatch_arp_lane(
                        s,
                        ArpLaneAction::PointerMove { lane: lkeyd.clone(), x: d.x, y: d.y, revision: live },
                    ),
                    // Rune delivers a cancelled Up on Escape, focus loss, modal
                    // takeover, cancel_pointer or scroll takeover. A cancelled
                    // drag discards the in-flight value without committing.
                    Phase::Up if d.cancelled() => {
                        s.arp_lane_ui_mut().drag = None;
                    }
                    Phase::Up => dispatch_arp_lane(
                        s,
                        ArpLaneAction::PointerEnd { lane: lkeyd.clone() },
                    ),
                }
            })
            .on_key_preview(move |s: &mut S, ev, _tx| {
                let live = match s.arp_lane_model(&lkey) {
                    Some(m) => m.revision,
                    None => return false,
                };
                let fine = ev.mods.shift;
                let ctl = ev.mods.ctrl;
                let other = ev.mods.alt || ev.mods.cmd || ev.mods.logo;
                match ev.key {
                    Key::Left if !ctl && !other => {
                        dispatch_arp_lane(s, ArpLaneAction::CursorKey { lane: lkey.clone(), dir: -1, revision: live });
                        true
                    }
                    Key::Right if !ctl && !other => {
                        dispatch_arp_lane(s, ArpLaneAction::CursorKey { lane: lkey.clone(), dir: 1, revision: live });
                        true
                    }
                    Key::Up if ctl && !other => {
                        // Accessible gate alternative: Ctrl+Up/Down exact 1/20
                        // steps, only when the host supports per-step gates.
                        if gates_supported {
                            dispatch_arp_lane(s, ArpLaneAction::NudgeGate { lane: lkey.clone(), delta: 0.05, revision: live });
                            true
                        } else {
                            false
                        }
                    }
                    Key::Down if ctl && !other => {
                        if gates_supported {
                            dispatch_arp_lane(s, ArpLaneAction::NudgeGate { lane: lkey.clone(), delta: -0.05, revision: live });
                            true
                        } else {
                            false
                        }
                    }
                    Key::Up if !ctl && !other => {
                        if offsets_supported {
                            let delta = if fine { 12 } else { 1 };
                            dispatch_arp_lane(s, ArpLaneAction::NudgePitch { lane: lkey.clone(), delta, revision: live });
                            true
                        } else {
                            false
                        }
                    }
                    Key::Down if !ctl && !other => {
                        if offsets_supported {
                            let delta = if fine { -12 } else { -1 };
                            dispatch_arp_lane(s, ArpLaneAction::NudgePitch { lane: lkey.clone(), delta, revision: live });
                            true
                        } else {
                            false
                        }
                    }
                    Key::Home | Key::Delete | Key::Backspace if !ctl && !other => {
                        if offsets_supported {
                            dispatch_arp_lane(s, ArpLaneAction::ResetPitch { lane: lkey.clone(), revision: live });
                            true
                        } else {
                            false
                        }
                    }
                    _ => false,
                }
            }),
    );

    // Exact readout of the cursor step (live values while dragging).
    if let Some(text_value) = readout(model, cursor, drag, width) {
        panel = panel.child(
            text(text_value)
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-readout")),
        );
    }
    if !model.offsets_supported {
        panel = panel.child(
            text("pitch offsets not supported by this engine")
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-nooffset")),
        );
    }
    panel
}
