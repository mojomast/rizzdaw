//! Host-neutral measured output peak indicator contract.
//!
//! Levels are host-supplied linear peak magnitudes measured from the actual
//! instrument output. This module never calculates audio, infers risk from
//! resonance or other patch parameters, runs on an audio thread, or changes
//! gain. It owns only deterministic presentation state, text, accessibility
//! metadata and logical hit geometry. Layout values are y-down logical points
//! before host scale; hosts own measurement, pixels, rasterization, input
//! routing, focus chrome and when measurement is unavailable.

use super::control::LogicalRect;
use serde::Serialize;

pub const PEAK_INDICATOR_MINIMUM_WIDTH: f32 = 280.;
pub const PEAK_INDICATOR_COMPACT_WIDTH: f32 = 520.;
pub const PEAK_INDICATOR_TITLE_HEIGHT: f32 = 18.;
pub const PEAK_INDICATOR_STATUS_HEIGHT: f32 = 18.;
pub const PEAK_INDICATOR_VALUE_HEIGHT: f32 = 18.;
pub const PEAK_INDICATOR_COMPACT_METER_HEIGHT: f32 = 48.;
pub const PEAK_INDICATOR_EXPANDED_METER_HEIGHT: f32 = 32.;
pub const PEAK_INDICATOR_RESET_HEIGHT: f32 = 28.;
pub const PEAK_INDICATOR_RESET_WIDTH: f32 = 132.;
pub const PEAK_INDICATOR_SPACING: f32 = 6.;
pub const PEAK_DISPLAY_MIN_DB: f64 = -60.;
pub const PEAK_DISPLAY_MAX_DB: f64 = 18.;
pub const PEAK_INDICATOR_CLIP_WIDTH: f32 = 116.;

/// One host-supplied stereo output measurement. Values are linear peak
/// magnitudes, where `1.0` is full scale. They are not patch parameters and
/// must come from measured output, not from resonance, gain or cascade state.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OutputLevelMeasurement {
    pub left_peak: f32,
    pub right_peak: f32,
}

impl OutputLevelMeasurement {
    pub fn new(left_peak: f32, right_peak: f32) -> Result<Self, String> {
        if !left_peak.is_finite() || !right_peak.is_finite() {
            return Err("Forge output peaks must be finite".into());
        }
        if left_peak < 0. || right_peak < 0. {
            return Err("Forge output peaks must be nonnegative magnitudes".into());
        }
        Ok(Self {
            left_peak,
            right_peak,
        })
    }

    pub fn maximum(self) -> f32 {
        self.left_peak.max(self.right_peak)
    }
}

/// Decibels relative to full scale for a linear peak magnitude. Zero is
/// negative infinity; presentation code should use [`format_dbfs`].
pub fn dbfs(level: f32) -> f64 {
    if level <= 0. {
        f64::NEG_INFINITY
    } else {
        20. * f64::from(level).log10()
    }
}

/// Canonical compact peak text. The explicit sign distinguishes positive
/// over-range measurements from negative headroom at a glance.
pub fn format_dbfs(level: f32) -> String {
    if level <= 0. {
        "-∞ dBFS".into()
    } else {
        format!("{:+.1} dBFS", dbfs(level))
    }
}

/// Canonical meter x position on a -60..+18 dB display scale. Text remains
/// exact even when the bar clamps at the display edge.
pub fn peak_meter_position(level: f32) -> f32 {
    if level <= 0. {
        return 0.;
    }
    ((dbfs(level) - PEAK_DISPLAY_MIN_DB) / (PEAK_DISPLAY_MAX_DB - PEAK_DISPLAY_MIN_DB))
        .clamp(0., 1.) as f32
}

pub fn full_scale_meter_position() -> f32 {
    peak_meter_position(1.)
}

