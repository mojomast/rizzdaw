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
    ScalarControl, position, wire,
};
use rizz_core::time::TempoBpm;
use rizz_dsp::forge::params::{Taper, V1};
use rizz_dsp::motion::division::Division;
use rizz_dsp::motion::lfo::Rate as CanonicalLfoRate;
use serde::Serialize;
use serde_json::Value;

pub const LFO_SECTION_MINIMUM_WIDTH: f32 = 280.;
pub const LFO_SECTION_COMPACT_WIDTH: f32 = 620.;
pub const LFO_SECTION_TITLE_HEIGHT: f32 = 18.;
pub const LFO_SECTION_STATUS_HEIGHT: f32 = 18.;
pub const LFO_SECTION_RATE_HEIGHT: f32 = 18.;
pub const LFO_SECTION_PERIOD_HEIGHT: f32 = 18.;
pub const LFO_SECTION_SYNC_PREVIEW_HEIGHT: f32 = 18.;
pub const LFO_SECTION_INCREMENT_HEIGHT: f32 = 28.;
pub const LFO_SECTION_INCREMENT_BUTTON_WIDTH: f32 = 56.;
pub const LFO_SECTION_INCREMENT_BUTTON_SPACING: f32 = 4.;
pub const LFO_SECTION_INCREMENT_GROUP_SPACING: f32 = 12.;
pub const LFO_SECTION_CHOICE_HEIGHT: f32 = 28.;
pub const LFO_SECTION_COMPACT_PREVIEW_HEIGHT: f32 = 112.;
pub const LFO_SECTION_EXPANDED_PREVIEW_HEIGHT: f32 = 96.;
pub const LFO_SECTION_SPACING: f32 = 6.;
pub const LFO_SECTION_CHOICE_SPACING: f32 = 8.;
pub const LFO_PREVIEW_POINTS: usize = 192;
pub const LFO_GATE_POINTS: usize = 128;
const SYNC_PREVIEW_TICK_COMPARISON_EPSILON: f64 = 1e-9;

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
        + LFO_SECTION_RATE_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_PERIOD_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_SYNC_PREVIEW_HEIGHT
        + LFO_SECTION_SPACING
        + LFO_SECTION_INCREMENT_HEIGHT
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
    pub rate_bounds: LogicalRect,
    pub period_bounds: LogicalRect,
    pub sync_preview_bounds: LogicalRect,
    pub rate_increment_bounds: LogicalRect,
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
    let rate_y = status_bounds.bottom() + spacing;
    let rate_bounds = LogicalRect::new(0., rate_y, width, LFO_SECTION_RATE_HEIGHT);
    let period_y = rate_bounds.bottom() + spacing;
    let period_bounds = LogicalRect::new(0., period_y, width, LFO_SECTION_PERIOD_HEIGHT);
    let sync_preview_y = period_bounds.bottom() + spacing;
    let sync_preview_bounds =
        LogicalRect::new(0., sync_preview_y, width, LFO_SECTION_SYNC_PREVIEW_HEIGHT);
    let first_choice_y = sync_preview_bounds.bottom() + spacing;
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
    let increment_y = preview_bounds.bottom() + spacing;
    let rate_increment_bounds =
        LogicalRect::new(0., increment_y, width, LFO_SECTION_INCREMENT_HEIGHT);
    let scalar_y = rate_increment_bounds.bottom() + spacing;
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
        rate_bounds,
        period_bounds,
        sync_preview_bounds,
        rate_increment_bounds,
        shape_bounds,
        sync_bounds,
        origin_bounds,
        global_bounds,
        bipolar_bounds,
        preview_bounds,
        scalar_control_bounds,
    })
}

/// Host transport state supplied with the project tempo for fixed-division
/// rate conversion. This is presentation context only; it is not a second
/// modulation clock and does not claim whether host playback is audible.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LfoTransportState {
    Playing,
    Stopped,
}

impl LfoTransportState {
    pub fn text(self) -> &'static str {
        match self {
            Self::Playing => "transport playing",
            Self::Stopped => "transport stopped",
        }
    }
}

/// Host-supplied musical tempo context for fixed-division conversion. BPM is
/// validated against the canonical project tempo range rather than clamped.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct LfoRateContext {
    pub bpm: f64,
    pub transport_state: LfoTransportState,
}

impl LfoRateContext {
    pub fn new(bpm: f64, transport_state: LfoTransportState) -> Result<Self, String> {
        if TempoBpm::new(bpm).is_err() {
            return Err(
                "Forge LFO rate context tempo must be finite and within 20..=999 BPM".into(),
            );
        }
        Ok(Self {
            bpm,
            transport_state,
        })
    }
}

impl Default for LfoRateContext {
    /// Canonical project default tempo with a stopped transport. Embedded
    /// hosts should replace this with their live tempo/transport context.
    fn default() -> Self {
        Self {
            bpm: TempoBpm::DEFAULT.get(),
            transport_state: LfoTransportState::Stopped,
        }
    }
}

/// Pure fixed-division conversion at a host-supplied tempo. `base_hz` is the
/// division rate before the canonical fine control multiplies it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoDivisionRateConversion {
    pub division: String,
    pub ticks: i64,
    pub bpm: f64,
    pub base_hz: f64,
}

pub fn lfo_division_rate_conversion(
    division: &str,
    bpm: f64,
) -> Result<LfoDivisionRateConversion, String> {
    if TempoBpm::new(bpm).is_err() {
        return Err(
            "Forge LFO rate conversion tempo must be finite and within 20..=999 BPM".into(),
        );
    }
    let parsed = division
        .parse::<Division>()
        .map_err(|_| format!("Forge LFO division {division} is unavailable"))?;
    let ticks = parsed.ticks();
    Ok(LfoDivisionRateConversion {
        division: division.to_owned(),
        ticks,
        bpm,
        base_hz: bpm * 16. / ticks as f64,
    })
}

/// Captured synchronized-to-free conversion preview. The target free rate is
/// the division's base Hz at the captured tempo; the canonical fine multiplier
/// is intentionally unchanged, so it applies equally before and after the
/// conversion and the effective audible period is preserved. Capture and view
/// construction never mutate the draft. Commit revalidates the exact captured
/// tempo and synchronized state, then writes `sync=free` and the target rate in
/// one draft revision; every rejection leaves the current synchronized division
/// and the rest of the patch untouched.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncToFreeConversion {
    pub lfo: usize,
    pub sync_key: String,
    pub rate_key: String,
    pub fine_key: String,
    pub division: String,
    pub division_ticks: i64,
    pub captured_bpm: f64,
    pub captured_fine: f64,
    pub target_base_hz: f64,
    pub target_effective_hz: f64,
    pub represented_base_hz: f64,
    pub represented_effective_hz: f64,
    pub target_period_seconds: f64,
    pub represented_period_seconds: f64,
    pub representation_period_error_seconds: f64,
    pub target_rate_wire: Value,
    pub captured_sync_wire: Value,
    pub captured_rate_wire: Value,
    pub captured_fine_wire: Value,
}

impl LfoSyncToFreeConversion {
    /// Capture a non-mutating conversion preview for a fixed synchronized
    /// division. Missing or invalid host tempo, an already-free LFO, an active
    /// rate pattern and canonical free-rate range overflow are rejected here,
    /// before any write can be attempted.
    pub fn capture(draft: &Draft, lfo: usize, bpm: Option<f64>) -> Result<Self, String> {
        let bpm = bpm.ok_or(
            "Forge synchronized-to-free conversion requires the host tempo; tempo is unavailable",
        )?;
        if TempoBpm::new(bpm).is_err() {
            return Err(
                "Forge synchronized-to-free conversion tempo must be finite and within 20..=999 BPM"
                    .into(),
            );
        }
        let sync_key = lfo_key(lfo, "sync")
            .ok_or("Forge synchronized-to-free conversion requires an LFO index")?
            .to_owned();
        let rate_key = lfo_key(lfo, "rate")
            .ok_or("Forge synchronized-to-free conversion requires an LFO index")?
            .to_owned();
        let fine_key = lfo_key(lfo, "fine")
            .ok_or("Forge synchronized-to-free conversion requires an LFO index")?
            .to_owned();
        let pattern_key = format!("lfo{lfo}.pattern");
        if draft.patch()["set"]
            .get(pattern_key.as_str())
            .is_some_and(|value| value.is_object())
        {
            return Err(
                "Forge synchronized-to-free conversion is unavailable while a rate pattern owns step timing"
                    .into(),
            );
        }
        let captured_sync_wire = draft
            .value(&sync_key)
            .ok_or("Forge synchronized-to-free conversion missing sync state")?;
        let division = captured_sync_wire
            .as_str()
            .ok_or("Forge synchronized-to-free conversion sync state is not a division")?
            .to_owned();
        if division == "free" {
            return Err(
                "Forge synchronized-to-free conversion is not applicable to an already free-running LFO"
                    .into(),
            );
        }
        let conversion = lfo_division_rate_conversion(&division, bpm)?;
        let captured_rate_wire = draft
            .value(&rate_key)
            .ok_or("Forge synchronized-to-free conversion missing free-rate state")?;
        let captured_fine_wire = draft
            .value(&fine_key)
            .ok_or("Forge synchronized-to-free conversion missing fine state")?;
        let captured_fine = draft
            .plain(&fine_key)
            .filter(|fine| fine.is_finite() && *fine > 0.)
            .ok_or("Forge synchronized-to-free conversion missing usable fine multiplier")?;
        let rate_descriptor = V1::get(&rate_key)
            .ok_or("Forge synchronized-to-free conversion missing rate descriptor")?;
        let target_base_hz = conversion.base_hz;
        let normalized = rate_descriptor.normalize(target_base_hz).ok_or_else(|| {
            format!(
                "Forge synchronized-to-free conversion rate {} Hz leaves the canonical free-rate range {}..={} Hz",
                format_hz(target_base_hz),
                format_hz(f64::from(rate_descriptor.min)),
                format_hz(f64::from(rate_descriptor.max)),
            )
        })?;
        let target_rate_wire = Value::from(normalized);
        let represented_base_hz = rate_descriptor
            .denormalize(normalized)
            .ok_or("Forge synchronized-to-free conversion rate wire is not representable")?;
        let target_effective_hz = target_base_hz * captured_fine;
        let represented_effective_hz = represented_base_hz * captured_fine;
        if !(represented_effective_hz.is_finite() && represented_effective_hz > 0.) {
            return Err(
                "Forge synchronized-to-free conversion effective rate must be finite and positive"
                    .into(),
            );
        }
        let division_period_seconds = conversion.ticks as f64 * 60. / (bpm * 960.);
        let target_period_seconds = division_period_seconds / captured_fine;
        let represented_period_seconds = 1. / represented_effective_hz;
        let representation_period_error_seconds =
            (represented_period_seconds - target_period_seconds).abs();
        Ok(Self {
            lfo,
            sync_key,
            rate_key,
            fine_key,
            division,
            division_ticks: conversion.ticks,
            captured_bpm: bpm,
            captured_fine,
            target_base_hz,
            target_effective_hz,
            represented_base_hz,
            represented_effective_hz,
            target_period_seconds,
            represented_period_seconds,
            representation_period_error_seconds,
            target_rate_wire,
            captured_sync_wire,
            captured_rate_wire,
            captured_fine_wire,
        })
    }

    /// Return the reason this captured preview cannot currently commit, or
    /// `None` when the host tempo and captured synchronized state still match
    /// exactly. Tempo comparison is bitwise: hosts must recapture rather than
    /// approximate when the tempo token they supply changes.
    pub fn commit_error(&self, draft: &Draft, bpm: Option<f64>) -> Option<String> {
        let Some(current_bpm) = bpm else {
            return Some(
                "host tempo is unavailable; recapture the synchronized-to-free conversion when tempo returns"
                    .into(),
            );
        };
        if TempoBpm::new(current_bpm).is_err() {
            return Some(
                "host tempo is outside the canonical 20..=999 BPM range; recapture the synchronized-to-free conversion"
                    .into(),
            );
        }
        if current_bpm.to_bits() != self.captured_bpm.to_bits() {
            return Some(format!(
                "host tempo changed from {} to {} BPM; recapture the synchronized-to-free conversion before writing",
                format_bpm_exact(self.captured_bpm),
                format_bpm_exact(current_bpm),
            ));
        }
        if draft.value(&self.sync_key) != Some(self.captured_sync_wire.clone())
            || draft.value(&self.rate_key) != Some(self.captured_rate_wire.clone())
            || draft.value(&self.fine_key) != Some(self.captured_fine_wire.clone())
        {
            return Some(
                "synchronized division, free-rate or fine state changed since capture; recapture the conversion preview before writing"
                    .into(),
            );
        }
        let pattern_key = format!("lfo{}.pattern", self.lfo);
        if draft.patch()["set"]
            .get(pattern_key.as_str())
            .is_some_and(|value| value.is_object())
        {
            return Some(
                "a rate pattern now owns step timing; clear it before converting to free-running rate"
                    .into(),
            );
        }
        None
    }

    pub fn validate_commit(&self, draft: &Draft, bpm: Option<f64>) -> Result<(), String> {
        if let Some(error) = self.commit_error(draft, bpm) {
            Err(error)
        } else {
            Ok(())
        }
    }

    /// Explicitly commit the previewed conversion in one draft revision. The
    /// whole patch is validated before assignment, so canonical rejection
    /// cannot leave `sync=free` written without its paired rate.
    pub fn commit(&self, draft: &mut Draft, bpm: Option<f64>) -> Result<bool, String> {
        self.validate_commit(draft, bpm)?;
        let mut next = draft.patch().clone();
        next["set"][self.sync_key.as_str()] = Value::String("free".into());
        next["set"][self.rate_key.as_str()] = self.target_rate_wire.clone();
        super::modulation::check(&next)?;
        draft.current = next;
        draft.bumped();
        Ok(true)
    }
}

/// Host-neutral commit-control presentation for a captured conversion preview.
/// Geometry remains logical points before host scale; hosts own focus and
/// activation routing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncToFreeConversionView {
    pub enabled: bool,
    pub error: Option<String>,
    pub text: String,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
}

impl LfoSyncToFreeConversion {
    pub fn view(
        &self,
        draft: &Draft,
        bpm: Option<f64>,
        bounds: LogicalRect,
    ) -> LfoSyncToFreeConversionView {
        let error = self.commit_error(draft, bpm);
        let enabled = error.is_none();
        let (period_visual, period_spoken) = period_time_texts(self.target_period_seconds);
        let text = if enabled {
            format!(
                "set free {} Hz · {}",
                format_hz_compact(self.target_base_hz),
                period_visual
            )
        } else {
            "free conversion unavailable".into()
        };
        let accessibility_label = format!("lfo{} synchronized-to-free conversion commit", self.lfo);
        let accessibility_value = if let Some(error) = &error {
            format!("Unavailable: {error}.")
        } else {
            format!(
                "Preview: {} at {} BPM becomes free-running {} Hz. The canonical fine multiplier {:.2} remains unchanged, preserving an effective period of {}.",
                self.division,
                format_bpm(self.captured_bpm),
                format_hz(self.target_base_hz),
                self.captured_fine,
                period_spoken,
            )
        };
        let accessibility_help = format!(
            "Activation writes {} as free and {} as {} Hz together in one draft revision only while the host tempo and captured synchronized state match exactly. The original division {} is retained whenever validation rejects the write. Cancel or recapture instead of committing if the tempo changes.",
            self.sync_key,
            self.rate_key,
            format_hz(self.target_base_hz),
            self.division,
        );
        LfoSyncToFreeConversionView {
            enabled,
            error,
            text,
            accessibility_label,
            accessibility_value,
            accessibility_help,
            bounds,
        }
    }
}

fn format_hz(value: f64) -> String {
    format!("{value:.2}")
}

fn format_hz_compact(value: f64) -> String {
    let mut text = format_hz(value);
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn format_bpm(value: f64) -> String {
    let mut text = format!("{value:.2}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

/// Shortest round-trip BPM text for exact stale-tempo diagnostics. Display
/// rows intentionally use the two-decimal `format_bpm`; rejection text must
/// not round two distinct host tempo tokens into the same spoken values.
fn format_bpm_exact(value: f64) -> String {
    let text = format!("{value:?}");
    text.strip_suffix(".0").unwrap_or(&text).to_owned()
}

/// What the rate row can truthfully display for the current rate mode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoRateDisplayKind {
    FixedDivision,
    RatePattern,
    Free,
}

/// Whether the effective musical period lands exactly on the canonical
/// 960-PPQ grid at the host-supplied tempo. Free-rate periods are evaluated
/// at that current tempo only; they do not become tempo locked.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LfoPeriodRatioPrecision {
    Exact,
    Approximate,
    Unavailable,
}

/// Host-neutral paired period presentation. The same effective LFO period is
/// exposed in canonical 960-PPQ ticks and in time units. Both values include
/// the canonical fine multiplier. `ratio_precision` describes the musical
/// tick ratio, not whether the condensed decimal time text needed rounding.
/// A structural rate pattern has no single period, so the values are absent
/// rather than approximated.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoPeriodPairView {
    pub ticks: Option<f64>,
    pub seconds: Option<f64>,
    pub ratio_precision: LfoPeriodRatioPrecision,
    pub ratio_text: String,
    pub unavailable_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Whether the nearest synchronized division preview is available, not
/// applicable to the current rate mode, or unavailable because required host
/// timing context is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncPreviewState {
    Available,
    NotApplicable,
    Unavailable,
}

/// Read-only nearest synchronized division preview for a free-running LFO.
/// The comparison uses the effective free rate after the canonical fine
/// multiplier, converts its period to canonical 960-PPQ ticks at the host
/// tempo, and chooses the canonical division with the smallest absolute tick
/// period error. Exact ties deterministically select the longer/slower
/// division. Positive signed error means the synchronized division is slower
/// (has a longer period) than the effective free rate; negative means faster.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncPreviewView {
    pub state: LfoSyncPreviewState,
    pub base_hz: Option<f64>,
    pub fine: Option<f64>,
    pub effective_hz: Option<f64>,
    pub bpm: Option<f64>,
    pub free_period_ticks: Option<f64>,
    pub free_period_seconds: Option<f64>,
    pub division: Option<String>,
    pub division_ticks: Option<i64>,
    pub division_hz: Option<f64>,
    pub error_ticks: Option<f64>,
    pub error_seconds: Option<f64>,
    pub error_text: Option<String>,
    pub exact_match: bool,
    pub tie: bool,
    pub tie_policy: &'static str,
    pub text: String,
    pub accessibility_text: String,
    pub state_reason: Option<String>,
    pub bounds: LogicalRect,
}

fn signed_timing_error_texts(seconds: f64) -> (String, String) {
    let sign = if seconds.is_sign_negative() { "-" } else { "+" };
    let absolute = seconds.abs();
    let (value, decimals, visual_unit, spoken_unit) = if absolute < 1. {
        (absolute * 1000., 2, "ms", "milliseconds")
    } else {
        (absolute, 3, "s", "seconds")
    };
    let (digits, exact_display) = decimal_text(value, decimals);
    let visual = if exact_display {
        format!("{sign}{digits} {visual_unit}")
    } else {
        format!("≈{sign}{digits} {visual_unit}")
    };
    let spoken_unit = if digits == "1" {
        spoken_unit.strip_suffix('s').unwrap_or(spoken_unit)
    } else {
        spoken_unit
    };
    let sign_text = if seconds.is_sign_negative() {
        "minus"
    } else {
        "plus"
    };
    let spoken = if exact_display {
        format!("{sign_text} {digits} {spoken_unit}")
    } else {
        format!("approximately {sign_text} {digits} {spoken_unit}")
    };
    (visual, spoken)
}

#[derive(Clone)]
struct CanonicalSyncDivision {
    value: String,
    ticks: i64,
    wire: Value,
}

