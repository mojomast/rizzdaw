//! Host-neutral oscillator source, frame, mix and tuning section contract.
//!
//! Layout values are y-down logical points before host scale. Hosts own
//! pixels, rasterization, input routing, focus chrome, undo publication and
//! parameter IDs; this contract owns canonical keys, descriptors, readable
//! values, active-frame analysis geometry and deterministic hit layout.

use super::Draft;
use super::analysis::Frames;
use super::control::{
    ControlSection, LogicalPoint, LogicalRect, ROTARY_CONTROL_COMPACT_SIZE,
    ROTARY_CONTROL_EXPANDED_SIZE, Role, ScalarControl,
};
use super::pitch::pitch_readout;
use rizz_dsp::forge::{params::Taper, recipes};
use serde::Serialize;

pub const OSCILLATOR_SECTION_MINIMUM_WIDTH: f32 = 280.;
pub const OSCILLATOR_SECTION_COMPACT_WIDTH: f32 = 520.;
pub const OSCILLATOR_SECTION_TITLE_HEIGHT: f32 = 18.;
pub const OSCILLATOR_SECTION_STATUS_HEIGHT: f32 = 18.;
pub const OSCILLATOR_SECTION_CHOICE_HEIGHT: f32 = 28.;
pub const OSCILLATOR_SECTION_COMPACT_PREVIEW_HEIGHT: f32 = 112.;
pub const OSCILLATOR_SECTION_EXPANDED_PREVIEW_HEIGHT: f32 = 96.;
pub const OSCILLATOR_SECTION_SPACING: f32 = 6.;
pub const OSCILLATOR_SECTION_CHOICE_SPACING: f32 = 8.;
pub const OSCILLATOR_SECTION_STACK_HEIGHT: f32 = 52.;

/// Canonical oscillator-section value keys in cache/signature order. Focus
/// order is spatial and remains table, warp mode, position, level and warp
/// amount before tuning; do not use this array as tab order.
pub const OSCILLATOR_SECTION_VALUE_SUFFIXES: [&str; 11] = [
    "table",
    "pos",
    "level",
    "warp.mode",
    "warp.amount",
    "unison",
    "detune",
    "curve",
    "spread",
    "blend",
    "random",
];

const PRIMARY_SUFFIXES: [&str; 3] = ["pos", "level", "warp.amount"];
const PRIMARY_CAPTIONS: [&str; 3] = ["Position", "Level", "Warp"];
const TUNING_SUFFIXES: [&str; 6] = ["unison", "detune", "curve", "spread", "blend", "random"];
const TUNING_CAPTIONS: [&str; 6] = ["Unison", "Detune", "Curve", "Spread", "Blend", "Random"];

fn oscillator_section(n: usize) -> Option<ControlSection> {
    match n {
        1 => Some(ControlSection::Oscillator1),
        2 => Some(ControlSection::Oscillator2),
        _ => None,
    }
}

/// Canonical key for one oscillator-section suffix, or `None` when the
/// oscillator number or suffix is outside the cohesive section.
pub fn oscillator_key(n: usize, suffix: &str) -> Option<&'static str> {
    match (n, suffix) {
        (1, "table") => Some("osc1.table"),
        (1, "pos") => Some("osc1.pos"),
        (1, "level") => Some("osc1.level"),
        (1, "warp.mode") => Some("osc1.warp.mode"),
        (1, "warp.amount") => Some("osc1.warp.amount"),
        (1, "unison") => Some("osc1.unison"),
        (1, "detune") => Some("osc1.detune"),
        (1, "curve") => Some("osc1.curve"),
        (1, "spread") => Some("osc1.spread"),
        (1, "blend") => Some("osc1.blend"),
        (1, "random") => Some("osc1.random"),
        (2, "table") => Some("osc2.table"),
        (2, "pos") => Some("osc2.pos"),
        (2, "level") => Some("osc2.level"),
        (2, "warp.mode") => Some("osc2.warp.mode"),
        (2, "warp.amount") => Some("osc2.warp.amount"),
        (2, "unison") => Some("osc2.unison"),
        (2, "detune") => Some("osc2.detune"),
        (2, "curve") => Some("osc2.curve"),
        (2, "spread") => Some("osc2.spread"),
        (2, "blend") => Some("osc2.blend"),
        (2, "random") => Some("osc2.random"),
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
        OSCILLATOR_SECTION_COMPACT_PREVIEW_HEIGHT
    } else {
        OSCILLATOR_SECTION_EXPANDED_PREVIEW_HEIGHT
    }
}

