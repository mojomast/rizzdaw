//! Host-neutral LFO rate, origin and modulation-preview section contract.
//!
//! Layout values are y-down logical points before host scale. Hosts own
//! pixels, rasterization, input routing, focus chrome, undo publication and
//! parameter IDs; this contract owns canonical keys, descriptors, conditional
//! availability, preview state, accessible text and deterministic hit layout.
//! Waveform and gate previews reuse the canonical DSP modulator analysis at
//! its fixed 120 BPM musical fixture; this module contains no second clock.

use super::Draft;
use super::analysis::{LfoShape, RatePatternShape};
use super::control::{
    ControlSection, LogicalRect, ROTARY_CONTROL_COMPACT_SIZE, ROTARY_CONTROL_EXPANDED_SIZE, Role,
    ScalarControl, wire,
};
use rizz_dsp::forge::params::Taper;
use serde::Serialize;
use serde_json::Value;

pub const LFO_SECTION_MINIMUM_WIDTH: f32 = 280.;
pub const LFO_SECTION_COMPACT_WIDTH: f32 = 620.;
pub const LFO_SECTION_TITLE_HEIGHT: f32 = 18.;
pub const LFO_SECTION_STATUS_HEIGHT: f32 = 18.;
pub const LFO_SECTION_CHOICE_HEIGHT: f32 = 28.;
pub const LFO_SECTION_COMPACT_PREVIEW_HEIGHT: f32 = 112.;
pub const LFO_SECTION_EXPANDED_PREVIEW_HEIGHT: f32 = 96.;
pub const LFO_SECTION_SPACING: f32 = 6.;
pub const LFO_SECTION_CHOICE_SPACING: f32 = 8.;
pub const LFO_PREVIEW_POINTS: usize = 192;
pub const LFO_GATE_POINTS: usize = 128;

const SCALAR_SUFFIXES: [&str; 7] = ["rate", "fine", "phase", "delay", "fade", "width", "count"];
const SCALAR_CAPTIONS: [&str; 7] = [
    "Free rate",
    "Fine",
    "Phase",
    "Delay",
    "Fade",
    "Width",
    "Step count",
];

fn lfo_section(n: usize) -> Option<ControlSection> {
    match n {
        1 => Some(ControlSection::Lfo1),
        2 => Some(ControlSection::Lfo2),
        3 => Some(ControlSection::Lfo3),
        4 => Some(ControlSection::Lfo4),
        _ => None,
    }
}

