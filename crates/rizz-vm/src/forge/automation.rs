//! Host-neutral Forge automation lane editing semantics.
//!
//! Forge lane values are plain physical values bounded by the canonical
//! parameter descriptors. Hosts own their timeline viewport, undo stack,
//! document commit/print operation and playback compilation; this module only
//! validates editable lanes, formats values with their canonical units,
//! describes curve segments accessibly and applies discrete edit operations
//! transactionally. It does not compile or render audio.
use rizz_core::time::{PPQ, TICKS_PER_BAR};
use rizz_dsp::forge::params::{Descriptor, V1};
use serde::{Deserialize, Serialize};

use super::control::{parse_plain, readout};

pub const MAX_POINTS: usize = 4096;
pub const MAX_TICK: i64 = 1_000_000_000;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeAutomationShape {
    Step,
    #[default]
    Linear,
    Curved,
}

impl ForgeAutomationShape {
    pub fn label(self) -> &'static str {
        match self {
            Self::Step => "Step",
            Self::Linear => "Linear",
            Self::Curved => "Curved",
        }
    }

    pub fn segment_text(self) -> &'static str {
        match self {
            Self::Step => "holds this value until the next point",
            Self::Linear => "moves in a straight line to the next point",
            Self::Curved => "eases smoothly toward the next point",
        }
    }

    pub fn is_discrete_hold(self) -> bool {
        self == Self::Step
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeAutomationShapeChoiceView {
    pub shape: ForgeAutomationShape,
    pub label: &'static str,
    pub segment_text: &'static str,
    pub discrete_hold: bool,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

pub fn forge_automation_shape_choices() -> [ForgeAutomationShapeChoiceView; 3] {
    [
        ForgeAutomationShape::Step,
        ForgeAutomationShape::Linear,
        ForgeAutomationShape::Curved,
    ]
    .map(|shape| {
        let discrete_hold = shape.is_discrete_hold();
        let accessibility_label = if discrete_hold {
            format!("{} curve · discrete hold", shape.label())
        } else {
            format!("{} curve", shape.label())
        };
        ForgeAutomationShapeChoiceView {
            shape,
            label: shape.label(),
            segment_text: shape.segment_text(),
            discrete_hold,
            accessibility_help: format!(
                "{}. The shape controls only the segment leaving the selected point.",
                shape.segment_text()
            ),
            accessibility_label,
        }
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ForgeAutomationPoint {
    pub tick: i64,
    /// Plain physical value in the target descriptor's units.
    pub value: f64,
    /// Shape of the segment leaving this point.
    pub shape: ForgeAutomationShape,
}

/// Resolve a canonical Forge automation destination. Accepts either the
/// registry key (`filter1.cutoff`) or serialized lane address
/// (`forge.filter1.cutoff`). Only the seven live continuous destinations are
/// editable automation targets; other continuous patch keys and all discrete
/// structural keys are rejected.
pub fn forge_automation_target(key: &str) -> Option<&'static Descriptor> {
    let key = key.strip_prefix("forge.").unwrap_or(key);
    V1::destination(key).and_then(|_| V1::get(key))
}

pub fn serialized_forge_target(key: &str) -> Option<String> {
    forge_automation_target(key).map(|d| format!("forge.{}", d.key))
}

fn validate_point(d: &Descriptor, point: ForgeAutomationPoint) -> Result<(), String> {
    if !(0..=MAX_TICK).contains(&point.tick) {
        return Err(format!(
            "Automation point tick {} is outside 0..={MAX_TICK}",
            point.tick
        ));
    }
    if !point.value.is_finite() || !(f64::from(d.min)..=f64::from(d.max)).contains(&point.value) {
        return Err(format!(
            "Automation value {} is outside {} range {}..={} {}",
            point.value, d.key, d.min, d.max, d.unit
        ));
    }
    Ok(())
}

/// Validate an editable point sequence. Empty means no lane yet; a persisted
/// lane must still contain at least one point and hosts remove empty lanes.
pub fn validate_editable_points(
    d: &Descriptor,
    points: &[ForgeAutomationPoint],
) -> Result<(), String> {
    if points.len() > MAX_POINTS {
        return Err(format!(
            "Forge automation lane is full at {MAX_POINTS} points"
        ));
    }
    for point in points {
        validate_point(d, *point)?;
    }
    if points.windows(2).any(|w| w[0].tick >= w[1].tick) {
        return Err("Forge automation points must have strictly increasing ticks".into());
    }
    Ok(())
}

pub fn format_automation_value(d: &Descriptor, value: f64) -> Result<String, String> {
    if !(f64::from(d.min)..=f64::from(d.max)).contains(&value) {
        return Err(format!("Outside control range: {}", d.key));
    }
    let normalized = d
        .normalize(value)
        .ok_or_else(|| format!("Outside control range: {}", d.key))?;
    Ok(readout(d, &serde_json::json!(normalized)))
}

/// Parse editable point text with the same physical units, scaled Hz/ms and
/// localized decimal handling as the shared scalar controls.
pub fn parse_automation_value(d: &Descriptor, text: &str) -> Result<f64, String> {
    parse_plain(d, text)
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeAutomationEdit {
    UpsertPoint(ForgeAutomationPoint),
    MovePoint {
        from_tick: i64,
        point: ForgeAutomationPoint,
    },
    DeletePoint {
        tick: i64,
    },
    SetPointShape {
        tick: i64,
        shape: ForgeAutomationShape,
    },
    ClearLane,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ForgeAutomationEditKind {
    InsertPoint,
    ReplacePoint,
    MovePoint,
    DeletePoint,
    SetPointShape,
    ClearLane,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeAutomationEditResult {
    pub points: Vec<ForgeAutomationPoint>,
    pub kind: ForgeAutomationEditKind,
    pub changed: bool,
    pub summary: String,
    pub accessibility_text: String,
}

fn point_brief(d: &Descriptor, point: ForgeAutomationPoint) -> String {
    let value = format_automation_value(d, point.value)
        .unwrap_or_else(|_| format!("{} {}", point.value, d.unit));
    format!("tick {} · {} · {}", point.tick, value, point.shape.label())
}

/// Apply one discrete edit transactionally. The input sequence is never
/// mutated; validation failure returns an error with the original lane
/// logically unchanged. Upserting an occupied tick replaces that point, while
/// moving onto a different occupied tick is rejected so a drag cannot silently
/// delete a second point.
pub fn apply_forge_automation_edit(
    d: &Descriptor,
    points: &[ForgeAutomationPoint],
    edit: ForgeAutomationEdit,
) -> Result<ForgeAutomationEditResult, String> {
    validate_editable_points(d, points)?;
    let mut next = points.to_vec();
    let (kind, subject) = match edit {
        ForgeAutomationEdit::UpsertPoint(point) => {
            validate_point(d, point)?;
            let kind = match next.binary_search_by_key(&point.tick, |p| p.tick) {
                Ok(i) => {
                    next[i] = point;
                    ForgeAutomationEditKind::ReplacePoint
                }
                Err(i) => {
                    if next.len() >= MAX_POINTS {
                        return Err("Lane full · remove a point first".into());
                    }
                    next.insert(i, point);
                    ForgeAutomationEditKind::InsertPoint
                }
            };
            (kind, point_brief(d, point))
        }
        ForgeAutomationEdit::MovePoint { from_tick, point } => {
            validate_point(d, point)?;
            let source = next
                .binary_search_by_key(&from_tick, |p| p.tick)
                .map_err(|_| "Move cancelled · original point is unavailable".to_string())?;
            if point.tick != from_tick
                && next
                    .iter()
                    .enumerate()
                    .any(|(i, p)| i != source && p.tick == point.tick)
            {
                return Err(
                    "Move cancelled · another automation point already uses that tick".into(),
                );
            }
            next.remove(source);
            let insert = next
                .binary_search_by_key(&point.tick, |p| p.tick)
                .unwrap_or_else(|i| i);
            next.insert(insert, point);
            (
                ForgeAutomationEditKind::MovePoint,
                format!("tick {from_tick} → {}", point_brief(d, point)),
            )
        }
        ForgeAutomationEdit::DeletePoint { tick } => {
            let i = next
                .binary_search_by_key(&tick, |p| p.tick)
                .map_err(|_| "Delete cancelled · automation point is unavailable".to_string())?;
            let point = next.remove(i);
            (ForgeAutomationEditKind::DeletePoint, point_brief(d, point))
        }
        ForgeAutomationEdit::SetPointShape { tick, shape } => {
            let i = next.binary_search_by_key(&tick, |p| p.tick).map_err(|_| {
                "Curve change cancelled · automation point is unavailable".to_string()
            })?;
            next[i].shape = shape;
            (
                ForgeAutomationEditKind::SetPointShape,
                format!("tick {tick} · {}", shape.label()),
            )
        }
        ForgeAutomationEdit::ClearLane => {
            next.clear();
            (ForgeAutomationEditKind::ClearLane, "all points".into())
        }
    };
    validate_editable_points(d, &next)?;
    let changed = next != points;
    let action = match kind {
        ForgeAutomationEditKind::InsertPoint => "Inserted automation point",
        ForgeAutomationEditKind::ReplacePoint => "Replaced automation point",
        ForgeAutomationEditKind::MovePoint => "Moved automation point",
        ForgeAutomationEditKind::DeletePoint => "Deleted automation point",
        ForgeAutomationEditKind::SetPointShape => "Changed automation curve",
        ForgeAutomationEditKind::ClearLane => "Cleared automation lane",
    };
    let summary = format!("{action} · {subject}");
    Ok(ForgeAutomationEditResult {
        points: next,
        kind,
        changed,
        accessibility_text: summary.clone(),
        summary,
    })
}

/// Tick-domain evaluation of validated editable points. This mirrors the
/// authoring semantics of the engine lane evaluator for display and vector
/// evidence only; playback remains the host/engine's compiled curve.
pub fn evaluate_forge_automation(points: &[ForgeAutomationPoint], at: i64) -> Option<f64> {
    let i = points.partition_point(|p| p.tick <= at);
    let a = points.get(i.saturating_sub(1))?;
    let Some(b) = points.get(i) else {
        return Some(a.value);
    };
    if i == 0 || a.shape == ForgeAutomationShape::Step {
        return Some(a.value);
    }
    let mut t = (at - a.tick) as f64 / (b.tick - a.tick) as f64;
    if a.shape == ForgeAutomationShape::Curved {
        t = t * t * (3. - 2. * t);
    }
    Some(a.value * (1. - t) + b.value * t)
}

/// Left-limit evaluation at a tick. At an exact point this deliberately uses
/// the segment before the point rather than the point's outgoing shape, which
/// is the correct boundary value for a half-open `[start,end)` selection. This
/// is display/vector evidence only; playback remains host/engine owned.
pub fn evaluate_forge_automation_before(points: &[ForgeAutomationPoint], at: i64) -> Option<f64> {
    let i = points.partition_point(|p| p.tick < at);
    if i == 0 {
        return points.first().map(|point| point.value);
    }
    let a = points.get(i - 1)?;
    let Some(b) = points.get(i) else {
        return Some(a.value);
    };
    if a.shape == ForgeAutomationShape::Step {
        return Some(a.value);
    }
    let mut t = (at - a.tick) as f64 / (b.tick - a.tick) as f64;
    if a.shape == ForgeAutomationShape::Curved {
        t = t * t * (3. - 2. * t);
    }
    Some(a.value * (1. - t) + b.value * t)
}

fn automation_duration_text(ticks: i64) -> String {
    if ticks == 0 {
        return "0 ticks".into();
    }
    let mut parts = Vec::new();
    let bars = ticks / TICKS_PER_BAR;
    if bars > 0 {
        parts.push(if bars == 1 {
            "1 bar".to_string()
        } else {
            format!("{bars} bars")
        });
    }
    let beats = ticks % TICKS_PER_BAR / PPQ;
    if beats > 0 {
        parts.push(if beats == 1 {
            "1 beat".to_string()
        } else {
            format!("{beats} beats")
        });
    }
    let part = ticks % PPQ;
    if part != 0 {
        parts.push(format!("{} beat", beat_fraction(part)));
    }
    format!("{} · {ticks} ticks", parts.join(" + "))
}

/// Host-neutral description of a half-open automation time selection
/// `[start_tick,end_tick)`. Point extrema intentionally cover actual selected
/// points only; the pickup value is separate so an empty selection is not
/// misrepresented as editable points. Curve extrema use the attained start and
/// interior point values plus the excluded end left-limit, with explicit
/// attainment flags so hosts do not treat that boundary as selected content.
/// Hosts own selection gestures and any copy/cut/move operations.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeAutomationSelectionView {
    pub target_key: &'static str,
    pub serialized_target: String,
    pub start_tick: i64,
    pub end_tick: i64,
    pub duration_ticks: i64,
    pub duration_beats: f64,
    pub start_text: String,
    pub end_text: String,
    pub duration_text: String,
    pub endpoint_rule_text: &'static str,
    pub start_point_included: bool,
    pub end_point_excluded: bool,
    pub selected_point_count: usize,
    pub first_selected_tick: Option<i64>,
    pub last_selected_tick: Option<i64>,
    pub lane_empty: bool,
    pub empty: bool,
    pub pickup_value: Option<f64>,
    pub pickup_value_text: Option<String>,
    pub empty_pickup: bool,
    pub pickup_text: String,
    pub curve_end_limit_value: Option<f64>,
    pub curve_end_limit_value_text: Option<String>,
    pub curve_min_value: Option<f64>,
    pub curve_max_value: Option<f64>,
    pub curve_min_value_text: Option<String>,
    pub curve_max_value_text: Option<String>,
    pub curve_min_attained: Option<bool>,
    pub curve_max_attained: Option<bool>,
    pub curve_range_text: String,
    pub min_value: Option<f64>,
    pub max_value: Option<f64>,
    pub min_value_text: Option<String>,
    pub max_value_text: Option<String>,
    pub range_text: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// Describe a half-open host automation selection without copying or mutating
/// the lane. A point exactly at `start_tick` is selected; a point exactly at
/// `end_tick` is not. Zero-length selections are valid empty selections so a
/// host cursor/pickup can be described without inventing editable points.
pub fn forge_automation_selection_view(
    key: &str,
    points: &[ForgeAutomationPoint],
    start_tick: i64,
    end_tick: i64,
) -> Result<ForgeAutomationSelectionView, String> {
    let d = forge_automation_target(key)
        .ok_or_else(|| format!("{key} is not a continuous Forge automation destination"))?;
    validate_editable_points(d, points)?;
    for (name, tick) in [("start", start_tick), ("end", end_tick)] {
        if !(0..=MAX_TICK).contains(&tick) {
            return Err(format!(
                "Automation selection {name} tick {tick} is outside 0..={MAX_TICK}"
            ));
        }
    }
    if end_tick < start_tick {
        return Err(format!(
            "Automation selection end tick {end_tick} is before start tick {start_tick}"
        ));
    }
    let selected = points
        .iter()
        .filter(|point| (start_tick..end_tick).contains(&point.tick))
        .copied()
        .collect::<Vec<_>>();
    let selected_point_count = selected.len();
    let start_point_included =
        end_tick > start_tick && points.iter().any(|point| point.tick == start_tick);
    let end_point_excluded = points.iter().any(|point| point.tick == end_tick);
    let pickup_value = evaluate_forge_automation(points, start_tick);
    let pickup_value_text = pickup_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let empty = selected_point_count == 0;
    let empty_pickup = empty && pickup_value.is_some();
    let pickup_text = if points.is_empty() {
        "No pickup · lane has no automation points".into()
    } else if start_point_included {
        format!(
            "Starts on selected point at {}",
            pickup_value_text
                .as_deref()
                .unwrap_or("an unavailable value")
        )
    } else if empty {
        format!(
            "Empty pickup · no selected points; lane value at pickup is {}",
            pickup_value_text.as_deref().unwrap_or("unavailable")
        )
    } else {
        format!(
            "Pickup carries {} into the selection",
            pickup_value_text
                .as_deref()
                .unwrap_or("an unavailable value")
        )
    };
    let mut curve_end_limit_value = None;
    let mut curve_min_value = None;
    let mut curve_max_value = None;
    let mut curve_min_attained = None;
    let mut curve_max_attained = None;
    if !points.is_empty() && end_tick > start_tick {
        curve_end_limit_value = evaluate_forge_automation_before(points, end_tick);
        if let (Some(start_value), Some(end_limit)) = (pickup_value, curve_end_limit_value) {
            let mut minimum = start_value.min(end_limit);
            let mut maximum = start_value.max(end_limit);
            for point in &selected {
                minimum = minimum.min(point.value);
                maximum = maximum.max(point.value);
            }
            let attained = std::iter::once(start_value).chain(selected.iter().map(|p| p.value));
            let mut min_attained = false;
            let mut max_attained = false;
            for value in attained {
                min_attained |= value == minimum;
                max_attained |= value == maximum;
            }
            curve_min_value = Some(minimum);
            curve_max_value = Some(maximum);
            curve_min_attained = Some(min_attained);
            curve_max_attained = Some(max_attained);
        }
    }
    let curve_end_limit_value_text = curve_end_limit_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let curve_min_value_text = curve_min_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let curve_max_value_text = curve_max_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let curve_range_text = match (
        curve_min_value,
        &curve_min_value_text,
        curve_max_value,
        &curve_max_value_text,
        curve_min_attained,
        curve_max_attained,
    ) {
        (Some(min), Some(min_text), Some(max), _, Some(min_attained), _)
            if min == max && min_attained =>
        {
            format!("Automation curve stays exactly {min_text} within the selection")
        }
        (
            Some(_),
            Some(min_text),
            Some(_),
            Some(max_text),
            Some(min_attained),
            Some(max_attained),
        ) => {
            let suffix = match (min_attained, max_attained) {
                (true, true) => "within the selection".to_string(),
                (false, true) => "the lower extent is only the excluded end limit".to_string(),
                (true, false) => "the upper extent is only the excluded end limit".to_string(),
                (false, false) => "both extents are only excluded end limits".to_string(),
            };
            format!("Automation curve spans {min_text} to {max_text}; {suffix}")
        }
        _ => "No automation curve range".into(),
    };

    let mut min_value = None;
    let mut max_value = None;
    for point in &selected {
        min_value = Some(min_value.map_or(point.value, |v: f64| v.min(point.value)));
        max_value = Some(max_value.map_or(point.value, |v: f64| v.max(point.value)));
    }
    let min_value_text = min_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let max_value_text = max_value.map(|value| {
        format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
    });
    let range_text = match (min_value, &min_value_text, max_value, &max_value_text) {
        (Some(min), Some(min_text), Some(max), Some(max_text)) if min == max => {
            format!("Selected point value range is exactly {min_text}")
        }
        (Some(_), Some(min_text), Some(_), Some(max_text)) => {
            format!("Selected point values range from {min_text} to {max_text}")
        }
        _ => "No selected-point range".into(),
    };
    let duration_ticks = end_tick - start_tick;
    let duration_text = automation_duration_text(duration_ticks);
    let start_text = automation_position_text(start_tick);
    let end_text = automation_position_text(end_tick);
    let points_text = match selected_point_count {
        0 => "no selected points".to_string(),
        1 => "1 selected point".to_string(),
        count => format!("{count} selected points"),
    };
    let endpoint_rule_text = "start tick included · end tick excluded";
    let accessibility_label = format!(
        "{} automation selection · {} · {}",
        d.key, duration_text, points_text
    );
    let accessibility_help = format!(
        "Half-open selection from {start_text} to {end_text}; duration {duration_text}. Start tick is included and end tick is excluded. {pickup_text}. {range_text}. {curve_range_text}.",
    );
    Ok(ForgeAutomationSelectionView {
        target_key: d.key,
        serialized_target: format!("forge.{}", d.key),
        start_tick,
        end_tick,
        duration_ticks,
        duration_beats: duration_ticks as f64 / PPQ as f64,
        start_text,
        end_text,
        duration_text,
        endpoint_rule_text,
        start_point_included,
        end_point_excluded,
        selected_point_count,
        first_selected_tick: selected.first().map(|point| point.tick),
        last_selected_tick: selected.last().map(|point| point.tick),
        lane_empty: points.is_empty(),
        empty,
        pickup_value,
        pickup_value_text,
        empty_pickup,
        pickup_text,
        curve_end_limit_value,
        curve_end_limit_value_text,
        curve_min_value,
        curve_max_value,
        curve_min_value_text,
        curve_max_value_text,
        curve_min_attained,
        curve_max_attained,
        curve_range_text,
        min_value,
        max_value,
        min_value_text,
        max_value_text,
        range_text,
        accessibility_label,
        accessibility_help,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeAutomationPointView {
    pub index: usize,
    pub tick: i64,
    pub beats: f64,
    pub time_text: String,
    pub value: f64,
    pub normalized_value: f64,
    pub value_text: String,
    pub shape: ForgeAutomationShape,
    pub shape_text: String,
    pub segment_text: String,
    pub accessibility_label: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ForgeAutomationLaneView {
    pub target_key: &'static str,
    pub serialized_target: String,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub point_count: usize,
    pub empty: bool,
    pub value_axis_text: String,
    pub curve_text: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub points: Vec<ForgeAutomationPointView>,
    pub shape_choices: Vec<ForgeAutomationShapeChoiceView>,
}

pub fn curve_accessibility_help() -> &'static str {
    "Forge automation points use plain physical values. A point's shape controls only the segment leaving that point: Step holds, Linear interpolates directly, and Curved eases smoothly with an ease-in/ease-out curve. Before the first point, the first value holds; after the last point, the last value holds."
}

fn beat_fraction(part: i64) -> String {
    let mut a = part;
    let mut b = PPQ;
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    let gcd = a.max(1);
    format!("{}/{}", part / gcd, PPQ / gcd)
}

/// Exact musician-facing automation position at 960 PPQ in the shared 4/4
/// timeline convention. Ticks are validated as nonnegative before use.
pub fn automation_position_text(tick: i64) -> String {
    let bar = tick / TICKS_PER_BAR + 1;
    let beat = tick % TICKS_PER_BAR / PPQ + 1;
    match tick % PPQ {
        0 => format!("Bar {bar} · Beat {beat}"),
        part => format!("Bar {bar} · Beat {beat} + {}", beat_fraction(part)),
    }
}

fn endpoint_text(d: &Descriptor, value: f64) -> String {
    format_automation_value(d, value).unwrap_or_else(|_| format!("{value:.2} {}", d.unit))
}

pub fn forge_automation_lane_view(
    key: &str,
    points: &[ForgeAutomationPoint],
) -> Result<ForgeAutomationLaneView, String> {
    let d = forge_automation_target(key)
        .ok_or_else(|| format!("{key} is not a continuous Forge automation destination"))?;
    validate_editable_points(d, points)?;
    let point_views = points
        .iter()
        .enumerate()
        .map(|(index, point)| {
            let normalized = d.normalize(point.value).unwrap_or_default();
            let value_text = format_automation_value(d, point.value)
                .unwrap_or_else(|_| format!("{} {}", point.value, d.unit));
            let beats = point.tick as f64 / PPQ as f64;
            let time_text = automation_position_text(point.tick);
            let segment_text = if index + 1 == points.len() {
                format!(
                    "{}; no following point, so the stored shape currently has no segment",
                    point.shape.segment_text()
                )
            } else {
                point.shape.segment_text().into()
            };
            ForgeAutomationPointView {
                index,
                tick: point.tick,
                beats,
                time_text: time_text.clone(),
                value: point.value,
                normalized_value: normalized,
                value_text: value_text.clone(),
                shape: point.shape,
                shape_text: point.shape.label().into(),
                segment_text: segment_text.clone(),
                accessibility_label: format!(
                    "{} automation point {} at {}, {}, curve {}",
                    d.key,
                    index + 1,
                    time_text,
                    value_text,
                    point.shape.label()
                ),
            }
        })
        .collect::<Vec<_>>();
    let step = points
        .iter()
        .filter(|p| p.shape == ForgeAutomationShape::Step)
        .count();
    let linear = points
        .iter()
        .filter(|p| p.shape == ForgeAutomationShape::Linear)
        .count();
    let curved = points
        .iter()
        .filter(|p| p.shape == ForgeAutomationShape::Curved)
        .count();
    let curve_text = if points.is_empty() {
        "No automation points".into()
    } else {
        format!(
            "{} points · step {step} · linear {linear} · curved {curved}",
            points.len()
        )
    };
    let mut help = String::from(curve_accessibility_help());
    if points.is_empty() {
        help.push_str(" This target has no editable automation points yet.");
    } else {
        help.push_str(" Points:");
        for point in &point_views {
            help.push_str(&format!(
                " {} at {}, {}, {}.",
                point.index + 1,
                point.time_text,
                point.value_text,
                point.segment_text
            ));
        }
    }
    let value_axis_text = format!(
        "range {} to {}",
        endpoint_text(d, f64::from(d.min)),
        endpoint_text(d, f64::from(d.max))
    );
    Ok(ForgeAutomationLaneView {
        target_key: d.key,
        serialized_target: format!("forge.{}", d.key),
        unit: d.unit,
        min: d.min,
        max: d.max,
        default: d.default,
        point_count: points.len(),
        empty: points.is_empty(),
        accessibility_label: format!("{} automation lane · {}", d.key, curve_text),
        accessibility_help: help,
        value_axis_text,
        curve_text,
        points: point_views,
        shape_choices: forge_automation_shape_choices().into(),
    })
}