/// Required logical height for the cohesive oscillator section. Compact
/// tuning controls use two rows with the lane display below; expanded
/// geometry fits one tuning row and places the lane display beside the primary controls.
pub fn oscillator_section_required_height(compact: bool) -> f32 {
    let size = control_size(compact);
    let before_controls = OSCILLATOR_SECTION_TITLE_HEIGHT
        + OSCILLATOR_SECTION_SPACING
        + OSCILLATOR_SECTION_STATUS_HEIGHT
        + OSCILLATOR_SECTION_SPACING
        + OSCILLATOR_SECTION_CHOICE_HEIGHT
        + OSCILLATOR_SECTION_SPACING
        + preview_height(compact)
        + OSCILLATOR_SECTION_SPACING;
    let row_spacing = OSCILLATOR_SECTION_SPACING * 2.;
    let tuning_rows = if compact { 2. } else { 1. };
    let base_height = before_controls
        + size.height
        + row_spacing
        + size.height * tuning_rows
        + row_spacing * (tuning_rows - 1.);
    if compact {
        base_height + OSCILLATOR_SECTION_SPACING + OSCILLATOR_SECTION_STACK_HEIGHT
    } else {
        base_height
    }
}

/// Deterministic logical geometry for one cohesive oscillator section.
/// Coordinates are relative to the section origin, y-down, before host scale.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OscillatorSectionFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub table_bounds: LogicalRect,
    pub warp_mode_bounds: LogicalRect,
    pub preview_bounds: LogicalRect,
    pub primary_control_bounds: [LogicalRect; 3],
    pub tuning_control_bounds: [LogicalRect; 6],
    pub stack_bounds: LogicalRect,
    pub stack_plot_bounds: LogicalRect,
}

/// Validate compact or expanded oscillator-section geometry. Widths under
/// 280 logical points and heights below the required height are rejected so
/// hosts preserve usable hit targets instead of shrinking them silently.
pub fn oscillator_section_frame(width: f32, height: f32) -> Result<OscillatorSectionFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge oscillator geometry must be finite".into());
    }
    if width < OSCILLATOR_SECTION_MINIMUM_WIDTH {
        return Err(format!(
            "Forge oscillator width must be at least {OSCILLATOR_SECTION_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < OSCILLATOR_SECTION_COMPACT_WIDTH;
    let required_height = oscillator_section_required_height(compact);
    if height < required_height {
        return Err(format!(
            "Forge oscillator height must be at least {required_height} logical points"
        ));
    }
    let size = control_size(compact);
    let spacing = OSCILLATOR_SECTION_SPACING;
    let control_spacing = super::control::ROTARY_CONTROL_FLOW_SPACING;
    let title_bounds = LogicalRect::new(0., 0., width, OSCILLATOR_SECTION_TITLE_HEIGHT);
    let status_y = title_bounds.bottom() + spacing;
    let status_bounds = LogicalRect::new(0., status_y, width, OSCILLATOR_SECTION_STATUS_HEIGHT);
    let choice_y = status_bounds.bottom() + spacing;
    let choice_width = (width - OSCILLATOR_SECTION_CHOICE_SPACING).max(0.) / 2.;
    let table_bounds =
        LogicalRect::new(0., choice_y, choice_width, OSCILLATOR_SECTION_CHOICE_HEIGHT);
    let warp_mode_bounds = LogicalRect::new(
        table_bounds.right() + OSCILLATOR_SECTION_CHOICE_SPACING,
        choice_y,
        choice_width,
        OSCILLATOR_SECTION_CHOICE_HEIGHT,
    );
    let preview_y = table_bounds.bottom() + spacing;
    let preview_bounds = LogicalRect::new(0., preview_y, width, preview_height(compact));
    let primary_y = preview_bounds.bottom() + spacing;
    let primary_control_bounds = std::array::from_fn(|index| {
        LogicalRect::new(
            index as f32 * (size.width + control_spacing),
            primary_y,
            size.width,
            size.height,
        )
    });
    let row_spacing = spacing * 2.;
    let tuning_y = primary_y + size.height + row_spacing;
    let tuning_control_bounds = if compact {
        std::array::from_fn(|index| {
            let row = index / 3;
            let column = index % 3;
            LogicalRect::new(
                column as f32 * (size.width + control_spacing),
                tuning_y + row as f32 * (size.height + row_spacing),
                size.width,
                size.height,
            )
        })
    } else {
        std::array::from_fn(|index| {
            LogicalRect::new(
                index as f32 * (size.width + control_spacing),
                tuning_y,
                size.width,
                size.height,
            )
        })
    };
    let tuning_rows = if compact { 2. } else { 1. };
    let tuning_bottom = tuning_y + size.height * tuning_rows + row_spacing * (tuning_rows - 1.);
    let stack_bounds = if compact {
        LogicalRect::new(
            0.,
            tuning_bottom + spacing,
            width,
            OSCILLATOR_SECTION_STACK_HEIGHT,
        )
    } else {
        let primary_row_width = 3. * size.width + 2. * control_spacing;
        let stack_x = primary_row_width + control_spacing;
        LogicalRect::new(stack_x, primary_y, (width - stack_x).max(0.), size.height)
    };
    let stack_plot_bounds = LogicalRect::new(
        stack_bounds.x + 10.,
        stack_bounds.y + 21.,
        (stack_bounds.width - 20.).max(0.),
        (stack_bounds.height - 25.).max(0.),
    );
    Ok(OscillatorSectionFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        status_bounds,
        table_bounds,
        warp_mode_bounds,
        preview_bounds,
        primary_control_bounds,
        tuning_control_bounds,
        stack_bounds,
        stack_plot_bounds,
    })
}

/// Canonical taper identity exposed for oscillator scalar lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum OscillatorScalarTaper {
    Linear,
    Log,
    Integer,
}