fn canonical_sync_divisions() -> Result<Vec<CanonicalSyncDivision>, String> {
    let descriptor = V1::get("lfo1.sync").ok_or("Missing canonical lfo1.sync descriptor")?;
    let Taper::Choice(items) = descriptor.taper else {
        return Err("Canonical lfo1.sync descriptor is not a choice lane".into());
    };
    let count = items.len();
    let mut divisions = items
        .iter()
        .enumerate()
        .filter(|(_, item)| **item != "free")
        .map(|(index, item)| {
            let parsed = item
                .parse::<Division>()
                .map_err(|_| format!("Forge LFO division {item} is unavailable"))?;
            let normalized = if count <= 1 {
                0.
            } else {
                index as f64 / (count - 1) as f64
            };
            Ok(CanonicalSyncDivision {
                value: (*item).to_owned(),
                ticks: parsed.ticks(),
                wire: wire(descriptor, normalized),
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    divisions.sort_by_key(|division| division.ticks);
    if divisions.len() != 21
        || divisions.first().map(|division| division.ticks) != Some(40)
        || divisions.last().map(|division| division.ticks) != Some(5_760)
    {
        return Err("Canonical LFO synchronized division table mismatch".into());
    }
    Ok(divisions)
}

fn unavailable_sync_preview(
    reason: &str,
    text_reason: &str,
    bounds: LogicalRect,
) -> LfoSyncPreviewView {
    LfoSyncPreviewView {
        state: LfoSyncPreviewState::Unavailable,
        base_hz: None,
        fine: None,
        effective_hz: None,
        bpm: None,
        free_period_ticks: None,
        free_period_seconds: None,
        division: None,
        division_ticks: None,
        division_hz: None,
        error_ticks: None,
        error_seconds: None,
        error_text: None,
        exact_match: false,
        tie: false,
        tie_policy: "ties select the longer/slower division",
        text: format!("sync preview unavailable · {text_reason}"),
        accessibility_text: format!(
            "Nearest synchronized division preview is unavailable because {reason}. No division or timing error is approximated. This readout is presentation only and does not modify the patch."
        ),
        state_reason: Some(reason.to_owned()),
        bounds,
    }
}

fn not_applicable_sync_preview(
    reason: &str,
    text_reason: &str,
    bounds: LogicalRect,
) -> LfoSyncPreviewView {
    LfoSyncPreviewView {
        state: LfoSyncPreviewState::NotApplicable,
        base_hz: None,
        fine: None,
        effective_hz: None,
        bpm: None,
        free_period_ticks: None,
        free_period_seconds: None,
        division: None,
        division_ticks: None,
        division_hz: None,
        error_ticks: None,
        error_seconds: None,
        error_text: None,
        exact_match: false,
        tie: false,
        tie_policy: "ties select the longer/slower division",
        text: format!("sync preview n/a · {text_reason}"),
        accessibility_text: format!(
            "Nearest synchronized division preview is not applicable because {reason}. The preview is read-only and does not modify the patch."
        ),
        state_reason: Some(reason.to_owned()),
        bounds,
    }
}

/// Resolve the nearest canonical synchronized division for an effective free
/// LFO rate. `bpm=None` represents a host that cannot supply tempo and yields
/// an explicit unavailable view; invalid supplied tempo, rate or fine values
/// are rejected rather than clamped because canonical patch descriptors already
/// enforce those ranges.
fn canonical_physical_range(key: &'static str) -> Result<(f64, f64), String> {
    let descriptor = V1::get(key).ok_or_else(|| format!("Missing canonical {key} descriptor"))?;
    let minimum = f64::from(descriptor.min);
    let maximum = f64::from(descriptor.max);
    if !minimum.is_finite() || !maximum.is_finite() || minimum >= maximum {
        return Err(format!("Canonical {key} descriptor range is invalid"));
    }
    Ok((minimum, maximum))
}

pub fn lfo_nearest_sync_preview(
    free_rate_hz: f64,
    fine: f64,
    bpm: Option<f64>,
    bounds: LogicalRect,
) -> Result<LfoSyncPreviewView, String> {
    let (rate_minimum, rate_maximum) = canonical_physical_range("lfo1.rate")?;
    if !free_rate_hz.is_finite() || !(rate_minimum..=rate_maximum).contains(&free_rate_hz) {
        return Err(
            "Forge sync preview free rate must be finite and within the canonical descriptor range"
                .into(),
        );
    }
    let (fine_minimum, fine_maximum) = canonical_physical_range("lfo1.fine")?;
    if !fine.is_finite() || !(fine_minimum..=fine_maximum).contains(&fine) {
        return Err("Forge sync preview fine multiplier must be finite and within the canonical descriptor range".into());
    }
    let Some(bpm) = bpm else {
        return Ok(unavailable_sync_preview(
            "the host tempo is unavailable",
            "tempo unavailable",
            bounds,
        ));
    };
    if TempoBpm::new(bpm).is_err() {
        return Err("Forge sync preview tempo must be finite and within 20..=999 BPM".into());
    }
    let seconds_per_tick = 60. / (bpm * 960.);
    let base_ticks = CanonicalLfoRate::FreeHz(free_rate_hz).period_ticks(bpm);
    if !base_ticks.is_finite() || base_ticks <= 0. {
        return Err("Forge sync preview base period must be finite and positive".into());
    }
    let canonical_base_hz = 1. / (base_ticks * seconds_per_tick);
    let effective_hz = canonical_base_hz * fine;
    if !effective_hz.is_finite() || effective_hz <= 0. {
        return Err("Forge sync preview effective rate must be finite and positive".into());
    }
    let free_period_ticks = base_ticks / fine;
    let free_period_seconds = 1. / effective_hz;
    if !free_period_ticks.is_finite() || free_period_ticks <= 0. {
        return Err("Forge sync preview free period must be finite and positive".into());
    }
    let divisions = canonical_sync_divisions()?;
    let mut best_index = 0;
    let mut tie = false;
    for index in 1..divisions.len() {
        let error = (divisions[index].ticks as f64 - free_period_ticks).abs();
        let best_error = (divisions[best_index].ticks as f64 - free_period_ticks).abs();
        if error < best_error - SYNC_PREVIEW_TICK_COMPARISON_EPSILON {
            best_index = index;
            tie = false;
        } else if (error - best_error).abs() <= SYNC_PREVIEW_TICK_COMPARISON_EPSILON {
            tie = true;
            if divisions[index].ticks > divisions[best_index].ticks {
                best_index = index;
            }
        }
    }
    let division = divisions[best_index].value.clone();
    let division_ticks = divisions[best_index].ticks;
    let division_hz = bpm * 16. / division_ticks as f64;
    let division_seconds = division_ticks as f64 * seconds_per_tick;
    let raw_error_ticks = division_ticks as f64 - free_period_ticks;
    let raw_error_seconds = division_seconds - free_period_seconds;
    let exact_match = raw_error_ticks.abs() <= 1e-9;
    let error_ticks = if exact_match { 0. } else { raw_error_ticks };
    let error_seconds = if exact_match { 0. } else { raw_error_seconds };
    let (error_text, spoken_error) = signed_timing_error_texts(error_seconds);
    let bpm_text = format_bpm(bpm);
    let direction = if error_seconds < 0. {
        "faster"
    } else {
        "slower"
    };
    let tie_text = if tie { " · tie→longer" } else { "" };
    let text = if exact_match {
        format!("nearest sync {division} · exact")
    } else {
        format!("nearest sync {division} · {error_text} {direction}{tie_text}")
    };
    let timing_sentence = if exact_match {
        format!(
            "The synchronized division exactly matches the effective free-running period at {bpm_text} BPM."
        )
    } else {
        format!(
            "The signed timing error is {spoken_error} ({error_ticks:+.2} ticks), meaning the synchronized division is {direction}; positive error means slower and negative error means faster."
        )
    };
    let tie_sentence = if tie {
        " The free period is exactly halfway between adjacent divisions; the deterministic tie selects the longer/slower division."
    } else {
        ""
    };
    Ok(LfoSyncPreviewView {
        state: LfoSyncPreviewState::Available,
        base_hz: Some(free_rate_hz),
        fine: Some(fine),
        effective_hz: Some(effective_hz),
        bpm: Some(bpm),
        free_period_ticks: Some(free_period_ticks),
        free_period_seconds: Some(free_period_seconds),
        division: Some(division.clone()),
        division_ticks: Some(division_ticks),
        division_hz: Some(division_hz),
        error_ticks: Some(error_ticks),
        error_seconds: Some(error_seconds),
        error_text: Some(error_text),
        exact_match,
        tie,
        tie_policy: "ties select the longer/slower division",
        text,
        accessibility_text: format!(
            "Nearest synchronized division preview: {division} at {} Hz at {bpm_text} BPM. The effective free rate is {} Hz after the canonical fine multiplier of {fine:.2}. {timing_sentence}{tie_sentence} This preview is read-only and does not modify the patch.",
            format_hz(division_hz),
            format_hz(effective_hz),
        ),
        state_reason: None,
        bounds,
    })
}

/// Exact positive rational arithmetic used only for presentation of musical
/// period relationships. Canonical fine values are binary floating-point
/// values; converting their exact binary representation avoids pretending that
/// a decimal approximation is the patch state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ExactPositiveRatio {
    numerator: u128,
    denominator: u128,
}

impl ExactPositiveRatio {
    fn reduced(numerator: u128, denominator: u128) -> Result<Self, String> {
        if numerator == 0 || denominator == 0 {
            return Err("Forge synchronized LFO ratio requires positive nonzero values".into());
        }
        let divisor = gcd_u128(numerator, denominator);
        Ok(Self {
            numerator: numerator / divisor,
            denominator: denominator / divisor,
        })
    }

    fn text(self) -> String {
        if self.denominator == 1 {
            self.numerator.to_string()
        } else {
            format!("{}/{}", self.numerator, self.denominator)
        }
    }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let next = a % b;
        a = b;
        b = next;
    }
    a.max(1)
}

fn lcm_u128(a: u128, b: u128) -> Option<u128> {
    (a / gcd_u128(a, b)).checked_mul(b)
}

/// Exact binary decomposition of a positive normal f64 as
/// `numerator / 2^denominator_power`, with powers of two reduced.
fn exact_binary_fraction(value: f64) -> Result<(u128, u32), String> {
    if !value.is_finite() || value <= 0. {
        return Err(
            "Forge synchronized LFO ratio fine multiplier must be finite and positive".into(),
        );
    }
    let bits = value.to_bits();
    let exponent_bits = ((bits >> 52) & 0x7ff) as i32;
    if exponent_bits == 0 || exponent_bits == 0x7ff {
        return Err(
            "Forge synchronized LFO ratio fine multiplier is not a normal binary value".into(),
        );
    }
    let mut numerator = (1_u128 << 52) | u128::from(bits & ((1_u64 << 52) - 1));
    let exponent = exponent_bits - 1023 - 52;
    let mut denominator_power = 0_u32;
    if exponent >= 0 {
        numerator = numerator
            .checked_shl(exponent as u32)
            .ok_or("Forge synchronized LFO ratio exact numerator overflow")?;
    } else {
        denominator_power = (-exponent) as u32;
    }
    while denominator_power > 0 && numerator.is_multiple_of(2) {
        numerator /= 2;
        denominator_power -= 1;
    }
    Ok((numerator, denominator_power))
}

impl ExactPositiveRatio {
    fn checked_mul(self, other: Self) -> Result<Self, String> {
        // Cross-reduce before multiplying to keep u128 headroom.
        let left = gcd_u128(self.numerator, other.denominator);
        let right = gcd_u128(other.numerator, self.denominator);
        let a = self.numerator / left;
        let b = other.denominator / left;
        let c = other.numerator / right;
        let d = self.denominator / right;
        let numerator = a
            .checked_mul(c)
            .ok_or("Forge exact ratio numerator overflow")?;
        let denominator = b
            .checked_mul(d)
            .ok_or("Forge exact ratio denominator overflow")?;
        ExactPositiveRatio::reduced(numerator, denominator)
    }

    fn checked_div(self, other: Self) -> Result<Self, String> {
        self.checked_mul(ExactPositiveRatio {
            numerator: other.denominator,
            denominator: other.numerator,
        })
    }

    /// self − other, exact; `None` when the difference is not positive
    /// (zero or negative spans are handled explicitly by callers).
    fn checked_sub_positive(self, other: Self) -> Result<Option<Self>, String> {
        let left = self
            .numerator
            .checked_mul(other.denominator)
            .ok_or("Forge exact ratio subtraction overflow")?;
        let right = other
            .numerator
            .checked_mul(self.denominator)
            .ok_or("Forge exact ratio subtraction overflow")?;
        if left <= right {
            return Ok(None);
        }
        let denominator = self
            .denominator
            .checked_mul(other.denominator)
            .ok_or("Forge exact ratio subtraction overflow")?;
        ExactPositiveRatio::reduced(left - right, denominator).map(Some)
    }
}

fn exact_nonnegative_fraction(value: f64) -> Result<Option<(u128, u32)>, String> {
    if value == 0. {
        return Ok(None);
    }
    exact_binary_fraction(value).map(Some)
}

fn exact_ratio_from_binary(parts: (u128, u32)) -> Result<ExactPositiveRatio, String> {
    let (numerator, power) = parts;
    ExactPositiveRatio::reduced(
        numerator,
        1_u128
            .checked_shl(power)
            .ok_or("Forge exact ratio shift overflow")?,
    )
}

fn exact_synchronized_period(ticks: i64, fine: f64) -> Result<ExactPositiveRatio, String> {
    if ticks <= 0 {
        return Err("Forge synchronized LFO ratio division period must be positive".into());
    }
    let (fine_minimum, fine_maximum) = canonical_physical_range("lfo1.fine")?;
    if !fine.is_finite() || !(fine_minimum..=fine_maximum).contains(&fine) {
        return Err("Forge synchronized LFO ratio fine multiplier must be finite and within the canonical descriptor range".into());
    }
    let (fine_numerator, fine_denominator_power) = exact_binary_fraction(fine)?;
    let numerator = (ticks as u128)
        .checked_shl(fine_denominator_power)
        .ok_or("Forge synchronized LFO ratio exact period overflow")?;
    ExactPositiveRatio::reduced(numerator, fine_numerator)
}

fn exact_cycle_count(
    common: ExactPositiveRatio,
    period: ExactPositiveRatio,
) -> Result<u128, String> {
    let numerator = common
        .numerator
        .checked_mul(period.denominator)
        .ok_or("Forge synchronized LFO ratio exact cycle count overflow")?;
    let denominator = common
        .denominator
        .checked_mul(period.numerator)
        .ok_or("Forge synchronized LFO ratio exact cycle count overflow")?;
    if denominator == 0 || numerator % denominator != 0 {
        return Err("Forge synchronized LFO ratio common cycle is not an exact multiple".into());
    }
    Ok(numerator / denominator)
}

/// Whether a requested cycle count has an exact canonical synchronized
/// division over the supplied beat span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncFitState {
    Exact,
    NoMatch,
}

/// Relationship of one candidate division to the exact period requested by
/// the host. Shorter periods are faster and complete more cycles in the same
/// span; longer periods are slower and complete fewer cycles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncFitDivisionRelation {
    Exact,
    ShorterFaster,
    LongerSlower,
}

/// One exact-fit or adjacent synchronized-division candidate. The canonical
/// wire is exposed for a later explicit host activation only: constructing
/// this view never applies it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitDivisionView {
    pub division: String,
    pub wire: Value,
    pub ticks: i64,
    pub relation: LfoSyncFitDivisionRelation,
    pub period_beats_numerator: String,
    pub period_beats_denominator: String,
    pub period_beats_text: String,
    pub cycles_in_span_numerator: String,
    pub cycles_in_span_denominator: String,
    pub cycles_in_span_text: String,
}

/// Read-only exact synchronized-division fit for a requested positive number
/// of cycles in a positive rational beat span. Exact integer and fractional
/// components are decimal strings so host-neutral serialization does not
/// round them through floats.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitView {
    pub state: LfoSyncFitState,
    pub requested_cycles: String,
    pub span_beats_numerator: String,
    pub span_beats_denominator: String,
    pub span_beats_text: String,
    pub span_ticks_numerator: String,
    pub span_ticks_denominator: String,
    pub span_ticks_text: String,
    pub required_period_ticks_numerator: String,
    pub required_period_ticks_denominator: String,
    pub required_period_ticks_text: String,
    pub exact: Option<LfoSyncFitDivisionView>,
    pub shorter_faster: Option<LfoSyncFitDivisionView>,
    pub longer_slower: Option<LfoSyncFitDivisionView>,
    pub no_match_reason: Option<String>,
    pub tempo_independent: bool,
    pub application_policy: &'static str,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

fn exact_ratio_fields(ratio: ExactPositiveRatio) -> (String, String, String) {
    (
        ratio.numerator.to_string(),
        ratio.denominator.to_string(),
        ratio.text(),
    )
}

fn exact_unit_text(ratio: ExactPositiveRatio, singular: &str, plural: &str) -> String {
    if ratio.denominator == 1 {
        let unit = if ratio.numerator == 1 {
            singular
        } else {
            plural
        };
        format!("{} {unit}", ratio.numerator)
    } else {
        format!("{} {plural}", ratio.text())
    }
}

fn exact_unit_text_parts(
    numerator: &str,
    denominator: &str,
    text: &str,
    singular: &str,
    plural: &str,
) -> String {
    if denominator == "1" {
        let unit = if numerator == "1" { singular } else { plural };
        format!("{numerator} {unit}")
    } else {
        format!("{text} {plural}")
    }
}

fn fit_division_view(
    division: &CanonicalSyncDivision,
    relation: LfoSyncFitDivisionRelation,
    span_ticks_numerator: u128,
    span_ticks_denominator: u128,
) -> Result<LfoSyncFitDivisionView, String> {
    let ticks = u128::try_from(division.ticks)
        .map_err(|_| "Forge synchronized division fit period must be positive".to_owned())?;
    let period_beats = ExactPositiveRatio::reduced(ticks, 960)?;
    let cycles_denominator = span_ticks_denominator
        .checked_mul(ticks)
        .ok_or("Forge synchronized division fit exact cycle-count overflow")?;
    let cycles = ExactPositiveRatio::reduced(span_ticks_numerator, cycles_denominator)?;
    let (period_beats_numerator, period_beats_denominator, period_beats_text) =
        exact_ratio_fields(period_beats);
    let (cycles_in_span_numerator, cycles_in_span_denominator, cycles_in_span_text) =
        exact_ratio_fields(cycles);
    Ok(LfoSyncFitDivisionView {
        division: division.value.clone(),
        wire: division.wire.clone(),
        ticks: division.ticks,
        relation,
        period_beats_numerator,
        period_beats_denominator,
        period_beats_text,
        cycles_in_span_numerator,
        cycles_in_span_denominator,
        cycles_in_span_text,
    })
}

fn compare_division_to_required(
    division_ticks: i64,
    required: ExactPositiveRatio,
) -> Result<std::cmp::Ordering, String> {
    let ticks = u128::try_from(division_ticks)
        .map_err(|_| "Forge synchronized division fit period must be positive".to_owned())?;
    // Compare `ticks` with `numerator / denominator` without forming the
    // cross product. Host beat spans are exact u64 rationals, and reducing
    // the required period can still leave denominators too large for a u128
    // cross multiplication after multiplication by the division length.
    let quotient = required.numerator / ticks;
    let remainder = required.numerator % ticks;
    Ok(match required.denominator.cmp(&quotient) {
        std::cmp::Ordering::Less => std::cmp::Ordering::Less,
        std::cmp::Ordering::Greater => std::cmp::Ordering::Greater,
        std::cmp::Ordering::Equal => {
            if remainder == 0 {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Less
            }
        }
    })
}

/// Derive the canonical synchronized division whose period exactly fits
/// `requested_cycles` cycles in `span_beats_numerator / span_beats_denominator`
/// beats. The span is rational rather than a float, so common musical fractions
/// such as half a beat remain exact. Hosts working in canonical ticks can pass
/// `ticks / 960` without a tempo conversion. When no exact division exists,
/// the nearest shorter/faster and longer/slower canonical divisions are
/// returned as read-only adjacent alternatives; neither is applied.
pub fn lfo_sync_fit_view(
    requested_cycles: u64,
    span_beats_numerator: u64,
    span_beats_denominator: u64,
    bounds: LogicalRect,
) -> Result<LfoSyncFitView, String> {
    if requested_cycles == 0 {
        return Err(
            "Forge synchronized division fit requested cycle count must be positive".into(),
        );
    }
    if span_beats_numerator == 0 {
        return Err("Forge synchronized division fit beat span must be positive".into());
    }
    if span_beats_denominator == 0 {
        return Err(
            "Forge synchronized division fit beat-span denominator must be positive".into(),
        );
    }
    let span_ticks_numerator_raw = u128::from(span_beats_numerator)
        .checked_mul(960)
        .ok_or("Forge synchronized division fit exact span overflow")?;
    let span_ticks_denominator_raw = u128::from(span_beats_denominator);
    let required_denominator = span_ticks_denominator_raw
        .checked_mul(u128::from(requested_cycles))
        .ok_or("Forge synchronized division fit exact requested-period overflow")?;
    let span_beats =
        ExactPositiveRatio::reduced(u128::from(span_beats_numerator), span_ticks_denominator_raw)?;
    let span_ticks =
        ExactPositiveRatio::reduced(span_ticks_numerator_raw, span_ticks_denominator_raw)?;
    let required = ExactPositiveRatio::reduced(span_ticks_numerator_raw, required_denominator)?;

    let mut exact_division = None;
    let mut shorter_division = None;
    let mut longer_division = None;
    for division in canonical_sync_divisions()? {
        match compare_division_to_required(division.ticks, required)? {
            std::cmp::Ordering::Less => shorter_division = Some(division),
            std::cmp::Ordering::Equal => {
                exact_division = Some(division);
                break;
            }
            std::cmp::Ordering::Greater => {
                longer_division = Some(division);
                break;
            }
        }
    }

    let exact = exact_division
        .as_ref()
        .map(|division| {
            fit_division_view(
                division,
                LfoSyncFitDivisionRelation::Exact,
                span_ticks_numerator_raw,
                span_ticks_denominator_raw,
            )
        })
        .transpose()?;
    let shorter_faster = if exact.is_some() {
        None
    } else {
        shorter_division
            .as_ref()
            .map(|division| {
                fit_division_view(
                    division,
                    LfoSyncFitDivisionRelation::ShorterFaster,
                    span_ticks_numerator_raw,
                    span_ticks_denominator_raw,
                )
            })
            .transpose()?
    };
    let longer_slower = if exact.is_some() {
        None
    } else {
        longer_division
            .as_ref()
            .map(|division| {
                fit_division_view(
                    division,
                    LfoSyncFitDivisionRelation::LongerSlower,
                    span_ticks_numerator_raw,
                    span_ticks_denominator_raw,
                )
            })
            .transpose()?
    };

    let state = if exact.is_some() {
        LfoSyncFitState::Exact
    } else {
        LfoSyncFitState::NoMatch
    };
    let requested_text = exact_unit_text(
        ExactPositiveRatio::reduced(u128::from(requested_cycles), 1)?,
        "cycle",
        "cycles",
    );
    let span_text = exact_unit_text(span_beats, "beat", "beats");
    let required_text = exact_unit_text(required, "canonical tick", "canonical ticks");
    let no_match_reason = if state == LfoSyncFitState::NoMatch {
        Some(match (&shorter_faster, &longer_slower) {
            (None, Some(longer)) => format!(
                "the required period of {required_text} is shorter than every canonical synchronized division; the fastest adjacent choice is {}",
                longer.division
            ),
            (Some(shorter), None) => format!(
                "the required period of {required_text} is longer than every canonical synchronized division; the slowest adjacent choice is {}",
                shorter.division
            ),
            (Some(shorter), Some(longer)) => format!(
                "the required period of {required_text} lies between adjacent canonical synchronized divisions {} and {}",
                shorter.division, longer.division
            ),
            (None, None) => "the canonical synchronized division table is empty".into(),
        })
    } else {
        None
    };

    let text = if let Some(exact) = &exact {
        format!(
            "sync fit {} · exact {} in {}",
            exact.division, requested_text, span_text
        )
    } else {
        let mut text = "no exact sync fit".to_owned();
        if let Some(shorter) = &shorter_faster {
            text.push_str(&format!(" · faster {}", shorter.division));
        }
        if let Some(longer) = &longer_slower {
            text.push_str(&format!(" · slower {}", longer.division));
        }
        text
    };
    let accessibility_text = if let Some(exact) = &exact {
        format!(
            "Exact synchronized division fit: {} completes exactly {} in {}. Its period is {} ticks ({}). The derivation is tempo independent, read-only and does not apply {} or modify the patch.",
            exact.division,
            requested_text,
            span_text,
            exact.ticks,
            exact_unit_text_parts(
                &exact.period_beats_numerator,
                &exact.period_beats_denominator,
                &exact.period_beats_text,
                "beat",
                "beats"
            ),
            exact.division,
        )
    } else {
        let mut sentence = format!(
            "No canonical synchronized division exactly fits {} in {}. The required period is {required_text}.",
            requested_text, span_text
        );
        if let Some(shorter) = &shorter_faster {
            sentence.push_str(&format!(
                " The adjacent shorter/faster choice is {} at {} ticks, completing {} in the same span.",
                shorter.division,
                shorter.ticks,
                exact_unit_text_parts(
                    &shorter.cycles_in_span_numerator,
                    &shorter.cycles_in_span_denominator,
                    &shorter.cycles_in_span_text,
                    "cycle",
                    "cycles"
                )
            ));
        }
        if let Some(longer) = &longer_slower {
            sentence.push_str(&format!(
                " The adjacent longer/slower choice is {} at {} ticks, completing {} in the same span.",
                longer.division,
                longer.ticks,
                exact_unit_text_parts(
                    &longer.cycles_in_span_numerator,
                    &longer.cycles_in_span_denominator,
                    &longer.cycles_in_span_text,
                    "cycle",
                    "cycles"
                )
            ));
        }
        sentence.push_str(
            " No division is applied and the patch is not modified. The derivation is tempo independent.",
        );
        sentence
    };

    let (span_beats_numerator, span_beats_denominator, span_beats_text) =
        exact_ratio_fields(span_beats);
    let (span_ticks_numerator, span_ticks_denominator, span_ticks_text) =
        exact_ratio_fields(span_ticks);
    let (
        required_period_ticks_numerator,
        required_period_ticks_denominator,
        required_period_ticks_text,
    ) = exact_ratio_fields(required);
    Ok(LfoSyncFitView {
        state,
        requested_cycles: requested_cycles.to_string(),
        span_beats_numerator,
        span_beats_denominator,
        span_beats_text,
        span_ticks_numerator,
        span_ticks_denominator,
        span_ticks_text,
        required_period_ticks_numerator,
        required_period_ticks_denominator,
        required_period_ticks_text,
        exact,
        shorter_faster,
        longer_slower,
        no_match_reason,
        tempo_independent: true,
        application_policy: "read-only derivation; no exact or adjacent division is applied",
        text,
        accessibility_text,
        bounds,
    })
}