/// Canonical clipping-hold state derived only from host-measured output
/// peaks. `Idle` means measurement is available and no measured peak has
/// exceeded full scale since reset; it does not mean silence. `Clipping` is a
/// sticky presentation latch until explicit reset, except that reset during
/// an ongoing over-range measurement truthfully remains clipping.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ClippingHoldState {
    Unavailable,
    Idle,
    Clipping,
}

impl ClippingHoldState {
    pub fn visual_caption(self) -> &'static str {
        match self {
            Self::Unavailable => "clip unavailable",
            Self::Idle => "clip idle",
            Self::Clipping => "clip held",
        }
    }

    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::Unavailable => "clipping measurement unavailable",
            Self::Idle => "clipping idle since reset",
            Self::Clipping => "clipping held since reset",
        }
    }
}

/// Per-instance held-peak state. Hosts feed one measurement per UI/meter
/// update. There is no time-dependent release or hidden decay in this first
/// contract: held means held until an explicit indicator reset.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct OutputPeakMeter {
    current: Option<OutputLevelMeasurement>,
    held: Option<OutputLevelMeasurement>,
    over_since_reset: bool,
}

impl OutputPeakMeter {
    /// Observe measured output. Invalid input is rejected without changing
    /// the previous indicator state; hosts must not pass patch parameters as
    /// a substitute for measurement.
    pub fn observe(&mut self, measurement: OutputLevelMeasurement) -> Result<(), String> {
        OutputLevelMeasurement::new(measurement.left_peak, measurement.right_peak)?;
        self.current = Some(measurement);
        self.held = Some(match self.held {
            Some(held) => OutputLevelMeasurement {
                left_peak: held.left_peak.max(measurement.left_peak),
                right_peak: held.right_peak.max(measurement.right_peak),
            },
            None => measurement,
        });
        self.over_since_reset |= measurement.maximum() > 1.;
        Ok(())
    }

    /// Mark measurement unavailable. The prototype intentionally does not
    /// display stale measurements as if they were current host evidence.
    pub fn mark_unavailable(&mut self) {
        *self = Self::default();
    }

    /// Clear held peaks and the over-range latch. The current measurement
    /// becomes the new held baseline; the next observation can latch again.
    /// If that measured baseline is itself over full scale, it remains
    /// truthful post-reset held evidence rather than being hidden. This
    /// affects only indicator history and never audio or patch state.
    pub fn reset_held(&mut self) {
        self.held = self.current;
        self.over_since_reset = false;
    }

    pub fn current(&self) -> Option<OutputLevelMeasurement> {
        self.current
    }

    pub fn held(&self) -> Option<OutputLevelMeasurement> {
        self.held
    }

    pub fn available(&self) -> bool {
        self.current.is_some()
    }

    pub fn over_range(&self) -> bool {
        self.over_since_reset
            || self
                .current
                .is_some_and(|measurement| measurement.maximum() > 1.)
            || self.held.is_some_and(|held| held.maximum() > 1.)
    }

    pub fn clipping_hold_state(&self) -> ClippingHoldState {
        if !self.available() {
            ClippingHoldState::Unavailable
        } else if self.over_range() {
            ClippingHoldState::Clipping
        } else {
            ClippingHoldState::Idle
        }
    }

