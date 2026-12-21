//! Host-neutral rotary scalar-control geometry and input reducers.
//!
//! Coordinates are logical points in the host-independent y-down UI coordinate
//! system, before the host applies its scale factor. The values here are paint
//! and hit-test geometry only; hosts own colors, rasterization, platform input
//! routing, focus chrome, undo and edit publication.

use super::{
    Gesture, Role, ScalarSnapshot, ScalarTransaction, control_section, knob_position_delta,
};
use crate::forge::Draft;
use crate::forge::embedding::LogicalSize;
use rizz_dsp::forge::params::{Taper, V1};
use serde::Serialize;

pub const OSC1_POSITION_KEY: &str = "osc1.pos";
pub const OSC1_POSITION_CAPTION: &str = "Position";

/// The seven continuous keys in the shared playable rotary surface. Host
/// parameter IDs intentionally do not appear here; consumers own that mapping.
pub const ROTARY_HOST_BACKED_KEYS: &[&str] = &[
    "filter1.cutoff",
    "filter2.cutoff",
    "osc1.pos",
    "osc2.pos",
    "osc1.level",
    "osc2.level",
    "glide.time",
];

/// Compact production rotary-control size used by the shared editor at unit
/// scale. Host scale multiplies physical pixels, not these logical values.
pub const ROTARY_CONTROL_COMPACT_SIZE: LogicalSize = LogicalSize::new(60., 94.);
/// Minimum logical rotary-control size. Below this, hosts should scroll or
/// allocate more room rather than shrinking hit targets further.
pub const ROTARY_CONTROL_MINIMUM_SIZE: LogicalSize = LogicalSize::new(56., 90.);
/// Expanded logical rotary-control size for hosts with additional room. The
/// layout algorithm also accepts intermediate and larger finite bounds.
pub const ROTARY_CONTROL_EXPANDED_SIZE: LogicalSize = LogicalSize::new(76., 110.);
/// Preferred compact logical rotary-control size.
pub const ROTARY_CONTROL_PREFERRED_SIZE: LogicalSize = ROTARY_CONTROL_COMPACT_SIZE;
/// Backward-compatible oscillator-position aliases for the shared rotary size.
pub const OSC1_POSITION_PREFERRED_SIZE: LogicalSize = ROTARY_CONTROL_COMPACT_SIZE;
pub const OSC1_POSITION_MINIMUM_SIZE: LogicalSize = ROTARY_CONTROL_MINIMUM_SIZE;
/// Logical spacing between independent rotary controls in the reusable flow.
pub const ROTARY_CONTROL_FLOW_SPACING: f32 = 8.;
/// Logical height reserved below each playable rotary row for its canonical
/// section label. Hosts own the typeface and capitalization style.
pub const ROTARY_SECTION_LABEL_HEIGHT: f32 = 12.;

const _: () = assert!(ROTARY_CONTROL_MINIMUM_SIZE.width < ROTARY_CONTROL_COMPACT_SIZE.width);

const STEP_VALUE_CAPTIONS: [&str; 32] = [
    "Step 1", "Step 2", "Step 3", "Step 4", "Step 5", "Step 6", "Step 7", "Step 8", "Step 9",
    "Step 10", "Step 11", "Step 12", "Step 13", "Step 14", "Step 15", "Step 16", "Step 17",
    "Step 18", "Step 19", "Step 20", "Step 21", "Step 22", "Step 23", "Step 24", "Step 25",
    "Step 26", "Step 27", "Step 28", "Step 29", "Step 30", "Step 31", "Step 32",
];
const STEP_GLIDE_CAPTIONS: [&str; 32] = [
    "Glide 1", "Glide 2", "Glide 3", "Glide 4", "Glide 5", "Glide 6", "Glide 7", "Glide 8",
    "Glide 9", "Glide 10", "Glide 11", "Glide 12", "Glide 13", "Glide 14", "Glide 15", "Glide 16",
    "Glide 17", "Glide 18", "Glide 19", "Glide 20", "Glide 21", "Glide 22", "Glide 23", "Glide 24",
    "Glide 25", "Glide 26", "Glide 27", "Glide 28", "Glide 29", "Glide 30", "Glide 31", "Glide 32",
];

fn step_lane_caption(key: &str) -> Option<&'static str> {
    for prefix in ["lfo1.step.", "lfo2.step.", "lfo3.step.", "lfo4.step."] {
        let Some(rest) = key.strip_prefix(prefix) else {
            continue;
        };
        let (number, kind) = rest.split_once('.')?;
        let index = number.parse::<usize>().ok()?.checked_sub(1)?;
        return match kind {
            "value" => STEP_VALUE_CAPTIONS.get(index).copied(),
            "glide" => STEP_GLIDE_CAPTIONS.get(index).copied(),
            _ => None,
        };
    }
    None
}

/// Host-owned mutable continuity state for one pointer drag. It re-anchors
/// cumulative host travel when fine mode changes or after host-reserved
/// modifier noise so skipped/retroactive travel cannot jump the scalar.
/// Cancellation and external-state validation still belong to
/// `ScalarTransaction`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotaryControlDrag {
    anchor_position: f64,
    anchor_dx: f32,
    anchor_dy: f32,
    fine: bool,
    suspended: bool,
}

impl RotaryControlDrag {
    fn reanchor(
        &mut self,
        transaction: &ScalarTransaction,
        cumulative_dx: f32,
        cumulative_dy: f32,
        fine: bool,
    ) {
        self.anchor_position = transaction.control().normalized();
        self.anchor_dx = cumulative_dx;
        self.anchor_dy = cumulative_dy;
        self.fine = fine;
    }
}

