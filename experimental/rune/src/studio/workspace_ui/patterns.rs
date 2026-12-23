//! Euclidean rhythm ring (UIW10): hits are supplied by the host, computed
//! through the real `manifold_pack_compose::euclidean_seq::compute_euclidean`
//! — the module never reimplements the algorithm. Steps/pulses/rotation
//! controls enforce exactly the validation ranges the upstream generator
//! enforces (1..=32 steps, pulses <= steps, rotation < steps, bars 1..=16,
//! swing 50..=75, gate 5..=95). Steps toggle by click; the ring never
//! fabricates a hit the host did not supply. MIDI preview and commit are
//! typed intents — the commit path (upstream `Take::commit` with revision
//! + document identity check) belongs to the host; the module is self-contained behind `PatternHost`.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::{S1, S2};
use rune::{Cx, El, Key, Shape, canvas, col, row, text};

/// Host-owned pattern truth. `hits.len()` must equal `steps`; anything
/// else is invalid supply and renders the honest state. `revision` bumps
/// on every host write.
#[derive(Clone, Debug, PartialEq)]
pub struct PatternModel {
    pub key: String,
    pub steps: u8,
    pub pulses: u8,
    pub rotation: u8,
    pub hits: Vec<bool>,
    pub bars: u8,
    pub swing_percent: u8,
    pub gate_percent: u8,
    pub note_key: u8,
    pub velocity: u8,
    pub accent: u8,
    /// Arp step lane: per-step semitone offsets supplied by the host —
    /// `None` means the step follows the base key. Length may be shorter
    /// than steps (steps beyond the lane use the base key) but never
    /// fabricated.
    pub arp: Vec<Option<i8>>,
    /// Host truth: why committing the current draft is blocked, if it is
    /// (e.g. the draft is dirty against a changed target clip). `None`
    /// means commit is allowed. The module never decides dirtiness — it
    /// renders and enforces exactly what the host supplies. Audition
    /// (preview) is NEVER blocked by this: hearing the draft is not a
    /// write.
    pub commit_block_reason: Option<String>,
    pub revision: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatternUi {
    pub gesture_seq: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PatternParam {
    Steps,
    Pulses,
    Rotation,
    Swing,
    Gate,
    Accent,
}

#[derive(Clone, Debug, PartialEq)]
pub enum PatternAction {
    /// Immediate validated adjustments. The reducer enforces exactly the
    /// upstream generator's ranges; out-of-range requests refuse silently
    /// (no intent) rather than clamping into a rhythm the musician didn't
    /// ask for.
    Adjust {
        pattern: String,
        param: PatternParam,
        delta: i32,
        revision: u64,
    },
    /// Toggle one step's hit — an edit of host truth through intent.
    ToggleHit {
        pattern: String,
        step: usize,
        revision: u64,
    },
    /// Set the arp offset of one step (or clear it).
    SetArp {
        pattern: String,
        step: usize,
        offset: Option<i8>,
        revision: u64,
    },
    /// Request a MIDI preview of exactly what is displayed.
    Preview { pattern: String, revision: u64 },
    /// Request commit of exactly what is displayed. The host's commit
    /// path re-validates revision and document identity upstream.
    Commit { pattern: String, revision: u64 },
}

#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum PatternIntent {
    SetSteps {
        pattern: String,
        value: u8,
        gesture_id: u64,
    },
    SetPulses {
        pattern: String,
        value: u8,
        gesture_id: u64,
    },
    SetRotation {
        pattern: String,
        value: u8,
        gesture_id: u64,
    },
    SetSwing {
        pattern: String,
        percent: u8,
        gesture_id: u64,
    },
    SetGate {
        pattern: String,
        percent: u8,
        gesture_id: u64,
    },
    SetAccent {
        pattern: String,
        value: u8,
        gesture_id: u64,
    },
    SetHit {
        pattern: String,
        step: usize,
        hit: bool,
        gesture_id: u64,
    },
    SetArpStep {
        pattern: String,
        step: usize,
        offset: Option<i8>,
        gesture_id: u64,
    },
    PreviewPattern {
        pattern: String,
        revision: u64,
        gesture_id: u64,
    },
    CommitPattern {
        pattern: String,
        revision: u64,
        gesture_id: u64,
    },
}

pub trait PatternHost {
    fn pattern_ui(&self) -> &PatternUi;
    fn pattern_ui_mut(&mut self) -> &mut PatternUi;
    fn pattern_model(&self, key: &str) -> Option<&PatternModel>;
    fn emit_pattern(&mut self, intent: PatternIntent);
}

fn valid(model: &PatternModel) -> bool {
    (1..=32).contains(&model.steps)
        && (1..=model.steps).contains(&model.pulses)
        && model.rotation < model.steps
        && model.hits.len() == model.steps as usize
        && (1..=16).contains(&model.bars)
        && (50..=75).contains(&model.swing_percent)
        && (5..=95).contains(&model.gate_percent)
        && model.note_key <= 127
        && (1..=127).contains(&model.velocity)
        && model.accent <= 127
        && model.arp.len() <= model.steps as usize
        && model.arp.iter().flatten().all(|&offset| {
            (-24..=24).contains(&i32::from(offset))
                && (0..=127).contains(&(i32::from(model.note_key) + i32::from(offset)))
        })
}

pub fn reduce<S: PatternHost>(s: &mut S, action: PatternAction) -> Vec<PatternIntent> {
    let seq = move |s: &mut S| {
        let ui = s.pattern_ui_mut();
        ui.gesture_seq += 1;
        ui.gesture_seq
    };
    match action {
        PatternAction::Adjust {
            pattern,
            param,
            delta,
            revision,
        } => {
            let Some(model) = s.pattern_model(&pattern) else {
                return vec![];
            };
            if model.revision != revision {
                return vec![];
            }
            // Compute the candidate and validate against exactly the
            // upstream ranges. Interdependent fields (pulses <= steps,
            // rotation < steps) validate against the candidate state.
            let (mut steps, mut pulses, mut rotation, mut swing, mut gate, mut accent) = (
                model.steps as i32,
                model.pulses as i32,
                model.rotation as i32,
                model.swing_percent as i32,
                model.gate_percent as i32,
                model.accent as i32,
            );
            match param {
                PatternParam::Steps => steps += delta,
                PatternParam::Pulses => pulses += delta,
                PatternParam::Rotation => rotation += delta,
                PatternParam::Swing => swing += delta,
                PatternParam::Gate => gate += delta,
                PatternParam::Accent => accent += delta,
            }
            if !(1..=32).contains(&steps)
                || pulses < 1
                || pulses > steps
                || rotation < 0
                || rotation >= steps
                || !(50..=75).contains(&swing)
                || !(5..=95).contains(&gate)
                || !(0..=127).contains(&accent)
            {
                return vec![]; // honest refusal: no clamped surprise
            }
            let id = seq(s);
            let key = pattern.clone();
            let intent = match param {
                PatternParam::Steps => PatternIntent::SetSteps {
                    pattern: key,
                    value: steps as u8,
                    gesture_id: id,
                },
                PatternParam::Pulses => PatternIntent::SetPulses {
                    pattern: key,
                    value: pulses as u8,
                    gesture_id: id,
                },
                PatternParam::Rotation => PatternIntent::SetRotation {
                    pattern: key,
                    value: rotation as u8,
                    gesture_id: id,
                },
                PatternParam::Swing => PatternIntent::SetSwing {
                    pattern: key,
                    percent: swing as u8,
                    gesture_id: id,
                },
                PatternParam::Gate => PatternIntent::SetGate {
                    pattern: key,
                    percent: gate as u8,
                    gesture_id: id,
                },
                PatternParam::Accent => PatternIntent::SetAccent {
                    pattern: key,
                    value: accent as u8,
                    gesture_id: id,
                },
            };
            vec![intent]
        }
        PatternAction::ToggleHit {
            pattern,
            step,
            revision,
        } => {
            let Some(model) = s.pattern_model(&pattern) else {
                return vec![];
            };
            if model.revision != revision || step >= model.hits.len() {
                return vec![];
            }
            let hit = !model.hits[step];
            let id = seq(s);
            vec![PatternIntent::SetHit {
                pattern,
                step,
                hit,
                gesture_id: id,
            }]
        }
        PatternAction::SetArp {
            pattern,
            step,
            offset,
            revision,
        } => {
            let Some(model) = s.pattern_model(&pattern) else {
                return vec![];
            };
            if model.revision != revision || step >= model.steps as usize {
                return vec![];
            }
            if offset.is_some_and(|o| {
                !(-24..=24).contains(&o)
                    || !(0..=127).contains(&(i32::from(model.note_key) + i32::from(o)))
            }) {
                return vec![]; // sane musical range, honestly enforced
            }
            let id = seq(s);
            vec![PatternIntent::SetArpStep {
                pattern,
                step,
                offset,
                gesture_id: id,
            }]
        }
        PatternAction::Preview { pattern, revision } => {
            let Some(model) = s.pattern_model(&pattern) else {
                return vec![];
            };
            if model.revision != revision || !valid(model) {
                return vec![]; // invalid supply cannot preview
            }
            let id = seq(s);
            vec![PatternIntent::PreviewPattern {
                pattern,
                revision,
                gesture_id: id,
            }]
        }
        PatternAction::Commit { pattern, revision } => {
            let Some(model) = s.pattern_model(&pattern) else {
                return vec![];
            };
            if model.revision != revision || !valid(model) {
                return vec![]; // invalid supply cannot commit
            }
            if model.commit_block_reason.is_some() {
                // Dirty-draft block: the host says this draft cannot
                // commit (exact reason rendered in the view). Audition
                // stays open — hearing is not writing.
                return vec![];
            }
            let id = seq(s);
            vec![PatternIntent::CommitPattern {
                pattern,
                revision,
                gesture_id: id,
            }]
        }
    }
}

pub fn dispatch_pattern<S: PatternHost>(s: &mut S, action: PatternAction) {
    for intent in reduce(s, action) {
        s.emit_pattern(intent);
    }
}

pub const RING_SIZE: f32 = 160.0;

fn ring_shape(model: &PatternModel, t: Tokens) -> Shape {
    let mut shape = Shape::new();
    let center = RING_SIZE / 2.0;
    let radius = center - 12.0;
    let steps = model.steps.max(1) as usize;
    for i in 0..steps {
        // Step zero at 12 o'clock, clockwise — rotation already applied
        // in the supplied hits, so step index is the truth.
        let angle = -90.0_f32 + 360.0 * i as f32 / steps as f32;
        let a = angle.to_radians();
        let x = center + radius * a.cos();
        let y = center + radius * a.sin();
        let hit = model.hits.get(i).copied().unwrap_or(false);
        let arp = model.arp.get(i).copied().flatten();
        if hit {
            // Hit: filled accent dot, enlarged when an arp offset rides it.
            let r = if arp.is_some() { 5.0 } else { 4.0 };
            shape = shape.rect([x - r, y - r, r * 2.0, r * 2.0], t.accent);
        } else {
            shape = shape.rect([x - 2.0, y - 2.0, 4.0, 4.0], t.secondary);
        }
        // Rotation marker: step zero carries a tick so rotation is visible.
        if i == 0 {
            shape = shape.rect([x - 1.0, y - 9.0, 2.0, 4.0], t.text);
        }
    }
    shape
}

pub fn supply_valid(model: &PatternModel) -> bool {
    model.hits.len() == model.steps as usize && (1..=32).contains(&model.steps)
}

pub fn invalid_supply(t: Tokens, model: &PatternModel) -> El {
    let key = format!("wui-pattern-{}", model.key);
    col()
        .key(format!("{key}-invalid"))
        .role("alert")
        .label("Invalid pattern data")
        .child(
            text(format!(
                "Invalid pattern supply ({} hits for {} steps) — editing is unavailable.",
                model.hits.len(),
                model.steps
            ))
            .font(CAPTION)
            .color(t.danger),
        )
}

/// The editable rhythm ring alone (same key and hit-test as `view`).
pub fn ring<S: PatternHost + 'static>(
    _s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &PatternModel,
) -> El {
    let key = format!("wui-pattern-{}", model.key);
    if !supply_valid(model) {
        return invalid_supply(t, model);
    }
    let revision = model.revision;
    let pkey2 = model.key.clone();
    let steps = model.steps;
    let shape = ring_shape(model, t);
    canvas(shape.view_box(RING_SIZE, RING_SIZE))
        .key(format!("{key}-ring"))
        .w(RING_SIZE)
        .h(RING_SIZE)
        .focusable(true)
        .label("rhythm ring")
        .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
            // Position comes from the press's local coordinates via the
            // drag-style data - on_press doesn't carry them, so hit
            // detection rides the drag path below. Kept focusable here.
            let _ = s;
        })
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
            if d.phase != rune::Phase::Down {
                return;
            }
            let center = RING_SIZE / 2.0;
            let dx = d.x - center;
            let dy = d.y - center;
            if dx.hypot(dy) < 8.0 {
                return; // center deadzone
            }
            let mut angle = dy.atan2(dx).to_degrees() + 90.0;
            if angle < 0.0 {
                angle += 360.0;
            }
            let step = ((angle / 360.0 * steps as f32).round() as usize) % steps as usize;
            dispatch_pattern(
                s,
                PatternAction::ToggleHit {
                    pattern: pkey2.clone(),
                    step,
                    revision,
                },
            );
        })
}