/// Whether two requested cycle counts both have exact canonical synchronized
/// divisions over one shared beat span.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncFitPairState {
    ExactPair,
    NoExactPair,
}

/// Exact shortest common repeat of the two fitted canonical base synchronized
/// periods before the separate fine multiplier. Counts are integers because
/// the repeat is the least common multiple of the two canonical tick periods.
/// This is tempo independent.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairRepeatView {
    pub ticks: u64,
    pub beats_numerator: String,
    pub beats_denominator: String,
    pub beats_text: String,
    pub cycles_a: u64,
    pub cycles_b: u64,
    pub text: String,
    pub accessibility_text: String,
}

fn sync_fit_pair_repeat(
    ticks_a: i64,
    ticks_b: i64,
    lfo_a: usize,
    lfo_b: usize,
) -> Result<LfoSyncFitPairRepeatView, String> {
    let ticks_a = u128::try_from(ticks_a)
        .map_err(|_| "Forge synchronized fit pair periods must be positive".to_owned())?;
    let ticks_b = u128::try_from(ticks_b)
        .map_err(|_| "Forge synchronized fit pair periods must be positive".to_owned())?;
    let repeat =
        lcm_u128(ticks_a, ticks_b).ok_or("Forge synchronized fit pair common-repeat overflow")?;
    let cycles_a = repeat / ticks_a;
    let cycles_b = repeat / ticks_b;
    let ticks = u64::try_from(repeat)
        .map_err(|_| "Forge synchronized fit pair common-repeat exceeds u64".to_owned())?;
    let cycles_a_u64 = u64::try_from(cycles_a)
        .map_err(|_| "Forge synchronized fit pair repeat cycle count exceeds u64".to_owned())?;
    let cycles_b_u64 = u64::try_from(cycles_b)
        .map_err(|_| "Forge synchronized fit pair repeat cycle count exceeds u64".to_owned())?;
    let beats = ExactPositiveRatio::reduced(repeat, 960)?;
    let (beats_numerator, beats_denominator, beats_text) = exact_ratio_fields(beats);
    let beats_spoken = exact_unit_text_parts(
        &beats_numerator,
        &beats_denominator,
        &beats_text,
        "beat",
        "beats",
    );
    let cycles_a_text =
        exact_unit_text(ExactPositiveRatio::reduced(cycles_a, 1)?, "cycle", "cycles");
    let cycles_b_text =
        exact_unit_text(ExactPositiveRatio::reduced(cycles_b, 1)?, "cycle", "cycles");
    Ok(LfoSyncFitPairRepeatView {
        ticks,
        beats_numerator,
        beats_denominator,
        beats_text: beats_text.clone(),
        cycles_a: cycles_a_u64,
        cycles_b: cycles_b_u64,
        text: format!(
            "common repeat {ticks} ticks · {beats_text} beats · L{lfo_a} {cycles_a_text} · L{lfo_b} {cycles_b_text}"
        ),
        accessibility_text: format!(
            "The shortest common repeat is exactly {ticks} canonical ticks, {beats_spoken}. It contains {cycles_a_text} for LFO {lfo_a} and {cycles_b_text} for LFO {lfo_b}."
        ),
    })
}

/// Captured state whose exact recheck prevents a stale paired fit activation.
/// Pattern state is captured as the exact sparse patch value because rate
/// patterns are structural rather than scalar descriptor values.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairCapturedLfo {
    pub lfo: usize,
    pub sync_key: String,
    pub sync_wire: Value,
    pub origin_key: String,
    pub origin_wire: Value,
    pub global_key: String,
    pub global_wire: Value,
    pub fine_key: String,
    pub fine_wire: Value,
    pub pattern_key: String,
    pub pattern_wire: Option<Value>,
}

impl LfoSyncFitPairCapturedLfo {
    fn capture(draft: &Draft, lfo: usize) -> Result<Self, String> {
        let sync_key = lfo_key(lfo, "sync")
            .ok_or("Forge synchronized fit pair requires LFO indices 1..=4")?
            .to_owned();
        let origin_key = lfo_key(lfo, "origin")
            .ok_or("Forge synchronized fit pair requires LFO indices 1..=4")?
            .to_owned();
        let global_key = lfo_key(lfo, "global")
            .ok_or("Forge synchronized fit pair requires LFO indices 1..=4")?
            .to_owned();
        let fine_key = lfo_key(lfo, "fine")
            .ok_or("Forge synchronized fit pair requires LFO indices 1..=4")?
            .to_owned();
        let pattern_key = format!("lfo{lfo}.pattern");
        let pattern_wire = draft.patch()["set"].get(&pattern_key).cloned();
        if pattern_wire.as_ref().is_some_and(Value::is_object) {
            return Err(format!(
                "Forge synchronized fit pair is unavailable while a rate pattern owns LFO {lfo} step timing"
            ));
        }
        Ok(Self {
            lfo,
            sync_wire: draft
                .value(&sync_key)
                .ok_or("Forge synchronized fit pair missing sync state")?,
            sync_key,
            origin_wire: draft
                .value(&origin_key)
                .ok_or("Forge synchronized fit pair missing origin state")?,
            origin_key,
            global_wire: draft
                .value(&global_key)
                .ok_or("Forge synchronized fit pair missing global state")?,
            global_key,
            fine_wire: draft
                .value(&fine_key)
                .ok_or("Forge synchronized fit pair missing fine state")?,
            fine_key,
            pattern_wire,
            pattern_key,
        })
    }

    fn matches(&self, draft: &Draft) -> bool {
        draft.value(&self.sync_key) == Some(self.sync_wire.clone())
            && draft.value(&self.origin_key) == Some(self.origin_wire.clone())
            && draft.value(&self.global_key) == Some(self.global_wire.clone())
            && draft.value(&self.fine_key) == Some(self.fine_wire.clone())
            && draft.patch()["set"].get(&self.pattern_key).cloned() == self.pattern_wire
    }
}

/// Host-supplied paired synchronized-fit request. Counts are exact positive
/// integers and the shared beat span is an exact positive rational.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LfoSyncFitPairRequest {
    pub lfo_a: usize,
    pub requested_cycles_a: u64,
    pub lfo_b: usize,
    pub requested_cycles_b: u64,
    pub span_beats_numerator: u64,
    pub span_beats_denominator: u64,
}

/// Whether the host-requested beat span is itself an exact common span for
/// the two requested cycle counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncSpanPairState {
    ExactSpan,
    UnavailableSpan,
    NoCommonSpan,
}

/// One canonical division assignment supporting the same exact common span.
/// Wires identify the canonical choices for host presentation or a later
/// explicit host-owned transaction; constructing this view applies neither.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncSpanPairAssignmentView {
    pub division_a: String,
    pub wire_a: Value,
    pub ticks_a: i64,
    pub division_b: String,
    pub wire_b: Value,
    pub ticks_b: i64,
    pub text: String,
}

/// One exact common beat span. Canonical ticks are an integer because the
/// span is a whole number of cycles of both canonical base periods. Exact
/// integer and fractional components are decimal strings rather than floats.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncSpanPairSpanView {
    pub span_ticks: String,
    pub span_ticks_text: String,
    pub span_beats_numerator: String,
    pub span_beats_denominator: String,
    pub span_beats_text: String,
    pub assignments: Vec<LfoSyncSpanPairAssignmentView>,
    pub text: String,
    pub accessibility_text: String,
}

fn sync_span_pair_assignment_view(
    division_a: &CanonicalSyncDivision,
    division_b: &CanonicalSyncDivision,
    lfo_a: usize,
    lfo_b: usize,
) -> LfoSyncSpanPairAssignmentView {
    LfoSyncSpanPairAssignmentView {
        division_a: division_a.value.clone(),
        wire_a: division_a.wire.clone(),
        ticks_a: division_a.ticks,
        division_b: division_b.value.clone(),
        wire_b: division_b.wire.clone(),
        ticks_b: division_b.ticks,
        text: format!(
            "L{lfo_a} {} ({} ticks) · L{lfo_b} {} ({} ticks)",
            division_a.value, division_a.ticks, division_b.value, division_b.ticks
        ),
    }
}

fn sync_span_pair_span_view(
    span_ticks: u128,
    mut assignments: Vec<(&CanonicalSyncDivision, &CanonicalSyncDivision)>,
    lfo_a: usize,
    lfo_b: usize,
) -> Result<LfoSyncSpanPairSpanView, String> {
    assignments.sort_by_key(|(division_a, division_b)| (division_a.ticks, division_b.ticks));
    let assignments = assignments
        .into_iter()
        .map(|(division_a, division_b)| {
            sync_span_pair_assignment_view(division_a, division_b, lfo_a, lfo_b)
        })
        .collect::<Vec<_>>();
    let beats = ExactPositiveRatio::reduced(span_ticks, 960)?;
    let (span_beats_numerator, span_beats_denominator, span_beats_text) = exact_ratio_fields(beats);
    let beats_spoken = exact_unit_text_parts(
        &span_beats_numerator,
        &span_beats_denominator,
        &span_beats_text,
        "beat",
        "beats",
    );
    let assignment_text = assignments
        .iter()
        .map(|assignment| assignment.text.as_str())
        .collect::<Vec<_>>()
        .join(" or ");
    let assignment_count = assignments.len();
    let text = format!(
        "{beats_spoken} · {assignment_text}{}",
        if assignment_count > 1 {
            format!(" · {assignment_count} assignments")
        } else {
            String::new()
        }
    );
    Ok(LfoSyncSpanPairSpanView {
        span_ticks: span_ticks.to_string(),
        span_ticks_text: span_ticks.to_string(),
        span_beats_numerator,
        span_beats_denominator,
        span_beats_text,
        assignments,
        text,
        accessibility_text: format!(
            "Common span exactly {span_ticks} canonical ticks, {beats_spoken}. Canonical assignments: {assignment_text}. Each requested cycle count is exact in this span."
        ),
    })
}

fn compare_positive_integer_to_ratio(
    integer: u128,
    ratio: ExactPositiveRatio,
) -> std::cmp::Ordering {
    // Compare `integer` with `numerator / denominator` without forming the
    // cross product. This is the integer-span analogue of the division-fit
    // comparison and remains exact for very large host cycle counts.
    let quotient = ratio.numerator / integer;
    let remainder = ratio.numerator % integer;
    match ratio.denominator.cmp(&quotient) {
        std::cmp::Ordering::Less => std::cmp::Ordering::Less,
        std::cmp::Ordering::Greater => std::cmp::Ordering::Greater,
        std::cmp::Ordering::Equal => {
            if remainder == 0 {
                std::cmp::Ordering::Equal
            } else {
                std::cmp::Ordering::Less
            }
        }
    }
}

/// Read-only derivation of every common beat span supported by two requested
/// cycle counts and the canonical synchronized-division table. For a common
/// span `S` ticks, the chosen divisions `A` and `B` satisfy
/// `cycles_a * ticks_a == cycles_b * ticks_b == S`. The requested host span is
/// classified exactly; when unavailable, the nearest smaller and larger common
/// spans are exposed as read-only alternatives. Neither LFO is changed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncSpanPairView {
    pub state: LfoSyncSpanPairState,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub requested_cycles_a: String,
    pub requested_cycles_b: String,
    pub requested_span_beats_numerator: String,
    pub requested_span_beats_denominator: String,
    pub requested_span_beats_text: String,
    pub requested_span_ticks_numerator: String,
    pub requested_span_ticks_denominator: String,
    pub requested_span_ticks_text: String,
    pub common_span_count: usize,
    pub common_spans: Vec<LfoSyncSpanPairSpanView>,
    pub matching_span_index: Option<usize>,
    pub matching_span: Option<LfoSyncSpanPairSpanView>,
    pub smaller_span: Option<LfoSyncSpanPairSpanView>,
    pub larger_span: Option<LfoSyncSpanPairSpanView>,
    pub tempo_independent: bool,
    pub application_policy: &'static str,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Derive all exact common beat spans for the paired request. This function
/// is pure canonical mathematics over base synchronized divisions before the
/// separate fine multiplier: it does not inspect or mutate draft patch state,
/// and active rate patterns do not matter because no write is offered here.
pub fn lfo_sync_span_pair_view(
    request: LfoSyncFitPairRequest,
    bounds: LogicalRect,
) -> Result<LfoSyncSpanPairView, String> {
    let LfoSyncFitPairRequest {
        lfo_a,
        requested_cycles_a,
        lfo_b,
        requested_cycles_b,
        span_beats_numerator,
        span_beats_denominator,
    } = request;
    if !(1..=4).contains(&lfo_a) || !(1..=4).contains(&lfo_b) {
        return Err("Forge synchronized span pair requires LFO indices 1..=4".into());
    }
    if lfo_a == lfo_b {
        return Err("Forge synchronized span pair requires two distinct LFOs".into());
    }
    if requested_cycles_a == 0 || requested_cycles_b == 0 {
        return Err("Forge synchronized span pair cycle counts must be positive".into());
    }
    if span_beats_numerator == 0 {
        return Err("Forge synchronized span pair beat span must be positive".into());
    }
    if span_beats_denominator == 0 {
        return Err("Forge synchronized span pair beat-span denominator must be positive".into());
    }

    let divisions = canonical_sync_divisions()?;
    let mut raw_spans: Vec<(u128, Vec<(&CanonicalSyncDivision, &CanonicalSyncDivision)>)> =
        Vec::new();
    for division_a in &divisions {
        let ticks_a = u128::try_from(division_a.ticks)
            .map_err(|_| "Forge synchronized span pair periods must be positive".to_owned())?;
        let span_a = u128::from(requested_cycles_a)
            .checked_mul(ticks_a)
            .ok_or("Forge synchronized span pair exact span overflow")?;
        for division_b in &divisions {
            let ticks_b = u128::try_from(division_b.ticks)
                .map_err(|_| "Forge synchronized span pair periods must be positive".to_owned())?;
            let span_b = u128::from(requested_cycles_b)
                .checked_mul(ticks_b)
                .ok_or("Forge synchronized span pair exact span overflow")?;
            if span_a != span_b {
                continue;
            }
            if let Some((_, assignments)) = raw_spans.iter_mut().find(|(ticks, _)| *ticks == span_a)
            {
                assignments.push((division_a, division_b));
            } else {
                raw_spans.push((span_a, vec![(division_a, division_b)]));
            }
        }
    }
    raw_spans.sort_by_key(|(ticks, _)| *ticks);

    let requested_ticks_numerator_raw = u128::from(span_beats_numerator)
        .checked_mul(960)
        .ok_or("Forge synchronized span pair exact requested-span overflow")?;
    let requested_ticks = ExactPositiveRatio::reduced(
        requested_ticks_numerator_raw,
        u128::from(span_beats_denominator),
    )?;
    let mut matching_span_index = None;
    let mut smaller_span_index = None;
    let mut larger_span_index = None;
    for (index, (ticks, _)) in raw_spans.iter().enumerate() {
        match compare_positive_integer_to_ratio(*ticks, requested_ticks) {
            std::cmp::Ordering::Less => smaller_span_index = Some(index),
            std::cmp::Ordering::Equal => {
                matching_span_index = Some(index);
                break;
            }
            std::cmp::Ordering::Greater => {
                larger_span_index = Some(index);
                break;
            }
        }
    }
    let exact_requested = matching_span_index.is_some();
    if exact_requested {
        smaller_span_index = None;
        larger_span_index = None;
    }

    let common_spans = raw_spans
        .into_iter()
        .map(|(ticks, assignments)| sync_span_pair_span_view(ticks, assignments, lfo_a, lfo_b))
        .collect::<Result<Vec<_>, _>>()?;
    let matching_span = matching_span_index.map(|index| common_spans[index].clone());
    let smaller_span = (!exact_requested)
        .then(|| smaller_span_index.map(|index| common_spans[index].clone()))
        .flatten();
    let larger_span = (!exact_requested)
        .then(|| larger_span_index.map(|index| common_spans[index].clone()))
        .flatten();
    let state = if common_spans.is_empty() {
        LfoSyncSpanPairState::NoCommonSpan
    } else if exact_requested {
        LfoSyncSpanPairState::ExactSpan
    } else {
        LfoSyncSpanPairState::UnavailableSpan
    };

    let requested_span_beats = ExactPositiveRatio::reduced(
        u128::from(span_beats_numerator),
        u128::from(span_beats_denominator),
    )?;
    let (
        requested_span_beats_numerator,
        requested_span_beats_denominator,
        requested_span_beats_text,
    ) = exact_ratio_fields(requested_span_beats);
    let (
        requested_span_ticks_numerator,
        requested_span_ticks_denominator,
        requested_span_ticks_text,
    ) = exact_ratio_fields(requested_ticks);
    let requested_span_spoken = exact_unit_text_parts(
        &requested_span_beats_numerator,
        &requested_span_beats_denominator,
        &requested_span_beats_text,
        "beat",
        "beats",
    );
    let cycles_a_text = exact_unit_text(
        ExactPositiveRatio::reduced(u128::from(requested_cycles_a), 1)?,
        "cycle",
        "cycles",
    );
    let cycles_b_text = exact_unit_text(
        ExactPositiveRatio::reduced(u128::from(requested_cycles_b), 1)?,
        "cycle",
        "cycles",
    );
    let common_span_count = common_spans.len();
    let (text, accessibility_text) = match state {
        LfoSyncSpanPairState::ExactSpan => {
            let matching = matching_span
                .as_ref()
                .ok_or("Forge synchronized span pair missing exact matching span")?;
            (
                format!("exact common span {requested_span_spoken}"),
                format!(
                    "Exact common beat span: {requested_span_spoken} supports LFO {lfo_a} {cycles_a_text} and LFO {lfo_b} {cycles_b_text} with canonical synchronized divisions. {} There are {common_span_count} exact common spans in total. This derivation is tempo independent, read-only and does not change either LFO.",
                    matching.accessibility_text,
                ),
            )
        }
        LfoSyncSpanPairState::UnavailableSpan => {
            let mut visual = format!("span unavailable · {common_span_count} common");
            let mut spoken = format!(
                "Requested beat span {requested_span_spoken} is not an exact common span for LFO {lfo_a} {cycles_a_text} and LFO {lfo_b} {cycles_b_text}."
            );
            if let Some(smaller) = &smaller_span {
                visual.push_str(&format!(" · smaller {}", smaller.text));
                spoken.push_str(&format!(
                    " The nearest smaller exact alternative is {}.",
                    smaller.accessibility_text
                ));
            }
            if let Some(larger) = &larger_span {
                visual.push_str(&format!(" · larger {}", larger.text));
                spoken.push_str(&format!(
                    " The nearest larger exact alternative is {}.",
                    larger.accessibility_text
                ));
            }
            spoken.push_str(&format!(
                " All {common_span_count} exact common spans are exposed. These alternatives are read-only and neither LFO is changed."
            ));
            (visual, spoken)
        }
        LfoSyncSpanPairState::NoCommonSpan => (
            "no common exact span".to_owned(),
            format!(
                "No pair of canonical synchronized divisions can satisfy LFO {lfo_a} {cycles_a_text} and LFO {lfo_b} {cycles_b_text} over any one common beat span. No nearest alternatives exist. This derivation is read-only and neither LFO is changed."
            ),
        ),
    };
    Ok(LfoSyncSpanPairView {
        state,
        lfo_a,
        lfo_b,
        requested_cycles_a: requested_cycles_a.to_string(),
        requested_cycles_b: requested_cycles_b.to_string(),
        requested_span_beats_numerator,
        requested_span_beats_denominator,
        requested_span_beats_text,
        requested_span_ticks_numerator,
        requested_span_ticks_denominator,
        requested_span_ticks_text,
        common_span_count,
        common_spans,
        matching_span_index,
        matching_span,
        smaller_span,
        larger_span,
        tempo_independent: true,
        application_policy: "read-only derivation; no beat span or division is applied; neither LFO is changed",
        text,
        accessibility_text,
        bounds,
    })
}

/// Captured paired synchronized-fit preview. Construction derives both sides
/// read-only as canonical base divisions before the separate fine multiplier.
/// Commit revalidates that both captured LFO sync, origin, global, fine and
/// rate-pattern states are unchanged, validates the complete paired target
/// patch before assignment, and writes both canonical sync choices in one
/// draft revision while leaving fine unchanged. If either requested count has
/// no exact division, no target pair exists and commit is a nonmutating
/// refusal rather than a partial application.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairPreview {
    pub state: LfoSyncFitPairState,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub requested_cycles_a: String,
    pub requested_cycles_b: String,
    pub span_beats_numerator: String,
    pub span_beats_denominator: String,
    pub span_beats_text: String,
    pub first: LfoSyncFitView,
    pub second: LfoSyncFitView,
    pub common_repeat: Option<LfoSyncFitPairRepeatView>,
    pub target_sync_wire_a: Option<Value>,
    pub target_sync_wire_b: Option<Value>,
    pub captured_a: LfoSyncFitPairCapturedLfo,
    pub captured_b: LfoSyncFitPairCapturedLfo,
    pub tempo_independent: bool,
    pub application_policy: &'static str,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