/// Editable continuous or integer scalar in the cohesive oscillator section.
/// Exact entry remains canonical physical-unit `ScalarTransaction` input;
/// hosts must not duplicate the parser.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorScalarView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub physical_value: f64,
    pub unit: String,
    pub normalized: f64,
    pub taper: OscillatorScalarTaper,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical oscillator choice lane. Choices are patch/DSP values, never
/// host parameter IDs or localized aliases.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorChoiceView {
    pub key: String,
    pub caption: String,
    pub value: String,
    pub choices: Vec<String>,
    pub role: Role,
    pub keyboard_step: f64,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical active-frame preview. `samples` are the interpolated canonical
/// wavetable frame at `position`; horizontal direct manipulation edits the
/// canonical `oscN.pos` scalar through a normal scalar transaction.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorPreviewView {
    pub bounds: LogicalRect,
    pub samples: Vec<f32>,
    pub table: String,
    pub table_description: String,
    pub position: f32,
    pub frame_count: usize,
    pub cycle_len: usize,
    pub direct_key: String,
    pub direct_manipulation_enabled: bool,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// One display lane in the canonical unison stack. Coordinates are derived
/// from base patch values before time-varying modulation; this is presentation
/// geometry only and performs no audio processing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorStackLaneView {
    pub index: usize,
    pub offset: f32,
    pub detune_cents: f32,
    pub pan: f32,
    pub centre: bool,
    pub gain: f32,
    pub center: LogicalPoint,
    pub radius: f32,
    pub tuning_text: String,
    pub tuning_accessibility_text: String,
    pub pan_text: String,
    pub accessibility_label: String,
}

/// Host-neutral per-lane tuning and stereo-spread display for a unison stack.
/// Horizontal position is canonical pan after spread; vertical position is
/// signed tuning on the fixed ±100 cent parameter scale, with positive tuning
/// visually upward despite y-down logical coordinates.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorStackView {
    pub bounds: LogicalRect,
    pub plot_bounds: LogicalRect,
    pub lanes: Vec<OscillatorStackLaneView>,
    pub lane_count_text: String,
    pub axis_text: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

fn unit_ratio(value: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0., 1.)
    } else {
        0.
    }
}