/// Six keyboard-operable spinbuttons for the generator and feel parameters.
pub fn controls<S: PatternHost + 'static>(
    _s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &PatternModel,
) -> El {
    let key = format!("wui-pattern-{}", model.key);
    let revision = model.revision;
    let pkey = model.key.clone();
    let mut controls = row().key(format!("{key}-controls")).gap(S2);
    for (param, label, current) in [
        (PatternParam::Steps, "steps", model.steps as i32),
        (PatternParam::Pulses, "pulses", model.pulses as i32),
        (PatternParam::Rotation, "rotation", model.rotation as i32),
        (PatternParam::Swing, "swing", model.swing_percent as i32),
        (PatternParam::Gate, "gate", model.gate_percent as i32),
        (PatternParam::Accent, "accent", model.accent as i32),
    ] {
        let pkey3 = pkey.clone();
        controls = controls.child(
            col()
                .key(format!("{key}-ctl-{label}"))
                .role("spinbutton")
                .label(format!("{} {label} {current}", model.key))
                .a11y_value(format!("{current}"))
                .focusable(true)
                .on_key_preview(move |s: &mut S, ev, _tx| {
                    let delta = match ev.key {
                        Key::Right | Key::Up => 1,
                        Key::Left | Key::Down => -1,
                        _ => return false,
                    };
                    dispatch_pattern(
                        s,
                        PatternAction::Adjust {
                            pattern: pkey3.clone(),
                            param,
                            delta,
                            revision,
                        },
                    );
                    true
                })
                .child(
                    text(format!("{label} {current}"))
                        .font(CAPTION)
                        .color(t.text),
                ),
        );
    }
    controls
}