impl LfoSyncFitPairPreview {
    /// Capture two exact-fit derivations over one shared rational beat span.
    /// Invalid indices, duplicate LFOs and nonpositive counts/span are input
    /// errors. A canonical no-match on either side is represented in the
    /// preview rather than thrown, so hosts can explain why paired activation
    /// is unavailable without losing the adjacent alternatives.
    pub fn capture(
        draft: &Draft,
        request: LfoSyncFitPairRequest,
        bounds: LogicalRect,
    ) -> Result<Self, String> {
        let LfoSyncFitPairRequest {
            lfo_a,
            requested_cycles_a,
            lfo_b,
            requested_cycles_b,
            span_beats_numerator,
            span_beats_denominator,
        } = request;
        if !(1..=4).contains(&lfo_a) || !(1..=4).contains(&lfo_b) {
            return Err("Forge synchronized fit pair requires LFO indices 1..=4".into());
        }
        if lfo_a == lfo_b {
            return Err("Forge synchronized fit pair requires two distinct LFOs".into());
        }
        let first_bounds = LogicalRect::new(bounds.x, bounds.y, bounds.width, bounds.height / 2.);
        let second_bounds = LogicalRect::new(
            bounds.x,
            bounds.y + bounds.height / 2.,
            bounds.width,
            bounds.height - bounds.height / 2.,
        );
        let first = lfo_sync_fit_view(
            requested_cycles_a,
            span_beats_numerator,
            span_beats_denominator,
            first_bounds,
        )?;
        let second = lfo_sync_fit_view(
            requested_cycles_b,
            span_beats_numerator,
            span_beats_denominator,
            second_bounds,
        )?;
        let exact_a = first.exact.clone();
        let exact_b = second.exact.clone();
        let state = if exact_a.is_some() && exact_b.is_some() {
            LfoSyncFitPairState::ExactPair
        } else {
            LfoSyncFitPairState::NoExactPair
        };
        let common_repeat = match (exact_a.as_ref(), exact_b.as_ref()) {
            (Some(a), Some(b)) => Some(sync_fit_pair_repeat(a.ticks, b.ticks, lfo_a, lfo_b)?),
            _ => None,
        };
        let span_text = first.span_beats_text.clone();
        let cycles_a_text = exact_unit_text(
            ExactPositiveRatio::reduced(u128::from(requested_cycles_a), 1)?,
            "cycle",
            "cycles",
        );
        let cycles_b_text = exact_unit_text(
            ExactPositiveRatio::reduced(u128::from(requested_cycles_b), 1)?,
            "cycle",
            "cycles",
        );
        let span_spoken = exact_unit_text_parts(
            &first.span_beats_numerator,
            &first.span_beats_denominator,
            &first.span_beats_text,
            "beat",
            "beats",
        );
        let (text, accessibility_text) = if let (Some(a), Some(b), Some(repeat)) =
            (exact_a.as_ref(), exact_b.as_ref(), common_repeat.as_ref())
        {
            (
                format!(
                    "sync pair L{lfo_a} {} · L{lfo_b} {} · repeat {}",
                    a.division, b.division, repeat.ticks
                ),
                format!(
                    "Exact synchronized period pair: LFO {lfo_a} uses base division {} for {cycles_a_text} and LFO {lfo_b} uses base division {} for {cycles_b_text} over {span_spoken}, before canonical fine. {} Activation is all-or-nothing, leaves fine unchanged, rechecks captured host edits, and never applies only one side.",
                    a.division, b.division, repeat.accessibility_text,
                ),
            )
        } else {
            let mut sentence = format!(
                "No exact synchronized period pair fits LFO {lfo_a} {cycles_a_text} and LFO {lfo_b} {cycles_b_text} over {span_spoken}."
            );
            if exact_a.is_none() {
                sentence.push_str(&format!(" LFO {lfo_a} has no exact division."));
            }
            if exact_b.is_none() {
                sentence.push_str(&format!(" LFO {lfo_b} has no exact division."));
            }
            sentence.push_str(
                " Partial application is refused: neither side is applied. Adjacent alternatives remain read-only previews.",
            );
            (
                "no exact sync pair · partial application refused".to_owned(),
                sentence,
            )
        };
        Ok(Self {
            state,
            lfo_a,
            lfo_b,
            requested_cycles_a: requested_cycles_a.to_string(),
            requested_cycles_b: requested_cycles_b.to_string(),
            span_beats_numerator: first.span_beats_numerator.clone(),
            span_beats_denominator: first.span_beats_denominator.clone(),
            span_beats_text: span_text,
            first,
            second,
            common_repeat,
            target_sync_wire_a: (state == LfoSyncFitPairState::ExactPair)
                .then(|| exact_a.as_ref().map(|division| division.wire.clone()))
                .flatten(),
            target_sync_wire_b: (state == LfoSyncFitPairState::ExactPair)
                .then(|| exact_b.as_ref().map(|division| division.wire.clone()))
                .flatten(),
            captured_a: LfoSyncFitPairCapturedLfo::capture(draft, lfo_a)?,
            captured_b: LfoSyncFitPairCapturedLfo::capture(draft, lfo_b)?,
            tempo_independent: true,
            application_policy: "paired activation is all-or-nothing over canonical base divisions before fine; no exact side is applied alone and fine is unchanged",
            text,
            accessibility_text,
            bounds,
        })
    }

    fn target_patch(&self, draft: &Draft) -> Result<Value, String> {
        let (Some(target_a), Some(target_b)) = (
            self.target_sync_wire_a.as_ref(),
            self.target_sync_wire_b.as_ref(),
        ) else {
            return Err(
                "no exact synchronized fit pair is available; partial application is refused"
                    .into(),
            );
        };
        let mut next = draft.patch().clone();
        let Some(set) = next.get_mut("set").and_then(Value::as_object_mut) else {
            return Err("Forge synchronized fit pair requires a control map".into());
        };
        set.insert(self.captured_a.sync_key.clone(), target_a.clone());
        set.insert(self.captured_b.sync_key.clone(), target_b.clone());
        super::validate(&next).map_err(|error| {
            format!(
                "paired synchronized fit target is not compatible with the current patch: {error}"
            )
        })?;
        Ok(next)
    }

    /// Return the reason this captured pair cannot currently commit, or
    /// `None` when both captured LFO states are unchanged and the complete
    /// paired target patch validates. Unrelated host edits do not stale the
    /// preview; edits to either target sync, origin, global, fine or
    /// structural rate-pattern state do.
    pub fn commit_error(&self, draft: &Draft) -> Option<String> {
        if self.state != LfoSyncFitPairState::ExactPair {
            return Some(
                "no exact synchronized fit pair is available; partial application is refused"
                    .into(),
            );
        }
        if !self.captured_a.matches(draft) {
            return Some(format!(
                "LFO {} sync, origin, global, fine or rate-pattern state changed since capture; recapture the synchronized fit pair before writing",
                self.lfo_a
            ));
        }
        if !self.captured_b.matches(draft) {
            return Some(format!(
                "LFO {} sync, origin, global, fine or rate-pattern state changed since capture; recapture the synchronized fit pair before writing",
                self.lfo_b
            ));
        }
        self.target_patch(draft).err()
    }

    pub fn validate_commit(&self, draft: &Draft) -> Result<(), String> {
        if let Some(error) = self.commit_error(draft) {
            Err(error)
        } else {
            Ok(())
        }
    }

    /// Explicitly commit both fitted divisions in one draft revision. The
    /// complete target patch is validated before assignment, so canonical
    /// rejection cannot leave one LFO written without the other. Returns
    /// `false` when the exact target patch is already present byte-for-byte.
    pub fn commit(&self, draft: &mut Draft) -> Result<bool, String> {
        self.validate_commit(draft)?;
        let next = self.target_patch(draft)?;
        if next == *draft.patch() {
            return Ok(false);
        }
        draft.current = next;
        draft.bumped();
        Ok(true)
    }
}

/// Host-neutral commit-control presentation for a captured synchronized fit
/// pair. Geometry remains logical points before host scale.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairCommitView {
    pub enabled: bool,
    pub error: Option<String>,
    pub text: String,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
}

impl LfoSyncFitPairPreview {
    pub fn view(&self, draft: &Draft, bounds: LogicalRect) -> LfoSyncFitPairCommitView {
        let error = self.commit_error(draft);
        let enabled = error.is_none();
        let text = if enabled {
            self.text.clone()
        } else {
            "sync pair unavailable".into()
        };
        let accessibility_label = format!(
            "lfo{} and lfo{} synchronized fit pair commit",
            self.lfo_a, self.lfo_b
        );
        let accessibility_value = if let Some(error) = &error {
            format!("Unavailable: {error}.")
        } else {
            self.accessibility_text.clone()
        };
        LfoSyncFitPairCommitView {
            enabled,
            error,
            text,
            accessibility_label,
            accessibility_value,
            accessibility_help: "Activation validates the complete paired target before writing and applies both canonical base synchronized divisions in one draft revision, or neither when a fit is missing, incompatible, or stale. Canonical fine is left unchanged. Adjacent no-match alternatives are never auto-applied.".into(),
            bounds,
        }
    }
}

/// Whether a synchronized pair period relationship is available, not
/// applicable because one side is not a fixed synchronized division, or
/// unavailable because exact presentation cannot be formed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncRatioState {
    Available,
    NotApplicable,
    Unavailable,
}

/// Read-only exact period relationship between two fixed synchronized LFOs.
/// The ratio is ordered as the first LFO's effective period compared with the
/// second LFO's effective period. Canonical fine is included exactly. Integer
/// values are decimal strings rather than floats so large exact ratios remain
/// lossless in host-neutral serialization.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncRatioView {
    pub state: LfoSyncRatioState,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub division_a: Option<String>,
    pub division_b: Option<String>,
    pub division_ticks_a: Option<i64>,
    pub division_ticks_b: Option<i64>,
    pub fine_a: Option<f64>,
    pub fine_b: Option<f64>,
    pub effective_period_ticks_a: Option<String>,
    pub effective_period_ticks_b: Option<String>,
    pub ratio_numerator: Option<String>,
    pub ratio_denominator: Option<String>,
    pub ratio_text: Option<String>,
    pub first_common_cycle_ticks: Option<String>,
    pub first_common_cycle_beats: Option<String>,
    pub first_common_cycle_beats_text: Option<String>,
    pub cycles_a: Option<String>,
    pub cycles_b: Option<String>,
    pub tempo_supplied: bool,
    pub tempo_independent: bool,
    pub state_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

impl LfoSyncRatioView {
    fn unavailable(
        state: LfoSyncRatioState,
        lfo_a: usize,
        lfo_b: usize,
        reason: String,
        tempo_supplied: bool,
        bounds: LogicalRect,
    ) -> Self {
        let concise = if reason.contains("free-running") {
            "free-running"
        } else if reason.contains("rate pattern") {
            "rate pattern"
        } else {
            "unavailable"
        };
        let text = format!("LFO{lfo_a}/LFO{lfo_b} ratio n/a · {concise}");
        Self {
            state,
            lfo_a,
            lfo_b,
            division_a: None,
            division_b: None,
            division_ticks_a: None,
            division_ticks_b: None,
            fine_a: None,
            fine_b: None,
            effective_period_ticks_a: None,
            effective_period_ticks_b: None,
            ratio_numerator: None,
            ratio_denominator: None,
            ratio_text: None,
            first_common_cycle_ticks: None,
            first_common_cycle_beats: None,
            first_common_cycle_beats_text: None,
            cycles_a: None,
            cycles_b: None,
            tempo_supplied,
            tempo_independent: false,
            state_reason: Some(reason.clone()),
            text,
            accessibility_text: format!(
                "No exact synchronized period ratio is available for LFO {lfo_a} and LFO {lfo_b}: {reason}. The inspection is read-only and does not modify the patch."
            ),
            bounds,
        }
    }
}

fn validate_sync_ratio_tempo(bpm: Option<f64>) -> Result<bool, String> {
    if let Some(bpm) = bpm {
        if TempoBpm::new(bpm).is_err() {
            return Err(
                "Forge synchronized LFO ratio tempo must be finite and within 20..=999 BPM".into(),
            );
        }
        Ok(true)
    } else {
        Ok(false)
    }
}

fn validate_sync_ratio_lfo(lfo: usize) -> Result<(), String> {
    if !(1..=4).contains(&lfo) {
        return Err("Forge synchronized LFO ratio requires LFO indices 1..=4".into());
    }
    Ok(())
}

fn validate_sync_ratio_pair_indices(lfo_a: usize, lfo_b: usize) -> Result<(), String> {
    validate_sync_ratio_lfo(lfo_a)?;
    validate_sync_ratio_lfo(lfo_b)?;
    if lfo_a == lfo_b {
        return Err("Forge synchronized LFO ratio requires two distinct LFOs".into());
    }
    Ok(())
}

fn exact_fine_text(value: f64) -> String {
    let compact = value.to_string();
    if compact.contains('.') {
        compact
    } else {
        format!("{value:.2}")
    }
}

fn sync_ratio_division_ticks(division: &str) -> Result<i64, String> {
    division
        .parse::<Division>()
        .map(Division::ticks)
        .map_err(|_| format!("Forge synchronized LFO ratio division {division} is unavailable"))
}

/// Pure exact ratio view for two fixed synchronized divisions. `bpm` is
/// validated when supplied but intentionally unused in the calculation: a
/// beat ratio and first shared beat cycle of two synchronized divisions are
/// tempo independent. Free-running rates must not be passed here because
/// their tempo-independent Hz period has no fixed musical grid relationship.
#[allow(clippy::too_many_arguments)]
pub fn lfo_sync_ratio_pair_view(
    lfo_a: usize,
    division_a: &str,
    fine_a: f64,
    lfo_b: usize,
    division_b: &str,
    fine_b: f64,
    bpm: Option<f64>,
    bounds: LogicalRect,
) -> Result<LfoSyncRatioView, String> {
    validate_sync_ratio_pair_indices(lfo_a, lfo_b)?;
    let tempo_supplied = validate_sync_ratio_tempo(bpm)?;
    let ticks_a = sync_ratio_division_ticks(division_a)?;
    let ticks_b = sync_ratio_division_ticks(division_b)?;
    let period_a = exact_synchronized_period(ticks_a, fine_a)?;
    let period_b = exact_synchronized_period(ticks_b, fine_b)?;

    let ratio = ExactPositiveRatio::reduced(
        period_a
            .numerator
            .checked_mul(period_b.denominator)
            .ok_or("Forge synchronized LFO ratio exact ratio overflow")?,
        period_a
            .denominator
            .checked_mul(period_b.numerator)
            .ok_or("Forge synchronized LFO ratio exact ratio overflow")?,
    )?;
    let common_numerator = lcm_u128(period_a.numerator, period_b.numerator)
        .ok_or("Forge synchronized LFO ratio exact common-cycle overflow")?;
    let common_denominator = gcd_u128(period_a.denominator, period_b.denominator);
    let common = ExactPositiveRatio::reduced(common_numerator, common_denominator)?;
    let cycles_a = exact_cycle_count(common, period_a)?;
    let cycles_b = exact_cycle_count(common, period_b)?;
    let beats = ExactPositiveRatio::reduced(
        common.numerator,
        common
            .denominator
            .checked_mul(960)
            .ok_or("Forge synchronized LFO ratio beat conversion overflow")?,
    )?;

    let ratio_text = format!("{}:{}", ratio.numerator, ratio.denominator);
    let common_ticks_text = common.text();
    let common_beats_text = if beats.denominator == 1 && beats.numerator == 1 {
        "1 beat".to_owned()
    } else if beats.denominator == 1 {
        format!("{} beats", beats.numerator)
    } else {
        format!("{} beats", beats.text())
    };
    let text = format!("LFO{lfo_a}/LFO{lfo_b} {ratio_text} · common {common_beats_text}");
    let tempo_sentence = if let Some(bpm) = bpm {
        format!(
            "The supplied host tempo of {} BPM does not change this ratio because both rates are synchronized divisions.",
            format_bpm(bpm)
        )
    } else {
        "Host tempo is unavailable, but this ratio does not need it because both rates are synchronized divisions.".to_owned()
    };
    let accessibility_text = format!(
        "LFO {lfo_a} to LFO {lfo_b} synchronized period ratio is exactly {ratio_text}. LFO {lfo_a} uses {division_a} with fine {}, an effective period of {} ticks; LFO {lfo_b} uses {division_b} with fine {}, an effective period of {} ticks. Their first shared cycle is exactly {common_beats_text} ({common_ticks_text} ticks), containing {cycles_a} LFO {lfo_a} cycles and {cycles_b} LFO {lfo_b} cycles. {tempo_sentence} This inspection is read-only and does not modify the patch.",
        exact_fine_text(fine_a),
        period_a.text(),
        exact_fine_text(fine_b),
        period_b.text(),
    );
    Ok(LfoSyncRatioView {
        state: LfoSyncRatioState::Available,
        lfo_a,
        lfo_b,
        division_a: Some(division_a.to_owned()),
        division_b: Some(division_b.to_owned()),
        division_ticks_a: Some(ticks_a),
        division_ticks_b: Some(ticks_b),
        fine_a: Some(fine_a),
        fine_b: Some(fine_b),
        effective_period_ticks_a: Some(period_a.text()),
        effective_period_ticks_b: Some(period_b.text()),
        ratio_numerator: Some(ratio.numerator.to_string()),
        ratio_denominator: Some(ratio.denominator.to_string()),
        ratio_text: Some(ratio_text),
        first_common_cycle_ticks: Some(common_ticks_text.clone()),
        first_common_cycle_beats: Some(beats.text()),
        first_common_cycle_beats_text: Some(common_beats_text),
        cycles_a: Some(cycles_a.to_string()),
        cycles_b: Some(cycles_b.to_string()),
        tempo_supplied,
        tempo_independent: true,
        state_reason: None,
        text,
        accessibility_text,
        bounds,
    })
}

enum SyncRatioDraftPeriod {
    Ready { division: String, fine: f64 },
    NotApplicable(String),
}

fn draft_sync_ratio_period(draft: &Draft, lfo: usize) -> Result<SyncRatioDraftPeriod, String> {
    validate_sync_ratio_lfo(lfo)?;
    if draft.patch()["set"]
        .get(format!("lfo{lfo}.pattern").as_str())
        .is_some_and(|value| value.is_object())
    {
        return Ok(SyncRatioDraftPeriod::NotApplicable(format!(
            "LFO {lfo} rate pattern owns step timing"
        )));
    }
    let sync_key =
        lfo_key(lfo, "sync").ok_or("Forge synchronized LFO ratio requires an LFO index")?;
    let sync = draft
        .value(sync_key)
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| format!("Forge synchronized LFO ratio missing {sync_key} division state"))?;
    if sync == "free" {
        return Ok(SyncRatioDraftPeriod::NotApplicable(format!(
            "LFO {lfo} is free-running, not synchronized"
        )));
    }
    sync_ratio_division_ticks(&sync)?;
    let fine_key =
        lfo_key(lfo, "fine").ok_or("Forge synchronized LFO ratio requires an LFO index")?;
    let fine = draft
        .plain(fine_key)
        .ok_or_else(|| format!("Forge synchronized LFO ratio missing {fine_key} state"))?;
    Ok(SyncRatioDraftPeriod::Ready {
        division: sync,
        fine,
    })
}

/// Exact read-only ratio view for two synchronized LFOs in canonical draft
/// state. A free-running LFO or active rate pattern makes the pair explicitly
/// not applicable rather than producing a false musical grid relationship.
/// Missing host tempo does not block the exact beat ratio of two synchronized
/// divisions because tempo cancels from both musical periods.
pub fn lfo_sync_ratio_view(
    draft: &Draft,
    lfo_a: usize,
    lfo_b: usize,
    bpm: Option<f64>,
    bounds: LogicalRect,
) -> Result<LfoSyncRatioView, String> {
    validate_sync_ratio_pair_indices(lfo_a, lfo_b)?;
    let tempo_supplied = validate_sync_ratio_tempo(bpm)?;
    let first = draft_sync_ratio_period(draft, lfo_a)?;
    let second = draft_sync_ratio_period(draft, lfo_b)?;
    let (first, second) = match (first, second) {
        (
            SyncRatioDraftPeriod::Ready {
                division: division_a,
                fine: fine_a,
                ..
            },
            SyncRatioDraftPeriod::Ready {
                division: division_b,
                fine: fine_b,
                ..
            },
        ) => ((division_a, fine_a), (division_b, fine_b)),
        (a, b) => {
            let mut reasons = Vec::new();
            if let SyncRatioDraftPeriod::NotApplicable(reason) = a {
                reasons.push(reason);
            }
            if let SyncRatioDraftPeriod::NotApplicable(reason) = b {
                reasons.push(reason);
            }
            let reason = if reasons.is_empty() {
                "synchronized division state is unavailable".to_owned()
            } else {
                reasons.join("; ")
            };
            return Ok(LfoSyncRatioView::unavailable(
                LfoSyncRatioState::NotApplicable,
                lfo_a,
                lfo_b,
                reason,
                tempo_supplied,
                bounds,
            ));
        }
    };
    lfo_sync_ratio_pair_view(
        lfo_a, &first.0, first.1, lfo_b, &second.0, second.1, bpm, bounds,
    )
}

/// Whether exact simultaneous synchronized-LFO boundary enumeration is
/// available for a half-open song selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncBoundaryRangeState {
    Available,
    NotApplicable,
    Unavailable,
}

/// Read-only exact enumeration of simultaneous cycle boundaries of two
/// synchronized base-rate LFOs inside a half-open song selection
/// `[start_tick, end_tick)` on the canonical 960-PPQ transport grid.
/// Simultaneous boundary positions are exact rational multiples of the common
/// effective cycle measured from the grid origin at tick zero; a boundary
/// exactly at `start_tick` is included and one exactly at `end_tick` is
/// excluded. Negative pickup positions enumerate with the same Euclidean
/// arithmetic, and an empty or boundary-free selection is a valid zero-count
/// result rather than an error. The per-note `phase` performance parameter is
/// not transport state and is intentionally excluded. Counts are decimal
/// strings so exact large enumerations survive host-neutral serialization.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncBoundaryRangeView {
    pub state: LfoSyncBoundaryRangeState,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub selection_start_tick: i64,
    pub selection_end_tick: i64,
    pub selection_empty: bool,
    pub negative_pickup: bool,
    pub division_a: Option<String>,
    pub division_b: Option<String>,
    pub fine_a: Option<f64>,
    pub fine_b: Option<f64>,
    pub fine_disclosed: bool,
    pub effective_period_ticks_a: Option<String>,
    pub effective_period_ticks_b: Option<String>,
    pub common_cycle_ticks: Option<String>,
    pub boundary_count: Option<String>,
    pub first_tick: Option<String>,
    pub last_tick: Option<String>,
    pub first_beats: Option<String>,
    pub last_beats: Option<String>,
    pub state_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

impl LfoSyncBoundaryRangeView {
    fn unavailable(
        state: LfoSyncBoundaryRangeState,
        lfo_a: usize,
        lfo_b: usize,
        selection_start_tick: i64,
        selection_end_tick: i64,
        reason: String,
        bounds: LogicalRect,
    ) -> Self {
        let concise = if reason.contains("free-running") {
            "free-running"
        } else if reason.contains("rate pattern") {
            "rate pattern"
        } else {
            "unavailable"
        };
        let text = format!("LFO{lfo_a}/LFO{lfo_b} boundaries n/a · {concise}");
        Self {
            state,
            lfo_a,
            lfo_b,
            selection_start_tick,
            selection_end_tick,
            selection_empty: selection_start_tick == selection_end_tick,
            negative_pickup: selection_start_tick < 0,
            division_a: None,
            division_b: None,
            fine_a: None,
            fine_b: None,
            fine_disclosed: false,
            effective_period_ticks_a: None,
            effective_period_ticks_b: None,
            common_cycle_ticks: None,
            boundary_count: None,
            first_tick: None,
            last_tick: None,
            first_beats: None,
            last_beats: None,
            state_reason: Some(reason.clone()),
            text,
            accessibility_text: format!(
                "No exact simultaneous boundary enumeration is available for LFO {lfo_a} and LFO {lfo_b} in the selection from tick {selection_start_tick} to {selection_end_tick}: {reason}. The inspection is read-only and does not modify the patch."
            ),
            bounds,
        }
    }
}

/// Exact rational tick position `units / denominator` formatted as an integer
/// or reduced fraction.
fn exact_tick_position_text(units: i128, denominator: u128) -> String {
    let negative = units < 0;
    let magnitude = units.unsigned_abs();
    let divisor = gcd_u128(magnitude, denominator);
    let numerator = magnitude / divisor;
    let denominator = denominator / divisor;
    let sign = if negative { "-" } else { "" };
    if denominator == 1 {
        format!("{sign}{numerator}")
    } else {
        format!("{sign}{numerator}/{denominator}")
    }
}