fn stack_lane_values(
    index: usize,
    lanes: usize,
    detune_cents: f32,
    curve: f32,
    spread: f32,
    blend: f32,
) -> (f32, f32, f32, bool, f32) {
    let cents = 100. * unit_ratio(detune_cents / 100.);
    let curve = if curve.is_finite() {
        curve.max(0.25).clamp(0.25, 4.)
    } else {
        1.
    };
    let blend = unit_ratio(blend);
    let offset_integer = 2 * index as i32 + 1 - lanes as i32;
    let offset = offset_integer as f32 / (lanes.saturating_sub(1).max(1)) as f32;
    let detune = offset.signum() * offset.abs().powf(curve) * cents;
    let detune = if detune == 0. { 0. } else { detune };
    let centre = if lanes == 2 {
        index == 0
    } else {
        offset_integer.abs() <= 1
    };
    let gain = if lanes == 1 {
        1.
    } else if centre {
        1. - blend
    } else {
        blend
    };
    let pan = offset * unit_ratio(spread);
    let pan = if pan == 0. { 0. } else { pan };
    (offset, detune, pan, centre, gain)
}

fn format_stack_pan(value: f32) -> String {
    if value.abs() < 0.005 {
        "centre".into()
    } else if value < 0. {
        format!("L {:.0}%", -value * 100.)
    } else {
        format!("R {:.0}%", value * 100.)
    }
}