/// Canonical key for one cohesive LFO-section suffix, or `None` outside the
/// section. Step-height and step-glide lanes intentionally remain in the
/// separate canonical Steps section.
pub fn lfo_key(n: usize, suffix: &str) -> Option<&'static str> {
    match (n, suffix) {
        (1, "sync") => Some("lfo1.sync"),
        (1, "origin") => Some("lfo1.origin"),
        (1, "shape") => Some("lfo1.shape"),
        (1, "bipolar") => Some("lfo1.bipolar"),
        (1, "global") => Some("lfo1.global"),
        (1, "count") => Some("lfo1.count"),
        (1, "rate") => Some("lfo1.rate"),
        (1, "fine") => Some("lfo1.fine"),
        (1, "phase") => Some("lfo1.phase"),
        (1, "delay") => Some("lfo1.delay"),
        (1, "fade") => Some("lfo1.fade"),
        (1, "width") => Some("lfo1.width"),
        (2, "sync") => Some("lfo2.sync"),
        (2, "origin") => Some("lfo2.origin"),
        (2, "shape") => Some("lfo2.shape"),
        (2, "bipolar") => Some("lfo2.bipolar"),
        (2, "global") => Some("lfo2.global"),
        (2, "count") => Some("lfo2.count"),
        (2, "rate") => Some("lfo2.rate"),
        (2, "fine") => Some("lfo2.fine"),
        (2, "phase") => Some("lfo2.phase"),
        (2, "delay") => Some("lfo2.delay"),
        (2, "fade") => Some("lfo2.fade"),
        (2, "width") => Some("lfo2.width"),
        (3, "sync") => Some("lfo3.sync"),
        (3, "origin") => Some("lfo3.origin"),
        (3, "shape") => Some("lfo3.shape"),
        (3, "bipolar") => Some("lfo3.bipolar"),
        (3, "global") => Some("lfo3.global"),
        (3, "count") => Some("lfo3.count"),
        (3, "rate") => Some("lfo3.rate"),
        (3, "fine") => Some("lfo3.fine"),
        (3, "phase") => Some("lfo3.phase"),
        (3, "delay") => Some("lfo3.delay"),
        (3, "fade") => Some("lfo3.fade"),
        (3, "width") => Some("lfo3.width"),
        (4, "sync") => Some("lfo4.sync"),
        (4, "origin") => Some("lfo4.origin"),
        (4, "shape") => Some("lfo4.shape"),
        (4, "bipolar") => Some("lfo4.bipolar"),
        (4, "global") => Some("lfo4.global"),
        (4, "count") => Some("lfo4.count"),
        (4, "rate") => Some("lfo4.rate"),
        (4, "fine") => Some("lfo4.fine"),
        (4, "phase") => Some("lfo4.phase"),
        (4, "delay") => Some("lfo4.delay"),
        (4, "fade") => Some("lfo4.fade"),
        (4, "width") => Some("lfo4.width"),
        _ => None,
    }
}

fn control_size(compact: bool) -> super::embedding::LogicalSize {
    if compact {
        ROTARY_CONTROL_COMPACT_SIZE
    } else {
        ROTARY_CONTROL_EXPANDED_SIZE
    }
}

fn preview_height(compact: bool) -> f32 {
    if compact {
        LFO_SECTION_COMPACT_PREVIEW_HEIGHT
    } else {
        LFO_SECTION_EXPANDED_PREVIEW_HEIGHT
    }
}

/// Required logical height for one cohesive LFO section. Compact geometry
/// uses two scalar rows (four plus three); expanded geometry uses one row.
pub fn lfo_section_required_height(compact: bool) -> f32 {
    let size = control_size(compact);
    let before_controls = LFO_SECTION_TITLE_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_STATUS_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_CHOICE_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_CHOICE_HEIGHT
        + LFO_SECTION_SPACING
        + preview_height(compact)
        + LFO_SECTION_SPACING;
    if compact {
        before_controls + size.height + LFO_SECTION_SPACING * 2. + size.height
    } else {
        before_controls + size.height
    }
}

/// Deterministic logical geometry for one cohesive LFO section. Coordinates
/// are relative to the section origin, y-down, before host scale.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LfoSectionFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub shape_bounds: LogicalRect,
    pub sync_bounds: LogicalRect,
    pub origin_bounds: LogicalRect,
    pub global_bounds: LogicalRect,
    pub bipolar_bounds: LogicalRect,
    pub preview_bounds: LogicalRect,
    pub scalar_control_bounds: [LogicalRect; 7],
}