/// Exact read-only enumeration of simultaneous base-rate cycle boundaries of
/// two synchronized LFOs inside a half-open song selection. Positions are
/// exact rational ticks on the transport grid; enumeration is tempo
/// independent, so no host tempo is required.
pub fn lfo_sync_boundary_range_view(
    draft: &Draft,
    lfo_a: usize,
    lfo_b: usize,
    selection_start_tick: i64,
    selection_end_tick: i64,
    bounds: LogicalRect,
) -> Result<LfoSyncBoundaryRangeView, String> {
    validate_sync_ratio_pair_indices(lfo_a, lfo_b)?;
    if selection_start_tick > selection_end_tick {
        return Err(format!(
            "Forge synchronized LFO boundary range requires the selection start {selection_start_tick} to be at or before the end {selection_end_tick}"
        ));
    }
    let first = draft_sync_ratio_period(draft, lfo_a)?;
    let second = draft_sync_ratio_period(draft, lfo_b)?;
    let ((division_a, fine_a), (division_b, fine_b)) = match (first, second) {
        (
            SyncRatioDraftPeriod::Ready {
                division: division_a,
                fine: fine_a,
            },
            SyncRatioDraftPeriod::Ready {
                division: division_b,
                fine: fine_b,
            },
        ) => ((division_a, fine_a), (division_b, fine_b)),
        (a, b) => {
            let mut reasons = Vec::new();
            if let SyncRatioDraftPeriod::NotApplicable(reason) = a {
                reasons.push(reason);
            }
            if let SyncRatioDraftPeriod::NotApplicable(reason) = b {
                reasons.push(reason);
            }
            let reason = if reasons.is_empty() {
                "synchronized division state is unavailable".to_owned()
            } else {
                reasons.join("; ")
            };
            return Ok(LfoSyncBoundaryRangeView::unavailable(
                LfoSyncBoundaryRangeState::NotApplicable,
                lfo_a,
                lfo_b,
                selection_start_tick,
                selection_end_tick,
                reason,
                bounds,
            ));
        }
    };
    let ticks_a = sync_ratio_division_ticks(&division_a)?;
    let ticks_b = sync_ratio_division_ticks(&division_b)?;
    let period_a = exact_synchronized_period(ticks_a, fine_a)?;
    let period_b = exact_synchronized_period(ticks_b, fine_b)?;
    let common_numerator = lcm_u128(period_a.numerator, period_b.numerator)
        .ok_or("Forge synchronized LFO boundary range exact common-cycle overflow")?;
    let common_denominator = gcd_u128(period_a.denominator, period_b.denominator);
    let cn = i128::try_from(common_numerator)
        .map_err(|_| "Forge synchronized LFO boundary range exact arithmetic overflow")?;
    let cd = i128::try_from(common_denominator)
        .map_err(|_| "Forge synchronized LFO boundary range exact arithmetic overflow")?;

    // A simultaneous boundary is at position k·cn/cd ticks for integer k.
    // Half-open inclusion [s, e) becomes s·cd <= k·cn < e·cd in exact integer
    // units of 1/cd ticks.
    let lo = (selection_start_tick as i128)
        .checked_mul(cd)
        .ok_or("Forge synchronized LFO boundary range exact arithmetic overflow")?;
    let hi = (selection_end_tick as i128)
        .checked_mul(cd)
        .ok_or("Forge synchronized LFO boundary range exact arithmetic overflow")?;
    let k_min = lo.div_euclid(cn) + i128::from(lo.rem_euclid(cn) != 0);
    let count;
    let (first_units, last_units) = if hi <= lo {
        count = 0_i128;
        (0, 0)
    } else {
        let k_max = (hi - 1).div_euclid(cn);
        count = (k_max - k_min + 1).max(0);
        (k_min * cn, k_max * cn)
    };
    let common_ticks = ExactPositiveRatio::reduced(common_numerator, common_denominator)?;
    let common_text = common_ticks.text();
    let selection_empty = selection_start_tick == selection_end_tick;
    let has_positions = count > 0;
    let first_tick =
        has_positions.then(|| exact_tick_position_text(first_units, common_denominator));
    let last_tick = has_positions.then(|| exact_tick_position_text(last_units, common_denominator));
    let beat_denominator = common_denominator
        .checked_mul(960)
        .ok_or("Forge synchronized LFO boundary range exact arithmetic overflow")?;
    let first_beats =
        has_positions.then(|| exact_tick_position_text(first_units, beat_denominator));
    let last_beats = has_positions.then(|| exact_tick_position_text(last_units, beat_denominator));

    let half_open_note = if selection_empty {
        "empty selection".to_owned()
    } else {
        format!("[{selection_start_tick}, {selection_end_tick})")
    };
    let text = if has_positions {
        format!(
            "LFO{lfo_a}/LFO{lfo_b} boundaries {count} · first {first_tick} · last {last_tick}",
            first_tick = first_tick.clone().unwrap_or_default(),
            last_tick = last_tick.clone().unwrap_or_default(),
        )
    } else {
        format!("LFO{lfo_a}/LFO{lfo_b} boundaries 0 · {half_open_note}")
    };
    let position_sentence = if has_positions {
        format!(
            "The first simultaneous boundary inside the selection is at tick {} ({} beats) and the last at tick {} ({} beats).",
            first_tick.clone().unwrap_or_default(),
            first_beats.clone().unwrap_or_default(),
            last_tick.clone().unwrap_or_default(),
            last_beats.clone().unwrap_or_default(),
        )
    } else if selection_empty {
        "The selection is empty, so no boundary can belong to it.".to_owned()
    } else {
        "No simultaneous boundary falls inside the half-open selection.".to_owned()
    };
    let fine_sentence = if fine_a == 1.0 && fine_b == 1.0 {
        String::new()
    } else {
        format!(
            " Canonical fine multipliers ×{} and ×{} are included exactly in these positions.",
            exact_fine_text(fine_a),
            exact_fine_text(fine_b),
        )
    };
    Ok(LfoSyncBoundaryRangeView {
        state: LfoSyncBoundaryRangeState::Available,
        lfo_a,
        lfo_b,
        selection_start_tick,
        selection_end_tick,
        selection_empty,
        negative_pickup: selection_start_tick < 0,
        division_a: Some(division_a),
        division_b: Some(division_b),
        fine_a: Some(fine_a),
        fine_b: Some(fine_b),
        fine_disclosed: fine_a != 1.0 || fine_b != 1.0,
        effective_period_ticks_a: Some(period_a.text()),
        effective_period_ticks_b: Some(period_b.text()),
        common_cycle_ticks: Some(common_text.clone()),
        boundary_count: Some(count.to_string()),
        first_tick,
        last_tick,
        first_beats,
        last_beats,
        state_reason: None,
        text,
        accessibility_text: format!(
            "Exactly {count} simultaneous LFO {lfo_a} and LFO {lfo_b} base cycle boundaries fall inside the half-open selection from tick {selection_start_tick} to tick {selection_end_tick}, including a boundary exactly at the start and excluding one exactly at the end. The common effective cycle is {common_text} ticks measured from the transport grid origin.{fine_sentence} {position_sentence} Negative pickup positions enumerate with the same grid arithmetic. This inspection is read-only and does not modify the patch."
        ),
        bounds,
    })
}

/// Whether exact synchronized phase presentation is available for a pair.
/// `NotApplicable` means at least one LFO is free-running or owned by a rate
/// pattern, so no fixed musical grid cycle exists; `Unavailable` means exact
/// arithmetic could not represent the relationship.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncPhasePairState {
    Available,
    NotApplicable,
    Unavailable,
}

/// Read-only exact transport-grid phase relationship of two synchronized LFOs
/// at one project tick. Phases are exact fractions of each effective cycle
/// (division ticks divided by canonical fine) relative to the musical grid
/// origin at tick zero; negative ticks are valid pickup positions. The
/// distance to the next simultaneous cycle boundary is inclusive: zero means
/// the pair is exactly aligned at the requested tick. The per-note `phase`
/// performance parameter is not transport state and is intentionally
/// excluded. Integer and rational values are decimal strings so large exact
/// positions survive host-neutral serialization losslessly.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncPhasePairView {
    pub state: LfoSyncPhasePairState,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub project_tick: i64,
    pub negative_pickup: bool,
    pub division_a: Option<String>,
    pub division_b: Option<String>,
    pub division_ticks_a: Option<i64>,
    pub division_ticks_b: Option<i64>,
    pub fine_a: Option<f64>,
    pub fine_b: Option<f64>,
    pub fine_disclosed: bool,
    pub effective_period_ticks_a: Option<String>,
    pub effective_period_ticks_b: Option<String>,
    pub phase_ticks_a: Option<String>,
    pub phase_ticks_b: Option<String>,
    pub phase_fraction_a: Option<String>,
    pub phase_fraction_b: Option<String>,
    pub common_cycle_ticks: Option<String>,
    pub distance_ticks: Option<String>,
    pub distance_beats: Option<String>,
    pub at_boundary: Option<bool>,
    pub tempo_supplied: bool,
    pub state_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

struct ExactPhasePosition {
    phase_ticks: String,
    phase_fraction: String,
}

/// Exact position of integer project tick `tick` inside a cycle of
/// `period` ticks, using Euclidean division so negative pickup positions wrap
/// into the cycle instead of mirroring it.
fn exact_phase_position(
    tick: i64,
    period: ExactPositiveRatio,
) -> Result<ExactPhasePosition, String> {
    let pn = i128::try_from(period.numerator)
        .map_err(|_| "Forge synchronized LFO phase position overflowed exact arithmetic")?;
    let pd = i128::try_from(period.denominator)
        .map_err(|_| "Forge synchronized LFO phase position overflowed exact arithmetic")?;
    let units = (tick as i128)
        .checked_mul(pd)
        .ok_or("Forge synchronized LFO phase position overflowed exact arithmetic")?;
    let rem = units.rem_euclid(pn);
    if rem == 0 {
        return Ok(ExactPhasePosition {
            phase_ticks: "0".to_owned(),
            phase_fraction: "0".to_owned(),
        });
    }
    let rem_u = rem as u128;
    let fraction_divisor = gcd_u128(rem_u, period.numerator);
    let phase_fraction = format!(
        "{}/{}",
        rem_u / fraction_divisor,
        period.numerator / fraction_divisor
    );
    let ticks_divisor = gcd_u128(rem_u, period.denominator);
    let ticks_numerator = rem_u / ticks_divisor;
    let ticks_denominator = period.denominator / ticks_divisor;
    let phase_ticks = if ticks_denominator == 1 {
        ticks_numerator.to_string()
    } else {
        format!("{ticks_numerator}/{ticks_denominator}")
    };
    Ok(ExactPhasePosition {
        phase_ticks,
        phase_fraction,
    })
}

/// Exact nonnegative distance in ticks from `tick` to the next multiple of
/// `common` at or after it, so an exactly aligned tick reports zero rather
/// than skipping ahead by a whole common cycle.
fn exact_boundary_distance(
    tick: i64,
    common: ExactPositiveRatio,
) -> Result<(String, bool), String> {
    let cn = i128::try_from(common.numerator)
        .map_err(|_| "Forge synchronized LFO phase boundary overflowed exact arithmetic")?;
    let cd = i128::try_from(common.denominator)
        .map_err(|_| "Forge synchronized LFO phase boundary overflowed exact arithmetic")?;
    let units = (tick as i128)
        .checked_mul(cd)
        .ok_or("Forge synchronized LFO phase boundary overflowed exact arithmetic")?;
    let rem = units.rem_euclid(cn);
    if rem == 0 {
        return Ok(("0".to_owned(), true));
    }
    let distance = cn - rem;
    let distance_u = distance as u128;
    let divisor = gcd_u128(distance_u, common.denominator);
    let numerator = distance_u / divisor;
    let denominator = common.denominator / divisor;
    let text = if denominator == 1 {
        numerator.to_string()
    } else {
        format!("{numerator}/{denominator}")
    };
    Ok((text, false))
}

impl LfoSyncPhasePairView {
    fn unavailable(
        state: LfoSyncPhasePairState,
        lfo_a: usize,
        lfo_b: usize,
        project_tick: i64,
        reason: String,
        tempo_supplied: bool,
        bounds: LogicalRect,
    ) -> Self {
        let concise = if reason.contains("free-running") {
            "free-running"
        } else if reason.contains("rate pattern") {
            "rate pattern"
        } else {
            "unavailable"
        };
        let text = format!("LFO{lfo_a}/LFO{lfo_b} phase n/a · {concise}");
        Self {
            state,
            lfo_a,
            lfo_b,
            project_tick,
            negative_pickup: project_tick < 0,
            division_a: None,
            division_b: None,
            division_ticks_a: None,
            division_ticks_b: None,
            fine_a: None,
            fine_b: None,
            fine_disclosed: false,
            effective_period_ticks_a: None,
            effective_period_ticks_b: None,
            phase_ticks_a: None,
            phase_ticks_b: None,
            phase_fraction_a: None,
            phase_fraction_b: None,
            common_cycle_ticks: None,
            distance_ticks: None,
            distance_beats: None,
            at_boundary: None,
            tempo_supplied,
            state_reason: Some(reason.clone()),
            text,
            accessibility_text: format!(
                "No exact synchronized phase pair is available for LFO {lfo_a} and LFO {lfo_b} at project tick {project_tick}: {reason}. The inspection is read-only and does not modify the patch."
            ),
            bounds,
        }
    }
}

/// Exact read-only transport-grid phase pair for two synchronized LFOs in
/// canonical draft state at one project tick. Musical-grid positions are
/// tempo independent: host tempo scales their clock duration but never the
/// exact tick fractions, so missing tempo does not block this inspection.
pub fn lfo_sync_phase_pair_view(
    draft: &Draft,
    lfo_a: usize,
    lfo_b: usize,
    project_tick: i64,
    bpm: Option<f64>,
    bounds: LogicalRect,
) -> Result<LfoSyncPhasePairView, String> {
    validate_sync_ratio_pair_indices(lfo_a, lfo_b)?;
    let tempo_supplied = validate_sync_ratio_tempo(bpm)?;
    let first = draft_sync_ratio_period(draft, lfo_a)?;
    let second = draft_sync_ratio_period(draft, lfo_b)?;
    let (first, second) = match (first, second) {
        (
            SyncRatioDraftPeriod::Ready {
                division: division_a,
                fine: fine_a,
                ..
            },
            SyncRatioDraftPeriod::Ready {
                division: division_b,
                fine: fine_b,
                ..
            },
        ) => ((division_a, fine_a), (division_b, fine_b)),
        (a, b) => {
            let mut reasons = Vec::new();
            if let SyncRatioDraftPeriod::NotApplicable(reason) = a {
                reasons.push(reason);
            }
            if let SyncRatioDraftPeriod::NotApplicable(reason) = b {
                reasons.push(reason);
            }
            let reason = if reasons.is_empty() {
                "synchronized division state is unavailable".to_owned()
            } else {
                reasons.join("; ")
            };
            return Ok(LfoSyncPhasePairView::unavailable(
                LfoSyncPhasePairState::NotApplicable,
                lfo_a,
                lfo_b,
                project_tick,
                reason,
                tempo_supplied,
                bounds,
            ));
        }
    };
    let ((division_a, fine_a), (division_b, fine_b)) = (first, second);
    let ticks_a = sync_ratio_division_ticks(&division_a)?;
    let ticks_b = sync_ratio_division_ticks(&division_b)?;
    let period_a = exact_synchronized_period(ticks_a, fine_a).map_err(|reason| {
        format!("Forge synchronized LFO phase pair period is not exactly representable: {reason}")
    })?;
    let period_b = exact_synchronized_period(ticks_b, fine_b).map_err(|reason| {
        format!("Forge synchronized LFO phase pair period is not exactly representable: {reason}")
    })?;
    let phase_a = match exact_phase_position(project_tick, period_a) {
        Ok(position) => position,
        Err(reason) => {
            return Ok(LfoSyncPhasePairView::unavailable(
                LfoSyncPhasePairState::Unavailable,
                lfo_a,
                lfo_b,
                project_tick,
                reason,
                tempo_supplied,
                bounds,
            ));
        }
    };
    let phase_b = match exact_phase_position(project_tick, period_b) {
        Ok(position) => position,
        Err(reason) => {
            return Ok(LfoSyncPhasePairView::unavailable(
                LfoSyncPhasePairState::Unavailable,
                lfo_a,
                lfo_b,
                project_tick,
                reason,
                tempo_supplied,
                bounds,
            ));
        }
    };
    let common_numerator = match lcm_u128(period_a.numerator, period_b.numerator) {
        Some(numerator) => numerator,
        None => {
            return Ok(LfoSyncPhasePairView::unavailable(
                LfoSyncPhasePairState::Unavailable,
                lfo_a,
                lfo_b,
                project_tick,
                "Forge synchronized LFO phase pair common cycle overflowed exact arithmetic".into(),
                tempo_supplied,
                bounds,
            ));
        }
    };
    let common_denominator = gcd_u128(period_a.denominator, period_b.denominator);
    let common = ExactPositiveRatio::reduced(common_numerator, common_denominator)?;
    let (distance_ticks, at_boundary) = match exact_boundary_distance(project_tick, common) {
        Ok(distance) => distance,
        Err(reason) => {
            return Ok(LfoSyncPhasePairView::unavailable(
                LfoSyncPhasePairState::Unavailable,
                lfo_a,
                lfo_b,
                project_tick,
                reason,
                tempo_supplied,
                bounds,
            ));
        }
    };
    let distance_beats = {
        let mut parts = distance_ticks.split('/');
        let numerator: u128 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
        let denominator: u128 = parts.next().and_then(|part| part.parse().ok()).unwrap_or(1);
        if numerator == 0 {
            "0".to_owned()
        } else {
            match ExactPositiveRatio::reduced(
                numerator,
                denominator
                    .checked_mul(960)
                    .ok_or("Forge synchronized LFO phase beat conversion overflow")?,
            ) {
                Ok(beats) => beats.text(),
                Err(_) => "0".to_owned(),
            }
        }
    };
    let fine_disclosed = fine_a != 1. || fine_b != 1.;
    let fine_suffix = if fine_disclosed {
        format!(" · fine ×{fine_a:.2} ×{fine_b:.2}")
    } else {
        String::new()
    };
    let alignment = if at_boundary {
        "aligned now".to_owned()
    } else {
        format!("align in {distance_ticks} ticks")
    };
    let text = format!(
        "LFO{lfo_a}/LFO{lfo_b} phase {}, {} · {alignment}{fine_suffix}",
        phase_a.phase_fraction, phase_b.phase_fraction
    );
    let pickup_sentence = if project_tick < 0 {
        " The negative tick is a pickup position before the project origin and wraps into each cycle exactly."
    } else {
        ""
    };
    let boundary_sentence = if at_boundary {
        "Both cycles are exactly aligned at this tick, so the distance to the next simultaneous boundary is zero.".to_owned()
    } else {
        format!(
            "The next simultaneous cycle boundary is exactly {distance_ticks} ticks ({distance_beats} beats) ahead."
        )
    };
    let accessibility_text = format!(
        "At project tick {project_tick}, LFO {lfo_a} is exactly {} through its synchronized cycle ({} ticks into an effective period of {} ticks) using division {division_a} with fine multiplier {}, and LFO {lfo_b} is exactly {} through its cycle ({} ticks into an effective period of {} ticks) using division {division_b} with fine multiplier {}. {boundary_sentence}{pickup_sentence} Phases derive from the shared transport grid origin at tick zero; per-note phase performance parameters are not transport state and are excluded. This inspection is read-only and does not modify the patch.",
        phase_a.phase_fraction,
        phase_a.phase_ticks,
        period_a.text(),
        format_args!("{fine_a:.2}"),
        phase_b.phase_fraction,
        phase_b.phase_ticks,
        period_b.text(),
        format_args!("{fine_b:.2}"),
    );
    Ok(LfoSyncPhasePairView {
        state: LfoSyncPhasePairState::Available,
        lfo_a,
        lfo_b,
        project_tick,
        negative_pickup: project_tick < 0,
        division_a: Some(division_a),
        division_b: Some(division_b),
        division_ticks_a: Some(ticks_a),
        division_ticks_b: Some(ticks_b),
        fine_a: Some(fine_a),
        fine_b: Some(fine_b),
        fine_disclosed,
        effective_period_ticks_a: Some(period_a.text()),
        effective_period_ticks_b: Some(period_b.text()),
        phase_ticks_a: Some(phase_a.phase_ticks),
        phase_ticks_b: Some(phase_b.phase_ticks),
        phase_fraction_a: Some(phase_a.phase_fraction),
        phase_fraction_b: Some(phase_b.phase_fraction),
        common_cycle_ticks: Some(common.text()),
        distance_ticks: Some(distance_ticks),
        distance_beats: Some(distance_beats),
        at_boundary: Some(at_boundary),
        tempo_supplied,
        state_reason: None,
        text,
        accessibility_text,
        bounds,
    })
}

/// Serializable host-neutral rate conversion row. Fixed-division values are
/// exact host-tempo conversion evidence; `effective_hz` includes the canonical
/// fine multiplier. A structural rate pattern has no single fixed rate, so its
/// conversion fields are intentionally absent rather than approximated.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoRateDisplayView {
    pub kind: LfoRateDisplayKind,
    pub division: Option<String>,
    pub ticks: Option<i64>,
    pub bpm: f64,
    pub base_hz: Option<f64>,
    pub fine: Option<f64>,
    pub effective_hz: Option<f64>,
    pub transport_state: LfoTransportState,
    pub text: String,
    pub accessibility_text: String,
    pub periods: LfoPeriodPairView,
    pub sync_preview: LfoSyncPreviewView,
    pub bounds: LogicalRect,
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
    /// Screen-reader wording for this option. Canonical patch values remain
    /// in `value`/`wire`; this label may use clearer free/sync wording.
    pub accessibility_label: String,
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

/// Direction used when a compact host control cycles through a choice lane.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LfoChoiceCycleDirection {
    Forward,
    Backward,
}

/// Compact choice-cycling contract. `preview_text` exposes the next enabled
/// canonical value before activation; disabled candidates are skipped and no
/// patch write occurs until a host explicitly applies `target_wire`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoChoiceCycleView {
    pub key: String,
    pub caption: String,
    pub direction: LfoChoiceCycleDirection,
    pub current_value: String,
    pub current_label: String,
    pub current_accessibility_label: String,
    pub target_value: Option<String>,
    pub target_label: Option<String>,
    pub target_accessibility_label: Option<String>,
    pub target_wire: Option<Value>,
    pub preview_text: String,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Which musical rate lane one tap increment edits. Coarse rate selects the
/// free-running Hz control in free mode or the musical division in sync mode;
/// fine rate always edits the canonical fine multiplier.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LfoRateIncrementLane {
    Coarse,
    Fine,
}

/// Direction of one tap-to-increment control.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum LfoRateIncrementDirection {
    Decrease,
    Increase,
}

/// One accessible tap increment. `target_wire` is the exact canonical patch
/// wire a host may write through its normal edit/undo path. No target is
/// exposed at an explicit bound, when less than one reversible continuous
/// increment remains before that bound, when every further division is
/// disabled by the current origin/global state, or while a structural rate
/// pattern owns the actual step timing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoRateIncrementView {
    pub lane: LfoRateIncrementLane,
    pub direction: LfoRateIncrementDirection,
    pub key: String,
    pub caption: String,
    pub label: String,
    pub current_text: String,
    /// Spoken form of the current value, including division wording and any
    /// host-tempo conversion already present in the source choice lane.
    pub current_accessibility_text: String,
    pub current_wire: Value,
    pub target_text: Option<String>,
    pub target_wire: Option<Value>,
    pub bound_text: String,
    pub canonical_step: f64,
    pub enabled: bool,
    pub at_bound: bool,
    pub disabled_reason: Option<String>,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Whether host tempo is available for audible-duration conversion in the
/// synchronized-division stepper. Ordering never depends on tempo because all
/// canonical divisions share the same 960-PPQ musical grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LfoSyncDivisionTempoState {
    Available,
    Unavailable,
}

/// One synchronized division in audible-duration order. `ticks` is the exact
/// canonical musical period; `seconds` and `hz` are host-tempo conversion
/// evidence and are absent rather than approximated when tempo is unavailable.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncDivisionStepView {
    pub value: String,
    pub wire: Value,
    pub ticks: i64,
    pub order_index: usize,
    pub seconds: Option<f64>,
    pub hz: Option<f64>,
    pub duration_text: String,
    pub duration_accessibility_text: String,
    pub selected: bool,
    pub enabled: bool,
    pub disabled_reason: Option<String>,
}