fn oscillator_stack_view(
    oscillator: usize,
    frame: &OscillatorSectionFrame,
    unison: usize,
    detune_cents: f32,
    curve: f32,
    spread: f32,
    blend: f32,
) -> OscillatorStackView {
    let plot = frame.stack_plot_bounds;
    let mut lanes = Vec::with_capacity(unison);
    for index in 0..unison {
        let (offset, detune, pan, centre, gain) =
            stack_lane_values(index, unison, detune_cents, curve, spread, blend);
        let radius = 3.5 + gain * 1.5;
        let inset = 5.;
        let stereo_position = ((pan + 1.) * 0.5).clamp(0., 1.);
        let tuning_position = (0.5 - detune / 200.).clamp(0., 1.);
        let center = LogicalPoint::new(
            plot.x + inset + (plot.width - inset * 2.).max(0.) * stereo_position,
            plot.y + inset + (plot.height - inset * 2.).max(0.) * tuning_position,
        );
        let detune_pitch = pitch_readout(f64::from(detune));
        let tuning_text = detune_pitch
            .as_ref()
            .map(|pitch| pitch.text.clone())
            .unwrap_or_else(|_| "pitch unavailable".into());
        let tuning_accessibility = detune_pitch
            .as_ref()
            .map(|pitch| pitch.accessibility_text.clone())
            .unwrap_or_else(|_| "pitch unavailable".into());
        let pan_text = format_stack_pan(pan);
        lanes.push(OscillatorStackLaneView {
            index,
            offset,
            detune_cents: detune,
            pan,
            centre,
            gain,
            center,
            radius,
            tuning_text,
            tuning_accessibility_text: tuning_accessibility.clone(),
            pan_text: pan_text.clone(),
            accessibility_label: format!(
                "Oscillator {oscillator} unison lane {} of {unison}, tuning {tuning_accessibility}, pan {pan_text}",
                index + 1
            ),
        });
    }
    let lane_count_text = if unison == 1 {
        "1 lane".into()
    } else {
        format!("{unison} lanes")
    };
    let lane_text = lanes
        .iter()
        .map(|lane| {
            format!(
                "lane {}: {}, {}",
                lane.index + 1,
                lane.tuning_accessibility_text,
                lane.pan_text
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    OscillatorStackView {
        bounds: frame.stack_bounds,
        plot_bounds: frame.stack_plot_bounds,
        lanes,
        lane_count_text,
        axis_text: "vertical ±1 st · horizontal stereo spread".into(),
        accessibility_label: format!("Oscillator {oscillator} unison stack display"),
        accessibility_help: format!(
            "Per-lane unison tuning and stereo spread from base patch values before time-varying modulation. Positive tuning is upward; left and right show stereo position. {lane_text}."
        ),
    }
}

/// Complete host-neutral cohesive oscillator section. Focus order is table
/// `1`, warp mode `2`, position `3`, level `4`, warp amount `5`, then unison,
/// detune, curve, spread, blend and random `6..=11`. The preview is a direct
/// affordance, not a separate keyboard stop, because position has a precise
/// editable scalar lane.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorSectionView {
    pub number: usize,
    pub title: String,
    pub frame: OscillatorSectionFrame,
    pub status_text: String,
    pub tuning_text: String,
    pub accessibility_status: String,
    pub table: OscillatorChoiceView,
    pub warp_mode: OscillatorChoiceView,
    pub preview: OscillatorPreviewView,
    pub primary_controls: Vec<OscillatorScalarView>,
    pub tuning_controls: Vec<OscillatorScalarView>,
    pub stack: OscillatorStackView,
}

fn oscillator_scalar_view(
    control: &ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<OscillatorScalarView, String> {
    let (taper, physical_value) = match control.descriptor().taper {
        Taper::Linear => (
            OscillatorScalarTaper::Linear,
            control.plain().unwrap_or_default(),
        ),
        Taper::Log => (
            OscillatorScalarTaper::Log,
            control.plain().unwrap_or_default(),
        ),
        Taper::Integer => (
            OscillatorScalarTaper::Integer,
            control.value().as_f64().unwrap_or_default(),
        ),
        _ => {
            return Err(format!(
                "Forge oscillator control {} is not a scalar lane",
                control.key()
            ));
        }
    };
    let keyboard_step = control.normalized_step();
    let keyboard_fine_step = if taper == OscillatorScalarTaper::Integer {
        keyboard_step
    } else {
        keyboard_step * super::control::FINE_STEP_RATIO
    };
    Ok(OscillatorScalarView {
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
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.accessibility_value(),
        accessibility_help: control.accessibility_help().to_owned(),
        bounds,
        focus_order,
    })
}

fn oscillator_choice_view(
    control: &ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<OscillatorChoiceView, String> {
    let choices = match control.descriptor().taper {
        Taper::Choice(items) => items.iter().map(|item| (*item).to_owned()).collect(),
        _ => {
            return Err(format!(
                "Forge oscillator control {} is not a choice lane",
                control.key()
            ));
        }
    };
    Ok(OscillatorChoiceView {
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

fn bind_scalar(draft: &Draft, n: usize, suffix: &str) -> Result<ScalarControl, String> {
    let key = oscillator_key(n, suffix)
        .ok_or_else(|| format!("Unsupported Forge oscillator {n}.{suffix}"))?;
    ScalarControl::bind(draft, key).ok_or_else(|| format!("Missing Forge oscillator control {key}"))
}

/// Construct the cohesive oscillator section using a caller-cached canonical
/// frame bank. The bank must belong to the currently selected table; this
/// lets hosts avoid rebuilding wavetable frames on every repaint.
pub fn oscillator_section_view_with_frames(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
    frames: &Frames,
) -> Result<OscillatorSectionView, String> {
    let section = oscillator_section(n).ok_or("Forge oscillator number must be 1 or 2")?;
    let frame = oscillator_section_frame(width, height)?;
    let table_control = bind_scalar(draft, n, "table")?;
    let table_name = table_control.readout();
    if frames.name != table_name {
        return Err(format!(
            "Forge oscillator frame bank {} is stale for selected table {table_name}",
            frames.name
        ));
    }
    let warp_mode_control = bind_scalar(draft, n, "warp.mode")?;
    let table = oscillator_choice_view(
        &table_control,
        "Wavetable",
        section.accessibility_caption(),
        frame.table_bounds,
        1,
    )?;
    let warp_mode = oscillator_choice_view(
        &warp_mode_control,
        "Warp mode",
        section.accessibility_caption(),
        frame.warp_mode_bounds,
        2,
    )?;

    let mut primary_controls = Vec::with_capacity(3);
    let primary_focus = [3, 4, 5];
    for (index, suffix) in PRIMARY_SUFFIXES.into_iter().enumerate() {
        let control = bind_scalar(draft, n, suffix)?;
        primary_controls.push(oscillator_scalar_view(
            &control,
            PRIMARY_CAPTIONS[index],
            section.accessibility_caption(),
            frame.primary_control_bounds[index],
            primary_focus[index],
        )?);
    }
    let mut tuning_controls = Vec::with_capacity(6);
    for (index, suffix) in TUNING_SUFFIXES.into_iter().enumerate() {
        let control = bind_scalar(draft, n, suffix)?;
        tuning_controls.push(oscillator_scalar_view(
            &control,
            TUNING_CAPTIONS[index],
            section.accessibility_caption(),
            frame.tuning_control_bounds[index],
            index + 6,
        )?);
    }

    let position = primary_controls[0].normalized as f32;
    let samples = frames.samples(position);
    let recipe = recipes::find(&table_name)
        .ok_or_else(|| format!("Unknown Forge oscillator table {table_name}"))?;
    let title = format!("{} / SOURCE", section.title().to_ascii_uppercase());
    let status_text = format!(
        "{} · pos {} · level {} · unison {}",
        table_name,
        primary_controls[0].value_text,
        primary_controls[1].value_text,
        tuning_controls[0].value_text,
    );
    let detune_pitch = pitch_readout(tuning_controls[1].physical_value);
    let detune_pitch_text = detune_pitch
        .as_ref()
        .map(|pitch| pitch.text.as_str())
        .unwrap_or("pitch unavailable");
    let detune_pitch_accessibility = detune_pitch
        .as_ref()
        .map(|pitch| pitch.accessibility_text.as_str())
        .unwrap_or("pitch unavailable");
    let tuning_text = format!(
        "detune {detune_pitch_text} · curve {} r · spread {}",
        tuning_controls[2].value_text, tuning_controls[3].value_text,
    );
    let accessibility_status = format!(
        "Oscillator {n}: table {table_name}, position {}, level {}. Warp mode {}, amount {}. Unison {}, detune {detune_pitch_accessibility}, curve {} r.",
        primary_controls[0].value_text,
        primary_controls[1].value_text,
        warp_mode.value,
        primary_controls[2].value_text,
        tuning_controls[0].value_text,
        tuning_controls[2].value_text,
    );
    let direct_key = oscillator_key(n, "pos")
        .ok_or("Unsupported Forge oscillator position key")?
        .to_owned();
    let preview = OscillatorPreviewView {
        bounds: frame.preview_bounds,
        samples,
        table: table_name.clone(),
        table_description: recipe.description.to_owned(),
        position,
        frame_count: frames.frame_count(),
        cycle_len: rizz_dsp::forge::tables::CYCLE,
        direct_key,
        direct_manipulation_enabled: true,
        accessibility_label: format!("Oscillator {n} waveform preview"),
        accessibility_help: format!(
            "{} Canonical interpolated wavetable frame at position {position:.3}. Drag horizontally to sweep the oscillator position; use the Position scalar for keyboard precision.",
            recipe.description
        ),
    };

    let unison = tuning_controls[0].physical_value.round().clamp(1., 16.) as usize;
    let stack = oscillator_stack_view(
        n,
        &frame,
        unison,
        tuning_controls[1].physical_value as f32,
        tuning_controls[2].physical_value as f32,
        tuning_controls[3].physical_value as f32,
        tuning_controls[4].physical_value as f32,
    );

    Ok(OscillatorSectionView {
        number: n,
        title,
        frame,
        status_text,
        tuning_text,
        accessibility_status,
        table,
        warp_mode,
        preview,
        primary_controls,
        tuning_controls,
        stack,
    })
}

/// Construct the cohesive oscillator section, building canonical wavetable
/// frames inline. Hosts that repaint frequently should cache `Frames` by
/// selected table and call [`oscillator_section_view_with_frames`].
pub fn oscillator_section_view(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
) -> Result<OscillatorSectionView, String> {
    let table = bind_scalar(draft, n, "table")?.readout();
    let recipe =
        recipes::find(&table).ok_or_else(|| format!("Unknown Forge oscillator table {table}"))?;
    let frames = Frames::build(recipe);
    oscillator_section_view_with_frames(draft, n, width, height, &frames)
}

/// Stable Osc 1 entry point over the generic cohesive oscillator contract.
pub fn osc1_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<OscillatorSectionView, String> {
    oscillator_section_view(draft, 1, width, height)
}

/// Stable Osc 2 entry point over the generic cohesive oscillator contract.
pub fn osc2_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<OscillatorSectionView, String> {
    oscillator_section_view(draft, 2, width, height)
}