    pub fn status(&self) -> PeakIndicatorStatus {
        let Some(held) = self.held else {
            return PeakIndicatorStatus::Unavailable;
        };
        if self.current.is_none() {
            return PeakIndicatorStatus::Unavailable;
        }
        if self.over_range() {
            PeakIndicatorStatus::OverFullScale
        } else if held.maximum() == 1. {
            PeakIndicatorStatus::AtFullScale
        } else {
            PeakIndicatorStatus::WithinFullScale
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum PeakIndicatorStatus {
    Unavailable,
    WithinFullScale,
    AtFullScale,
    OverFullScale,
}

impl PeakIndicatorStatus {
    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::Unavailable => "measurement unavailable",
            Self::WithinFullScale => "within full scale",
            Self::AtFullScale => "at full scale",
            Self::OverFullScale => "over full scale",
        }
    }
}

fn meter_height(compact: bool) -> f32 {
    if compact {
        PEAK_INDICATOR_COMPACT_METER_HEIGHT
    } else {
        PEAK_INDICATOR_EXPANDED_METER_HEIGHT
    }
}

pub fn peak_indicator_required_height(compact: bool) -> f32 {
    PEAK_INDICATOR_TITLE_HEIGHT
        + PEAK_INDICATOR_SPACING
        + PEAK_INDICATOR_STATUS_HEIGHT
        + PEAK_INDICATOR_SPACING
        + meter_height(compact)
        + PEAK_INDICATOR_SPACING
        + if compact {
            PEAK_INDICATOR_VALUE_HEIGHT + PEAK_INDICATOR_SPACING + PEAK_INDICATOR_RESET_HEIGHT
        } else {
            PEAK_INDICATOR_RESET_HEIGHT
        }
}

/// Logical-section geometry in y-down points before host scale. Only the
/// reset lane is interactive; the meter itself is read-only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeakIndicatorFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub clip_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub meter_bounds: LogicalRect,
    pub value_bounds: LogicalRect,
    pub reset_bounds: LogicalRect,
}