/// Validate compact or expanded LFO-section geometry. Widths under 280
/// logical points and heights below the required height are rejected so hosts
/// preserve usable hit targets instead of shrinking them silently.
pub fn lfo_section_frame(width: f32, height: f32) -> Result<LfoSectionFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge LFO geometry must be finite".into());
    }
    if width < LFO_SECTION_MINIMUM_WIDTH {
        return Err(format!(
            "Forge LFO width must be at least {LFO_SECTION_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < LFO_SECTION_COMPACT_WIDTH;
    let required_height = lfo_section_required_height(compact);
    if height < required_height {
        return Err(format!(
            "Forge LFO height must be at least {required_height} logical points"
        ));
    }
    let spacing = LFO_SECTION_SPACING;
    let title_bounds = LogicalRect::new(0., 0., width, LFO_SECTION_TITLE_HEIGHT);
    let status_y = title_bounds.bottom() + spacing;
    let status_bounds = LogicalRect::new(0., status_y, width, LFO_SECTION_STATUS_HEIGHT);
    let first_choice_y = status_bounds.bottom() + spacing;
    let first_choice_width = (width - LFO_SECTION_CHOICE_SPACING).max(0.) / 2.;
    let shape_bounds = LogicalRect::new(
        0.,
        first_choice_y,
        first_choice_width,
        LFO_SECTION_CHOICE_HEIGHT,
    );
    let sync_bounds = LogicalRect::new(
        shape_bounds.right() + LFO_SECTION_CHOICE_SPACING,
        first_choice_y,
        first_choice_width,
        LFO_SECTION_CHOICE_HEIGHT,
    );
    let second_choice_y = shape_bounds.bottom() + spacing;
    let second_choice_width = (width - LFO_SECTION_CHOICE_SPACING * 2.).max(0.) / 3.;
    let origin_bounds = LogicalRect::new(
        0.,
        second_choice_y,
        second_choice_width,
        LFO_SECTION_CHOICE_HEIGHT,
    );
    let global_bounds = LogicalRect::new(
        origin_bounds.right() + LFO_SECTION_CHOICE_SPACING,
        second_choice_y,
        second_choice_width,
        LFO_SECTION_CHOICE_HEIGHT,
    );
    let bipolar_bounds = LogicalRect::new(
        global_bounds.right() + LFO_SECTION_CHOICE_SPACING,
        second_choice_y,
        second_choice_width,
        LFO_SECTION_CHOICE_HEIGHT,
    );
    let preview_y = origin_bounds.bottom() + spacing;
    let preview_bounds = LogicalRect::new(0., preview_y, width, preview_height(compact));
    let scalar_y = preview_bounds.bottom() + spacing;
    let size = control_size(compact);
    let control_spacing = super::control::ROTARY_CONTROL_FLOW_SPACING;
    let scalar_control_bounds = std::array::from_fn(|index| {
        let (row, column) = if compact {
            (index / 4, index % 4)
        } else {
            (0, index)
        };
        LogicalRect::new(
            column as f32 * (size.width + control_spacing),
            scalar_y + row as f32 * (size.height + spacing * 2.),
            size.width,
            size.height,
        )
    });
    Ok(LfoSectionFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        status_bounds,
        shape_bounds,
        sync_bounds,
        origin_bounds,
        global_bounds,
        bipolar_bounds,
        preview_bounds,
        scalar_control_bounds,
    })
}

/// Canonical scalar-taper identity exposed for LFO scalar lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum LfoScalarTaper {
    Linear,
    Log,
    Integer,
}

/// Whether the scalar currently affects the generated modulation shape.
/// Inactive lanes remain visible so the musician can see the latent patch
/// state, but hosts should render them disabled/dimmed rather than implying
/// immediate audible effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum LfoControlActivity {
    Active,
    Inactive,
}

/// Editable continuous or integer scalar in the cohesive LFO section. Exact
/// entry remains canonical physical-unit `ScalarTransaction` input; hosts
/// must not duplicate the parser.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoScalarView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub physical_value: f64,
    pub unit: String,
    pub normalized: f64,
    pub taper: LfoScalarTaper,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub activity: LfoControlActivity,
    pub enabled: bool,
    pub activity_text: String,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// One canonical option in an LFO choice lane. `wire` is the exact patch wire
/// representation; `enabled` is evaluated against the whole current patch so
/// rate-pattern, free/sync, origin and global invariants are not duplicated by
/// host code.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoChoiceOptionView {
    pub value: String,
    pub label: String,
    pub wire: Value,
    pub selected: bool,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

