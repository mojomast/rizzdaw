//! Granular cloud waveform (UIW07): caller-prepared peak bins over the
//! full buffer, half-open crop, grain position and spray, and up to 64
//! live voice dots — every pixel derived from supplied data, in full-buffer
//! normalized coordinates i/N with no second crop transform. Passive view
//! model: the host owns truth, the module reducer owns only the in-flight
//! drag, typed intents carry stable gesture identity, stale echoes are
//! dropped by revision pin. Empty, invalid and stale states render
//! honestly. Self-contained behind its own `CloudHost` trait — the shared
//! chrome `Host` gains no required fields.

use crate::design::{CAPTION, Tokens};
use rune::tok::space::S1;
use rune::{Color, Cx, El, Key, Phase, Shape, canvas, col, text};

/// One live grain voice exactly as the engine supplies it: position and age
/// normalized over the FULL buffer (not crop-relative), envelope 0..=1
/// driving dot intensity. Voices beyond 64 are never supplied by contract;
/// the view clamps at 64 honestly rather than dropping silently.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GrainVoice {
    pub normalized_position: f32,
    pub normalized_age: f32,
    pub envelope: f32,
}

/// Host-owned cloud truth. `peaks` are worker-prepared (min, max) bins in
/// normalized full-buffer order; bin `i` covers `[i/N, (i+1)/N)` of the
/// buffer. `crop_start..crop_end` is the half-open normalized crop.
/// `data_revision` must increase whenever peaks or voices are re-supplied;
/// gestures pin the revision they began against so stale echoes die.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudModel {
    pub key: String,
    pub peaks: Vec<(f32, f32)>,
    pub crop_start: f32,
    pub crop_end: f32,
    pub position: f32,
    pub spray: f32,
    pub voices: Vec<GrainVoice>,
    /// Total frames in the source buffer, host-supplied. Required for the
    /// within-crop position binding: the engine's position parameter is
    /// normalized *within* the crop (granulator.rs:765-806), so the marker
    /// x is (startFrame + position x (len-1))/N in full-buffer coordinates.
    pub frame_count: u64,
    pub data_revision: u64,
}

/// Crop geometry in frames. `None` when the supply cannot carry a marker:
/// zero frames, empty crop, or non-finite crop. Reversed crops are invalid
/// supply and never reach here (the view refuses them wholesale).
pub fn crop_frames(model: &CloudModel) -> Option<(f64, f64)> {
    if model.frame_count == 0 {
        return None;
    }
    let n = model.frame_count as f64;
    // Round-to-nearest at both ends: floor/ceil amplify the f32
    // representation error of a boundary-exact normalized crop into a
    // phantom extra frame; round is the round-trip-consistent inverse of
    // frame/N.
    let start = (model.crop_start as f64 * n).round().max(0.0);
    let end = (model.crop_end as f64 * n).round().min(n);
    let len = end - start;
    if len < 1.0 {
        return None;
    }
    Some((start, len))
}

/// Full-buffer normalized x of the position marker, per the engine binding
/// x = (startFrame + position x (len-1))/N. `None` when no crop interior
/// exists (one frame or empty) — the marker honestly hides rather than
/// drawing at an invented position. A single-frame crop still renders the
/// marker at that exact frame: position is degenerate but the frame is real.
pub fn position_x(model: &CloudModel) -> Option<f32> {
    let (start, len) = crop_frames(model)?;
    let n = model.frame_count as f64;
    let x = if len <= 1.0 {
        start / n
    } else {
        (start + model.position as f64 * (len - 1.0)) / n
    };
    Some(x as f32)
}

/// Inverse pointer transform: a full-buffer normalized x back into the
/// within-crop position parameter. Exact inverse of `position_x`; `None`
/// when the crop cannot carry a position (len <= 1 means every position
/// reads the same frame — the parameter is meaningless and never written).
pub fn position_inverse(model: &CloudModel, x: f32) -> Option<f32> {
    let (start, len) = crop_frames(model)?;
    if len <= 1.0 {
        return None;
    }
    let n = model.frame_count as f64;
    let pos = (x as f64 * n - start) / (len - 1.0);
    Some(pos.clamp(0.0, 1.0) as f32)
}

