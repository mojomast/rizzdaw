//! Host-neutral measured output peak indicator contract.
//!
//! Levels are host-supplied linear peak magnitudes measured from the actual
//! instrument output. Sample peaks are presented in dBFS. Optional true
//! (intersample) peaks are separately host-measured and presented in dBTP;
//! missing true-peak measurements remain explicitly unavailable and are never
//! replaced with zero, sample peaks, or patch inference. This module never
//! calculates audio, infers risk from resonance or other patch parameters,
//! runs on an audio thread, or changes gain. It owns only deterministic
//! presentation state, text, accessibility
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

fn validate_peak_value(kind: &str, value: f32) -> Result<(), String> {
    if !value.is_finite() {
        return Err(format!("Forge output {kind} peaks must be finite"));
    }
    if value < 0. {
        return Err(format!(
            "Forge output {kind} peaks must be nonnegative magnitudes"
        ));
    }
    Ok(())
}

/// Optional host-supplied stereo true-peak measurement. Values are linear
/// intersample peak magnitudes measured by the host, where `1.0` is full
/// scale. They are never synthesized from sample peaks or patch state.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OutputTruePeakMeasurement {
    pub left_peak: f32,
    pub right_peak: f32,
}

impl OutputTruePeakMeasurement {
    pub fn new(left_peak: f32, right_peak: f32) -> Result<Self, String> {
        validate_peak_value("true", left_peak)?;
        validate_peak_value("true", right_peak)?;
        Ok(Self {
            left_peak,
            right_peak,
        })
    }

    fn validate(self) -> Result<(), String> {
        Self::new(self.left_peak, self.right_peak).map(|_| ())
    }

    pub fn maximum(self) -> f32 {
        self.left_peak.max(self.right_peak)
    }
}

/// One host-supplied stereo output measurement. Sample values are linear
/// peak magnitudes, where `1.0` is full scale. They are not patch parameters
/// and must come from measured output, not from resonance, gain or cascade
/// state. `true_peak` is optional because some hosts cannot measure
/// intersample peaks; missing true-peak evidence remains explicitly
/// unavailable rather than being replaced by zero or the sample peak.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct OutputLevelMeasurement {
    pub left_peak: f32,
    pub right_peak: f32,
    pub true_peak: Option<OutputTruePeakMeasurement>,
}

impl OutputLevelMeasurement {
    pub fn new(left_peak: f32, right_peak: f32) -> Result<Self, String> {
        validate_peak_value("sample", left_peak)?;
        validate_peak_value("sample", right_peak)?;
        Ok(Self {
            left_peak,
            right_peak,
            true_peak: None,
        })
    }

    pub fn new_with_true_peak(
        left_peak: f32,
        right_peak: f32,
        left_true_peak: f32,
        right_true_peak: f32,
    ) -> Result<Self, String> {
        let mut measurement = Self::new(left_peak, right_peak)?;
        measurement.true_peak = Some(OutputTruePeakMeasurement::new(
            left_true_peak,
            right_true_peak,
        )?);
        Ok(measurement)
    }

    fn validate(self) -> Result<(), String> {
        validate_peak_value("sample", self.left_peak)?;
        validate_peak_value("sample", self.right_peak)?;
        if let Some(true_peak) = self.true_peak {
            true_peak.validate()?;
        }
        Ok(())
    }

    /// Maximum sample peak across the stereo measurement. This deliberately
    /// excludes true peak so the existing sample-clipping latch cannot be
    /// conflated with intersample headroom.
    pub fn maximum(self) -> f32 {
        self.left_peak.max(self.right_peak)
    }

    pub fn maximum_true_peak(self) -> Option<f32> {
        self.true_peak.map(OutputTruePeakMeasurement::maximum)
    }
}