/// Canonical LFO choice lane. Choices are patch/DSP values, never host
/// parameter IDs or localized aliases.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoChoiceView {
    pub key: String,
    pub caption: String,
    pub value: String,
    pub choices: Vec<LfoChoiceOptionView>,
    pub role: Role,
    pub keyboard_step: f64,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Serializable structural rate-pattern step. Rates and lengths retain their
/// canonical division labels; no secondary timing conversion is invented.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LfoRatePatternStepView {
    pub length: String,
    pub length_ticks: i64,
    pub rate: String,
}

/// Structural rate-pattern preview metadata.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct LfoRatePatternView {
    pub continuous: bool,
    pub mode_label: String,
    pub total_ticks: i64,
    pub steps: Vec<LfoRatePatternStepView>,
}

/// What the preview lane is currently able to show truthfully.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum LfoPreviewKind {
    Waveform,
    RatePattern,
    Unavailable,
}

/// Canonical LFO modulation preview. Waveform samples are generated by the
/// shared `analysis::LfoShape` fixed 120 BPM fixture through the canonical DSP
/// modulator; gate samples use its canonical delay/fade depth analysis. A
/// structural rate pattern hides the waveform rather than approximating it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoPreviewView {
    pub bounds: LogicalRect,
    pub kind: LfoPreviewKind,
    pub samples: Vec<f32>,
    pub gate_samples: Option<Vec<f32>>,
    pub pattern: Option<LfoRatePatternView>,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// Complete host-neutral cohesive LFO section. Focus order is shape `1`,
/// sync/division `2`, origin `3`, global `4`, bipolar `5`, then free rate,
/// fine, phase, delay, fade, width and step count `6..=12`. The preview is not
/// a separate keyboard stop because it is read-only in this contract.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSectionView {
    pub number: usize,
    pub title: String,
    pub frame: LfoSectionFrame,
    pub status_text: String,
    pub rate_label: String,
    pub division_label: Option<String>,
    pub origin_label: String,
    pub inactive_summary: Vec<String>,
    pub accessibility_status: String,
    pub shape: LfoChoiceView,
    pub sync: LfoChoiceView,
    pub origin: LfoChoiceView,
    pub global: LfoChoiceView,
    pub bipolar: LfoChoiceView,
    pub preview: LfoPreviewView,
    pub scalar_controls: Vec<LfoScalarView>,
}

fn bind_scalar(draft: &Draft, n: usize, suffix: &str) -> Result<ScalarControl, String> {
    let key = lfo_key(n, suffix).ok_or_else(|| format!("Unsupported Forge LFO {n}.{suffix}"))?;
    ScalarControl::bind(draft, key).ok_or_else(|| format!("Missing Forge LFO control {key}"))
}

struct LfoScalarSpec<'a> {
    suffix: &'a str,
    caption: &'a str,
    bounds: LogicalRect,
    focus_order: usize,
}

struct LfoChoiceState<'a> {
    sync: &'a str,
    origin: &'a str,
    global: bool,
    pattern_active: bool,
}

fn scalar_activity(suffix: &str, shape: &str, sync: &str) -> (LfoControlActivity, bool, String) {
    match suffix {
        "rate" if sync != "free" => (
            LfoControlActivity::Inactive,
            false,
            "inactive while a musical division is selected".into(),
        ),
        "width" if shape != "pulse" => (
            LfoControlActivity::Inactive,
            false,
            "inactive unless the pulse shape is selected".into(),
        ),
        "count" if shape != "steps" => (
            LfoControlActivity::Inactive,
            false,
            "inactive unless the steps shape is selected".into(),
        ),
        _ => (LfoControlActivity::Active, true, String::new()),
    }
}

