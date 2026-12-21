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

/// Exact oscillator wavetable position and waveform-choice presentation.
/// Position is the canonical wire-roundtrip-honest physical ratio; frame
/// position decomposes exactly into base frame and interpolation blend
/// mirroring the canonical nine-frame interpolation, never approximated.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorPositionView {
    pub oscillator: usize,
    pub table: String,
    pub table_implicit: bool,
    pub position: f64,
    pub position_implicit: bool,
    pub frame_count: usize,
    pub frame_position: f64,
    pub base_frame: usize,
    pub blend: f64,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Canonical baked frame count for every wavetable recipe (nine normalized
/// periodic frames; validated against the built recipes in vectors).
pub const OSCILLATOR_CANONICAL_FRAME_COUNT: usize = 9;

/// Read the exact oscillator position presentation from canonical descriptor
/// state. Read-only: never mutates the patch.
pub fn oscillator_position_view(
    draft: &Draft,
    oscillator: usize,
    bounds: LogicalRect,
) -> Result<OscillatorPositionView, String> {
    if !(1..=2).contains(&oscillator) {
        return Err("Forge oscillator position requires oscillator index 1..=2".into());
    }
    let table_key =
        oscillator_key(oscillator, "table").ok_or("Forge oscillator position missing table key")?;
    let table = draft
        .value(table_key)
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Forge oscillator position missing table state")?;
    if rizz_dsp::forge::recipes::find(&table).is_none() {
        return Err(format!(
            "Forge oscillator table {table} is not a canonical recipe"
        ));
    }
    let table_implicit =
        draft.patch()["set"].get(table_key).is_none() || draft.patch()["set"][table_key].is_null();
    let pos_key =
        oscillator_key(oscillator, "pos").ok_or("Forge oscillator position missing pos key")?;
    let control = super::control::ScalarControl::bind(draft, pos_key)
        .ok_or("Forge oscillator position missing pos control")?;
    let position = control
        .plain()
        .ok_or("Forge oscillator position missing pos conversion")?;
    let position_implicit =
        draft.patch()["set"].get(pos_key).is_none() || draft.patch()["set"][pos_key].is_null();
    let frame_count = OSCILLATOR_CANONICAL_FRAME_COUNT;
    // The canonical interpolation narrows the ratio to f32 before scaling
    // (shared preview and engine agree), so the exact playback frame
    // decomposition derives from the f32-narrowed position, never the f64
    // wire value directly.
    let narrowed = position.clamp(0., 1.) as f32;
    let last = (frame_count - 1) as f32;
    let frame_position = f64::from(narrowed * last);
    // Mirrors the canonical interpolation exactly: `first = x as usize`
    // indexes frames directly, so at exactly position 1.0 the base frame is
    // the final frame with zero blend, never clamped down one frame.
    let base_frame = (frame_position as usize).min(frame_count - 1);
    let blend = frame_position.fract();
    let text = format!(
        "osc{oscillator} · {table} · pos {position} · frame {frame_position} (base {base_frame} + blend {blend})"
    );
    let accessibility_text = format!(
        "Oscillator {oscillator} plays the {table} wavetable at exact position {position}, frame {frame_position} of 8: interpolating base frame {base_frame} with blend {blend}."
    );
    Ok(OscillatorPositionView {
        oscillator,
        table,
        table_implicit,
        position,
        position_implicit,
        frame_count,
        frame_position,
        base_frame,
        blend,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral unison voice count and detune presentation for one
/// oscillator. The unison wire is a raw integer taper, so every stored value
/// is already a whole voice count exactly — no truncation ambiguity exists.
/// `single_voice` discloses the collapse to one voice at count 1, where
/// detune has no audible width — honest, never hidden.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnisonDetuneView {
    pub oscillator: usize,
    /// Whole voice count as exact integer.
    pub unison_plain: f64,
    /// Effective whole voice count after canonical truncation.
    pub voices: usize,
    pub single_voice: bool,
    /// Exact detune in cents, f64.
    pub detune_cents: f64,
    pub detune_readout: String,
    pub unison_implicit: bool,
    pub detune_implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Read-only unison/detune presentation. Exact across integer steps: the
/// integer wire is the whole voice count directly, and detune endpoints are
/// exact cents.
pub fn unison_detune_view(
    draft: &Draft,
    oscillator: usize,
    bounds: LogicalRect,
) -> Result<UnisonDetuneView, String> {
    let unison_key = oscillator_key(oscillator, "unison").ok_or("Forge unison missing key")?;
    let detune_key = oscillator_key(oscillator, "detune").ok_or("Forge unison missing key")?;
    let unison_control =
        ScalarControl::bind(draft, unison_key).ok_or("Forge unison missing control")?;
    let detune_control =
        ScalarControl::bind(draft, detune_key).ok_or("Forge unison missing control")?;
    // Integer taper wires are the raw physical value: exact whole counts.
    let unison_plain = unison_control
        .value()
        .as_u64()
        .ok_or("Forge unison missing integer conversion")? as f64;
    let detune_cents = detune_control
        .plain()
        .ok_or("Forge unison missing detune conversion")?;
    let voices = (unison_plain as usize).clamp(1, 16);
    let single_voice = voices == 1;
    let detune_readout = detune_control.readout();
    let unison_implicit = draft.patch()["set"].get(unison_key).is_none()
        || draft.patch()["set"][unison_key].is_null();
    let detune_implicit = draft.patch()["set"].get(detune_key).is_none()
        || draft.patch()["set"][detune_key].is_null();
    let collapse = if single_voice { " · single voice" } else { "" };
    let noun = if voices == 1 { "voice" } else { "voices" };
    let text = format!(
        "osc{oscillator} unison · {voices} {noun} (dialed {unison_plain}){collapse} · detune {detune_readout}"
    );
    let accessibility_text = if single_voice {
        format!(
            "Oscillator {oscillator} unison is a single voice: no unison stacking, so detune width is inaudible. Dialed value {unison_plain}, detune {detune_readout}."
        )
    } else {
        format!(
            "Oscillator {oscillator} unison plays {voices} voices, dialed exactly {unison_plain}, detuned by {detune_readout}."
        )
    };
    Ok(UnisonDetuneView {
        oscillator,
        unison_plain,
        voices,
        single_voice,
        detune_cents,
        detune_readout,
        unison_implicit,
        detune_implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral warp mode and amount presentation for one oscillator.
///
/// Canonical engine semantics: the warp amount is inert when the mode is
/// `none` — the unwarped path never reads it — and the presentation must
/// disclose that rather than implying the amount shapes the sound. Every
/// other mode (bend, sync, mirror, pulse-width and the anti-aliased pair)
/// applies the amount through the canonical warp curve.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorWarpView {
    pub oscillator: usize,
    pub mode: String,
    /// Exact physical warp amount 0..=1.
    pub amount: f64,
    /// True when the amount actually shapes the sound: any mode except none.
    pub amount_active: bool,
    pub amount_implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Read-only warp presentation exact across both oscillators.
pub fn oscillator_warp_view(
    draft: &Draft,
    oscillator: usize,
    bounds: LogicalRect,
) -> Result<OscillatorWarpView, String> {
    let mode_key = oscillator_key(oscillator, "warp.mode").ok_or("Forge warp missing key")?;
    let amount_key = oscillator_key(oscillator, "warp.amount").ok_or("Forge warp missing key")?;
    let amount_control =
        ScalarControl::bind(draft, amount_key).ok_or("Forge warp missing control")?;
    let amount = amount_control
        .plain()
        .ok_or("Forge warp missing conversion")?;
    let mode = draft.patch()["set"][mode_key]
        .as_str()
        .unwrap_or("none")
        .to_owned();
    let amount_active = mode != "none";
    let amount_implicit = draft.patch()["set"].get(amount_key).is_none()
        || draft.patch()["set"][amount_key].is_null();
    let state = if amount_active {
        format!("amount {amount}")
    } else {
        format!("amount {amount} · inert in none mode")
    };
    let text = format!("osc{oscillator} warp · {mode} · {state}");
    let accessibility_text = if amount_active {
        format!(
            "Oscillator {oscillator} warp mode is {mode} with exact amount {amount}, actively reshaping the waveform."
        )
    } else {
        format!(
            "Oscillator {oscillator} warp is off: the dialed amount {amount} is inert and does not shape the sound while the mode is none."
        )
    };
    Ok(OscillatorWarpView {
        oscillator,
        mode,
        amount,
        amount_active,
        amount_implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral unison spread and blend readout for one oscillator. Both are
/// canonical ratio wires 0..=1 defaulting to 0.5 — the exact center of the
/// range. The center is disclosed as a detent position because it is the
/// canonical default a double-click reset returns to; endpoints are exact.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorSpreadBlendView {
    pub oscillator: usize,
    pub spread: f64,
    pub blend: f64,
    pub spread_centered: bool,
    pub blend_centered: bool,
    pub spread_implicit: bool,
    pub blend_implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Read-only spread/blend presentation exact across the canonical range.
pub fn oscillator_spread_blend_view(
    draft: &Draft,
    oscillator: usize,
    bounds: LogicalRect,
) -> Result<OscillatorSpreadBlendView, String> {
    let spread_key = oscillator_key(oscillator, "spread").ok_or("Forge spread missing key")?;
    let blend_key = oscillator_key(oscillator, "blend").ok_or("Forge spread missing key")?;
    let spread = ScalarControl::bind(draft, spread_key)
        .and_then(|control| control.plain())
        .ok_or("Forge spread missing conversion")?;
    let blend = ScalarControl::bind(draft, blend_key)
        .and_then(|control| control.plain())
        .ok_or("Forge spread missing conversion")?;
    let spread_implicit = draft.patch()["set"].get(spread_key).is_none()
        || draft.patch()["set"][spread_key].is_null();
    let blend_implicit =
        draft.patch()["set"].get(blend_key).is_none() || draft.patch()["set"][blend_key].is_null();
    let spread_centered = spread == 0.5;
    let blend_centered = blend == 0.5;
    let center = |centered: bool| if centered { " · center" } else { "" };
    let text = format!(
        "osc{oscillator} stereo · spread {spread}{} · blend {blend}{}",
        center(spread_centered),
        center(blend_centered)
    );
    let accessibility_text = format!(
        "Oscillator {oscillator} unison spread is exactly {spread}{} and blend is exactly {blend}{}.",
        if spread_centered {
            ", the center detent"
        } else {
            ""
        },
        if blend_centered {
            ", the center detent"
        } else {
            ""
        },
    );
    Ok(OscillatorSpreadBlendView {
        oscillator,
        spread,
        blend,
        spread_centered,
        blend_centered,
        spread_implicit,
        blend_implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral oscillator mix balance readout. The canonical registry has
/// no dedicated crossfade parameter: the audible mix is the independent
/// pairing of `osc1.level` (default 0.5) and `osc2.level` (default 0.0).
/// The balance is derived exactly as osc1/(osc1+osc2) when the sum is
/// nonzero — exactly 0.5 whenever the levels are equal, which is the only
/// honest center the canonical state admits. When both levels are exactly
/// zero the mix is silent and the balance is undefined; presentation must
/// say so rather than inventing a center.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorMixView {
    pub osc1_level: f64,
    pub osc2_level: f64,
    /// Exact derived balance osc1/(osc1+osc2); `None` when both are zero.
    pub balance: Option<f64>,
    /// True when both levels are exactly zero: the oscillators are silent.
    pub silent: bool,
    /// True when the levels are exactly equal and nonzero: the canonical center.
    pub centered: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only oscillator mix balance readout derived exactly from real state.
pub fn oscillator_mix_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<OscillatorMixView, String> {
    let first = super::control::ScalarControl::bind(draft, "osc1.level")
        .ok_or("Forge oscillator mix missing osc1 control")?;
    let second = super::control::ScalarControl::bind(draft, "osc2.level")
        .ok_or("Forge oscillator mix missing osc2 control")?;
    let osc1_level = first
        .plain()
        .ok_or("Forge oscillator mix missing osc1 conversion")?;
    let osc2_level = second
        .plain()
        .ok_or("Forge oscillator mix missing osc2 conversion")?;
    let sum = osc1_level + osc2_level;
    let silent = osc1_level == 0. && osc2_level == 0.;
    let balance = if sum == 0. {
        None
    } else {
        Some(osc1_level / sum)
    };
    let centered = !silent && osc1_level == osc2_level;
    let implicit = (draft.patch()["set"].get("osc1.level").is_none()
        || draft.patch()["set"]["osc1.level"].is_null())
        && (draft.patch()["set"].get("osc2.level").is_none()
            || draft.patch()["set"]["osc2.level"].is_null());
    let text = if silent {
        "oscillator mix · silent · both levels exactly zero".to_owned()
    } else {
        let balance = balance.unwrap_or(0.);
        format!("oscillator mix · osc1 {osc1_level} osc2 {osc2_level} · balance {balance}")
    };
    let accessibility_text = if silent {
        "Both oscillator levels are exactly zero: the oscillators make no sound regardless of the mix.".to_owned()
    } else if centered {
        format!(
            "Oscillator levels are exactly equal at {osc1_level}: the mix is centered, neither oscillator dominates."
        )
    } else {
        let balance = balance.unwrap_or(0.);
        let dominant = if osc1_level > osc2_level {
            "one"
        } else {
            "two"
        };
        format!(
            "Oscillator mix balance is exactly {balance} toward oscillator one: oscillator {dominant} dominates the mix with levels {osc1_level} and {osc2_level}."
        )
    };
    Ok(OscillatorMixView {
        osc1_level,
        osc2_level,
        balance,
        silent,
        centered,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral oscillator random-phase presentation. Canonical DSP: the
/// `random` amount scatters the initial oscillator phase — each note seeds
/// a phase scaled by a per-note random unit factor, so higher values spread
/// the start phase further across the waveform cycle per note. Zero means
/// every note starts at the same phase. Presentation states the per-note
/// reseed semantics exactly rather than implying continuous randomization.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorRandomView {
    pub oscillator: usize,
    pub amount: f64,
    /// True at exactly zero: every note starts at the same phase.
    pub deterministic: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only oscillator random-phase presentation exact per oscillator.
pub fn oscillator_random_view(
    draft: &Draft,
    oscillator: usize,
    bounds: super::control::LogicalRect,
) -> Result<OscillatorRandomView, String> {
    if !(1..=2).contains(&oscillator) {
        return Err("Forge oscillator random missing oscillator".into());
    }
    let key = format!("osc{oscillator}.random");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge oscillator random missing control")?;
    let amount = control
        .plain()
        .ok_or("Forge oscillator random missing conversion")?;
    let deterministic = amount == 0.;
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let text = format!("osc{oscillator} random phase · {amount}");
    let accessibility_text = if deterministic {
        format!(
            "Oscillator {oscillator} random phase is exactly zero: every note starts at the same oscillator phase, so attack transients are consistent across notes."
        )
    } else {
        format!(
            "Oscillator {oscillator} random phase is {amount}: each note reseeds its initial oscillator phase scattered up to this amount across the waveform cycle, so notes start at different phases. The scatter applies once per note, not continuously."
        )
    };
    Ok(OscillatorRandomView {
        oscillator,
        amount,
        deterministic,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Canonical oscillator warp modes in stable order per the descriptor.
pub const WARP_MODES: &[&str] = &[
    "none",
    "bend",
    "sync",
    "mirror",
    "pulse-width",
    "sync-aa",
    "mirror-aa",
];

/// Host-neutral oscillator warp mode presentation. Canonical DSP warp
/// families: none passes phase through; bend compresses phase toward the
/// cycle start; sync multiplies phase rate up to 8× at full amount;
/// mirror folds the phase triangle-wise; pulse-width remaps the duty
/// cycle; sync-aa and mirror-aa are the anti-aliased variants that soften
/// seams and return to the base wave at extreme pitches. Amount is inert
/// in none mode and presentation must say so.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WarpModeView {
    pub osc: u8,
    pub mode: String,
    /// Canonical warp amount.
    pub amount: f64,
    /// True in none mode: amount has no audible effect.
    pub amount_inert: bool,
    /// True for the anti-aliased variants.
    pub anti_aliased: bool,
    pub family_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only warp mode presentation exact per canonical DSP.
pub fn warp_mode_view(
    draft: &Draft,
    osc: u8,
    bounds: super::control::LogicalRect,
) -> Result<WarpModeView, String> {
    if !(1..=2).contains(&osc) {
        return Err(format!("unknown oscillator {osc}"));
    }
    let mode = super::control::ScalarControl::bind(draft, &format!("osc{osc}.warp.mode"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "none".to_owned());
    let amount = super::control::ScalarControl::bind(draft, &format!("osc{osc}.warp.amount"))
        .and_then(|control| control.plain())
        .unwrap_or(0.);
    let amount_inert = mode == "none";
    let anti_aliased = mode.ends_with("-aa");
    let family_text = match mode.as_str() {
        "none" => "no phase distortion",
        "bend" => "compresses phase toward the cycle start",
        "sync" => "multiplies phase rate up to 8 times at full amount",
        "mirror" => "folds phase triangle-wise",
        "pulse-width" => "remaps the duty cycle",
        "sync-aa" => "hard sync with anti-aliasing that softens seams",
        "mirror-aa" => "mirror warp with anti-aliasing that softens seams",
        other => return Err(format!("unknown warp mode {other}")),
    }
    .to_owned();
    let text = format!(
        "warp · {mode} · amount {}",
        super::control::precision_label(amount, 2)
    );
    let accessibility_text = if amount_inert {
        "Warp mode is none: the amount control has no audible effect until a warp family is chosen."
            .to_owned()
    } else if anti_aliased {
        format!(
            "Warp mode {mode}: {family_text}, returning to the base wave at extreme pitches. Amount reads {}.",
            super::control::precision_label(amount, 2)
        )
    } else {
        format!(
            "Warp mode {mode}: {family_text}. Amount reads {}.",
            super::control::precision_label(amount, 2)
        )
    };
    Ok(WarpModeView {
        osc,
        mode,
        amount,
        amount_inert,
        anti_aliased,
        family_text,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral unison outer-spread readout filling the gap beyond voice
/// counting: the outermost lanes sit exactly ±detune cents from center and
/// intermediate lanes are distributed by the canonical detune curve
/// `signum(x)·|x|^curve` over normalized lane positions.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UnisonSpreadView {
    pub osc: u8,
    /// Exact outer-lane spread in cents: ±detune.
    pub outer_spread_cents: f64,
    pub voices: u64,
    /// True at one voice: spread is inaudible.
    pub inert_single_voice: bool,
    pub curve_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only unison outer-spread exact per canonical DSP.
pub fn unison_spread_view(
    draft: &Draft,
    osc: u8,
    bounds: super::control::LogicalRect,
) -> Result<UnisonSpreadView, String> {
    if !(1..=2).contains(&osc) {
        return Err(format!("unknown oscillator {osc}"));
    }
    let detune_cents = super::control::ScalarControl::bind(draft, &format!("osc{osc}.detune"))
        .and_then(|control| control.plain())
        .unwrap_or(10.);
    let voices = super::control::ScalarControl::bind(draft, &format!("osc{osc}.unison"))
        .and_then(|control| control.value().as_u64())
        .unwrap_or(1);
    let inert_single_voice = voices <= 1;
    let curve_text = "intermediate lanes distributed by signum(x)·|x|^curve".to_owned();
    let text = format!(
        "detune spread · ±{} cents",
        super::control::precision_label(detune_cents, 1)
    );
    let accessibility_text = if inert_single_voice {
        format!(
            "Detune spread reads ±{} cents, but unison is a single voice, so the spread has no audible effect until more voices are added.",
            super::control::precision_label(detune_cents, 1)
        )
    } else {
        format!(
            "The outermost of {voices} unison voices sit exactly ±{} cents from center; {curve_text}.",
            super::control::precision_label(detune_cents, 1)
        )
    };
    Ok(UnisonSpreadView {
        osc,
        outer_spread_cents: detune_cents,
        voices,
        inert_single_voice,
        curve_text,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral level readout exact in percent and dB. Canonical levels
/// are linear amplitudes in 0..1; percent is exact and dB is
/// `20·log10(level)` with silence at exactly zero disclosed rather than
/// negative infinity.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LevelReadoutView {
    pub key: String,
    pub level: f64,
    pub percent_text: String,
    /// Exact dB when nonzero; None at exactly zero (silence).
    pub db: Option<f64>,
    pub db_text: String,
    /// True at exactly zero: the source is silent.
    pub silent: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only level readout exact per canonical amplitude.
pub fn level_readout_view(
    draft: &Draft,
    key: &str,
    bounds: super::control::LogicalRect,
) -> Result<LevelReadoutView, String> {
    let control = super::control::ScalarControl::bind(draft, key)
        .ok_or_else(|| format!("unknown level key {key}"))?;
    let level = control.plain().ok_or("missing canonical conversion")?;
    let silent = level == 0.;
    let percent_text = format!("{:.1}%", level * 100.);
    let db = if silent {
        None
    } else {
        Some(20. * level.log10())
    };
    let db_text = match db {
        Some(db) => super::control::precision_label(db, 1),
        None => "silent".to_owned(),
    };
    let text = format!("{key} · {percent_text}");
    let accessibility_text = if silent {
        format!("{key} is exactly zero: complete silence, no finite dB value exists.")
    } else {
        format!(
            "{key} reads exactly {percent_text}, {db_text} dB relative to full scale; unity is exactly 0 dB."
        )
    };
    Ok(LevelReadoutView {
        key: key.to_owned(),
        level,
        percent_text,
        db,
        db_text,
        silent,
        text,
        accessibility_text,
        bounds,
    })
}