/// Complete synchronized-division ordering used by the coarse division
/// stepper. The order is slowest to fastest by exact canonical tick duration,
/// interleaving straight, dotted and triplet choices. Equal durations would
/// deterministically retain canonical descriptor order; the current canonical
/// table has no duplicate durations.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncDivisionOrderView {
    pub bpm: Option<f64>,
    pub tempo_state: LfoSyncDivisionTempoState,
    pub tempo_reason: Option<String>,
    pub ordering: &'static str,
    pub tie_policy: &'static str,
    pub commit_policy: &'static str,
    pub divisions: Vec<LfoSyncDivisionStepView>,
}

/// Four tap increments for the effective LFO rate: coarse down/up followed by
/// fine down/up. Ordering and geometry are deterministic logical points.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoRateIncrementStripView {
    pub coarse_mode: String,
    pub coarse_key: String,
    pub fine_key: String,
    pub sync_divisions: LfoSyncDivisionOrderView,
    pub coarse_decrease: LfoRateIncrementView,
    pub coarse_increase: LfoRateIncrementView,
    pub fine_decrease: LfoRateIncrementView,
    pub fine_increase: LfoRateIncrementView,
    pub summary: String,
    pub accessibility_summary: String,
    pub bounds: LogicalRect,
}

fn increment_button_bounds(
    strip: LogicalRect,
    lane: LfoRateIncrementLane,
    direction: LfoRateIncrementDirection,
) -> LogicalRect {
    let pair_index = match lane {
        LfoRateIncrementLane::Coarse => 0.,
        LfoRateIncrementLane::Fine => 1.,
    };
    let button_index = match direction {
        LfoRateIncrementDirection::Decrease => 0.,
        LfoRateIncrementDirection::Increase => 1.,
    };
    let pair_width = LFO_SECTION_INCREMENT_BUTTON_WIDTH * 2. + LFO_SECTION_INCREMENT_BUTTON_SPACING;
    let x = strip.x
        + pair_index * (pair_width + LFO_SECTION_INCREMENT_GROUP_SPACING)
        + button_index
            * (LFO_SECTION_INCREMENT_BUTTON_WIDTH + LFO_SECTION_INCREMENT_BUTTON_SPACING);
    LogicalRect::new(
        x,
        strip.y,
        LFO_SECTION_INCREMENT_BUTTON_WIDTH,
        LFO_SECTION_INCREMENT_HEIGHT,
    )
}

fn increment_label(
    lane: LfoRateIncrementLane,
    direction: LfoRateIncrementDirection,
) -> &'static str {
    match (lane, direction) {
        (LfoRateIncrementLane::Coarse, LfoRateIncrementDirection::Decrease) => "coarse−",
        (LfoRateIncrementLane::Coarse, LfoRateIncrementDirection::Increase) => "coarse+",
        (LfoRateIncrementLane::Fine, LfoRateIncrementDirection::Decrease) => "fine−",
        (LfoRateIncrementLane::Fine, LfoRateIncrementDirection::Increase) => "fine+",
    }
}

fn increment_direction_text(direction: LfoRateIncrementDirection) -> &'static str {
    match direction {
        LfoRateIncrementDirection::Decrease => "decrease",
        LfoRateIncrementDirection::Increase => "increase",
    }
}

fn continuous_bound_text(control: &ScalarControl) -> String {
    let descriptor = control.descriptor();
    format!(
        "{} to {}",
        super::control::readout(descriptor, &wire(descriptor, 0.)),
        super::control::readout(descriptor, &wire(descriptor, 1.)),
    )
}

struct ContinuousIncrementSpec<'a> {
    control: &'a ScalarControl,
    lane: LfoRateIncrementLane,
    direction: LfoRateIncrementDirection,
    caption: &'a str,
    section_title: &'a str,
    strip: LogicalRect,
    focus_order: usize,
    bound_text: String,
}

fn continuous_increment_view(
    spec: ContinuousIncrementSpec<'_>,
) -> Result<LfoRateIncrementView, String> {
    let ContinuousIncrementSpec {
        control,
        lane,
        direction,
        caption,
        section_title,
        strip,
        focus_order,
        bound_text,
    } = spec;
    let delta = match direction {
        LfoRateIncrementDirection::Decrease => -1.,
        LfoRateIncrementDirection::Increase => 1.,
    };
    let step = control.normalized_step();
    let descriptor = control.descriptor();
    let at_endpoint = control.plain().is_some_and(|plain| {
        let endpoint = match direction {
            LfoRateIncrementDirection::Decrease => f64::from(descriptor.min),
            LfoRateIncrementDirection::Increase => f64::from(descriptor.max),
        };
        (plain - endpoint).abs() <= f64::from(f32::EPSILON) * endpoint.abs()
    });
    let current_position = position(control.descriptor(), control.value())
        .ok_or("Forge LFO rate increment requires a continuous control value")?;
    let requested_position = current_position + delta * step;
    let endpoint_tolerance = step * 1e-9;
    let clipped_partial = !at_endpoint
        && (requested_position < -endpoint_tolerance
            || requested_position > 1. + endpoint_tolerance);
    let target_wire = if at_endpoint || clipped_partial {
        None
    } else {
        control
            .change(control.step_gesture(delta, false))
            .ok()
            .filter(|wire| position(control.descriptor(), wire) != Some(current_position))
    };
    let at_bound = at_endpoint;
    let current_text = control.readout();
    let target_text = target_wire
        .as_ref()
        .map(|wire| super::control::readout(control.descriptor(), wire));
    let boundary = match direction {
        LfoRateIncrementDirection::Decrease => "lower",
        LfoRateIncrementDirection::Increase => "upper",
    };
    let disabled_reason = if at_endpoint {
        Some(format!("already at the {boundary} bound of {bound_text}"))
    } else if clipped_partial {
        Some(format!(
            "less than one reversible canonical increment remains before the {boundary} bound of {bound_text}; use drag or numeric entry for the final distance"
        ))
    } else {
        target_wire
            .is_none()
            .then(|| "increment would not change the canonical control value".into())
    };
    let direction_text = increment_direction_text(direction);
    let accessibility_label = format!("{caption} {direction_text} {section_title}");
    let mut accessibility_value = format!("Current: {current_text}.");
    if let Some(target_text) = &target_text {
        accessibility_value.push_str(&format!(" Tap target: {target_text}."));
    } else if let Some(reason) = &disabled_reason {
        accessibility_value.push_str(&format!(" Disabled: {reason}."));
    }
    let accessibility_help = format!(
        "Tap once for one canonical keyboard increment of {:.4} normalized units. Explicit bounds are {}. The opposite increment restores the prior value when the target state has not changed; host undo restores exact document state.",
        step, bound_text,
    );
    let enabled = target_wire.is_some();
    Ok(LfoRateIncrementView {
        lane,
        direction,
        key: control.key().to_owned(),
        caption: caption.to_owned(),
        label: increment_label(lane, direction).to_owned(),
        current_accessibility_text: current_text.clone(),
        current_text,
        current_wire: control.value().clone(),
        target_text,
        target_wire,
        bound_text,
        canonical_step: step,
        enabled,
        at_bound,
        disabled_reason,
        accessibility_label,
        accessibility_value,
        accessibility_help,
        bounds: increment_button_bounds(strip, lane, direction),
        focus_order,
    })
}

fn ordered_division_choice_indexes(choices: &[LfoChoiceOptionView]) -> Result<Vec<usize>, String> {
    let mut indexed = choices
        .iter()
        .enumerate()
        .filter(|(_, choice)| choice.value != "free")
        .map(|(index, choice)| {
            choice
                .value
                .parse::<Division>()
                .map(|division| (division.ticks(), index))
                .map_err(|_| format!("Forge LFO division {} is unavailable", choice.value))
        })
        .collect::<Result<Vec<_>, _>>()?;
    indexed.sort_by(|(left_ticks, left_index), (right_ticks, right_index)| {
        right_ticks
            .cmp(left_ticks)
            .then(left_index.cmp(right_index))
    });
    Ok(indexed.into_iter().map(|(_, index)| index).collect())
}

fn ordered_division_choices(
    sync_lane: &LfoChoiceView,
) -> Result<Vec<&LfoChoiceOptionView>, String> {
    Ok(ordered_division_choice_indexes(&sync_lane.choices)?
        .into_iter()
        .map(|index| &sync_lane.choices[index])
        .collect())
}

/// Build the complete synchronized-division ordering behind the coarse
/// division stepper. `bpm=None` represents host tempo loss: audible seconds
/// and Hz are explicitly unavailable, while stepping remains ordered by the
/// tempo-independent canonical musical ratios. Invalid supplied tempo is
/// rejected rather than clamped.
pub fn lfo_sync_division_order_view(
    sync_lane: &LfoChoiceView,
    bpm: Option<f64>,
) -> Result<LfoSyncDivisionOrderView, String> {
    if let Some(bpm) = bpm
        && TempoBpm::new(bpm).is_err()
    {
        return Err(
            "Forge synchronized division stepper tempo must be finite and within 20..=999 BPM"
                .into(),
        );
    }
    let indexes = ordered_division_choice_indexes(&sync_lane.choices)?;
    let mut divisions = Vec::with_capacity(indexes.len());
    for (order_index, choice_index) in indexes.into_iter().enumerate() {
        let choice = &sync_lane.choices[choice_index];
        let ticks = choice
            .value
            .parse::<Division>()
            .map_err(|_| format!("Forge LFO division {} is unavailable", choice.value))?
            .ticks();
        let seconds = bpm.map(|bpm| ticks as f64 * 60. / (bpm * 960.));
        let hz = bpm.map(|bpm| bpm * 16. / ticks as f64);
        let (duration_text, duration_accessibility_text) = if let (Some(seconds), Some(bpm)) =
            (seconds, bpm)
        {
            let (visual, spoken) = period_time_texts(seconds);
            (visual, format!("{spoken} at {} BPM", format_bpm(bpm)))
        } else {
            (
                "tempo unavailable".into(),
                "audible duration unavailable because the host tempo is unavailable; canonical musical ordering remains available".into(),
            )
        };
        divisions.push(LfoSyncDivisionStepView {
            value: choice.value.clone(),
            wire: choice.wire.clone(),
            ticks,
            order_index,
            seconds,
            hz,
            duration_text,
            duration_accessibility_text,
            selected: choice.selected,
            enabled: choice.enabled,
            disabled_reason: choice.disabled_reason.clone(),
        });
    }
    if divisions.len() != 21
        || divisions.first().map(|division| division.ticks) != Some(5_760)
        || divisions.last().map(|division| division.ticks) != Some(40)
    {
        return Err("Canonical LFO synchronized division stepper table mismatch".into());
    }
    Ok(LfoSyncDivisionOrderView {
        bpm,
        tempo_state: if bpm.is_some() {
            LfoSyncDivisionTempoState::Available
        } else {
            LfoSyncDivisionTempoState::Unavailable
        },
        tempo_reason: bpm.is_none().then(|| "host tempo unavailable".into()),
        ordering: "slowest-to-fastest by exact canonical 960-PPQ audible duration",
        tie_policy: "equal durations deterministically retain canonical descriptor order",
        commit_policy: "target wires are previews until explicit host activation writes one canonical edit",
        divisions,
    })
}

fn sync_increment_view(
    sync_lane: &LfoChoiceView,
    direction: LfoRateIncrementDirection,
    section_title: &str,
    strip: LogicalRect,
    focus_order: usize,
) -> Result<LfoRateIncrementView, String> {
    let ordered = ordered_division_choices(sync_lane)?;
    let current_index = ordered
        .iter()
        .position(|choice| choice.selected)
        .ok_or("Forge LFO sync increment requires a selected musical division")?;
    let candidate_indexes: Vec<usize> = match direction {
        LfoRateIncrementDirection::Decrease => (0..current_index).rev().collect(),
        LfoRateIncrementDirection::Increase => (current_index + 1..ordered.len()).collect(),
    };
    let target = candidate_indexes
        .iter()
        .map(|index| ordered[*index])
        .find(|choice| choice.enabled);
    let at_bound = candidate_indexes.is_empty();
    let current = ordered[current_index];
    let direction_text = increment_direction_text(direction);
    let musical_direction = match direction {
        LfoRateIncrementDirection::Decrease => "slower",
        LfoRateIncrementDirection::Increase => "faster",
    };
    let bound_text = format!(
        "{} slowest to {} fastest",
        ordered
            .first()
            .map(|choice| choice.value.as_str())
            .unwrap_or("unavailable"),
        ordered
            .last()
            .map(|choice| choice.value.as_str())
            .unwrap_or("unavailable"),
    );
    let disabled_reason = if target.is_some() {
        None
    } else if at_bound {
        Some(format!(
            "already at the {musical_direction} musical division bound of {bound_text}"
        ))
    } else {
        Some(format!(
            "no enabled {musical_direction} musical division is compatible with the current origin, global and rate-pattern state"
        ))
    };
    let caption = "Coarse rate";
    let accessibility_label = format!("{caption} {direction_text} {section_title}");
    let mut accessibility_value = format!("Current: {}.", current.accessibility_label);
    if let Some(target) = target {
        accessibility_value.push_str(&format!(" Tap target: {}.", target.accessibility_label));
    } else if let Some(reason) = &disabled_reason {
        accessibility_value.push_str(&format!(" Disabled: {reason}."));
    }
    let accessibility_help = format!(
        "Tap once to move one canonical musical-rate step, skipping divisions disabled by the current patch. Explicit bounds are {}. Divisions are ordered by audible duration across straight, dotted and triplet choices using exact 960-PPQ ratios; ties retain canonical descriptor order and ordering remains available when host tempo is unavailable. Activation explicitly commits only the previewed target wire. The opposite increment restores the prior value when the target state has not changed; host undo restores exact document state.",
        bound_text,
    );
    Ok(LfoRateIncrementView {
        lane: LfoRateIncrementLane::Coarse,
        direction,
        key: sync_lane.key.clone(),
        caption: caption.to_owned(),
        label: increment_label(LfoRateIncrementLane::Coarse, direction).to_owned(),
        current_accessibility_text: current.accessibility_label.clone(),
        current_text: current.value.clone(),
        current_wire: current.wire.clone(),
        target_text: target.map(|choice| choice.value.clone()),
        target_wire: target.map(|choice| choice.wire.clone()),
        bound_text,
        canonical_step: sync_lane.keyboard_step,
        enabled: target.is_some(),
        at_bound,
        disabled_reason,
        accessibility_label,
        accessibility_value,
        accessibility_help,
        bounds: increment_button_bounds(strip, LfoRateIncrementLane::Coarse, direction),
        focus_order,
    })
}

/// Host context and logical geometry for the LFO rate increment strip.
/// `sync_bpm` is presentation conversion context only; the canonical musical
/// ordering remains valid when it is absent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LfoRateIncrementStripContext<'a> {
    pub sync_bpm: Option<f64>,
    pub section_title: &'a str,
    pub bounds: LogicalRect,
    pub first_focus_order: usize,
}

/// Build the four-button accessible LFO rate increment strip. This
/// compatibility entry point supplies no tempo context, so synchronized
/// seconds/Hz conversion is explicitly unavailable while the canonical musical
/// ordering and commit targets remain valid. Embedded sections should prefer
/// [`lfo_rate_increment_strip_view_with_sync_tempo`] with the host tempo state.
pub fn lfo_rate_increment_strip_view(
    sync_lane: &LfoChoiceView,
    rate_control: &ScalarControl,
    fine_control: &ScalarControl,
    pattern_active: bool,
    section_title: &str,
    bounds: LogicalRect,
    first_focus_order: usize,
) -> Result<LfoRateIncrementStripView, String> {
    lfo_rate_increment_strip_view_with_sync_tempo(
        sync_lane,
        rate_control,
        fine_control,
        pattern_active,
        LfoRateIncrementStripContext {
            sync_bpm: None,
            section_title,
            bounds,
            first_focus_order,
        },
    )
}

/// Build the increment strip with explicit synchronized-division tempo
/// context. Musical divisions are ordered by exact canonical tick duration
/// rather than menu position, so forward movement is monotonically faster and
/// backward movement is exactly the reverse path across straight, dotted and
/// triplet choices. `sync_bpm` is conversion context only: pass `None` when
/// host tempo is unavailable; the musical ordering and commit targets remain
/// valid while seconds/Hz are explicitly absent. Disabled candidates are
/// skipped; explicit bounds expose no target instead of wrapping, and target
/// wires mutate only on explicit host activation.
pub fn lfo_rate_increment_strip_view_with_sync_tempo(
    sync_lane: &LfoChoiceView,
    rate_control: &ScalarControl,
    fine_control: &ScalarControl,
    pattern_active: bool,
    context: LfoRateIncrementStripContext<'_>,
) -> Result<LfoRateIncrementStripView, String> {
    let LfoRateIncrementStripContext {
        sync_bpm,
        section_title,
        bounds,
        first_focus_order,
    } = context;
    let sync_divisions = lfo_sync_division_order_view(sync_lane, sync_bpm)?;
    let selected_sync = sync_lane
        .choices
        .iter()
        .find(|choice| choice.selected)
        .ok_or("Forge LFO sync increment strip requires a selected sync choice")?;
    let free = selected_sync.value == "free";
    let coarse_mode = if free { "free" } else { "division" }.to_owned();
    let coarse_key = if free {
        rate_control.key().to_owned()
    } else {
        sync_lane.key.clone()
    };
    let make_coarse = |direction, focus_order| {
        if free {
            continuous_increment_view(ContinuousIncrementSpec {
                control: rate_control,
                lane: LfoRateIncrementLane::Coarse,
                direction,
                caption: "Coarse rate",
                section_title,
                strip: bounds,
                focus_order,
                bound_text: continuous_bound_text(rate_control),
            })
        } else {
            sync_increment_view(sync_lane, direction, section_title, bounds, focus_order)
        }
    };
    let mut coarse_decrease = make_coarse(LfoRateIncrementDirection::Decrease, first_focus_order)?;
    let mut coarse_increase =
        make_coarse(LfoRateIncrementDirection::Increase, first_focus_order + 1)?;
    if pattern_active {
        let reason =
            "a rate pattern owns the step timing; clear the pattern before editing the coarse rate";
        for button in [&mut coarse_decrease, &mut coarse_increase] {
            button.target_text = None;
            button.target_wire = None;
            button.enabled = false;
            button.at_bound = false;
            button.disabled_reason = Some(reason.into());
            button.accessibility_value = format!(
                "Current: {}. Disabled: {reason}.",
                button.current_accessibility_text
            );
            button.accessibility_help.push_str(
                " A structural rate pattern currently owns the actual step timing, so this control is disabled rather than simulating a rate edit.",
            );
        }
    }
    let fine_bounds = continuous_bound_text(fine_control);
    let fine_decrease = continuous_increment_view(ContinuousIncrementSpec {
        control: fine_control,
        lane: LfoRateIncrementLane::Fine,
        direction: LfoRateIncrementDirection::Decrease,
        caption: "Fine multiplier",
        section_title,
        strip: bounds,
        focus_order: first_focus_order + 2,
        bound_text: fine_bounds.clone(),
    })?;
    let fine_increase = continuous_increment_view(ContinuousIncrementSpec {
        control: fine_control,
        lane: LfoRateIncrementLane::Fine,
        direction: LfoRateIncrementDirection::Increase,
        caption: "Fine multiplier",
        section_title,
        strip: bounds,
        focus_order: first_focus_order + 3,
        bound_text: fine_bounds,
    })?;
    let coarse_current = coarse_increase.current_text.clone();
    let fine_current = fine_increase.current_text.clone();
    let summary = format!("coarse {coarse_mode} {coarse_current} · fine {fine_current}");
    let accessibility_summary = format!(
        "LFO rate increments. Coarse rate uses {coarse_key}. Fine multiplier uses {}. {} {} {} {}",
        fine_control.key(),
        coarse_decrease.accessibility_value,
        coarse_increase.accessibility_value,
        fine_decrease.accessibility_value,
        fine_increase.accessibility_value,
    );
    Ok(LfoRateIncrementStripView {
        coarse_mode,
        coarse_key,
        fine_key: fine_control.key().to_owned(),
        sync_divisions,
        coarse_decrease,
        coarse_increase,
        fine_decrease,
        fine_increase,
        summary,
        accessibility_summary,
        bounds,
    })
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
    /// Number of periodic waveform cycles in the plotted span when a waveform
    /// is visible. Structural patterns and unavailable previews use `None`.
    pub waveform_cycles: Option<f64>,
    /// Canonical 120 BPM tick span backing the plotted waveform cycles.
    pub waveform_span_ticks: Option<f64>,
    pub accessibility_label: String,
    pub accessibility_value: String,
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
    pub rate_display: LfoRateDisplayView,
    pub rate_increments: LfoRateIncrementStripView,
    pub rate_label: String,
    pub division_label: Option<String>,
    pub origin_label: String,
    pub inactive_summary: Vec<String>,
    pub accessibility_status: String,
    pub shape: LfoChoiceView,
    pub sync: LfoChoiceView,
    /// Compact forward-cycle projection of `shape`. Hosts render either this
    /// alternate representation or the direct choice lane, never both.
    pub shape_cycle: LfoChoiceCycleView,
    /// Compact forward-cycle projection of `sync`, with the same alternate-
    /// representation rule as `shape_cycle`.
    pub sync_cycle: LfoChoiceCycleView,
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
    rate_context: LfoRateContext,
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
        ..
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
    let choices: Vec<LfoChoiceOptionView> = items
        .iter()
        .enumerate()
        .map(|(index, item)| {
            let wire_value = choice_wire(control, index, items.len());
            let disabled_reason = disabled_reason(draft, control.key(), item, &wire_value, state);
            let mut label = super::control::readout(control.descriptor(), &wire_value);
            if control.key().ends_with(".sync")
                && *item != "free"
                && let Ok(conversion) = lfo_division_rate_conversion(item, state.rate_context.bpm)
            {
                label = format!("{label} · {} Hz", format_hz(conversion.base_hz));
            }
            LfoChoiceOptionView {
                value: (*item).to_owned(),
                accessibility_label: choice_accessibility_label(control.key(), item, &label),
                label,
                selected: wire_value == *control.value(),
                wire: wire_value,
                enabled: disabled_reason.is_none(),
                disabled_reason,
            }
        })
        .collect();
    let mut accessibility_help = control.accessibility_help().to_owned();
    if control.key().ends_with(".sync") {
        accessibility_help.push_str(&format!(
            " Rate conversion labels are fixed-division equivalents at the host-supplied tempo of {} BPM; {}. An active rate pattern owns the actual step timing.",
            format_bpm(state.rate_context.bpm),
            state.rate_context.transport_state.text(),
        ));
    }
    let accessibility_value = choices
        .iter()
        .find(|choice| choice.selected)
        .map(|choice| choice.accessibility_label.clone())
        .unwrap_or_else(|| control.readout());
    Ok(LfoChoiceView {
        key: control.key().to_owned(),
        caption: caption.to_owned(),
        value: control.readout(),
        choices,
        role: control.role(),
        keyboard_step: control.normalized_step(),
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value,
        accessibility_help,
        bounds,
        focus_order,
    })
}