fn lfo_scalar_view(
    control: &ScalarControl,
    spec: LfoScalarSpec<'_>,
    section_title: &str,
    shape: &str,
    sync: &str,
) -> Result<LfoScalarView, String> {
    let LfoScalarSpec {
        suffix,
        caption,
        bounds,
        focus_order,
    } = spec;
    let (taper, physical_value) = match control.descriptor().taper {
        Taper::Linear => (LfoScalarTaper::Linear, control.plain().unwrap_or_default()),
        Taper::Log => (LfoScalarTaper::Log, control.plain().unwrap_or_default()),
        Taper::Integer => (
            LfoScalarTaper::Integer,
            control.value().as_f64().unwrap_or_default(),
        ),
        _ => {
            return Err(format!(
                "Forge LFO control {} is not a scalar lane",
                control.key()
            ));
        }
    };
    let keyboard_step = control.normalized_step();
    let keyboard_fine_step = if taper == LfoScalarTaper::Integer {
        keyboard_step
    } else {
        keyboard_step * super::control::FINE_STEP_RATIO
    };
    let (activity, enabled, activity_text) = scalar_activity(suffix, shape, sync);
    let mut accessibility_help = control.accessibility_help().to_owned();
    if !activity_text.is_empty() {
        accessibility_help.push_str(" Currently ");
        accessibility_help.push_str(&activity_text);
        accessibility_help.push('.');
    }
    Ok(LfoScalarView {
        key: control.key().to_owned(),
        caption: caption.to_owned(),
        value_text: control.readout(),
        physical_value,
        unit: control.descriptor().unit.to_owned(),
        normalized: control.normalized(),
        taper,
        keyboard_step,
        keyboard_fine_step,
        role: control.role(),
        activity,
        enabled,
        activity_text,
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.readout(),
        accessibility_help,
        bounds,
        focus_order,
    })
}

fn choice_wire(control: &ScalarControl, index: usize, count: usize) -> Value {
    let normalized = if count <= 1 {
        0.
    } else {
        index as f64 / (count - 1) as f64
    };
    wire(control.descriptor(), normalized)
}

fn candidate_valid(draft: &Draft, key: &str, wire_value: &Value) -> bool {
    let mut patch = draft.patch().clone();
    let Some(set) = patch.get_mut("set").and_then(Value::as_object_mut) else {
        return false;
    };
    set.insert(key.to_owned(), wire_value.clone());
    Draft::new(draft.target(), patch).is_ok()
}

fn disabled_reason(
    draft: &Draft,
    key: &str,
    candidate: &str,
    candidate_wire: &Value,
    state: &LfoChoiceState<'_>,
) -> Option<String> {
    let LfoChoiceState {
        sync,
        origin,
        global,
        pattern_active,
    } = *state;
    if candidate_valid(draft, key, candidate_wire) {
        return None;
    }
    if key.ends_with(".sync") && candidate == "free" && pattern_active {
        return Some("clear the rate pattern before choosing free speed".into());
    }
    if key.ends_with(".sync") && candidate != "free" && origin == "free" {
        return Some("choose a note or transport origin before choosing a division".into());
    }
    if key.ends_with(".origin") && candidate == "free" && sync != "free" {
        return Some("free origin requires free-running rate".into());
    }
    if key.ends_with(".origin") && candidate != "transport" && global {
        return Some("turn off Global before leaving transport origin".into());
    }
    if key.ends_with(".global") && candidate_wire.as_bool() == Some(true) && origin != "transport" {
        return Some("shared playback requires transport origin".into());
    }
    Some("not compatible with the current rate, origin, global and pattern state".into())
}

fn lfo_choice_view(
    draft: &Draft,
    control: &ScalarControl,
    caption: &str,
    section_title: &str,
    state: &LfoChoiceState<'_>,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<LfoChoiceView, String> {
    let items: Vec<&'static str> = match control.descriptor().taper {
        Taper::Choice(items) => items.to_vec(),
        _ => {
            return Err(format!(
                "Forge LFO control {} is not a choice lane",
                control.key()
            ));
        }
    };
    let choices = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let wire_value = choice_wire(control, index, items.len());
            let disabled_reason = disabled_reason(draft, control.key(), item, &wire_value, state);
            LfoChoiceOptionView {
                value: (*item).to_owned(),
                label: super::control::readout(control.descriptor(), &wire_value),
                selected: wire_value == *control.value(),
                wire: wire_value,
                enabled: disabled_reason.is_none(),
                disabled_reason,
            }
        })
        .collect();
    Ok(LfoChoiceView {
        key: control.key().to_owned(),
        caption: caption.to_owned(),
        value: control.readout(),
        choices,
        role: control.role(),
        keyboard_step: control.normalized_step(),
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.readout(),
        accessibility_help: control.accessibility_help().to_owned(),
        bounds,
        focus_order,
    })
}