/// Preview and Commit actions with the host-supplied commit block reason.
pub fn actions<S: PatternHost + 'static>(
    _s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &PatternModel,
) -> El {
    let key = format!("wui-pattern-{}", model.key);
    let revision = model.revision;
    let commit_block = model.commit_block_reason.clone();
    let pkey4 = model.key.clone();
    let pkey4b = model.key.clone();
    let pkey5 = model.key.clone();
    let pkey5b = model.key.clone();
    row()
        .key(format!("{key}-actions"))
        .gap(S2)
        .child(
            col()
                .key(format!("{key}-preview"))
                .role("button")
                .label("Preview pattern")
                .focusable(true)
                .padding(S2)
                .radius(4.0)
                .border(1.0, t.stroke)
                .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                    dispatch_pattern(
                        s,
                        PatternAction::Preview {
                            pattern: pkey4.clone(),
                            revision,
                        },
                    );
                })
                .on_key_preview(move |s: &mut S, ev, _tx| match ev.key {
                    Key::Enter => {
                        dispatch_pattern(
                            s,
                            PatternAction::Preview {
                                pattern: pkey4b.clone(),
                                revision,
                            },
                        );
                        true
                    }
                    _ => false,
                })
                .child(text("Preview").font(CAPTION).color(t.text)),
        )
        .child({
            // UIW56: the commit control keeps ONE semantic identity
            // whether blocked or not - same key, same role, same
            // position. When blocked it is inert-with-reason (no
            // handlers, dimmed, accessible name carries the exact
            // host reason) rather than morphing into a different
            // element. Audition is untouched: preview is never a
            // write.
            let blocked = commit_block.is_some();
            let mut btn = col()
                .key(format!("{key}-commit"))
                .role("button")
                .label(match &commit_block {
                    Some(reason) => format!("Commit pattern to MIDI — unavailable: {reason}"),
                    None => "Commit pattern to MIDI".to_owned(),
                })
                .focusable(true)
                .padding(S2)
                .radius(4.0)
                .border(1.0, t.stroke);
            if !blocked {
                btn = btn
                    .on_press(move |s: &mut S, _tx: &mut rune::Tx| {
                        dispatch_pattern(
                            s,
                            PatternAction::Commit {
                                pattern: pkey5.clone(),
                                revision,
                            },
                        );
                    })
                    .on_key_preview(move |s: &mut S, ev, _tx| match ev.key {
                        Key::Enter => {
                            dispatch_pattern(
                                s,
                                PatternAction::Commit {
                                    pattern: pkey5b.clone(),
                                    revision,
                                },
                            );
                            true
                        }
                        _ => false,
                    });
            }
            btn = btn.child(
                text(match &commit_block {
                    Some(reason) => format!("Commit — unavailable: {reason}"),
                    None => "Commit".to_owned(),
                })
                .font(CAPTION)
                .color(if blocked { t.secondary } else { t.accent })
                .key(if blocked {
                    format!("{key}-commit-block-reason")
                } else {
                    format!("{key}-commit-label")
                }),
            );
            btn
        })
}