fn preview_number(value: f64) -> String {
    let mut text = format!("{value:.2}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn spoken_division_name(value: &str) -> String {
    let (base, qualifier) = if let Some(base) = value.strip_suffix('D') {
        (base, " dotted")
    } else if let Some(base) = value.strip_suffix('T') {
        (base, " triplet")
    } else {
        (value, "")
    };
    format!("synced division {base}{qualifier}")
}

fn choice_accessibility_label(key: &str, value: &str, visual_label: &str) -> String {
    if key.ends_with(".sync") {
        if value == "free" {
            "free-running rate".into()
        } else {
            let rate = visual_label
                .strip_prefix(value)
                .and_then(|suffix| suffix.strip_prefix(" · "));
            let mut spoken = spoken_division_name(value);
            if let Some(rate) = rate {
                spoken.push_str(", ");
                spoken.push_str(rate);
            }
            spoken
        }
    } else if key.ends_with(".shape") {
        format!("{} modulation shape", value.replace('-', " "))
    } else if key.ends_with(".origin") {
        match value {
            "transport" => "transport origin".into(),
            "note" => "note origin".into(),
            "free" => "free-running phase origin".into(),
            _ => visual_label.to_owned(),
        }
    } else {
        visual_label.to_owned()
    }
}

fn fixed_preview_spoken_rate(
    sync_value: &str,
    free_rate_hz: f64,
    fine: f64,
) -> Result<String, String> {
    let fine = fine.clamp(0.5, 2.);
    if sync_value == "free" {
        let effective = free_rate_hz * fine;
        if (fine - 1.).abs() <= f64::EPSILON {
            return Ok(format!("free-running rate {} Hz", format_hz(free_rate_hz)));
        }
        return Ok(format!(
            "free-running rate {} Hz × fine {:.2} = {} Hz",
            format_hz(free_rate_hz),
            fine,
            format_hz(effective)
        ));
    }
    let conversion = lfo_division_rate_conversion(sync_value, 120.)?;
    let effective = conversion.base_hz * fine;
    let spoken = spoken_division_name(sync_value);
    if (fine - 1.).abs() <= f64::EPSILON {
        return Ok(format!("{spoken}, {} Hz", format_hz(conversion.base_hz)));
    }
    Ok(format!(
        "{spoken}, {} Hz × fine {:.2} = {} Hz",
        format_hz(conversion.base_hz),
        fine,
        format_hz(effective)
    ))
}

/// Build the compact next-choice preview for one canonical choice lane.
///
/// The helper is pure: it never writes the draft. It scans canonical order,
/// skipping every disabled candidate, and returns the exact wire a host may
/// apply on activation. If no other enabled candidate exists, `enabled` is
/// false and `target_wire` is absent, so activation must be a non-mutating
/// no-op with `disabled_reason` available to the host.
pub fn lfo_choice_cycle_view(
    lane: &LfoChoiceView,
    direction: LfoChoiceCycleDirection,
) -> Result<LfoChoiceCycleView, String> {
    if lane.choices.is_empty() {
        return Err(format!("Forge LFO choice lane {} has no choices", lane.key));
    }
    let selected_matches = lane.choices.iter().filter(|choice| choice.selected).count();
    if selected_matches != 1 {
        return Err(format!(
            "Forge LFO choice lane {} must have exactly one selected choice",
            lane.key
        ));
    }
    let selected_index = lane
        .choices
        .iter()
        .position(|choice| choice.selected)
        .ok_or_else(|| format!("Forge LFO choice lane {} has no selected choice", lane.key))?;
    let current = &lane.choices[selected_index];
    let len = lane.choices.len();
    let target = (1..len).find_map(|step| {
        let index = match direction {
            LfoChoiceCycleDirection::Forward => (selected_index + step) % len,
            LfoChoiceCycleDirection::Backward => (selected_index + len - step) % len,
        };
        let candidate = &lane.choices[index];
        candidate.enabled.then_some(candidate)
    });
    let direction_text = match direction {
        LfoChoiceCycleDirection::Forward => "forward",
        LfoChoiceCycleDirection::Backward => "backward",
    };
    let disabled_reason = target.is_none().then(|| {
        format!(
            "no other enabled {} choice is available while cycling {direction_text}",
            lane.caption.to_lowercase()
        )
    });
    let preview_text = target.map_or_else(
        || "no enabled next".to_owned(),
        |target| format!("→ {}", target.value),
    );
    let mut accessibility_value = format!("Current: {}.", current.accessibility_label);
    if let Some(target) = target {
        accessibility_value.push_str(&format!(" Next: {}.", target.accessibility_label));
    } else {
        accessibility_value.push_str(" No other enabled choice is available.");
    }
    let mut accessibility_help = lane.accessibility_help.clone();
    accessibility_help.push_str(&format!(
        " Activation cycles {direction_text} through enabled choices only. The visible arrow previews the next enabled value before activation; disabled candidates are skipped and are never written."
    ));
    let section_title = lane
        .accessibility_label
        .strip_prefix(&lane.caption)
        .map(str::trim_start)
        .filter(|title| !title.is_empty())
        .unwrap_or(&lane.accessibility_label);
    Ok(LfoChoiceCycleView {
        key: lane.key.clone(),
        caption: lane.caption.clone(),
        direction,
        current_value: current.value.clone(),
        current_label: current.label.clone(),
        current_accessibility_label: current.accessibility_label.clone(),
        target_value: target.map(|choice| choice.value.clone()),
        target_label: target.map(|choice| choice.label.clone()),
        target_accessibility_label: target.map(|choice| choice.accessibility_label.clone()),
        target_wire: target.map(|choice| choice.wire.clone()),
        preview_text,
        enabled: target.is_some(),
        disabled_reason,
        accessibility_label: format!("Cycle {} for {section_title}", lane.caption.to_lowercase()),
        accessibility_value,
        accessibility_help,
        bounds: lane.bounds,
        focus_order: lane.focus_order,
    })
}

fn trimmed_decimal(mut text: String) -> String {
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn decimal_text(value: f64, decimals: usize) -> (String, bool) {
    let scale = 10_f64.powi(decimals as i32);
    let rounded = (value * scale).round() / scale;
    let exact = (value - rounded).abs() <= 1e-9;
    (trimmed_decimal(format!("{:.*}", decimals, rounded)), exact)
}

fn exact_tick_ratio(ticks: f64) -> bool {
    ticks.is_finite() && (ticks.round() - ticks).abs() <= 1e-9
}

fn period_tick_texts(ticks: f64) -> (String, String) {
    if exact_tick_ratio(ticks) {
        let exact = format!("{} ticks", ticks.round() as i64);
        return (exact.clone(), exact);
    }
    let (digits, exact_display) = decimal_text(ticks, 2);
    let visual = if exact_display {
        format!("{digits} ticks")
    } else {
        format!("≈{digits} ticks")
    };
    let spoken = if exact_display {
        format!("{digits} ticks")
    } else {
        format!("approximately {digits} ticks")
    };
    (visual, spoken)
}

fn period_time_texts(seconds: f64) -> (String, String) {
    let (value, decimals, visual_unit, spoken_unit) = if seconds < 1. {
        (seconds * 1000., 1, "ms", "milliseconds")
    } else {
        (seconds, 3, "s", "seconds")
    };
    let (digits, exact_display) = decimal_text(value, decimals);
    let visual = if exact_display {
        format!("{digits} {visual_unit}")
    } else {
        format!("≈{digits} {visual_unit}")
    };
    let spoken_unit = if digits == "1" {
        spoken_unit.strip_suffix('s').unwrap_or(spoken_unit)
    } else {
        spoken_unit
    };
    let spoken = if exact_display {
        format!("{digits} {spoken_unit}")
    } else {
        format!("approximately {digits} {spoken_unit}")
    };
    (visual, spoken)
}

fn period_pair_view(
    base_ticks: f64,
    base_seconds: f64,
    fine: f64,
    bpm: f64,
    free_mode: bool,
    bounds: LogicalRect,
) -> Result<LfoPeriodPairView, String> {
    if !base_ticks.is_finite()
        || !base_seconds.is_finite()
        || !fine.is_finite()
        || base_ticks <= 0.
        || base_seconds <= 0.
        || fine <= 0.
    {
        return Err("Forge LFO period conversion requires finite positive input".into());
    }
    let ticks = base_ticks / fine;
    let seconds = base_seconds / fine;
    if !ticks.is_finite() || !seconds.is_finite() || ticks <= 0. || seconds <= 0. {
        return Err("Forge LFO effective period must be finite and positive".into());
    }
    let ratio_precision = if exact_tick_ratio(ticks) {
        LfoPeriodRatioPrecision::Exact
    } else {
        LfoPeriodRatioPrecision::Approximate
    };
    let ratio_text = match (ratio_precision, free_mode) {
        (LfoPeriodRatioPrecision::Exact, false) => "exact grid",
        (LfoPeriodRatioPrecision::Approximate, false) => "approximate grid",
        (LfoPeriodRatioPrecision::Exact, true) => "exact at tempo",
        (LfoPeriodRatioPrecision::Approximate, true) => "approximate at tempo",
        (LfoPeriodRatioPrecision::Unavailable, _) => "unavailable",
    }
    .to_owned();
    let (tick_text, spoken_ticks) = period_tick_texts(ticks);
    let (time_text, spoken_time) = period_time_texts(seconds);
    let bpm_text = format_bpm(bpm);
    let ratio_sentence = match (ratio_precision, free_mode) {
        (LfoPeriodRatioPrecision::Exact, false) => "an exact musical ratio on the 960-PPQ grid",
        (LfoPeriodRatioPrecision::Approximate, false) => {
            "an approximate musical ratio on the 960-PPQ grid"
        }
        (LfoPeriodRatioPrecision::Exact, true) => "an exact ratio at the current host tempo",
        (LfoPeriodRatioPrecision::Approximate, true) => {
            "an approximate ratio at the current host tempo"
        }
        (LfoPeriodRatioPrecision::Unavailable, _) => "an unavailable ratio",
    };
    let conversion_sentence = if free_mode {
        format!(
            "The time period comes from the free rate and is tempo independent; the tick period is evaluated at the host tempo of {bpm_text} BPM without becoming tempo locked."
        )
    } else {
        format!(
            "The tick period comes from the selected division; the time period uses the host tempo of {bpm_text} BPM."
        )
    };
    Ok(LfoPeriodPairView {
        ticks: Some(ticks),
        seconds: Some(seconds),
        ratio_precision,
        ratio_text: ratio_text.clone(),
        unavailable_reason: None,
        text: format!("period {tick_text} · {time_text} · {ratio_text}"),
        accessibility_text: format!(
            "Effective LFO period is {spoken_ticks}, {spoken_time}, {ratio_sentence}. The canonical fine multiplier of {fine:.2} is included. {conversion_sentence}"
        ),
        bounds,
    })
}

fn unavailable_period_pair_view(bounds: LogicalRect) -> LfoPeriodPairView {
    LfoPeriodPairView {
        ticks: None,
        seconds: None,
        ratio_precision: LfoPeriodRatioPrecision::Unavailable,
        ratio_text: "unavailable".into(),
        unavailable_reason: Some("rate pattern owns step timing".into()),
        text: "period unavailable · rate pattern active".into(),
        accessibility_text: "No single LFO period is available because the rate pattern owns step timing. The period is unavailable rather than approximated.".into(),
        bounds,
    }
}

struct LfoRateDisplayLayout {
    bounds: LogicalRect,
    period_bounds: LogicalRect,
    sync_preview_bounds: LogicalRect,
}

fn rate_display_view(
    sync_value: &str,
    pattern_active: bool,
    free_rate_hz: f64,
    fine: f64,
    rate_context: LfoRateContext,
    layout: LfoRateDisplayLayout,
) -> Result<LfoRateDisplayView, String> {
    let LfoRateDisplayLayout {
        bounds,
        period_bounds,
        sync_preview_bounds,
    } = layout;
    let pattern_sync_preview = || {
        not_applicable_sync_preview(
            "the rate pattern owns step timing",
            "rate pattern active",
            sync_preview_bounds,
        )
    };
    let fixed_sync_preview = || {
        not_applicable_sync_preview(
            "the current rate is already synchronized",
            "division active",
            sync_preview_bounds,
        )
    };
    let bpm_text = format_bpm(rate_context.bpm);
    let transport = rate_context.transport_state.text();
    if pattern_active {
        return Ok(LfoRateDisplayView {
            kind: LfoRateDisplayKind::RatePattern,
            division: (sync_value != "free").then(|| sync_value.to_owned()),
            ticks: None,
            bpm: rate_context.bpm,
            base_hz: None,
            fine: None,
            effective_hz: None,
            transport_state: rate_context.transport_state,
            text: format!("rate pattern active · no single fixed rate · {transport}"),
            periods: unavailable_period_pair_view(period_bounds),
            sync_preview: pattern_sync_preview(),
            accessibility_text: format!(
                "A rate pattern is active, so no single fixed-division conversion describes the actual modulation phase. Division menu labels remain fixed-division equivalents at {bpm_text} BPM only. The transport is {}.",
                if rate_context.transport_state == LfoTransportState::Playing {
                    "playing"
                } else {
                    "stopped"
                },
            ),
            bounds,
        });
    }
    if sync_value == "free" {
        let effective = free_rate_hz * fine;
        let text = if (fine - 1.).abs() <= f64::EPSILON {
            format!(
                "free rate {} Hz · tempo independent",
                format_hz(free_rate_hz)
            )
        } else {
            format!(
                "free rate {} Hz × fine {:.2} = {} Hz · tempo independent",
                format_hz(free_rate_hz),
                fine,
                format_hz(effective),
            )
        };
        let base_ticks = CanonicalLfoRate::FreeHz(free_rate_hz).period_ticks(rate_context.bpm);
        let periods = period_pair_view(
            base_ticks,
            1. / free_rate_hz,
            fine,
            rate_context.bpm,
            true,
            period_bounds,
        )?;
        let sync_preview = lfo_nearest_sync_preview(
            free_rate_hz,
            fine,
            Some(rate_context.bpm),
            sync_preview_bounds,
        )?;
        return Ok(LfoRateDisplayView {
            kind: LfoRateDisplayKind::Free,
            division: None,
            ticks: None,
            bpm: rate_context.bpm,
            base_hz: Some(free_rate_hz),
            fine: Some(fine),
            effective_hz: Some(effective),
            transport_state: rate_context.transport_state,
            accessibility_text: format!(
                "Free rate is {} Hz before the canonical fine multiplier of {:.2}, giving an effective rate of {} Hz. Free rate is tempo independent.",
                format_hz(free_rate_hz),
                fine,
                format_hz(effective),
            ),
            periods,
            sync_preview,
            text,
            bounds,
        });
    }
    let conversion = lfo_division_rate_conversion(sync_value, rate_context.bpm)?;
    let effective = conversion.base_hz * fine;
    let base = format_hz(conversion.base_hz);
    let effective_text = format_hz(effective);
    let text = if (fine - 1.).abs() <= f64::EPSILON {
        format!(
            "{} = {} Hz at {} BPM · {transport}",
            conversion.division, base, bpm_text,
        )
    } else {
        format!(
            "{} = {} Hz × fine {:.2} = {} Hz at {} BPM · {transport}",
            conversion.division, base, fine, effective_text, bpm_text,
        )
    };
    let periods = period_pair_view(
        conversion.ticks as f64,
        1. / conversion.base_hz,
        fine,
        rate_context.bpm,
        false,
        period_bounds,
    )?;
    Ok(LfoRateDisplayView {
        kind: LfoRateDisplayKind::FixedDivision,
        division: Some(conversion.division.clone()),
        ticks: Some(conversion.ticks),
        bpm: rate_context.bpm,
        base_hz: Some(conversion.base_hz),
        fine: Some(fine),
        effective_hz: Some(effective),
        transport_state: rate_context.transport_state,
        accessibility_text: format!(
            "Selected division {} has a period of {} ticks. At {} BPM its base rate is {} Hz; canonical fine {:.2} makes the effective rate {} Hz. The transport is {}. This conversion is presentation only and does not create a second clock.",
            conversion.division,
            conversion.ticks,
            bpm_text,
            base,
            fine,
            effective_text,
            if rate_context.transport_state == LfoTransportState::Playing {
                "playing"
            } else {
                "stopped"
            },
        ),
        periods,
        sync_preview: fixed_sync_preview(),
        text,
        bounds,
    })
}

/// Construct the cohesive LFO section. `n` is the canonical one-based LFO
/// number (`1..=4`).
pub fn lfo_section_view(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
    rate_context: LfoRateContext,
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
        rate_context,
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
    let shape_cycle = lfo_choice_cycle_view(&shape, LfoChoiceCycleDirection::Forward)?;
    let sync_cycle = lfo_choice_cycle_view(&sync, LfoChoiceCycleDirection::Forward)?;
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
                focus_order: index + 10,
            },
            section_title,
            &shape_value,
            &sync_value,
        )?);
    }

    let rate_control = bind_scalar(draft, n, "rate")?;
    let fine_control = bind_scalar(draft, n, "fine")?;
    let rate_increments = lfo_rate_increment_strip_view_with_sync_tempo(
        &sync,
        &rate_control,
        &fine_control,
        pattern_active,
        LfoRateIncrementStripContext {
            sync_bpm: Some(rate_context.bpm),
            section_title,
            bounds: frame.rate_increment_bounds,
            first_focus_order: 6,
        },
    )?;

    let rate_display = rate_display_view(
        &sync_value,
        pattern_active,
        scalar_controls[0].physical_value,
        scalar_controls[1].physical_value,
        rate_context,
        LfoRateDisplayLayout {
            bounds: frame.rate_bounds,
            period_bounds: frame.period_bounds,
            sync_preview_bounds: frame.sync_preview_bounds,
        },
    )?;

    let analysis = LfoShape::read(draft, n).ok_or("Forge LFO analysis is unavailable")?;
    let waveform_cycle_span = analysis.waveform_cycle_span(LFO_PREVIEW_POINTS);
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
    let spoken_shape = shape
        .choices
        .iter()
        .find(|choice| choice.selected)
        .map(|choice| choice.accessibility_label.clone())
        .unwrap_or_else(|| shape.value.clone());
    let spoken_rate = fixed_preview_spoken_rate(
        &sync_value,
        scalar_controls[0].physical_value,
        scalar_controls[1].physical_value,
    )?;
    let spoken_cycle_span = waveform_cycle_span.map(|span| {
        format!(
            "Preview spans {} cycles over {} ticks at 120 BPM",
            preview_number(span.cycles),
            preview_number(span.span_ticks)
        )
    });
    let accessibility_value = match kind {
        LfoPreviewKind::Waveform => format!(
            "{spoken_shape}; {spoken_rate}. {}.",
            spoken_cycle_span.unwrap_or_else(|| "Preview cycle span unavailable".into())
        ),
        LfoPreviewKind::RatePattern => {
            format!("{spoken_shape}; {spoken_rate}. Structural rate pattern active.")
        }
        LfoPreviewKind::Unavailable => {
            format!("{spoken_shape}; {spoken_rate}. Preview unavailable.")
        }
    };
    let preview = LfoPreviewView {
        bounds: frame.preview_bounds,
        kind,
        samples,
        gate_samples,
        pattern,
        waveform_cycles: waveform_cycle_span.map(|span| span.cycles),
        waveform_span_ticks: waveform_cycle_span.map(|span| span.span_ticks),
        accessibility_label: match kind {
            LfoPreviewKind::Waveform => format!("lfo{n} waveform preview"),
            LfoPreviewKind::RatePattern => format!("lfo{n} rate pattern structure"),
            LfoPreviewKind::Unavailable => format!("LFO {n} modulation preview"),
        },
        accessibility_value,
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
        rate_display,
        rate_increments,
        rate_label,
        division_label,
        origin_label: origin.value.clone(),
        inactive_summary,
        accessibility_status,
        shape,
        sync,
        shape_cycle,
        sync_cycle,
        origin,
        global,
        bipolar,
        preview,
        scalar_controls,
    })
}

/// Stable LFO 1 entry point over the generic cohesive LFO contract.
pub fn lfo1_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
    rate_context: LfoRateContext,
) -> Result<LfoSectionView, String> {
    lfo_section_view(draft, 1, width, height, rate_context)
}

/// Stable LFO 2 entry point over the generic cohesive LFO contract.
pub fn lfo2_section_view(
    draft: &Draft,
    width: f32,
    height: f32,
    rate_context: LfoRateContext,
) -> Result<LfoSectionView, String> {
    lfo_section_view(draft, 2, width, height, rate_context)
}

/// State of a cycle-count derivation. Unavailable tempo and unsupported rate
/// patterns are explicit states, never silently reported as zero cycles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LfoCycleCountState {
    Exact,
    UnavailableTempo,
    UnsupportedRatePattern,
}