/// Begin host-neutral drag continuity state at the transaction baseline.
/// Hosts keep the state beside the active transaction for the duration of one
/// pointer capture and discard both when the gesture ends.
pub fn rotary_control_drag_begin(
    transaction: &ScalarTransaction,
    modifiers: RotaryInputModifiers,
) -> RotaryControlDrag {
    RotaryControlDrag {
        anchor_position: transaction.baseline_normalized(),
        anchor_dx: 0.,
        anchor_dy: 0.,
        fine: modifiers.fine,
        suspended: modifiers.host_reserved,
    }
}

/// Apply cumulative pointer travel with canonical dynamic-fine and host-
/// reserved-modifier continuity. While a host-reserved chord is held, input is
/// ignored. The first unreserved update re-anchors cumulative travel at the
/// last accepted scalar position, then subsequent movement applies normally.
/// Toggling Shift re-anchors without mutating so fine mode never applies
/// retroactively to travel already accumulated in coarse mode.
pub fn rotary_control_drag_input(
    state: &mut RotaryControlDrag,
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    cumulative_dx: f32,
    cumulative_dy: f32,
    modifiers: RotaryInputModifiers,
) -> Result<bool, String> {
    require_continuous(transaction, "rotary_control_drag_input")?;
    if modifiers.host_reserved {
        state.suspended = true;
        return Ok(false);
    }
    if state.suspended || state.fine != modifiers.fine {
        state.reanchor(transaction, cumulative_dx, cumulative_dy, modifiers.fine);
        state.suspended = false;
    }
    let delta = knob_position_delta(
        cumulative_dx - state.anchor_dx,
        cumulative_dy - state.anchor_dy,
        modifiers.fine,
    )
    .ok_or("Unsupported Forge gesture")?;
    transaction.change(draft, Gesture::SetPosition(state.anchor_position + delta))
}

/// Host-independent modifier classification for rotary keyboard and pointer
/// input. Shift is the shared fine-adjust modifier; Control, Alt/Option and
/// Command/Super remain host-reserved. Hosts may use a reserved primary click
/// for a deliberately implemented exact-entry gesture, but must never turn
/// reserved modified pointer noise into a scalar drag.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
pub struct RotaryInputModifiers {
    pub fine: bool,
    pub host_reserved: bool,
}

/// Classify platform modifier bits without coupling the shared contract to a
/// windowing or plug-in API.
pub fn rotary_input_modifiers(
    shift: bool,
    control: bool,
    alternate: bool,
    command: bool,
) -> RotaryInputModifiers {
    RotaryInputModifiers {
        fine: shift,
        host_reserved: control || alternate || command,
    }
}

/// Canonical concise caption for production rotary scalar controls. Keys are
/// deliberately enumerated so hosts cannot invent inconsistent captions for
/// the shared instrument surface.
pub fn rotary_control_caption(key: &str) -> Option<&'static str> {
    if key == "glide.time" {
        return Some("Glide time");
    }
    if let Some(slot) = super::super::modulation::depth_slot(key)
        && (1..=16).contains(&slot)
    {
        return Some("Depth");
    }
    if let Some(caption) = step_lane_caption(key) {
        return Some(caption);
    }
    match key {
        "macro1" => return Some("Macro 1"),
        "macro2" => return Some("Macro 2"),
        "macro3" => return Some("Macro 3"),
        "macro4" => return Some("Macro 4"),
        "macro5" => return Some("Macro 5"),
        "macro6" => return Some("Macro 6"),
        "macro7" => return Some("Macro 7"),
        "macro8" => return Some("Macro 8"),
        _ => {}
    }
    if let Some(suffix) = key
        .strip_prefix("osc1.")
        .or_else(|| key.strip_prefix("osc2."))
    {
        return match suffix {
            "pos" => Some("Position"),
            "warp.amount" => Some("Warp"),
            "level" => Some("Level"),
            "detune" => Some("Detune"),
            "curve" => Some("Curve"),
            "spread" => Some("Spread"),
            "blend" => Some("Blend"),
            "random" => Some("Random"),
            _ => None,
        };
    }
    if let Some(suffix) = key
        .strip_prefix("filter1.")
        .or_else(|| key.strip_prefix("filter2."))
    {
        return match suffix {
            "cutoff" => Some("Cutoff"),
            "resonance" => Some("Resonance"),
            "drive" => Some("Drive"),
            "vowel" => Some("Vowel"),
            _ => None,
        };
    }
    if let Some(suffix) = key
        .strip_prefix("env1.")
        .or_else(|| key.strip_prefix("env2."))
        .or_else(|| key.strip_prefix("env3."))
    {
        return match suffix {
            "attack" => Some("Attack"),
            "decay" => Some("Decay"),
            "sustain" => Some("Sustain"),
            "release" => Some("Release"),
            "attack_curve" => Some("Attack bend"),
            "decay_curve" => Some("Decay bend"),
            "release_curve" => Some("Release bend"),
            _ => None,
        };
    }
    if let Some(suffix) = key
        .strip_prefix("lfo1.")
        .or_else(|| key.strip_prefix("lfo2."))
        .or_else(|| key.strip_prefix("lfo3."))
        .or_else(|| key.strip_prefix("lfo4."))
    {
        return match suffix {
            "rate" => Some("Free rate"),
            "fine" => Some("Fine"),
            "phase" => Some("Phase"),
            "width" => Some("Width"),
            "delay" => Some("Delay"),
            "fade" => Some("Fade"),
            _ => None,
        };
    }
    None
}