/// Spray half-width in full-buffer normalized units: 0.2 x spray x (len-1)/N,
/// never extending outside the crop.
pub fn spray_half_width(model: &CloudModel, x_norm: f32) -> f32 {
    let Some((start, len)) = crop_frames(model) else {
        return 0.0;
    };
    let n = model.frame_count as f64;
    let half = 0.2 * model.spray as f64 * (len - 1.0).max(0.0) / n;
    // Clip to the crop: the band never draws outside it.
    let crop_lo = start / n;
    let crop_hi = (start + len) / n;
    let x = x_norm as f64;
    half.min(x - crop_lo).min(crop_hi - x).max(0.0) as f32
}

/// The three honest sizes — compact prioritizes the waveform and position,
/// standard adds the full handle row, expanded adds the readout line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudSize {
    Compact,
    Standard,
    Expanded,
}

impl CloudSize {
    pub fn dimensions(self) -> (f32, f32) {
        match self {
            CloudSize::Compact => (280.0, 110.0),
            CloudSize::Standard => (480.0, 200.0),
            CloudSize::Expanded => (720.0, 380.0),
        }
    }
}

/// Which cloud value a gesture or key nudge targets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloudTarget {
    CropStart,
    CropEnd,
    Position,
    Spray,
}

/// Reducer-owned in-flight cloud gesture.
#[derive(Clone, Debug, PartialEq)]
pub struct CloudDrag {
    pub cloud: String,
    pub target: CloudTarget,
    pub revision: u64,
    pub gesture_id: u64,
    pub start_value: f32,
    pub current: f32,
}

/// Module interaction state: everything the reducer owns. Hosts keep one
/// of these beside their cloud models.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CloudUi {
    pub drag: Option<CloudDrag>,
    pub gesture_seq: u64,
}

/// Typed actions into the module reducer.
#[derive(Clone, Debug, PartialEq)]
pub enum CloudAction {
    /// Begin pins revision + start value and allocates the gesture id.
    Begin {
        cloud: String,
        target: CloudTarget,
        revision: u64,
        start_value: f32,
    },
    /// Live preview update — never emits an intent, never mutates truth.
    Update { cloud: String, value: f32 },
    /// Commit: emits the typed intent exactly once with the gesture id.
    End { cloud: String },
    /// Escape rollback: drops the gesture with NO intent; the host reverts
    /// to the still-untouched model truth, so cancellation is exact by
    /// construction.
    Cancel { cloud: String },
    /// Keyboard alternative: an immediate commit at current + delta.
    Nudge {
        cloud: String,
        target: CloudTarget,
        delta: f32,
        revision: u64,
    },
}

/// Typed intents out. The host applies them to its own truth and
/// re-supplies the model with a bumped revision.
#[allow(clippy::enum_variant_names)]
#[derive(Clone, Debug, PartialEq)]
pub enum CloudIntent {
    SetCrop {
        cloud: String,
        start: f32,
        end: f32,
        gesture_id: u64,
    },
    SetPosition {
        cloud: String,
        value: f32,
        gesture_id: u64,
    },
    SetSpray {
        cloud: String,
        value: f32,
        gesture_id: u64,
    },
}

/// The host contract for cloud widgets. Distinct from the chrome `Host`:
/// implementors opt into clouds without inheriting unrelated requirements.
pub trait CloudHost {
    fn cloud_ui(&self) -> &CloudUi;
    fn cloud_ui_mut(&mut self) -> &mut CloudUi;
    /// Read the current model truth for a cloud (host-owned).
    fn cloud_model(&self, key: &str) -> Option<&CloudModel>;
    fn emit_cloud(&mut self, intent: CloudIntent);
}

/// The crop is half-open and never inverts: a start dragged past the end
/// clamps at the end (and vice versa) rather than crossing or flipping.
pub fn clamp_crop(start: f32, end: f32) -> (f32, f32) {
    let s = start.clamp(0.0, 1.0);
    let e = end.clamp(0.0, 1.0);
    (s.min(e), e.max(s))
}