/// Exact derivation of complete LFO cycles and the fractional remainder over
/// a host beat range. Counts are decimal strings because exact values can
/// exceed machine integers; the remainder is an exact reduced fraction of
/// one cycle. Synchronized divisions are tempo-independent; free rates are
/// exact given the host tempo, and missing tempo is an explicit state rather
/// than a zero-count answer.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoCycleCountView {
    pub lfo: usize,
    pub state: LfoCycleCountState,
    pub span_beats_text: String,
    pub complete_cycles: Option<String>,
    pub remainder_numerator: Option<String>,
    pub remainder_denominator: Option<String>,
    pub remainder_text: Option<String>,
    pub period_text: Option<String>,
    pub state_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Derive complete cycles and fractional remainder over `[beat_start,
/// beat_end)`. Inverted ranges reject; an empty range is honestly zero
/// cycles (distinct from unavailable tempo). Rate patterns are unsupported
/// because step timing is not a single period.
pub fn lfo_cycle_count_view(
    draft: &Draft,
    lfo: usize,
    beat_start: f64,
    beat_end: f64,
    tempo_bpm: Option<f64>,
    bounds: super::control::LogicalRect,
) -> Result<LfoCycleCountView, String> {
    if !(1..=4).contains(&lfo) {
        return Err("Forge LFO cycle count requires LFO index 1..=4".into());
    }
    if !beat_start.is_finite() || !beat_end.is_finite() {
        return Err("Forge LFO cycle count beat range must be finite".into());
    }
    if beat_end < beat_start {
        return Err("Forge LFO cycle count beat range is inverted".into());
    }
    let make = |state,
                span_beats_text: String,
                complete: Option<String>,
                rem: Option<(u128, u128)>,
                period_text: Option<String>,
                reason: Option<String>| {
        let remainder_text = rem.map(|(n, d)| {
            if n == 0 {
                "0".to_owned()
            } else {
                format!("{n}/{d} of a cycle")
            }
        });
        let text = match state {
            LfoCycleCountState::Exact => format!(
                "lfo{lfo} · {} complete cycles · remainder {} · over {} beats",
                complete.clone().unwrap_or_else(|| "0".into()),
                remainder_text.clone().unwrap_or_else(|| "0".into()),
                span_beats_text
            ),
            LfoCycleCountState::UnavailableTempo => {
                format!("lfo{lfo} · cycle count unavailable · host tempo missing")
            }
            LfoCycleCountState::UnsupportedRatePattern => {
                format!("lfo{lfo} · cycle count unsupported · rate pattern owns step timing")
            }
        };
        let accessibility_text = match state {
            LfoCycleCountState::Exact => format!(
                "LFO {lfo} completes {} full cycles over the beat range with {} remainder. Zero would mean genuinely no cycles.",
                complete.clone().unwrap_or_else(|| "0".into()),
                remainder_text.clone().unwrap_or_else(|| "0".into())
            ),
            LfoCycleCountState::UnavailableTempo => format!(
                "LFO {lfo} runs free in Hertz, so counting cycles over a beat range needs the host tempo. The tempo is unavailable; this is not zero cycles."
            ),
            LfoCycleCountState::UnsupportedRatePattern => format!(
                "LFO {lfo} is driven by a rate pattern whose steps are not a single period, so cycle counting is unsupported rather than zero."
            ),
        };
        LfoCycleCountView {
            lfo,
            state,
            span_beats_text,
            complete_cycles: complete,
            remainder_numerator: rem.map(|(n, _)| n.to_string()),
            remainder_denominator: rem.map(|(_, d)| d.to_string()),
            remainder_text,
            period_text,
            state_reason: reason,
            text,
            accessibility_text,
            bounds,
        }
    };

    let span_text = {
        let span = beat_end - beat_start;
        format!("{span}")
    };

    // Empty span: honestly zero cycles regardless of mode.
    if beat_end == beat_start {
        return Ok(make(
            LfoCycleCountState::Exact,
            span_text,
            Some("0".into()),
            Some((0, 1)),
            None,
            None,
        ));
    }

    // Rate patterns own step timing: unsupported, never zero.
    let pattern_key = format!("lfo{lfo}.pattern");
    if draft.patch()["set"]
        .get(pattern_key.as_str())
        .is_some_and(|value| value.is_object())
    {
        return Ok(make(
            LfoCycleCountState::UnsupportedRatePattern,
            span_text,
            None,
            None,
            None,
            Some("rate pattern owns step timing".into()),
        ));
    }

    let sync_key = lfo_key(lfo, "sync").ok_or("Forge LFO cycle count requires an LFO index")?;
    let division = draft
        .value(sync_key)
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Forge LFO cycle count missing sync state")?;

    // Exact span as a positive rational in beats.
    let exact_span = {
        let start_parts =
            exact_nonnegative_fraction(beat_start).map_err(|e| format!("beat start: {e}"))?;
        let end_parts =
            exact_nonnegative_fraction(beat_end).map_err(|e| format!("beat end: {e}"))?;
        let zero = ExactPositiveRatio {
            numerator: 1,
            denominator: 1,
        };
        let start_ratio = match start_parts {
            None => None,
            Some(parts) => Some(exact_ratio_from_binary(parts)?),
        };
        let end_ratio = match end_parts {
            None => None,
            Some(parts) => Some(exact_ratio_from_binary(parts)?),
        };
        let _ = zero;
        match (end_ratio, start_ratio) {
            (Some(end), Some(start)) => end
                .checked_sub_positive(start)?
                .ok_or("Forge LFO cycle count span is not positive")?,
            (Some(end), None) => end,
            (None, _) => return Err("Forge LFO cycle count span is not positive".into()),
        }
    };

    if division == "free" {
        let Some(bpm) = tempo_bpm else {
            return Ok(make(
                LfoCycleCountState::UnavailableTempo,
                span_text,
                None,
                None,
                None,
                Some("host tempo unavailable for free-rate conversion".into()),
            ));
        };
        if TempoBpm::new(bpm).is_err() {
            return Err(
                "Forge LFO cycle count tempo must be finite and within 20..=999 BPM".into(),
            );
        }
        let rate_key = lfo_key(lfo, "rate").ok_or("Forge LFO cycle count requires an LFO index")?;
        let fine_key = lfo_key(lfo, "fine").ok_or("Forge LFO cycle count requires an LFO index")?;
        let control = super::control::ScalarControl::bind(draft, rate_key)
            .ok_or("missing free-rate control")?;
        let rate_hz = control.plain().ok_or("missing free-rate conversion")?;
        let fine_control =
            super::control::ScalarControl::bind(draft, fine_key).ok_or("missing fine control")?;
        let fine = fine_control.plain().ok_or("missing fine conversion")?;
        let effective_hz = rate_hz * fine;
        if !(effective_hz.is_finite() && effective_hz > 0.) {
            return Err("Forge LFO free rate must be positive and finite".into());
        }
        // cycles = span_beats × (60/bpm) × hz, all exact binary rationals.
        let bpm_parts = exact_binary_fraction(bpm)?;
        let hz_parts = exact_binary_fraction(effective_hz)?;
        let bpm_ratio = exact_ratio_from_binary(bpm_parts)?;
        let hz_ratio = exact_ratio_from_binary(hz_parts)?;
        let sixty = ExactPositiveRatio::reduced(60, 1)?;
        let seconds = exact_span.checked_mul(sixty)?.checked_div(bpm_ratio)?;
        let cycles = seconds.checked_mul(hz_ratio)?;
        let complete = cycles.numerator / cycles.denominator;
        let rem_numerator = cycles.numerator % cycles.denominator;
        let rem = ExactPositiveRatio::reduced(rem_numerator.max(1), cycles.denominator).unwrap_or(
            ExactPositiveRatio {
                numerator: 1,
                denominator: 1,
            },
        );
        let rem_pair = if rem_numerator == 0 {
            (0, 1)
        } else {
            (rem.numerator, rem.denominator)
        };
        let period_text = Some(format!("free · {effective_hz} Hz"));
        return Ok(make(
            LfoCycleCountState::Exact,
            span_text,
            Some(complete.to_string()),
            Some(rem_pair),
            period_text,
            None,
        ));
    }

    // Synchronized division: tempo-independent, exact in beats.
    let parsed = division
        .parse::<Division>()
        .map_err(|_| format!("Forge LFO division {division} is unavailable"))?;
    let fine_key = lfo_key(lfo, "fine").ok_or("Forge LFO cycle count requires an LFO index")?;
    let fine_control =
        super::control::ScalarControl::bind(draft, fine_key).ok_or("missing fine control")?;
    let fine = fine_control.plain().ok_or("missing fine conversion")?;
    let period_ticks = exact_synchronized_period(parsed.ticks(), fine)?;
    // period in beats = ticks/960; cycles = span_beats / period_beats
    // = span × 960 / period_ticks.
    let ppq = ExactPositiveRatio::reduced(960, 1)?;
    let cycles = exact_span.checked_mul(ppq)?.checked_div(period_ticks)?;
    let complete = cycles.numerator / cycles.denominator;
    let rem_numerator = cycles.numerator % cycles.denominator;
    let rem_pair = if rem_numerator == 0 {
        (0, 1)
    } else {
        let rem = ExactPositiveRatio::reduced(rem_numerator, cycles.denominator)?;
        (rem.numerator, rem.denominator)
    };
    let period_text = Some(format!(
        "{division} · {} ticks",
        exact_synchronized_period(parsed.ticks(), fine).map(|period| period.text())?
    ));
    Ok(make(
        LfoCycleCountState::Exact,
        span_text,
        Some(complete.to_string()),
        Some(rem_pair),
        period_text,
        None,
    ))
}

/// Host-neutral per-LFO timing ownership presentation. The canonical
/// `lfo{N}.global` wire chooses shared transport phase across voices
/// (global) or per-voice independent phase (local). Slots are never
/// renumbered: each LFO keeps its canonical index regardless of the others'
/// settings.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoTimingEntry {
    pub lfo: usize,
    pub global: bool,
    pub implicit: bool,
    pub text: String,
}

/// Read-only timing ownership summary across all four LFOs in stable order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoTimingView {
    pub entries: Vec<LfoTimingEntry>,
    pub global_count: usize,
    pub local_count: usize,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Exact per-LFO global/local timing visibility across all four LFOs.
pub fn lfo_timing_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<LfoTimingView, String> {
    let mut entries = Vec::new();
    for lfo in 1..=4usize {
        let key = format!("lfo{lfo}.global");
        let wire = &draft.patch()["set"][&key];
        let global = match wire {
            serde_json::Value::Bool(value) => *value,
            serde_json::Value::String(name) => name == "true",
            _ => false,
        };
        let implicit = wire.is_null();
        let mode = if global { "global" } else { "local" };
        let meaning = if global {
            "shared transport phase across voices"
        } else {
            "independent per-voice phase"
        };
        entries.push(LfoTimingEntry {
            lfo,
            global,
            implicit,
            text: format!("lfo{lfo} · {mode} · {meaning}"),
        });
    }
    let global_count = entries.iter().filter(|entry| entry.global).count();
    let local_count = entries.len() - global_count;
    let text = format!("lfo timing · {global_count} global · {local_count} local of 4");
    let detail = entries
        .iter()
        .map(|entry| {
            let mode = if entry.global { "global" } else { "local" };
            format!("LFO {} is {mode}", entry.lfo)
        })
        .collect::<Vec<_>>()
        .join("; ");
    let accessibility_text = format!(
        "LFO timing ownership: {global_count} of 4 LFOs share transport phase across voices; the rest run independent per-voice phase. {detail}."
    );
    Ok(LfoTimingView {
        entries,
        global_count,
        local_count,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral rate-pattern step summary for one LFO. Step counts and
/// division identities are exact — straight, dotted and triplet divisions
/// keep their canonical names rather than approximate decimal lengths, and
/// the total length is the exact sum of canonical 960-PPQ ticks.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoPatternSummaryView {
    pub lfo: usize,
    pub present: bool,
    pub continuous: bool,
    pub step_count: usize,
    pub total_ticks: i64,
    pub steps: Vec<String>,
    pub mixed_division_kinds: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only rate-pattern summary exact across the canonical divisions.
pub fn lfo_pattern_summary_view(
    draft: &Draft,
    lfo: usize,
    bounds: super::control::LogicalRect,
) -> Result<LfoPatternSummaryView, String> {
    let Some(shape) = RatePatternShape::read(draft, lfo) else {
        return Ok(LfoPatternSummaryView {
            lfo,
            present: false,
            continuous: false,
            step_count: 0,
            total_ticks: 0,
            steps: Vec::new(),
            mixed_division_kinds: false,
            text: format!("lfo{lfo} pattern · none"),
            accessibility_text: format!(
                "LFO {lfo} has no rate pattern: it runs at its own rate control."
            ),
            bounds,
        });
    };
    let step_count = shape.steps.len();
    let total_ticks: i64 = shape.steps.iter().map(|step| step.length_ticks).sum();
    let steps: Vec<String> = shape
        .steps
        .iter()
        .map(|step| format!("{}@{}", step.length, step.rate))
        .collect();
    // Division kinds: straight divisions end without D/T suffix; dotted end
    // in D; triplet in T. Mixed kinds are disclosed because the groove is
    // not a uniform grid.
    let kind = |division: &str| {
        if division.ends_with('D') {
            'D'
        } else if division.ends_with('T') {
            'T'
        } else {
            'S'
        }
    };
    let first = shape.steps.first().map(|step| kind(&step.length));
    let mixed_division_kinds = shape
        .steps
        .iter()
        .any(|step| Some(kind(&step.length)) != first);
    let mode = if shape.continuous {
        "continuous"
    } else {
        "reset"
    };
    let mixed = if mixed_division_kinds {
        " · mixed division kinds"
    } else {
        ""
    };
    let text =
        format!("lfo{lfo} pattern · {step_count} steps · {total_ticks} ticks · {mode}{mixed}");
    let accessibility_text = format!(
        "LFO {lfo} rate pattern: {step_count} steps totaling exactly {total_ticks} ticks in {mode} mode, divisions {}.{}",
        steps.join(", "),
        if mixed_division_kinds {
            " The steps mix straight, dotted or triplet divisions: the groove is not a uniform grid."
        } else {
            ""
        }
    );
    Ok(LfoPatternSummaryView {
        lfo,
        present: true,
        continuous: shape.continuous,
        step_count,
        total_ticks,
        steps,
        mixed_division_kinds,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral per-LFO waveform-shape readout. Canonical shapes come from
/// the registry select descriptor. Random-family shapes interact with the
/// global/local timing ownership: `smooth-random` and `steps` generate new
/// random values, and whether those values are shared across voices or
/// independent per voice follows the same canonical `lfo{N}.global` wiring
/// as the phase. Presentation states the exact shape and the ownership
/// interaction without inventing shape behavior the DSP does not implement.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoShapeReadoutView {
    pub lfo: usize,
    pub shape: String,
    pub global: bool,
    /// True for the random-family shapes smooth-random and steps.
    pub random_family: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Canonical LFO shapes in registry order.
pub const LFO_SHAPES: [&str; 9] = [
    "sine",
    "triangle",
    "saw-up",
    "saw-down",
    "square",
    "pulse",
    "hold",
    "smooth-random",
    "steps",
];

/// Read-only per-LFO waveform-shape readout exact across canonical shapes.
pub fn lfo_shape_readout_view(
    draft: &Draft,
    lfo: usize,
    bounds: super::control::LogicalRect,
) -> Result<LfoShapeReadoutView, String> {
    if !(1..=4).contains(&lfo) {
        return Err("Forge LFO shape readout missing LFO".into());
    }
    let key = format!("lfo{lfo}.shape");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge LFO shape readout missing control")?;
    let shape = control
        .value()
        .as_str()
        .ok_or("Forge LFO shape readout missing shape")?
        .to_owned();
    if !LFO_SHAPES.contains(&shape.as_str()) {
        return Err("Forge LFO shape readout unknown shape".into());
    }
    let global_key = format!("lfo{lfo}.global");
    let global = draft.patch()["set"]
        .get(&global_key)
        .and_then(|wire| {
            wire.as_bool()
                .or_else(|| wire.as_str().and_then(|text| text.parse().ok()))
        })
        .unwrap_or(false);
    let random_family = matches!(shape.as_str(), "smooth-random" | "steps");
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let text = format!("lfo{lfo} shape · {shape}");
    let accessibility_text = if random_family {
        let ownership = if global {
            "the generated random values are shared across all voices because this LFO uses global timing"
        } else {
            "each voice generates its own independent random values because this LFO uses per-voice timing"
        };
        format!(
            "LFO {lfo} waveform is {shape}: random values are generated continuously, and {ownership}."
        )
    } else {
        format!("LFO {lfo} waveform is {shape}.")
    };
    Ok(LfoShapeReadoutView {
        lfo,
        shape,
        global,
        random_family,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral per-LFO phase origin presentation. Canonical origins:
/// `transport` anchors phase to the host transport timeline shared across
/// voices; `note` re-anchors phase at each note start, so every voice
/// begins the cycle at the same phase relative to its own note; `free`
/// lets the oscillator run continuously without re-anchoring. Presentation
/// states the per-voice versus shared interaction exactly.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoOriginView {
    pub lfo: usize,
    pub origin: String,
    /// Exact phase anchoring behavior of the canonical origin.
    pub anchoring: String,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Exact phase anchoring per canonical origin.
pub fn lfo_origin_anchoring(origin: &str) -> Option<&'static str> {
    match origin {
        "transport" => Some(
            "phase is anchored to the host transport timeline, so all voices share the same absolute phase",
        ),
        "note" => Some(
            "phase restarts at each note start, so every voice begins its cycle at the same phase relative to its own note",
        ),
        "free" => Some(
            "phase runs continuously without re-anchoring, so voices do not realign at note starts",
        ),
        _ => None,
    }
}

/// Read-only per-LFO phase origin presentation exact across anchors.
pub fn lfo_origin_view(
    draft: &Draft,
    lfo: usize,
    bounds: super::control::LogicalRect,
) -> Result<LfoOriginView, String> {
    if !(1..=4).contains(&lfo) {
        return Err("Forge LFO origin missing LFO".into());
    }
    let key = format!("lfo{lfo}.origin");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge LFO origin missing control")?;
    let origin = control
        .value()
        .as_str()
        .ok_or("Forge LFO origin missing value")?
        .to_owned();
    let anchoring = lfo_origin_anchoring(&origin).ok_or("Forge LFO origin missing anchoring")?;
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let text = format!("lfo{lfo} origin · {origin}");
    let accessibility_text = format!("LFO {lfo} phase origin is {origin}: {anchoring}.");
    Ok(LfoOriginView {
        lfo,
        origin,
        anchoring: anchoring.to_owned(),
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral bipolar/unipolar LFO output presentation. Canonical truth:
/// `lfo{N}.bipolar` defaults true. Bipolar output swings signed around zero
/// (negative modulation allowed); unipolar output stays positive from zero
/// to full depth. The same shape produces different audible extremes under
/// the two wirings, and presentation must state the signed range exactly
/// rather than implying the shape alone determines polarity.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoBipolarView {
    pub lfo: usize,
    pub bipolar: bool,
    /// Exact signed output range description.
    pub range_text: String,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only bipolar/unipolar output presentation exact per LFO.
pub fn lfo_bipolar_view(
    draft: &Draft,
    lfo: usize,
    bounds: super::control::LogicalRect,
) -> Result<LfoBipolarView, String> {
    if !(1..=4).contains(&lfo) {
        return Err("Forge LFO bipolar missing LFO".into());
    }
    let key = format!("lfo{lfo}.bipolar");
    let bipolar = draft.patch()["set"]
        .get(&key)
        .and_then(|wire| {
            wire.as_bool()
                .or_else(|| wire.as_str().and_then(|text| text.parse().ok()))
        })
        .unwrap_or(true);
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let range_text = if bipolar {
        "signed output swinging negative through zero to positive".to_owned()
    } else {
        "unipolar output from zero to positive only".to_owned()
    };
    let text = format!(
        "lfo{lfo} output · {}",
        if bipolar { "bipolar" } else { "unipolar" }
    );
    let accessibility_text = if bipolar {
        format!(
            "LFO {lfo} output is bipolar: modulation swings signed around zero, so destinations move both below and above their base values."
        )
    } else {
        format!(
            "LFO {lfo} output is unipolar: modulation stays positive, so destinations only move above their base values."
        )
    };
    Ok(LfoBipolarView {
        lfo,
        bipolar,
        range_text,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral pulse-width presentation. Canonical DSP: the width
/// parameter is consumed only when the LFO shape is pulse — the waveform
/// reads high while the cycle fraction is below width and low otherwise,
/// with width clamped to 0.01..0.99 and non-finite input falling back to
/// 0.5. Width also shifts the pulse cycle-boundary detection in tempo-
/// synchronized playback. For every other shape width is inert, and
/// presentation must say so.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoWidthView {
    pub key: String,
    /// Canonical width ratio 0.01..0.99.
    pub width: f64,
    /// Width in percent of the cycle spent high.
    pub percent_text: String,
    /// True when the shape is not pulse: width has no audible effect.
    pub inert: bool,
    pub inert_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only LFO pulse-width presentation exact per canonical DSP.
pub fn lfo_width_view(
    draft: &Draft,
    lfo: u8,
    bounds: super::control::LogicalRect,
) -> Result<LfoWidthView, String> {
    if !(1..=4).contains(&lfo) {
        return Err(format!("unknown LFO {lfo}"));
    }
    let key = format!("lfo{lfo}.width");
    let width = super::control::ScalarControl::bind(draft, &key)
        .and_then(|control| control.value().as_f64())
        .unwrap_or(0.5);
    let percent_text = format!("{:.1}%", width * 100.);
    let shape = super::control::ScalarControl::bind(draft, &format!("lfo{lfo}.shape"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "sine".to_owned());
    let inert = shape != "pulse";
    let inert_text = if inert {
        format!("shape is {shape}: width has no audible effect")
    } else {
        String::new()
    };
    let text = format!("pulse width · {percent_text} high");
    let accessibility_text = if inert {
        format!(
            "Width reads {percent_text}, but LFO {lfo} shape is {shape}, so changing width has no audible effect. Width applies only to the pulse shape, where it sets how much of each cycle stays high."
        )
    } else {
        format!(
            "Width reads {percent_text}: the pulse stays high for that share of each cycle and low for the remainder, clamped between 1 and 99 percent."
        )
    };
    Ok(LfoWidthView {
        key,
        width,
        percent_text,
        inert,
        inert_text,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral free LFO frequency readout. Canonical free rate is exact
/// in Hz across the descriptor range 0.01..20 Hz; presentation never
/// displays a nonzero rate as zero and synchronized rates are out of
/// scope (they are grid-derived, not free).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoFrequencyView {
    pub key: String,
    /// Canonical free rate in Hz.
    pub hz: f64,
    /// Hz readout never displaying nonzero as zero.
    pub hz_text: String,
    /// True when the LFO is synchronized: the free rate does not govern
    /// playback.
    pub sync_inactive: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only free LFO frequency readout exact per canonical state.
pub fn lfo_frequency_view(
    draft: &Draft,
    lfo: u8,
    bounds: super::control::LogicalRect,
) -> Result<LfoFrequencyView, String> {
    if !(1..=4).contains(&lfo) {
        return Err(format!("unknown LFO {lfo}"));
    }
    let key = format!("lfo{lfo}.rate");
    let hz = super::control::ScalarControl::bind(draft, &key)
        .and_then(|control| control.plain())
        .unwrap_or(1.);
    let sync = super::control::ScalarControl::bind(draft, &format!("lfo{lfo}.sync"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "free".to_owned());
    let sync_inactive = sync != "free";
    let hz_text = super::control::precision_label(hz, 2);
    let text = format!("free rate · {hz_text} Hz");
    let accessibility_text = if sync_inactive {
        format!(
            "Free rate reads {hz_text} Hz, but LFO {lfo} is synchronized to the transport grid, so the free rate does not govern playback until sync is free."
        )
    } else {
        format!(
            "Free rate reads exactly {hz_text} Hz across the canonical 0.01 to 40 Hz range; sub-hertz precision is never displayed as zero."
        )
    };
    Ok(LfoFrequencyView {
        key,
        hz,
        hz_text,
        sync_inactive,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral LFO step editing visibility: active step count versus the
/// canonical 32 slots, step values exact in their -1..1 range, inactive
/// slots disclosed rather than hidden.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoStepEditView {
    pub lfo: u8,
    /// Active step count 1..=32.
    pub active_count: u64,
    /// Canonical maximum slots.
    pub total_slots: u64,
    /// Active step values exact in canonical order.
    pub values: Vec<f64>,
    /// True when shape is not steps/pattern-driven: steps are inactive.
    pub steps_inactive: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only LFO step editing visibility exact per canonical state.
pub fn lfo_step_edit_view(
    draft: &Draft,
    lfo: u8,
    bounds: super::control::LogicalRect,
) -> Result<LfoStepEditView, String> {
    if !(1..=4).contains(&lfo) {
        return Err(format!("unknown LFO {lfo}"));
    }
    let active_count = super::control::ScalarControl::bind(draft, &format!("lfo{lfo}.count"))
        .and_then(|control| control.value().as_u64())
        .unwrap_or(8)
        .clamp(1, 32);
    let shape = super::control::ScalarControl::bind(draft, &format!("lfo{lfo}.shape"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "sine".to_owned());
    let steps_inactive = shape != "steps";
    let mut values = Vec::new();
    for step in 1..=active_count {
        let key = format!("lfo{lfo}.step.{step}.value");
        let value = super::control::ScalarControl::bind(draft, &key)
            .and_then(|control| control.plain())
            .unwrap_or(0.);
        values.push(value);
    }
    let text = format!("steps · {active_count} of 32 active");
    let accessibility_text = if steps_inactive {
        format!(
            "LFO {lfo} has {active_count} active steps of 32 slots, but shape is {shape}, so step values have no audible effect until the steps shape is chosen."
        )
    } else {
        format!(
            "LFO {lfo} plays {active_count} of 32 step slots in order, each exact in the -1 to 1 range; slots beyond {active_count} are inactive."
        )
    };
    Ok(LfoStepEditView {
        lfo,
        active_count,
        total_slots: 32,
        values,
        steps_inactive,
        text,
        accessibility_text,
        bounds,
    })
}