const CAPTION_OFFSET: f32 = 14.;
const READOUT_HEIGHT: f32 = 16.;
const TRACK_INSET: f32 = 2.;
const BODY_INSET: f32 = 7.;
const START_ANGLE: f32 = std::f32::consts::PI * 0.75;
const SWEEP_ANGLE: f32 = std::f32::consts::PI * 1.5;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LogicalPoint {
    pub x: f32,
    pub y: f32,
}

impl LogicalPoint {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct LogicalRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LogicalRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn right(self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(self) -> f32 {
        self.y + self.height
    }

    pub fn center(self) -> LogicalPoint {
        LogicalPoint::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }

    pub fn contains(self, point: LogicalPoint) -> bool {
        point.x >= self.x
            && point.x <= self.right()
            && point.y >= self.y
            && point.y <= self.bottom()
    }

    fn finite(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct CircleGeometry {
    pub center: LogicalPoint,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LineGeometry {
    pub start: LogicalPoint,
    pub end: LogicalPoint,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ArcGeometry {
    pub center: LogicalPoint,
    pub radius: f32,
    /// Radians in the logical y-down coordinate system.
    pub start_angle: f32,
    /// Radians in the logical y-down coordinate system.
    pub end_angle: f32,
    pub line_width: f32,
    /// Deterministic polyline for hosts that do not have native arc output.
    pub points: Vec<LogicalPoint>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlPaint {
    pub track_arc: ArcGeometry,
    /// None at exact zero travel, matching the shared editor's paint omission.
    pub value_arc: Option<ArcGeometry>,
    pub shadow: CircleGeometry,
    pub body: CircleGeometry,
    pub indicator: LineGeometry,
    /// Square focus geometry around the rotary body when focused.
    pub focus_rect: Option<LogicalRect>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlText {
    pub caption: String,
    /// Center-top text anchor in logical points.
    pub caption_position: LogicalPoint,
    pub caption_font_size: f32,
    pub value: String,
    /// Center-center text anchor in logical points.
    pub value_position: LogicalPoint,
    pub value_font_size: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlAccessibility {
    pub role: Role,
    pub label: String,
    pub value: String,
    pub help: String,
    pub numeric_value: f64,
    pub numeric_minimum: f64,
    pub numeric_maximum: f64,
    pub numeric_step: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlLayout {
    /// Full logical bounds allocated by the host.
    pub bounds: LogicalRect,
    /// Primary mouse/touch hit region for press, drag and keyboard focus.
    pub hit_region: LogicalRect,
    /// Square hit region useful for hosts that distinguish rotary dragging
    /// from exact value entry in the readout.
    pub rotary_hit_region: LogicalRect,
    pub readout_rect: LogicalRect,
    pub caption_position: LogicalPoint,
    pub center: LogicalPoint,
    pub diameter: f32,
    pub start_angle: f32,
    pub sweep_angle: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ScalarGestureVisualState {
    Idle,
    Active,
}

/// Deterministic logical flow layout for a row-major group of rotary controls.
/// Coordinates are relative to the host-allocated flow origin; the host owns
/// scrolling, centering and physical scaling. If the available width is below
/// one control, the layout still emits one minimum-width column and the host
/// should scroll horizontally rather than shrinking the hit target.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlFlowLayout {
    pub compact: bool,
    pub columns: usize,
    pub rows: usize,
    pub spacing: f32,
    pub required_width: f32,
    pub required_height: f32,
    pub bounds: Vec<LogicalRect>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryPlayableControlLayout {
    pub key: &'static str,
    pub bounds: LogicalRect,
    /// Canonical mixed-case section caption. Hosts decide whether to paint it
    /// uppercase, but must not invent a different grouping.
    pub section_caption: &'static str,
    /// Center-center logical anchor for the section caption.
    pub section_position: LogicalPoint,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryPlayableFlowLayout {
    /// Underlying control-only flow before section-label strips are inserted.
    pub flow: RotaryControlFlowLayout,
    pub required_width: f32,
    /// Flow height plus one section-label strip below every row.
    pub required_height: f32,
    pub section_label_height: f32,
    /// Bounds and canonical section metadata in `ROTARY_HOST_BACKED_KEYS`
    /// order. Coordinates are relative to `(0, 0)`; hosts own centering,
    /// scrolling and physical scale.
    pub controls: Vec<RotaryPlayableControlLayout>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlView {
    pub key: String,
    pub normalized: f64,
    pub layout: RotaryControlLayout,
    pub paint: RotaryControlPaint,
    pub text: RotaryControlText,
    pub accessibility: RotaryControlAccessibility,
    pub gesture: ScalarGestureVisualState,
}

/// Backward-compatible name for the first exported rotary scalar view.
pub type Osc1PositionView = RotaryControlView;

fn angled(center: LogicalPoint, angle: f32, radius: f32) -> LogicalPoint {
    LogicalPoint::new(
        center.x + angle.cos() * radius,
        center.y + angle.sin() * radius,
    )
}

fn arc(center: LogicalPoint, radius: f32, start: f32, end: f32, width: f32) -> ArcGeometry {
    let segments = ((end - start).abs() / 0.08).ceil().max(2.) as usize;
    let points = (0..=segments)
        .map(|index| {
            let angle = start + (end - start) * index as f32 / segments as f32;
            angled(center, angle, radius)
        })
        .collect();
    ArcGeometry {
        center,
        radius,
        start_angle: start,
        end_angle: end,
        line_width: width,
        points,
    }
}

/// Resolve deterministic rotary layout inside host-allocated logical bounds.
/// The rotary diameter is bounded by width and by the vertical space remaining
/// after caption/readout reserves, matching the shared production editor.
pub fn rotary_control_layout(bounds: LogicalRect) -> Result<RotaryControlLayout, String> {
    if !bounds.finite() || bounds.width <= 0. || bounds.height <= 0. {
        return Err("Forge rotary control bounds must be finite and positive".into());
    }
    let diameter = bounds.width.min((bounds.height - 34.).max(0.));
    if diameter < 1. {
        return Err("Forge rotary control bounds leave no rotary body".into());
    }
    let center = LogicalPoint::new(
        bounds.x + bounds.width * 0.5,
        bounds.y + CAPTION_OFFSET + diameter * 0.5,
    );
    let rotary_hit_region = LogicalRect::new(
        center.x - diameter * 0.5,
        center.y - diameter * 0.5,
        diameter,
        diameter,
    );
    let readout_rect = LogicalRect::new(
        bounds.x,
        bounds.bottom() - READOUT_HEIGHT,
        bounds.width,
        READOUT_HEIGHT,
    );
    Ok(RotaryControlLayout {
        bounds,
        hit_region: bounds,
        rotary_hit_region,
        readout_rect,
        caption_position: LogicalPoint::new(bounds.x + bounds.width * 0.5, bounds.y),
        center,
        diameter,
        start_angle: START_ANGLE,
        sweep_angle: SWEEP_ANGLE,
    })
}

/// Resolve a deterministic row-major logical flow for independent rotary
/// controls. `available_width` is in logical points. The result is relative to
/// `(0, 0)`; hosts may offset it, center it, or scroll it as a group.
pub fn rotary_control_flow_layout(
    available_width: f32,
    control_count: usize,
    compact: bool,
) -> Result<RotaryControlFlowLayout, String> {
    if !available_width.is_finite() || available_width <= 0. || control_count == 0 {
        return Err(
            "Forge rotary flow requires finite positive width and at least one control".into(),
        );
    }
    let size = if compact {
        ROTARY_CONTROL_COMPACT_SIZE
    } else {
        ROTARY_CONTROL_EXPANDED_SIZE
    };
    let spacing = ROTARY_CONTROL_FLOW_SPACING;
    let columns = ((available_width + spacing) / (size.width + spacing))
        .floor()
        .max(1.) as usize;
    let columns = columns.min(control_count);
    let rows = control_count.div_ceil(columns);
    let required_width = columns as f32 * size.width + columns.saturating_sub(1) as f32 * spacing;
    let required_height = rows as f32 * size.height + rows.saturating_sub(1) as f32 * spacing;
    let bounds = (0..control_count)
        .map(|index| {
            let column = index % columns;
            let row = index / columns;
            LogicalRect::new(
                column as f32 * (size.width + spacing),
                row as f32 * (size.height + spacing),
                size.width,
                size.height,
            )
        })
        .collect();
    Ok(RotaryControlFlowLayout {
        compact,
        columns,
        rows,
        spacing,
        required_width,
        required_height,
        bounds,
    })
}

/// Canonical section caption for one production rotary scalar key.
pub fn rotary_control_section_caption(key: &str) -> Option<&'static str> {
    control_section(key).map(|section| section.title())
}

/// Resolve the canonical seven-control playable rotary surface, including the
/// section-label strip inserted below each row. The result is relative to
/// `(0, 0)`; hosts may offset, center or scroll it as a group. Embedded
/// consumers should normally use [`rotary_playable_flow_layout_auto`] so compact
/// versus expanded remains a shared sizing policy.
pub fn rotary_playable_flow_layout(
    available_width: f32,
    compact: bool,
) -> Result<RotaryPlayableFlowLayout, String> {
    let flow = rotary_control_flow_layout(available_width, ROTARY_HOST_BACKED_KEYS.len(), compact)?;
    let mut controls = Vec::with_capacity(flow.bounds.len());
    for (index, (key, bounds)) in ROTARY_HOST_BACKED_KEYS
        .iter()
        .copied()
        .zip(flow.bounds.iter().copied())
        .enumerate()
    {
        let row = index / flow.columns;
        let bounds = LogicalRect::new(
            bounds.x,
            bounds.y + row as f32 * ROTARY_SECTION_LABEL_HEIGHT,
            bounds.width,
            bounds.height,
        );
        controls.push(RotaryPlayableControlLayout {
            key,
            bounds,
            section_caption: rotary_control_section_caption(key)
                .ok_or_else(|| format!("missing canonical rotary section for {key}"))?,
            section_position: LogicalPoint::new(
                bounds.center().x,
                bounds.bottom() + ROTARY_SECTION_LABEL_HEIGHT * 0.5,
            ),
        });
    }
    Ok(RotaryPlayableFlowLayout {
        required_width: flow.required_width,
        required_height: flow.required_height + flow.rows as f32 * ROTARY_SECTION_LABEL_HEIGHT,
        section_label_height: ROTARY_SECTION_LABEL_HEIGHT,
        flow,
        controls,
    })
}

/// Resolve the canonical playable surface with the shared compact/expanded
/// sizing policy. Expanded controls are selected only when they remain in one
/// row and fit the host's logical width and height; otherwise the compact
/// surface is used. Centering and scrolling remain host-owned.
pub fn rotary_playable_flow_layout_auto(
    available_width: f32,
    available_height: f32,
) -> Result<RotaryPlayableFlowLayout, String> {
    if !available_height.is_finite() || available_height <= 0. {
        return Err("Forge playable rotary flow requires finite positive height".into());
    }
    let expanded = rotary_playable_flow_layout(available_width, false)?;
    let use_expanded = expanded.flow.rows == 1
        && expanded.required_width <= available_width
        && expanded.required_height <= available_height;
    if use_expanded {
        Ok(expanded)
    } else {
        rotary_playable_flow_layout(available_width, true)
    }
}

/// Construct the complete logical view for one continuous production rotary
/// scalar control. `snapshot` must bind a canonical linear/log control whose
/// key has a shared production caption. Hosts rebind the snapshot after
/// canonical revision changes. `focused` only affects focus paint and
/// `gesture` only affects pressed/active paint state. Text is physical-unit
/// canonical readout, while numeric accessibility remains normalized `0..=1`.
pub fn rotary_control_view(
    bounds: LogicalRect,
    snapshot: &ScalarSnapshot,
    focused: bool,
    gesture: ScalarGestureVisualState,
) -> Result<RotaryControlView, String> {
    let control = snapshot.control();
    if !matches!(control.descriptor().taper, Taper::Linear | Taper::Log) {
        return Err(format!(
            "rotary_control_view requires a continuous Forge scalar, got {}",
            control.key()
        ));
    }
    let caption = rotary_control_caption(control.key()).ok_or_else(|| {
        format!(
            "rotary_control_view has no production caption for {}",
            control.key()
        )
    })?;
    if bounds.width < ROTARY_CONTROL_MINIMUM_SIZE.width
        || bounds.height < ROTARY_CONTROL_MINIMUM_SIZE.height
    {
        return Err(format!(
            "rotary_control_view requires at least {}x{} logical points",
            ROTARY_CONTROL_MINIMUM_SIZE.width, ROTARY_CONTROL_MINIMUM_SIZE.height
        ));
    }
    let layout = rotary_control_layout(bounds)?;
    let normalized = control.normalized().clamp(0., 1.);
    let track_radius = layout.diameter * 0.5 - TRACK_INSET;
    let body_radius = layout.diameter * 0.5 - BODY_INSET;
    let start = layout.start_angle;
    let end = start + layout.sweep_angle * normalized as f32;
    let value_arc =
        ((end - start).abs() > 0.01).then(|| arc(layout.center, track_radius, start, end, 3.));
    let indicator_angle = end;
    let view = RotaryControlView {
        key: control.key().to_owned(),
        normalized,
        paint: RotaryControlPaint {
            track_arc: arc(
                layout.center,
                track_radius,
                start,
                start + layout.sweep_angle,
                3.,
            ),
            value_arc,
            shadow: CircleGeometry {
                center: LogicalPoint::new(layout.center.x, layout.center.y + 1.5),
                radius: body_radius,
            },
            body: CircleGeometry {
                center: layout.center,
                radius: body_radius,
            },
            indicator: LineGeometry {
                start: angled(layout.center, indicator_angle, body_radius * 0.35),
                end: angled(layout.center, indicator_angle, body_radius - 2.),
                width: 2.,
            },
            focus_rect: focused.then_some(layout.rotary_hit_region),
        },
        text: RotaryControlText {
            caption: caption.to_owned(),
            caption_position: layout.caption_position,
            caption_font_size: 11.,
            value: control.readout(),
            value_position: layout.readout_rect.center(),
            value_font_size: 11.,
        },
        accessibility: RotaryControlAccessibility {
            role: control.role(),
            label: control.accessibility_label(caption),
            value: control.accessibility_value(),
            help: control.accessibility_help().to_owned(),
            numeric_value: normalized,
            numeric_minimum: 0.,
            numeric_maximum: 1.,
            numeric_step: control.normalized_step(),
        },
        gesture,
        layout,
    };
    Ok(view)
}

/// Construct the complete logical view for the production oscillator-one
/// table-position control. This is the stable A1.1 entry point over the
/// generic rotary scalar implementation.
pub fn osc1_position_view(
    bounds: LogicalRect,
    snapshot: &ScalarSnapshot,
    focused: bool,
    gesture: ScalarGestureVisualState,
) -> Result<Osc1PositionView, String> {
    let key = snapshot.control().key();
    if key != OSC1_POSITION_KEY {
        return Err(format!(
            "osc1_position_view requires {OSC1_POSITION_KEY}, got {key}"
        ));
    }
    rotary_control_view(bounds, snapshot, focused, gesture)
}

/// Primary hit test for a rotary scalar control in logical points.
pub fn rotary_control_hit(layout: &RotaryControlLayout, point: LogicalPoint) -> bool {
    layout.hit_region.contains(point)
}

/// Backward-compatible oscillator-position hit-test entry point.
pub fn osc1_position_hit(layout: &RotaryControlLayout, point: LogicalPoint) -> bool {
    rotary_control_hit(layout, point)
}

/// Begin a canonical transaction for a continuous production rotary scalar
/// control. Discrete, unknown and non-production continuous keys return
/// `None`; hosts should use their appropriate control path instead.
pub fn rotary_control_begin(draft: &Draft, key: &str) -> Option<ScalarTransaction> {
    let descriptor = V1::get(key)?;
    (matches!(descriptor.taper, Taper::Linear | Taper::Log)
        && rotary_control_caption(key).is_some())
    .then(|| ScalarTransaction::begin(draft, key))
    .flatten()
}

fn require_continuous(transaction: &ScalarTransaction, operation: &str) -> Result<(), String> {
    if matches!(
        transaction.control().descriptor().taper,
        Taper::Linear | Taper::Log
    ) && rotary_control_caption(transaction.control().key()).is_some()
    {
        Ok(())
    } else {
        Err(format!(
            "{operation} requires a production continuous Forge rotary transaction"
        ))
    }
}

/// Apply cumulative logical-point drag travel since gesture start. Right or
/// upward travel is positive, the dominant axis wins, and fine mode is one
/// tenth sensitivity. The canonical baseline captured at transaction start is
/// retained, so exact reversal restores the original wire representation.
pub fn rotary_control_drag(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    cumulative_dx: f32,
    cumulative_dy: f32,
    fine: bool,
) -> Result<bool, String> {
    require_continuous(transaction, "rotary_control_drag")?;
    let delta = knob_position_delta(cumulative_dx, cumulative_dy, fine)
        .ok_or("Unsupported Forge gesture")?;
    transaction.change(
        draft,
        Gesture::SetPosition(transaction.baseline_normalized() + delta),
    )
}

/// Apply a canonical keyboard, wheel or accessibility step to an open
/// continuous rotary scalar transaction.
pub fn rotary_control_step(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    steps: f64,
    fine: bool,
) -> Result<bool, String> {
    require_continuous(transaction, "rotary_control_step")?;
    transaction.change(draft, transaction.control().step_gesture(steps, fine))
}

/// Apply canonical reset input to an open continuous rotary scalar transaction.
pub fn rotary_control_reset(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
) -> Result<bool, String> {
    require_continuous(transaction, "rotary_control_reset")?;
    transaction.change(draft, Gesture::Reset)
}

/// Apply canonical typed physical-unit input to an open continuous rotary
/// scalar transaction.
pub fn rotary_control_type(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    text: &str,
) -> Result<bool, String> {
    require_continuous(transaction, "rotary_control_type")?;
    transaction.change(draft, Gesture::Type(text.to_owned()))
}

fn require_osc1(transaction: &ScalarTransaction, operation: &str) -> Result<(), String> {
    if transaction.control().key() == OSC1_POSITION_KEY {
        Ok(())
    } else {
        Err(format!("{operation} requires an osc1.pos transaction"))
    }
}

/// Begin a canonical oscillator-position transaction.
pub fn osc1_position_begin(draft: &Draft) -> Option<ScalarTransaction> {
    rotary_control_begin(draft, OSC1_POSITION_KEY)
}

/// Backward-compatible oscillator-position drag entry point.
pub fn osc1_position_drag(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    cumulative_dx: f32,
    cumulative_dy: f32,
    fine: bool,
) -> Result<bool, String> {
    require_osc1(transaction, "osc1_position_drag")?;
    rotary_control_drag(transaction, draft, cumulative_dx, cumulative_dy, fine)
}

/// Backward-compatible oscillator-position step entry point.
pub fn osc1_position_step(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    steps: f64,
    fine: bool,
) -> Result<bool, String> {
    require_osc1(transaction, "osc1_position_step")?;
    rotary_control_step(transaction, draft, steps, fine)
}

/// Backward-compatible oscillator-position reset entry point.
pub fn osc1_position_reset(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
) -> Result<bool, String> {
    require_osc1(transaction, "osc1_position_reset")?;
    rotary_control_reset(transaction, draft)
}

/// Backward-compatible oscillator-position typed-input entry point.
pub fn osc1_position_type(
    transaction: &mut ScalarTransaction,
    draft: &mut Draft,
    text: &str,
) -> Result<bool, String> {
    require_osc1(transaction, "osc1_position_type")?;
    rotary_control_type(transaction, draft, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forge::{Draft, Target};
    use rizz_core::{DeviceId, TrackId};
    use serde_json::json;

    fn draft() -> Draft {
        Draft::new(
            Target {
                track: TrackId::new(),
                slot: DeviceId::new(),
                revision: 1,
            },
            json!({"version":1,"set":{"osc1.pos":0.5},"route":[]}),
        )
        .unwrap()
    }

    #[test]
    fn osc1_view_is_deterministic_logical_geometry() {
        let d = draft();
        let snapshot = ScalarSnapshot::bind(&d, OSC1_POSITION_KEY).unwrap();
        let bounds = LogicalRect::new(10., 20., 60., 94.);
        let a =
            osc1_position_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle).unwrap();
        let b =
            osc1_position_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.layout.center, LogicalPoint::new(40., 64.));
        assert_eq!(a.text.caption, "Position");
        assert_eq!(a.text.value, "0.500");
        assert_eq!(a.accessibility.label, "Position · osc1.pos");
        assert!(osc1_position_hit(&a.layout, LogicalPoint::new(40., 64.)));
        assert!(a.paint.focus_rect.is_some());
    }

    #[test]
    fn osc1_layout_is_scale_independent_logical_geometry() {
        let d = draft();
        let snapshot = ScalarSnapshot::bind(&d, OSC1_POSITION_KEY).unwrap();
        let logical = LogicalRect::new(0., 0., 60., 94.);
        let unit =
            osc1_position_view(logical, &snapshot, false, ScalarGestureVisualState::Idle).unwrap();
        let nonunit =
            osc1_position_view(logical, &snapshot, false, ScalarGestureVisualState::Idle).unwrap();
        assert_eq!(unit.layout, nonunit.layout);
        assert_eq!(OSC1_POSITION_PREFERRED_SIZE.width, 60.);
        let minimum = rotary_control_layout(LogicalRect::new(
            0.,
            0.,
            OSC1_POSITION_MINIMUM_SIZE.width,
            OSC1_POSITION_MINIMUM_SIZE.height,
        ))
        .unwrap();
        assert_eq!(minimum.diameter, 56.);
        assert_eq!(minimum.hit_region.width, OSC1_POSITION_MINIMUM_SIZE.width);
    }

    #[test]
    fn rotary_input_modifiers_separate_fine_from_host_reserved_chords() {
        assert_eq!(
            rotary_input_modifiers(true, false, false, false),
            RotaryInputModifiers {
                fine: true,
                host_reserved: false,
            }
        );
        for (control, alternate, command) in [
            (true, false, false),
            (false, true, false),
            (false, false, true),
            (true, true, true),
        ] {
            assert_eq!(
                rotary_input_modifiers(false, control, alternate, command),
                RotaryInputModifiers {
                    fine: false,
                    host_reserved: true,
                }
            );
        }
    }

    #[test]
    fn production_rotary_captions_cover_all_continuous_keys() {
        for descriptor in rizz_dsp::forge::params::DESCRIPTORS.iter() {
            let key = descriptor.key;
            if matches!(descriptor.taper, Taper::Linear | Taper::Log) {
                assert!(
                    rotary_control_caption(key).is_some(),
                    "missing caption for {key}"
                );
            }
        }
        for key in ROTARY_HOST_BACKED_KEYS {
            assert!(rotary_control_caption(key).is_some(), "missing {key}");
        }
        assert_eq!(rotary_control_caption("macro8"), Some("Macro 8"));
        assert_eq!(
            rotary_control_caption("env2.release_curve"),
            Some("Release bend")
        );
        assert_eq!(rotary_control_caption("lfo4.rate"), Some("Free rate"));
        assert_eq!(rotary_control_caption("lfo1.step.1.value"), Some("Step 1"));
        assert_eq!(
            rotary_control_caption("lfo4.step.32.glide"),
            Some("Glide 32")
        );
        assert_eq!(rotary_control_caption("matrix.1.depth"), Some("Depth"));
        assert_eq!(rotary_control_caption("matrix.17.depth"), None);
    }

    #[test]
    fn generic_rotary_scalar_supports_log_controls_and_rejects_discrete_keys() {
        let mut d = draft();
        d.set_plain("filter1.cutoff", 1000.).unwrap();
        let snapshot = ScalarSnapshot::bind(&d, "filter1.cutoff").unwrap();
        let bounds = LogicalRect::new(0., 0., 68., 102.);
        let view =
            rotary_control_view(bounds, &snapshot, true, ScalarGestureVisualState::Idle).unwrap();
        assert_eq!(view.text.caption, "Cutoff");
        assert_eq!(view.accessibility.label, "Cutoff · filter1.cutoff");
        assert_eq!(view.layout.diameter, 68.);
        assert_eq!(view.text.value, snapshot.control().readout());
        assert!(rotary_control_hit(&view.layout, view.layout.center));

        let mut transaction = rotary_control_begin(&d, "filter1.cutoff").unwrap();
        assert!(rotary_control_type(&mut transaction, &mut d, "4000").unwrap());
        assert_eq!(
            transaction.commit(&mut d).unwrap(),
            super::super::ScalarGestureEnd::Commit { changed: true }
        );
        assert!((d.plain("filter1.cutoff").unwrap() - 4000.).abs() < 1e-6);
        assert!(rotary_control_begin(&d, "filter1.mode").is_none());
        let envelope_snapshot = ScalarSnapshot::bind(&d, "env1.attack").unwrap();
        let envelope = rotary_control_view(
            bounds,
            &envelope_snapshot,
            false,
            ScalarGestureVisualState::Idle,
        )
        .unwrap();
        assert_eq!(envelope.text.caption, "Attack");
        assert_eq!(envelope.accessibility.label, "Attack · env1.attack");

        let mut macro_transaction = rotary_control_begin(&d, "macro1").unwrap();
        assert!(rotary_control_type(&mut macro_transaction, &mut d, "0.75").unwrap());
        assert_eq!(
            macro_transaction.commit(&mut d).unwrap(),
            super::super::ScalarGestureEnd::Commit { changed: true }
        );
        assert_eq!(d.value("macro1"), Some(json!(0.75)));
    }

    #[test]
    fn playable_flow_layout_adds_canonical_section_strips() {
        let compact = rotary_playable_flow_layout(300., true).unwrap();
        assert_eq!(compact.flow.columns, 4);
        assert_eq!(compact.flow.rows, 2);
        assert_eq!(compact.required_width, 264.);
        assert_eq!(compact.required_height, 220.);
        assert_eq!(compact.controls.len(), ROTARY_HOST_BACKED_KEYS.len());
        assert_eq!(compact.controls[0].key, "filter1.cutoff");
        assert_eq!(compact.controls[0].section_caption, "Filter 1");
        assert_eq!(
            compact.controls[0].bounds,
            LogicalRect::new(0., 0., 60., 94.)
        );
        assert_eq!(
            compact.controls[0].section_position,
            LogicalPoint::new(30., 100.)
        );
        assert_eq!(compact.controls[2].section_caption, "Osc 1");
        assert_eq!(
            compact.controls[4].bounds,
            LogicalRect::new(0., 114., 60., 94.)
        );
        assert_eq!(
            compact.controls[4].section_position,
            LogicalPoint::new(30., 214.)
        );
        assert_eq!(compact.controls[6].section_caption, "Voice");

        let expanded = rotary_playable_flow_layout(1280., false).unwrap();
        assert_eq!(expanded.flow.rows, 1);
        assert_eq!(expanded.required_width, 580.);
        assert_eq!(expanded.required_height, 122.);

        let automatic_wide = rotary_playable_flow_layout_auto(600., 448.).unwrap();
        assert!(!automatic_wide.flow.compact);
        assert_eq!(automatic_wide.flow.rows, 1);
        let automatic_short = rotary_playable_flow_layout_auto(600., 110.).unwrap();
        assert!(automatic_short.flow.compact);
        let automatic_narrow = rotary_playable_flow_layout_auto(300., 448.).unwrap();
        assert!(automatic_narrow.flow.compact);
        assert!(rotary_playable_flow_layout_auto(300., 0.).is_err());
        assert!(rotary_playable_flow_layout(0., true).is_err());
    }

    #[test]
    fn matrix_depth_cancellation_restores_implicit_route_representation() {
        let mut d = draft();
        d.route(
            1,
            Some(json!({"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.32})),
        )
        .unwrap();
        assert!(d.patch()["set"].get("matrix.1.depth").is_none());
        assert!((d.plain("matrix.1.depth").unwrap() - 0.32).abs() < 1e-9);

        let mut transaction = rotary_control_begin(&d, "matrix.1.depth").unwrap();
        assert!(rotary_control_type(&mut transaction, &mut d, "0.6").unwrap());
        assert!((d.plain("matrix.1.depth").unwrap() - 0.6).abs() < 1e-9);
        assert!(d.patch()["set"].get("matrix.1.depth").is_some());
        let end = transaction.cancel(&mut d).unwrap();
        assert!(matches!(
            end,
            super::super::ScalarGestureEnd::Cancel { restored: true }
        ));
        assert!(d.patch()["set"].get("matrix.1.depth").is_none());
        assert!((d.plain("matrix.1.depth").unwrap() - 0.32).abs() < 1e-9);
    }

    #[test]
    fn drag_input_reanchors_fine_and_host_reserved_travel_without_jumps() {
        let mut d = draft();
        let mut transaction = osc1_position_begin(&d).unwrap();
        let plain = rotary_input_modifiers(false, false, false, false);
        let fine = rotary_input_modifiers(true, false, false, false);
        let reserved = rotary_input_modifiers(false, true, false, false);
        let mut drag = rotary_control_drag_begin(&transaction, plain);
        let position = |d: &Draft| d.value(OSC1_POSITION_KEY).unwrap().as_f64().unwrap();

        assert!(
            rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 18., 0., plain).unwrap()
        );
        assert!((position(&d) - 0.6).abs() < 1e-9);

        assert!(
            !rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 18., 0., fine).unwrap()
        );
        assert!((position(&d) - 0.6).abs() < 1e-9);
        assert!(
            rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 36., 0., fine).unwrap()
        );
        assert!((position(&d) - 0.61).abs() < 1e-9);

        assert!(
            !rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 72., 0., reserved)
                .unwrap()
        );
        assert!((position(&d) - 0.61).abs() < 1e-9);
        assert!(
            !rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 72., 0., plain)
                .unwrap()
        );
        assert!((position(&d) - 0.61).abs() < 1e-9);
        assert!(
            rotary_control_drag_input(&mut drag, &mut transaction, &mut d, 90., 0., plain).unwrap()
        );
        assert!((position(&d) - 0.71).abs() < 1e-9);

        assert!(matches!(
            transaction.cancel(&mut d).unwrap(),
            super::super::ScalarGestureEnd::Cancel { restored: true }
        ));
        assert!((position(&d) - 0.5).abs() < 1e-9);
    }

    #[test]
    fn osc1_transaction_drag_fine_reset_cancel_and_stale_validation() {
        let mut d = draft();
        let mut transaction = osc1_position_begin(&d).unwrap();
        assert!(osc1_position_drag(&mut transaction, &mut d, 18., 0., false).unwrap());
        assert!((d.value(OSC1_POSITION_KEY).unwrap().as_f64().unwrap() - 0.6).abs() < 1e-9);
        assert!(osc1_position_drag(&mut transaction, &mut d, -180., 0., true).unwrap());
        assert!((d.value(OSC1_POSITION_KEY).unwrap().as_f64().unwrap() - 0.4).abs() < 1e-9);
        assert!(osc1_position_reset(&mut transaction, &mut d).unwrap());
        assert_eq!(d.value(OSC1_POSITION_KEY), Some(json!(0.)));
        let end = transaction.cancel(&mut d).unwrap();
        assert!(matches!(
            end,
            super::super::ScalarGestureEnd::Cancel { restored: true }
        ));
        assert_eq!(d.value(OSC1_POSITION_KEY), Some(json!(0.5)));

        let transaction = osc1_position_begin(&d).unwrap();
        d.set_plain(OSC1_POSITION_KEY, 0.7).unwrap();
        assert!(transaction.validate(&d).is_err());
    }
}