fn clamp01(v: f32) -> f32 {
    if v.is_finite() {
        v.clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// Pure reducer: interaction state in, typed intents out. Model truth is
/// never mutated here — the host alone writes it on commit intents.
pub fn reduce<S: CloudHost>(s: &mut S, action: CloudAction) -> Vec<CloudIntent> {
    match action {
        CloudAction::Begin {
            cloud,
            target,
            revision,
            start_value,
        } => {
            // A gesture that arrives pinned to a revision older than the
            // host's current truth is a stale echo: it never begins.
            let current_revision = s.cloud_model(&cloud).map(|m| m.data_revision);
            if current_revision != Some(revision) {
                return vec![];
            }
            // Empty data cannot dispatch: no peaks or zero frames means
            // there is nothing the gesture could mean.
            if s.cloud_model(&cloud)
                .is_some_and(|m| m.peaks.is_empty() || m.frame_count == 0)
            {
                return vec![];
            }
            let ui = s.cloud_ui_mut();
            ui.gesture_seq += 1;
            let gesture_id = ui.gesture_seq;
            ui.drag = Some(CloudDrag {
                cloud,
                target,
                revision,
                gesture_id,
                start_value,
                current: start_value,
            });
            vec![]
        }
        CloudAction::Update { cloud, value } => {
            let current_revision = s.cloud_model(&cloud).map(|m| m.data_revision);
            let ui = s.cloud_ui_mut();
            let Some(drag) = ui.drag.as_mut() else {
                return vec![];
            };
            if drag.cloud != cloud {
                return vec![];
            }
            // Stale-echo suppression: if the host re-supplied the model at a
            // newer revision mid-gesture, the drag is invalidated rather
            // than writing against truth the musician never saw.
            if current_revision != Some(drag.revision) {
                ui.drag = None;
                return vec![];
            }
            drag.current = clamp01(value);
            vec![]
        }
        CloudAction::End { cloud } => {
            let Some(drag) = s.cloud_ui_mut().drag.take() else {
                return vec![];
            };
            if drag.cloud != cloud {
                return vec![];
            }
            if s.cloud_model(&cloud).map(|m| m.data_revision) != Some(drag.revision) {
                return vec![]; // invalidated mid-gesture: no commit
            }
            let model = s.cloud_model(&cloud).expect("revision-checked model");
            let value = drag.current;
            let id = drag.gesture_id;
            let key = cloud.clone();
            match drag.target {
                CloudTarget::CropStart => {
                    // Directional, never crossing: the start clamps at the
                    // end and the end NEVER moves under a start drag.
                    let start = clamp01(value).min(model.crop_end);
                    vec![CloudIntent::SetCrop {
                        cloud: key,
                        start,
                        end: model.crop_end,
                        gesture_id: id,
                    }]
                }
                CloudTarget::CropEnd => {
                    let end = clamp01(value).max(model.crop_start);
                    vec![CloudIntent::SetCrop {
                        cloud: key,
                        start: model.crop_start,
                        end,
                        gesture_id: id,
                    }]
                }
                CloudTarget::Position => vec![CloudIntent::SetPosition {
                    cloud: key,
                    value,
                    gesture_id: id,
                }],
                CloudTarget::Spray => vec![CloudIntent::SetSpray {
                    cloud: key,
                    value,
                    gesture_id: id,
                }],
            }
        }
        CloudAction::Cancel { cloud } => {
            // Exact rollback by construction: the gesture never wrote truth,
            // so dropping it restores exactly. No intent escapes.
            if s.cloud_ui().drag.as_ref().is_some_and(|d| d.cloud == cloud) {
                s.cloud_ui_mut().drag = None;
            }
            vec![]
        }
        CloudAction::Nudge {
            cloud,
            target,
            delta,
            revision,
        } => {
            let Some(model) = s.cloud_model(&cloud) else {
                return vec![];
            };
            if model.data_revision != revision {
                return vec![]; // stale keyboard echo
            }
            if model.peaks.is_empty() || model.frame_count == 0 {
                return vec![]; // empty data cannot dispatch
            }
            let ui = s.cloud_ui_mut();
            ui.gesture_seq += 1;
            let id = ui.gesture_seq;
            let key = cloud.clone();
            let model = s.cloud_model(&cloud).expect("revision-checked model");
            match target {
                CloudTarget::CropStart => {
                    let start = clamp01(model.crop_start + delta).min(model.crop_end);
                    vec![CloudIntent::SetCrop {
                        cloud: key,
                        start,
                        end: model.crop_end,
                        gesture_id: id,
                    }]
                }
                CloudTarget::CropEnd => {
                    let end = clamp01(model.crop_end + delta).max(model.crop_start);
                    vec![CloudIntent::SetCrop {
                        cloud: key,
                        start: model.crop_start,
                        end,
                        gesture_id: id,
                    }]
                }
                CloudTarget::Position => vec![CloudIntent::SetPosition {
                    cloud: key,
                    value: clamp01(model.position + delta),
                    gesture_id: id,
                }],
                CloudTarget::Spray => vec![CloudIntent::SetSpray {
                    cloud: key,
                    value: clamp01(model.spray + delta),
                    gesture_id: id,
                }],
            }
        }
    }
}

/// Convenience dispatch for view code.
pub fn dispatch_cloud<S: CloudHost>(s: &mut S, action: CloudAction) {
    let intents = reduce(s, action);
    for intent in intents {
        s.emit_cloud(intent);
    }
}

fn x_of(v: f32, width: f32) -> f32 {
    clamp01(v) * width
}

fn waveform_shape(
    model: &CloudModel,
    gesture: Option<&CloudDrag>,
    t: Tokens,
    width: f32,
    height: f32,
) -> Shape {
    let mut shape = Shape::new();
    let bins = model.peaks.len();
    if bins > 0 {
        let bw = (width / bins as f32).max(1.0);
        let mid = height / 2.0;
        for (i, &(lo, hi)) in model.peaks.iter().enumerate() {
            // Bin i sits at its true full-buffer coordinate — no crop
            // transform. Silent bins draw as a center hairline so silence
            // is visible as silence, never fabricated energy.
            let x = i as f32 / bins as f32 * width;
            let half = ((hi - lo) / 2.0 * mid).max(0.5);
            let center = mid - (hi + lo) / 2.0 * mid;
            shape = shape.rect([x, center - half, bw * 0.8, half * 2.0], t.secondary);
        }
    }
    // Live preview positions: during a drag the dragged handle renders at
    // the reducer's current value; everything else at model truth.
    let preview = |target: CloudTarget, truth: f32| -> f32 {
        match gesture {
            Some(d) if d.target == target => d.current,
            _ => truth,
        }
    };
    let crop_start = preview(CloudTarget::CropStart, model.crop_start);
    let crop_end = preview(CloudTarget::CropEnd, model.crop_end);
    let position = preview(CloudTarget::Position, model.position);
    let spray = preview(CloudTarget::Spray, model.spray);

    // Crop dimming outside the half-open crop, full-buffer coordinates.
    let cs = x_of(crop_start, width);
    let ce = x_of(crop_end, width);
    let dim = Color {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.45,
    };
    shape = shape.rect([0.0, 0.0, cs.max(0.0), height], dim);
    shape = shape.rect([ce.max(0.0), 0.0, (width - ce).max(0.0), height], dim);
    shape = shape.rect([(cs - 0.5).max(0.0), 0.0, 1.0, height], t.accent);
    shape = shape.rect([(ce - 0.5).max(0.0), 0.0, 1.0, height], t.accent);
    // Voices: x exact full-buffer position, intensity = envelope, color by
    // age. Zero-envelope voices do not draw — no fake activity. Y is a
    // fixed baseline; age never moves a dot (no inferred trajectory).
    let baseline = height * 0.85;
    for v in model.voices.iter().take(64) {
        if v.envelope <= 0.0 {
            continue;
        }
        let vx = x_of(v.normalized_position, width);
        let age = clamp01(v.normalized_age);
        let color = Color {
            r: t.accent.r + (1.0 - t.accent.r) * age * 0.6,
            g: t.accent.g * (1.0 - age * 0.5),
            b: t.accent.b * (1.0 - age * 0.7),
            a: clamp01(v.envelope),
        };
        shape = shape.rect([vx - 1.5, baseline - 1.5, 3.0, 3.0], color);
    }
    // Position marker + spray band bound per the engine: position is
    // normalized WITHIN the crop, x = (startFrame + position x (len-1))/N.
    // With no crop interior the marker honestly hides. Spray half width
    // 0.2 x spray x (len-1)/N clipped to the crop.
    let mut marker_model = model.clone();
    marker_model.position = position;
    marker_model.spray = spray;
    if let Some(xn) = position_x(&marker_model) {
        let px = xn * width;
        let sw = spray_half_width(&marker_model, xn) * width;
        shape = shape.rect(
            [(px - sw).max(0.0), height * 0.7, sw * 2.0, height * 0.3],
            t.accent.alpha(0.15),
        );
        shape = shape.rect([(px - 0.75).max(0.0), 0.0, 1.5, height], t.accent);
    }
    shape
}

fn hit_fraction(local_x: f32, width: f32) -> f32 {
    (local_x / width).clamp(0.0, 1.0)
}

/// One cloud editor surface. The view never measures itself; the caller
/// picks the honest size.
pub fn view<S: CloudHost + 'static>(
    s: &S,
    _cx: &mut Cx<S>,
    t: Tokens,
    model: &CloudModel,
    size: CloudSize,
) -> El {
    let key = model.key.clone();
    let (width, height) = size.dimensions();
    let canvas_key = format!("wui-cloud-{}", key);

    if model.peaks.is_empty() {
        return col()
            .key(format!("{}-empty", canvas_key))
            .role("note")
            .label("No audio data supplied")
            .child(
                text("No audio data supplied — crop, position and spray are unavailable.")
                    .font(CAPTION)
                    .color(t.secondary),
            );
    }
    if !(model.crop_start.is_finite() && model.crop_end.is_finite())
        || model.crop_start < 0.0
        || model.crop_end > 1.0
        || model.crop_start >= model.crop_end
    {
        return col()
            .key(format!("{}-invalid", canvas_key))
            .role("alert")
            .label("Invalid crop data")
            .child(
                text(format!(
                    "Invalid crop data supplied ({:.3}..{:.3}) — editing is unavailable.",
                    model.crop_start, model.crop_end
                ))
                .font(CAPTION)
                .color(t.danger),
            );
    }

    // Generation invalidation (UIW42): an in-flight gesture only paints
    // while the supply it began against is still current. A re-supplied
    // snapshot (generation/data_revision bump) retires the stale overlay
    // immediately — the true supply renders instead of a misleading
    // in-flight state derived from the old buffer.
    let gesture = s
        .cloud_ui()
        .drag
        .as_ref()
        .filter(|d| d.cloud == model.key && d.revision == model.data_revision);
    let shape = waveform_shape(model, gesture, t, width, height);
    let key2 = key.clone();
    let key3 = key.clone();
    let model_drag = model.clone();
    let revision = model.data_revision;
    let crop_start = model.crop_start;
    let crop_end = model.crop_end;
    let position = model.position;
    let spray = model.spray;

    let mut root = col()
        .key(canvas_key.clone())
        .role("group")
        .label("Granular cloud waveform")
        .gap(S1);

    let surface = canvas(shape.view_box(width, height))
        .key(format!("{}-surface", canvas_key))
        .w(width)
        .h(height)
        .focusable(true)
        .label(format!("{} waveform", key))
        .on_key_preview(move |s: &mut S, ev, _tx| {
            // Keyboard alternative on the surface itself: arrows nudge
            // position, `[`/`]` the crop edges, `S` with arrows adjusts
            // spray via PageUp/PageDown. Shift = fine. Escape cancels an
            // in-flight drag exactly.
            let fine = ev.mods.shift;
            let step = if fine { 1.0 / 4096.0 } else { 1.0 / 256.0 };
            let key5 = key3.clone();
            let nudge = |s: &mut S, target: CloudTarget, delta: f32| {
                dispatch_cloud(
                    s,
                    CloudAction::Nudge {
                        cloud: key5.clone(),
                        target,
                        delta,
                        revision,
                    },
                );
            };
            match ev.key {
                Key::Escape => {
                    dispatch_cloud(
                        s,
                        CloudAction::Cancel {
                            cloud: key3.clone(),
                        },
                    );
                    true
                }
                Key::Right => {
                    nudge(s, CloudTarget::Position, step);
                    true
                }
                Key::Left => {
                    nudge(s, CloudTarget::Position, -step);
                    true
                }
                Key::PageUp => {
                    nudge(s, CloudTarget::Spray, step);
                    true
                }
                Key::PageDown => {
                    nudge(s, CloudTarget::Spray, -step);
                    true
                }
                Key::Text(ref ch) if ch == "[" || ch == "]" => {
                    // UIW17: crop keys are the integer-frame alternative —
                    // one keypress moves the edge exactly one frame of the
                    // supplied buffer (1/N in normalized units), because
                    // frames are the domain truth of a crop. Without a
                    // supplied frame count there is no honest frame step:
                    // the key refuses rather than inventing one.
                    // Shift selects the fine normalized step instead.
                    let target = if ch == "[" {
                        CloudTarget::CropStart
                    } else {
                        CloudTarget::CropEnd
                    };
                    let sign = if ch == "[" { 1.0 } else { -1.0 };
                    let frame_step = s.cloud_model(&key5).and_then(|m| {
                        if m.frame_count > 0 && crop_frames(m).is_some() {
                            Some(1.0 / m.frame_count as f32)
                        } else {
                            None
                        }
                    });
                    if let Some(d) = if fine { Some(step) } else { frame_step } {
                        nudge(s, target, sign * d);
                    }
                    true
                }
                _ => false,
            }
        })
        .on_drag(move |s: &mut S, d: &mut rune::Drag, _tx| {
            let fx = hit_fraction(d.x, width);
            match d.phase {
                Phase::Down => {
                    let csx = x_of(crop_start, width);
                    let cex = x_of(crop_end, width);
                    let x = d.x;
                    // Crop edges win within 8pt; everything else positions.
                    let (target, start_value) = if (x - csx).abs() <= 8.0 {
                        (CloudTarget::CropStart, crop_start)
                    } else if (x - cex).abs() <= 8.0 {
                        (CloudTarget::CropEnd, crop_end)
                    } else {
                        (CloudTarget::Position, position)
                    };
                    dispatch_cloud(
                        s,
                        CloudAction::Begin {
                            cloud: key2.clone(),
                            target,
                            revision,
                            start_value,
                        },
                    );
                    let value = match target {
                        CloudTarget::Position => {
                            // Exact inverse of the engine binding; `None`
                            // when the crop cannot carry a position (len<=1)
                            // — the parameter is meaningless and never moves.
                            match position_inverse(&model_drag, fx) {
                                Some(v) => v,
                                None => position,
                            }
                        }
                        CloudTarget::CropStart | CloudTarget::CropEnd => fx,
                        CloudTarget::Spray => spray,
                    };
                    dispatch_cloud(
                        s,
                        CloudAction::Update {
                            cloud: key2.clone(),
                            value,
                        },
                    );
                }
                Phase::Move => {
                    // Whatever target Down picked: crop handles map full-
                    // buffer x directly; position goes through the exact
                    // inverse of the within-crop engine binding.
                    let fx = hit_fraction(d.x, width);
                    let is_position = s
                        .cloud_ui()
                        .drag
                        .as_ref()
                        .is_some_and(|d| d.target == CloudTarget::Position);
                    let value = if is_position {
                        match position_inverse(&model_drag, fx) {
                            Some(v) => v,
                            None => return,
                        }
                    } else {
                        fx
                    };
                    dispatch_cloud(
                        s,
                        CloudAction::Update {
                            cloud: key2.clone(),
                            value,
                        },
                    );
                }
                Phase::Up => {
                    dispatch_cloud(
                        s,
                        CloudAction::End {
                            cloud: key2.clone(),
                        },
                    );
                }
            }
        });
    root = root.child(surface);

    if size != CloudSize::Compact {
        root = root.child(crate::presentation::grain_handles::<S>(t, model, gesture));
    }

    if size == CloudSize::Expanded {
        let preview_position = gesture
            .filter(|d| d.target == CloudTarget::Position)
            .map(|d| d.current)
            .unwrap_or(position);
        root = root.child(
            text(format!(
                "crop {:.4}..{:.4} · position {:.4} · spray {:.4} · {} voices · rev {}",
                crop_start,
                crop_end,
                preview_position,
                spray,
                model.voices.len(),
                model.data_revision,
            ))
            .font(CAPTION)
            .color(t.secondary)
            .key(format!("{}-readout", canvas_key)),
        );
    }
    let _ = S1;
    root
}