/// Complete generic pattern surface, preserved for previews and other hosts.
/// Studio's Pattern panel composes `ring`, `controls`, `actions` and the real
/// graphical `arp_lane` directly in its own responsive grid.
pub fn view<S: PatternHost + 'static>(
    s: &S,
    cx: &mut Cx<S>,
    t: Tokens,
    model: &PatternModel,
) -> El {
    let key = format!("wui-pattern-{}", model.key);
    if !supply_valid(model) {
        return invalid_supply(t, model);
    }
    let mut root = col()
        .key(key.clone())
        .role("group")
        .label("Euclidean pattern")
        .gap(S1)
        .child(ring(s, cx, t, model))
        .child(controls(s, cx, t, model))
        .child(actions(s, cx, t, model));

    // Text summary of supplied offsets when any step carries one. Studio
    // mounts the interactive arp_lane on the real Pattern panel; this remains
    // a compact truthful readout for generic hosts.
    if model.arp.iter().any(|offset| offset.is_some()) {
        let lane: String = (0..model.steps as usize)
            .map(|i| match model.arp.get(i).copied().flatten() {
                Some(o) => format!("{o:+}"),
                None => "-".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" ");
        root = root.child(
            text(format!("arp {lane}"))
                .font(CAPTION)
                .color(t.secondary)
                .key(format!("{key}-arp")),
        );
    }
    root
}