/// Construct the cohesive LFO section. `n` is the canonical one-based LFO
/// number (`1..=4`).
pub fn lfo_section_view(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
) -> Result<LfoSectionView, String> {
    let section = lfo_section(n).ok_or("Forge LFO number must be 1 through 4")?;
    let frame = lfo_section_frame(width, height)?;
    let shape_control = bind_scalar(draft, n, "shape")?;
    let sync_control = bind_scalar(draft, n, "sync")?;
    let origin_control = bind_scalar(draft, n, "origin")?;
    let global_control = bind_scalar(draft, n, "global")?;
    let bipolar_control = bind_scalar(draft, n, "bipolar")?;
    let shape_value = shape_control
        .value()
        .as_str()
        .ok_or("Forge LFO shape is unavailable")?
        .to_owned();
    let sync_value = sync_control
        .value()
        .as_str()
        .ok_or("Forge LFO sync is unavailable")?
        .to_owned();
    let origin_value = origin_control
        .value()
        .as_str()
        .ok_or("Forge LFO origin is unavailable")?
        .to_owned();
    let global_value = global_control.value().as_bool().unwrap_or(false);
    let pattern_key = format!("lfo{n}.pattern");
    let pattern_active = draft.patch()["set"]
        .get(&pattern_key)
        .is_some_and(|v| !v.is_null());
    let section_title = section.accessibility_caption();
    let choice_state = LfoChoiceState {
        sync: &sync_value,
        origin: &origin_value,
        global: global_value,
        pattern_active,
    };
    let shape = lfo_choice_view(
        draft,
        &shape_control,
        "Shape",
        section_title,
        &choice_state,
        frame.shape_bounds,
        1,
    )?;
    let sync = lfo_choice_view(
        draft,
        &sync_control,
        "Division",
        section_title,
        &choice_state,
        frame.sync_bounds,
        2,
    )?;
    let origin = lfo_choice_view(
        draft,
        &origin_control,
        "Origin",
        section_title,
        &choice_state,
        frame.origin_bounds,
        3,
    )?;
    let global = lfo_choice_view(
        draft,
        &global_control,
        "Global",
        section_title,
        &choice_state,
        frame.global_bounds,
        4,
    )?;
    let bipolar = lfo_choice_view(
        draft,
        &bipolar_control,
        "Bipolar",
        section_title,
        &choice_state,
        frame.bipolar_bounds,
        5,
    )?;

    let mut scalar_controls = Vec::with_capacity(SCALAR_SUFFIXES.len());
    for (index, suffix) in SCALAR_SUFFIXES.into_iter().enumerate() {
        let control = bind_scalar(draft, n, suffix)?;
        scalar_controls.push(lfo_scalar_view(
            &control,
            LfoScalarSpec {
                suffix,
                caption: SCALAR_CAPTIONS[index],
                bounds: frame.scalar_control_bounds[index],
                focus_order: index + 6,
            },
            section_title,
            &shape_value,
            &sync_value,
        )?);
    }

    let analysis = LfoShape::read(draft, n).ok_or("Forge LFO analysis is unavailable")?;
    let waveform = analysis.waveform(LFO_PREVIEW_POINTS);
    let gate_samples = analysis
        .has_gate_motion()
        .then(|| analysis.gate(LFO_GATE_POINTS))
        .flatten();
    let pattern = RatePatternShape::read(draft, n).map(|pattern| LfoRatePatternView {
        continuous: pattern.continuous,
        mode_label: pattern.mode_label().to_owned(),
        total_ticks: pattern.total_ticks(),
        steps: pattern
            .steps
            .iter()
            .map(|step| LfoRatePatternStepView {
                length: step.length.clone(),
                length_ticks: step.length_ticks,
                rate: step.rate.clone(),
            })
            .collect(),
    });
    let (kind, samples) = if let Some(samples) = waveform {
        (LfoPreviewKind::Waveform, samples)
    } else if pattern.is_some() {
        (LfoPreviewKind::RatePattern, Vec::new())
    } else {
        (LfoPreviewKind::Unavailable, Vec::new())
    };
    let preview = LfoPreviewView {
        bounds: frame.preview_bounds,
        kind,
        samples,
        gate_samples,
        pattern,
        accessibility_label: match kind {
            LfoPreviewKind::Waveform => format!("lfo{n} waveform preview"),
            LfoPreviewKind::RatePattern => format!("lfo{n} rate pattern structure"),
            LfoPreviewKind::Unavailable => format!("LFO {n} modulation preview"),
        },
        accessibility_help: match kind {
            LfoPreviewKind::Waveform => "Canonical modulation waveform preview at 120 BPM, limited to eight cycles for fast rates. Delay and fade depth are shown by the gate preview when active.".into(),
            LfoPreviewKind::RatePattern => "Structural rate pattern preview. The fixed musical waveform is hidden because pattern phase is structural rather than approximated.".into(),
            LfoPreviewKind::Unavailable => "Modulation preview is unavailable for the current canonical LFO state.".into(),
        },
    };

    let division_label = (sync_value != "free").then(|| sync.value.clone());
    let rate_label = if sync_value == "free" {
        scalar_controls[0].value_text.clone()
    } else {
        sync.value.clone()
    };
    let inactive_summary = scalar_controls
        .iter()
        .filter(|control| control.activity == LfoControlActivity::Inactive)
        .map(|control| format!("{} is {}", control.caption, control.activity_text))
        .collect::<Vec<_>>();
    let status_text = format!(
        "{} · {} · {} · {}",
        shape.value, rate_label, origin.value, bipolar.value
    );
    let mut accessibility_status = format!(
        "LFO {n}: shape {}, rate {}, origin {}, bipolar {}.",
        shape.value, rate_label, origin.value, bipolar.value
    );
    if global.value == "On" {
        accessibility_status.push_str(" Global transport phase is enabled.");
    }
    if let Some(pattern) = &preview.pattern {
        accessibility_status.push_str(&format!(
            " Rate pattern: {} steps over {} ticks in {} phase.",
            pattern.steps.len(),
            pattern.total_ticks,
            pattern.mode_label
        ));
    }
    if !inactive_summary.is_empty() {
        accessibility_status.push_str(" Inactive controls: ");
        accessibility_status.push_str(&inactive_summary.join("; "));
        accessibility_status.push('.');
    }
    let title = format!("{} / RATE + PHASE", section.title().to_ascii_uppercase());
    Ok(LfoSectionView {
        number: n,
        title,
        frame,
        status_text,
        rate_label,
        division_label,
        origin_label: origin.value.clone(),
        inactive_summary,
        accessibility_status,
        shape,
        sync,
        origin,
        global,
        bipolar,
        preview,
        scalar_controls,
    })
}

/// Stable LFO 1 entry point over the generic cohesive LFO contract.
pub fn lfo1_section_view(draft: &Draft, width: f32, height: f32) -> Result<LfoSectionView, String> {
    lfo_section_view(draft, 1, width, height)
}

/// Stable LFO 2 entry point over the generic cohesive LFO contract.
pub fn lfo2_section_view(draft: &Draft, width: f32, height: f32) -> Result<LfoSectionView, String> {
    lfo_section_view(draft, 2, width, height)
}