fn merge_held_measurement(
    held: OutputLevelMeasurement,
    measurement: OutputLevelMeasurement,
) -> OutputLevelMeasurement {
    let true_peak = match (held.true_peak, measurement.true_peak) {
        (Some(held_true), Some(new_true)) => Some(OutputTruePeakMeasurement {
            left_peak: held_true.left_peak.max(new_true.left_peak),
            right_peak: held_true.right_peak.max(new_true.right_peak),
        }),
        (Some(held_true), None) => Some(held_true),
        (None, new_true) => new_true,
    };
    OutputLevelMeasurement {
        left_peak: held.left_peak.max(measurement.left_peak),
        right_peak: held.right_peak.max(measurement.right_peak),
        true_peak,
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
fn format_signed_db(level: f32) -> String {
    if level <= 0. {
        "-∞".into()
    } else {
        format!("{:+.1}", dbfs(level))
    }
}

pub fn format_dbfs(level: f32) -> String {
    format!("{} dBFS", format_signed_db(level))
}

/// Canonical compact true-peak text. dBTP is intentionally distinct from
/// sample-peak dBFS so hosts do not present intersample headroom as sample
/// clipping or vice versa.
pub fn format_dbtp(level: f32) -> String {
    format!("{} dBTP", format_signed_db(level))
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

/// Canonical sample-clipping-hold state derived only from host-measured
/// sample peaks. `Idle` means measurement is available and no measured sample
/// peak has exceeded full scale since reset; it does not mean silence.
/// `Clipping` is a sticky presentation latch until explicit reset, except
/// that reset during an ongoing over-range measurement truthfully remains
/// clipping. True-peak headroom is exposed separately and never changes this
/// sample-clip latch.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ClippingHoldState {
    Unavailable,
    Idle,
    Clipping,
}

impl ClippingHoldState {
    pub fn visual_caption(self) -> &'static str {
        match self {
            Self::Unavailable => "sample clip unavailable",
            Self::Idle => "sample clip idle",
            Self::Clipping => "sample clip held",
        }
    }

    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::Unavailable => "sample clipping measurement unavailable",
            Self::Idle => "sample clipping idle since reset",
            Self::Clipping => "sample clipping held since reset",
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
    over_true_since_reset: bool,
}

impl OutputPeakMeter {
    /// Observe measured output. Invalid input is rejected without changing
    /// the previous indicator state; hosts must not pass patch parameters as
    /// a substitute for measurement.
    pub fn observe(&mut self, measurement: OutputLevelMeasurement) -> Result<(), String> {
        measurement.validate()?;
        self.current = Some(measurement);
        self.held = Some(match self.held {
            Some(held) => merge_held_measurement(held, measurement),
            None => measurement,
        });
        self.over_since_reset |= measurement.maximum() > 1.;
        self.over_true_since_reset |= measurement
            .maximum_true_peak()
            .is_some_and(|peak| peak > 1.);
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
        self.over_true_since_reset = false;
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

    pub fn true_peak_over_range(&self) -> bool {
        self.over_true_since_reset
            || self
                .current
                .and_then(OutputLevelMeasurement::maximum_true_peak)
                .is_some_and(|peak| peak > 1.)
            || self
                .held
                .and_then(OutputLevelMeasurement::maximum_true_peak)
                .is_some_and(|peak| peak > 1.)
    }

    /// True-peak headroom state over the same display thresholds. This is
    /// deliberately separate from `status` and `clipping_hold_state`, which
    /// describe sample peaks and sample clipping.
    pub fn true_peak_status(&self) -> PeakIndicatorStatus {
        if self.current.is_none() {
            return PeakIndicatorStatus::Unavailable;
        }
        let Some(held_true) = self.held.and_then(|measurement| measurement.true_peak) else {
            return PeakIndicatorStatus::Unavailable;
        };
        if self.true_peak_over_range() {
            PeakIndicatorStatus::OverFullScale
        } else if held_true.maximum() == 1. {
            PeakIndicatorStatus::AtFullScale
        } else {
            PeakIndicatorStatus::WithinFullScale
        }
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
        + PEAK_INDICATOR_VALUE_HEIGHT
        + PEAK_INDICATOR_SPACING
        + PEAK_INDICATOR_VALUE_HEIGHT
        + PEAK_INDICATOR_SPACING
        + PEAK_INDICATOR_RESET_HEIGHT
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
    pub true_value_bounds: LogicalRect,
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
    let value_bounds = LogicalRect::new(0., row_y, width, PEAK_INDICATOR_VALUE_HEIGHT);
    let true_value_bounds = LogicalRect::new(
        0.,
        value_bounds.bottom() + spacing,
        width,
        PEAK_INDICATOR_VALUE_HEIGHT,
    );
    let reset_bounds = LogicalRect::new(
        width - PEAK_INDICATOR_RESET_WIDTH,
        true_value_bounds.bottom() + spacing,
        PEAK_INDICATOR_RESET_WIDTH,
        PEAK_INDICATOR_RESET_HEIGHT,
    );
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
        true_value_bounds,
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
/// display scale, not linear sample amplitudes. Sample-peak positions use
/// dBFS evidence; true-peak positions use host-supplied dBTP evidence on the
/// same full-scale-referenced display scale without conflating the two units.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PeakIndicatorView {
    pub frame: PeakIndicatorFrame,
    pub status: PeakIndicatorStatus,
    pub true_peak_status: PeakIndicatorStatus,
    pub true_peak_over_range: bool,
    pub clipping: ClippingHoldState,
    pub clipping_text: &'static str,
    pub current_left_position: f32,
    pub current_right_position: f32,
    pub held_left_position: f32,
    pub held_right_position: f32,
    pub held_position: f32,
    pub current_true_peak_available: bool,
    pub held_true_peak_available: bool,
    pub current_left_true_position: f32,
    pub current_right_true_position: f32,
    pub held_left_true_position: f32,
    pub held_right_true_position: f32,
    pub held_true_position: f32,
    pub full_scale_position: f32,
    pub status_text: String,
    pub value_text: String,
    pub true_peak_status_text: String,
    pub true_value_text: String,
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
    let true_peak_status = meter.true_peak_status();
    let clipping = meter.clipping_hold_state();
    let current = meter.current();
    let held = meter.held();
    let current_true = current.and_then(|measurement| measurement.true_peak);
    let held_true = held.and_then(|measurement| measurement.true_peak);
    let held_maximum = held.map(OutputLevelMeasurement::maximum).unwrap_or(0.);
    let held_true_maximum = held_true
        .map(OutputTruePeakMeasurement::maximum)
        .unwrap_or(0.);
    let held_text = format_dbfs(held_maximum);
    let status_text = match status {
        PeakIndicatorStatus::Unavailable => "measurement unavailable".into(),
        PeakIndicatorStatus::WithinFullScale => {
            format!("sample held {held_text} · within full scale")
        }
        PeakIndicatorStatus::AtFullScale => format!("sample held {held_text} · at full scale"),
        PeakIndicatorStatus::OverFullScale => {
            format!("sample held {held_text} · over full scale")
        }
    };
    let value_text = match (current, held) {
        (Some(current), Some(held)) => format!(
            "sample L {} · R {} · held {} dBFS",
            format_signed_db(current.left_peak),
            format_signed_db(current.right_peak),
            format_signed_db(held.maximum())
        ),
        _ => "no host output levels supplied".into(),
    };
    let true_peak_status_text = format!("true peak {}", true_peak_status.accessibility_caption());
    let true_value_text = match (current_true, held_true) {
        (Some(current_true), Some(held_true)) => format!(
            "true L {} · R {} · held {} dBTP · {}",
            format_signed_db(current_true.left_peak),
            format_signed_db(current_true.right_peak),
            format_signed_db(held_true.maximum()),
            true_peak_status.accessibility_caption()
        ),
        (None, Some(held_true)) => format!(
            "true current unavailable · held {} dBTP · {}",
            format_signed_db(held_true.maximum()),
            true_peak_status.accessibility_caption()
        ),
        (Some(current_true), None) => format!(
            "true L {} · R {} · no held dBTP evidence · {}",
            format_signed_db(current_true.left_peak),
            format_signed_db(current_true.right_peak),
            true_peak_status.accessibility_caption()
        ),
        (None, None) => "true peak measurement unavailable".into(),
    };
    let accessibility_label = if status == PeakIndicatorStatus::Unavailable {
        "Measured output peak indicator, measurement unavailable".into()
    } else {
        format!(
            "Measured output peak indicator, sample {}, true peak {}",
            status.accessibility_caption(),
            true_peak_status.accessibility_caption()
        )
    };
    let true_peak_help = match (current_true, held_true) {
        (Some(current_true), Some(held_true)) => format!(
            "True peak current left {}, right {}; held true peak {}. True peak status {}.",
            format_dbtp(current_true.left_peak),
            format_dbtp(current_true.right_peak),
            format_dbtp(held_true.maximum()),
            true_peak_status.accessibility_caption()
        ),
        (None, Some(held_true)) => format!(
            "True peak current measurement is unavailable; held true peak {}. True peak status {}.",
            format_dbtp(held_true.maximum()),
            true_peak_status.accessibility_caption()
        ),
        (Some(current_true), None) => format!(
            "True peak current left {}, right {}; no held true-peak evidence is available. True peak status {}.",
            format_dbtp(current_true.left_peak),
            format_dbtp(current_true.right_peak),
            true_peak_status.accessibility_caption()
        ),
        (None, None) => "True peak measurement is unavailable; no intersample overload inference is substituted.".into(),
    };
    let accessibility_help = match (current, held) {
        (Some(current), Some(held)) => format!(
            "Read-only measured output feedback. Sample peak current left {}, right {}; held sample peak {}. Sample peak status {}. {}. {} Measurement is supplied by the host and does not alter audio, gain, resonance, or the patch.",
            format_dbfs(current.left_peak),
            format_dbfs(current.right_peak),
            format_dbfs(held.maximum()),
            status.accessibility_caption(),
            clipping.accessibility_caption(),
            true_peak_help
        ),
        _ => format!(
            "Read-only measured output feedback is unavailable because the host is not supplying output levels. {}. True peak measurement is also unavailable. No patch inference is substituted, and no sample or intersample estimate is invented.",
            clipping.accessibility_caption()
        ),
    };
    Ok(PeakIndicatorView {
        frame: frame.clone(),
        status,
        true_peak_status,
        true_peak_over_range: meter.true_peak_over_range(),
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
        current_true_peak_available: current_true.is_some(),
        held_true_peak_available: held_true.is_some(),
        current_left_true_position: current_true
            .map(|measurement| peak_meter_position(measurement.left_peak))
            .unwrap_or(0.),
        current_right_true_position: current_true
            .map(|measurement| peak_meter_position(measurement.right_peak))
            .unwrap_or(0.),
        held_left_true_position: held_true
            .map(|measurement| peak_meter_position(measurement.left_peak))
            .unwrap_or(0.),
        held_right_true_position: held_true
            .map(|measurement| peak_meter_position(measurement.right_peak))
            .unwrap_or(0.),
        held_true_position: peak_meter_position(held_true_maximum),
        full_scale_position: full_scale_meter_position(),
        status_text,
        value_text,
        true_peak_status_text,
        true_value_text,
        accessibility_label,
        accessibility_help,
        reset: PeakResetView {
            bounds: frame.reset_bounds,
            focus_order: 1,
            enabled: meter.available(),
            label: "Reset held peak",
            accessibility_label: "Reset held measured output peak",
            accessibility_help: "Clear held sample and true-peak history plus the over-range latches. This does not change audio, gain, resonance, or the patch.",
        },
    })
}