pub fn peak_indicator_frame(width: f32, height: f32) -> Result<PeakIndicatorFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge peak indicator geometry must be finite".into());
    }
    if width < PEAK_INDICATOR_MINIMUM_WIDTH {
        return Err(format!(
            "Forge peak indicator width must be at least {PEAK_INDICATOR_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < PEAK_INDICATOR_COMPACT_WIDTH;
    let required_height = peak_indicator_required_height(compact);
    if height < required_height {
        return Err(format!(
            "Forge peak indicator height must be at least {required_height} logical points"
        ));
    }
    let spacing = PEAK_INDICATOR_SPACING;
    let title_width = (width - PEAK_INDICATOR_CLIP_WIDTH - spacing).max(0.);
    let title_bounds = LogicalRect::new(0., 0., title_width, PEAK_INDICATOR_TITLE_HEIGHT);
    let clip_bounds = LogicalRect::new(
        title_bounds.right() + spacing,
        0.,
        PEAK_INDICATOR_CLIP_WIDTH,
        PEAK_INDICATOR_TITLE_HEIGHT,
    );
    let status_y = title_bounds.bottom() + spacing;
    let status_bounds = LogicalRect::new(0., status_y, width, PEAK_INDICATOR_STATUS_HEIGHT);
    let meter_y = status_bounds.bottom() + spacing;
    let meter_bounds = LogicalRect::new(0., meter_y, width, meter_height(compact));
    let row_y = meter_bounds.bottom() + spacing;
    let (value_bounds, reset_bounds) = if compact {
        (
            LogicalRect::new(0., row_y, width, PEAK_INDICATOR_VALUE_HEIGHT),
            LogicalRect::new(
                width - PEAK_INDICATOR_RESET_WIDTH,
                row_y + PEAK_INDICATOR_VALUE_HEIGHT + spacing,
                PEAK_INDICATOR_RESET_WIDTH,
                PEAK_INDICATOR_RESET_HEIGHT,
            ),
        )
    } else {
        (
            LogicalRect::new(
                0.,
                row_y + 5.,
                width - PEAK_INDICATOR_RESET_WIDTH - spacing,
                PEAK_INDICATOR_VALUE_HEIGHT,
            ),
            LogicalRect::new(
                width - PEAK_INDICATOR_RESET_WIDTH,
                row_y,
                PEAK_INDICATOR_RESET_WIDTH,
                PEAK_INDICATOR_RESET_HEIGHT,
            ),
        )
    };
    Ok(PeakIndicatorFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        clip_bounds,
        status_bounds,
        meter_bounds,
        value_bounds,
        reset_bounds,
    })
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeakResetView {
    pub bounds: LogicalRect,
    pub focus_order: u8,
    pub enabled: bool,
    pub label: &'static str,
    pub accessibility_label: &'static str,
    pub accessibility_help: &'static str,
}

/// Complete read-only measured-output presentation. Current and held
/// channel positions are canonical x positions on the shared -60..+18 dB
/// display scale, not linear sample amplitudes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeakIndicatorView {
    pub frame: PeakIndicatorFrame,
    pub status: PeakIndicatorStatus,
    pub clipping: ClippingHoldState,
    pub clipping_text: &'static str,
    pub current_left_position: f32,
    pub current_right_position: f32,
    pub held_left_position: f32,
    pub held_right_position: f32,
    pub held_position: f32,
    pub full_scale_position: f32,
    pub status_text: String,
    pub value_text: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub reset: PeakResetView,
}

pub fn peak_indicator_view(
    meter: &OutputPeakMeter,
    width: f32,
    height: f32,
) -> Result<PeakIndicatorView, String> {
    let frame = peak_indicator_frame(width, height)?;
    let status = meter.status();
    let clipping = meter.clipping_hold_state();
    let current = meter.current();
    let held = meter.held();
    let held_maximum = held.map(OutputLevelMeasurement::maximum).unwrap_or(0.);
    let held_text = format_dbfs(held_maximum);
    let status_text = match status {
        PeakIndicatorStatus::Unavailable => "measurement unavailable".into(),
        PeakIndicatorStatus::WithinFullScale => format!("held {held_text} · within full scale"),
        PeakIndicatorStatus::AtFullScale => format!("held {held_text} · at full scale"),
        PeakIndicatorStatus::OverFullScale => format!("held {held_text} · over full scale"),
    };
    let value_text = match (current, held) {
        (Some(current), Some(held)) => format!(
            "now L {} · R {} · held {}",
            format_dbfs(current.left_peak),
            format_dbfs(current.right_peak),
            format_dbfs(held.maximum())
        ),
        _ => "no host output levels supplied".into(),
    };
    let accessibility_label = format!(
        "Measured output peak indicator, {}",
        status.accessibility_caption()
    );
    let accessibility_help = match (current, held) {
        (Some(current), Some(held)) => format!(
            "Read-only measured output feedback. Current left {}, right {}; held peak {}. {}. Measurement is supplied by the host and does not alter audio, gain, resonance, or the patch.",
            format_dbfs(current.left_peak),
            format_dbfs(current.right_peak),
            format_dbfs(held.maximum()),
            clipping.accessibility_caption()
        ),
        _ => format!(
            "Read-only measured output feedback is unavailable because the host is not supplying output levels. {}. No patch inference is substituted.",
            clipping.accessibility_caption()
        ),
    };
    Ok(PeakIndicatorView {
        frame: frame.clone(),
        status,
        clipping,
        clipping_text: clipping.visual_caption(),
        current_left_position: current
            .map(|measurement| peak_meter_position(measurement.left_peak))
            .unwrap_or(0.),
        current_right_position: current
            .map(|measurement| peak_meter_position(measurement.right_peak))
            .unwrap_or(0.),
        held_left_position: held
            .map(|measurement| peak_meter_position(measurement.left_peak))
            .unwrap_or(0.),
        held_right_position: held
            .map(|measurement| peak_meter_position(measurement.right_peak))
            .unwrap_or(0.),
        held_position: peak_meter_position(held_maximum),
        full_scale_position: full_scale_meter_position(),
        status_text,
        value_text,
        accessibility_label,
        accessibility_help,
        reset: PeakResetView {
            bounds: frame.reset_bounds,
            focus_order: 1,
            enabled: meter.available(),
            label: "Reset held peak",
            accessibility_label: "Reset held measured output peak",
            accessibility_help: "Clear held peak history and the over-range latch. This does not change audio, gain, resonance, or the patch.",
        },
    })
}
