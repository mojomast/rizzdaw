//! Host-neutral filter-response direct-manipulation contract.
//!
//! The canonical response uses a logarithmic frequency axis that exactly
//! matches the cutoff descriptor's normalized wire taper. Drag transactions
//! therefore receive normalized horizontal travel rather than physical Hz
//! travel. Vertical input is normalized resonance amount. Hosts own pixels,
//! input routing and drawing; this contract owns canonical keys, conversion,
//! atomic two-scalar mutation and exact cancellation.

use super::analysis::Response;
use super::control::{ControlSection, LogicalRect, Role, ScalarControl, ScalarGestureEnd};
use super::direct::{
    DirectScalar, restore_representation as restore_scalar_representation, write_wires,
};
use super::{Draft, Target};
use rizz_dsp::forge::params::Taper;
use serde::Serialize;

/// Canonical scalar keys controlled by one filter-response handle.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterKeys {
    pub cutoff: &'static str,
    pub resonance: &'static str,
}

/// Normalized handle state for the canonical response preview.
///
/// `x` is horizontal position on the log-frequency axis. `resonance` is the
/// normalized resonance amount; it is intentionally not a decibel y position
/// because response gain depends on mode, cascade, drive and frequency. Hosts
/// choose the visual y mapping while sharing the same canonical handle state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FilterHandleLayout {
    pub x: f32,
    pub resonance: f32,
}

pub fn handle_layout(response: &Response) -> FilterHandleLayout {
    FilterHandleLayout {
        x: response.cutoff_x(),
        resonance: response.resonance().clamp(0., 1.),
    }
}

pub const FILTER_RESPONSE_MINIMUM_WIDTH: f32 = 280.;
pub const FILTER_RESPONSE_COMPACT_WIDTH: f32 = 520.;
pub const FILTER_RESPONSE_TITLE_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_STATUS_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_AXIS_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_FEEDBACK_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_COMPACT_PREVIEW_HEIGHT: f32 = 144.;
pub const FILTER_RESPONSE_EXPANDED_PREVIEW_HEIGHT: f32 = 176.;
pub const FILTER_RESPONSE_CHOICE_HEIGHT: f32 = 28.;
pub const FILTER_RESPONSE_SPACING: f32 = 6.;
pub const FILTER_RESPONSE_CHOICE_SPACING: f32 = 8.;
pub const FILTER_RESPONSE_CONTROL_PAIR_SPACING: f32 = 16.;

fn control_size(compact: bool) -> super::embedding::LogicalSize {
    if compact {
        super::control::ROTARY_CONTROL_COMPACT_SIZE
    } else {
        super::control::ROTARY_CONTROL_EXPANDED_SIZE
    }
}

fn preview_height(compact: bool) -> f32 {
    if compact {
        FILTER_RESPONSE_COMPACT_PREVIEW_HEIGHT
    } else {
        FILTER_RESPONSE_EXPANDED_PREVIEW_HEIGHT
    }
}

/// Required logical height for the cohesive filter-response section.
pub fn filter_response_required_height(compact: bool) -> f32 {
    let choice_rows = if compact {
        FILTER_RESPONSE_CHOICE_HEIGHT * 2. + FILTER_RESPONSE_SPACING
    } else {
        FILTER_RESPONSE_CHOICE_HEIGHT
    };
    let size = control_size(compact);
    FILTER_RESPONSE_TITLE_HEIGHT
        + FILTER_RESPONSE_SPACING
        + FILTER_RESPONSE_STATUS_HEIGHT
        + FILTER_RESPONSE_SPACING
        + choice_rows
        + FILTER_RESPONSE_SPACING
        + preview_height(compact)
        + FILTER_RESPONSE_SPACING
        + FILTER_RESPONSE_AXIS_HEIGHT
        + FILTER_RESPONSE_SPACING
        + FILTER_RESPONSE_FEEDBACK_HEIGHT
        + FILTER_RESPONSE_SPACING
        + size.height
}

/// Logical-section geometry in y-down points before host scale. Choice lanes
/// are section lanes, not platform widgets; hosts decide their exact native
/// chrome inside these bounds.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseFrame {
    pub width: f32,
    pub height: f32,
    pub required_height: f32,
    pub compact: bool,
    pub title_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub mode_bounds: LogicalRect,
    pub cascade_bounds: LogicalRect,
    pub negative_bounds: LogicalRect,
    pub preview_bounds: LogicalRect,
    pub axis_bounds: LogicalRect,
    pub cutoff_control_bounds: LogicalRect,
    pub resonance_control_bounds: LogicalRect,
    pub feedback_bounds: LogicalRect,
}

/// Validate compact or expanded section geometry. Widths under 280 logical
/// points and heights under the mode-specific required height are rejected so
/// hosts preserve usable hit targets instead of shrinking them silently.
pub fn filter_response_frame(width: f32, height: f32) -> Result<FilterResponseFrame, String> {
    if !width.is_finite() || !height.is_finite() {
        return Err("Forge filter response geometry must be finite".into());
    }
    if width < FILTER_RESPONSE_MINIMUM_WIDTH {
        return Err(format!(
            "Forge filter response width must be at least {FILTER_RESPONSE_MINIMUM_WIDTH} logical points"
        ));
    }
    let compact = width < FILTER_RESPONSE_COMPACT_WIDTH;
    let required_height = filter_response_required_height(compact);
    if height < required_height {
        return Err(format!(
            "Forge filter response height must be at least {required_height} logical points"
        ));
    }
    let spacing = FILTER_RESPONSE_SPACING;
    let title_bounds = LogicalRect::new(0., 0., width, FILTER_RESPONSE_TITLE_HEIGHT);
    let status_y = title_bounds.bottom() + spacing;
    let status_bounds = LogicalRect::new(0., status_y, width, FILTER_RESPONSE_STATUS_HEIGHT);
    let choice_y = status_bounds.bottom() + spacing;
    let (mode_bounds, cascade_bounds, negative_bounds, choice_rows_height) = if compact {
        let half = ((width - FILTER_RESPONSE_CHOICE_SPACING) * 0.5).max(1.);
        (
            LogicalRect::new(0., choice_y, width.min(180.), FILTER_RESPONSE_CHOICE_HEIGHT),
            LogicalRect::new(
                0.,
                choice_y + FILTER_RESPONSE_CHOICE_HEIGHT + spacing,
                half,
                FILTER_RESPONSE_CHOICE_HEIGHT,
            ),
            LogicalRect::new(
                half + FILTER_RESPONSE_CHOICE_SPACING,
                choice_y + FILTER_RESPONSE_CHOICE_HEIGHT + spacing,
                half,
                FILTER_RESPONSE_CHOICE_HEIGHT,
            ),
            FILTER_RESPONSE_CHOICE_HEIGHT * 2. + spacing,
        )
    } else {
        (
            LogicalRect::new(0., choice_y, 160., FILTER_RESPONSE_CHOICE_HEIGHT),
            LogicalRect::new(168., choice_y, 110., FILTER_RESPONSE_CHOICE_HEIGHT),
            LogicalRect::new(286., choice_y, 150., FILTER_RESPONSE_CHOICE_HEIGHT),
            FILTER_RESPONSE_CHOICE_HEIGHT,
        )
    };
    let preview_y = choice_y + choice_rows_height + spacing;
    let preview_bounds = LogicalRect::new(0., preview_y, width, preview_height(compact));
    let axis_y = preview_bounds.bottom() + spacing;
    let axis_bounds = LogicalRect::new(0., axis_y, width, FILTER_RESPONSE_AXIS_HEIGHT);
    let feedback_y = axis_bounds.bottom() + spacing;
    let feedback_bounds = LogicalRect::new(0., feedback_y, width, FILTER_RESPONSE_FEEDBACK_HEIGHT);
    let control_y = feedback_bounds.bottom() + spacing;
    let size = control_size(compact);
    let pair_width = size.width * 2. + FILTER_RESPONSE_CONTROL_PAIR_SPACING;
    let pair_x = ((width - pair_width) * 0.5).max(0.);
    let cutoff_control_bounds = LogicalRect::new(pair_x, control_y, size.width, size.height);
    let resonance_control_bounds = LogicalRect::new(
        pair_x + size.width + FILTER_RESPONSE_CONTROL_PAIR_SPACING,
        control_y,
        size.width,
        size.height,
    );
    Ok(FilterResponseFrame {
        width,
        height,
        required_height,
        compact,
        title_bounds,
        status_bounds,
        mode_bounds,
        cascade_bounds,
        negative_bounds,
        preview_bounds,
        axis_bounds,
        cutoff_control_bounds,
        resonance_control_bounds,
        feedback_bounds,
    })
}

/// Continuous-taper identity exposed by the filter cutoff/resonance lanes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum FilterResponseTaper {
    Linear,
    Log,
}

/// Editable cutoff or resonance scalar in the cohesive filter section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseScalarView {
    pub key: String,
    pub caption: String,
    pub value_text: String,
    pub physical_value: f64,
    pub unit: String,
    pub normalized: f64,
    pub taper: FilterResponseTaper,
    pub keyboard_step: f64,
    pub keyboard_fine_step: f64,
    pub role: Role,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Editable filter-response mode choice.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseChoiceView {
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

/// Editable boolean response-shaping lane (cascade or negative feedback).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseToggleView {
    pub key: String,
    pub caption: String,
    pub value: bool,
    pub value_text: String,
    pub role: Role,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub bounds: LogicalRect,
    pub focus_order: usize,
}

/// Canonical mode-aware response preview. The frequency axis is logarithmic
/// from 20 Hz to 20 kHz and exactly shares cutoff's normalized wire taper.
/// Samples are normalized to the visible ±36 dB range; the unclamped peak
/// metadata distinguishes extreme cascade gain truthfully without changing
/// DSP or pretending the visual clamp is the processor limit.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponsePreviewView {
    pub bounds: LogicalRect,
    pub samples: Vec<f32>,
    pub min_hz: f64,
    pub max_hz: f64,
    pub range_db: f64,
    pub sample_rate: u32,
    pub mode: String,
    pub cascade: bool,
    pub negative_feedback: bool,
    pub cutoff_x: f32,
    pub resonance: f32,
    pub peak_db: Option<f32>,
    pub peak_x: Option<f32>,
    pub positive_peak_clamped: bool,
    pub direct_manipulation_enabled: bool,
    pub accessibility_label: String,
    pub accessibility_help: String,
}

/// Complete compact or expanded filter cutoff/resonance section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseSectionView {
    pub number: usize,
    pub title: String,
    pub status_text: String,
    pub gain_text: String,
    pub axis_text: String,
    pub accessibility_status: String,
    pub frame: FilterResponseFrame,
    pub preview: FilterResponsePreviewView,
    pub cutoff: FilterResponseScalarView,
    pub resonance: FilterResponseScalarView,
    pub mode: FilterResponseChoiceView,
    pub cascade: FilterResponseToggleView,
    pub negative: FilterResponseToggleView,
}

fn scalar_view(
    control: ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<FilterResponseScalarView, String> {
    let taper = match control.descriptor().taper {
        Taper::Linear => FilterResponseTaper::Linear,
        Taper::Log => FilterResponseTaper::Log,
        _ => {
            return Err(format!(
                "Forge filter control {} is not continuous",
                control.key()
            ));
        }
    };
    let keyboard_step = control.normalized_step();
    Ok(FilterResponseScalarView {
        key: control.key().to_owned(),
        caption: caption.into(),
        value_text: control.readout(),
        physical_value: control.plain().unwrap_or_default(),
        unit: control.descriptor().unit.to_owned(),
        normalized: control.normalized(),
        taper,
        keyboard_step,
        keyboard_fine_step: keyboard_step * super::control::FINE_STEP_RATIO,
        role: control.role(),
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.readout(),
        accessibility_help: control.accessibility_help().to_owned(),
        bounds,
        focus_order,
    })
}

fn choice_view(
    control: ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<FilterResponseChoiceView, String> {
    let choices = match control.descriptor().taper {
        Taper::Choice(items) if !control.descriptor().is_boolean() => {
            items.iter().map(|item| (*item).to_owned()).collect()
        }
        _ => {
            return Err(format!(
                "Forge filter control {} is not a choice",
                control.key()
            ));
        }
    };
    Ok(FilterResponseChoiceView {
        key: control.key().to_owned(),
        caption: caption.into(),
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

fn toggle_view(
    control: ScalarControl,
    caption: &str,
    section_title: &str,
    bounds: LogicalRect,
    focus_order: usize,
) -> Result<FilterResponseToggleView, String> {
    if !control.descriptor().is_boolean() {
        return Err(format!(
            "Forge filter control {} is not boolean",
            control.key()
        ));
    }
    let value = control.value().as_bool().unwrap_or_default();
    Ok(FilterResponseToggleView {
        key: control.key().to_owned(),
        caption: caption.into(),
        value,
        value_text: control.readout(),
        role: control.role(),
        accessibility_label: format!("{caption} {section_title}"),
        accessibility_value: control.readout(),
        accessibility_help: control.accessibility_help().to_owned(),
        bounds,
        focus_order,
    })
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn frequency_text(x: f32) -> String {
    let hz = Response::MIN_HZ * (Response::MAX_HZ / Response::MIN_HZ).powf(f64::from(x));
    if hz >= 1000. {
        format!("{:.2} kHz", hz / 1000.)
    } else {
        format!("{hz:.0} Hz")
    }
}

/// Build the canonical cohesive cutoff/resonance section for filter `n`.
/// All scalar conversion, exact-entry parsing, stepping and cancellation stay
/// in the existing `ScalarControl`/`ScalarTransaction` implementation; this
/// view only aligns lanes, labels, focus order, hit geometry and analysis.
pub fn filter_response_view(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
) -> Result<FilterResponseSectionView, String> {
    if !(1..=2).contains(&n) {
        return Err("Forge filter response section must be filter 1 or 2".into());
    }
    let frame = filter_response_frame(width, height)?;
    let section = match n {
        1 => ControlSection::Filter1,
        _ => ControlSection::Filter2,
    };
    let section_title = section.accessibility_caption();
    let keys = FilterKeys::for_filter(n).ok_or("Missing Forge filter keys")?;
    let cutoff_control = ScalarControl::bind(draft, keys.cutoff)
        .ok_or_else(|| format!("Missing Forge control {}", keys.cutoff))?;
    let resonance_control = ScalarControl::bind(draft, keys.resonance)
        .ok_or_else(|| format!("Missing Forge control {}", keys.resonance))?;
    let mode_key = format!("filter{n}.mode");
    let cascade_key = format!("filter{n}.cascade");
    let negative_key = format!("filter{n}.negative");
    let mode_control = ScalarControl::bind(draft, &mode_key)
        .ok_or_else(|| format!("Missing Forge control {mode_key}"))?;
    let cascade_control = ScalarControl::bind(draft, &cascade_key)
        .ok_or_else(|| format!("Missing Forge control {cascade_key}"))?;
    let negative_control = ScalarControl::bind(draft, &negative_key)
        .ok_or_else(|| format!("Missing Forge control {negative_key}"))?;

    let cutoff = scalar_view(
        cutoff_control,
        "Cutoff",
        section_title,
        frame.cutoff_control_bounds,
        1,
    )?;
    let resonance = scalar_view(
        resonance_control,
        "Resonance",
        section_title,
        frame.resonance_control_bounds,
        2,
    )?;
    let mode = choice_view(
        mode_control,
        "Response",
        section_title,
        frame.mode_bounds,
        3,
    )?;
    let cascade = toggle_view(
        cascade_control,
        "Cascade",
        section_title,
        frame.cascade_bounds,
        4,
    )?;
    let negative = toggle_view(
        negative_control,
        "Negative feedback",
        section_title,
        frame.negative_bounds,
        5,
    )?;

    let response = Response::read(draft, n);
    let curve = response.curve_analysis();
    let handle = handle_layout(&response);
    let direct_manipulation_enabled = response.mode() != "off";
    let status_text = format!(
        "{} · cutoff {} · resonance {} · cascade {}",
        response.mode(),
        cutoff.value_text,
        resonance.value_text,
        on_off(response.cascade()),
    );
    let gain_text = if let Some(peak_db) = curve.peak_db {
        let where_text = curve.peak_x.map(frequency_text).unwrap_or_default();
        if curve.positive_peak_clamped {
            format!(
                "Small-signal response peak {peak_db:+.1} dB at {where_text} · display clamps above +36 dB"
            )
        } else {
            format!(
                "Small-signal response peak {peak_db:+.1} dB at {where_text} · within ±36 dB preview"
            )
        }
    } else {
        "Filter off · flat bypass response preview".into()
    };
    let accessibility_status = format!(
        "Filter {n}: mode {}, cutoff {}, resonance {}, cascade {}, negative feedback {}. {}.",
        response.mode(),
        cutoff.accessibility_value,
        resonance.accessibility_value,
        on_off(response.cascade()),
        on_off(response.negative_feedback()),
        gain_text,
    );
    let preview = FilterResponsePreviewView {
        bounds: frame.preview_bounds,
        samples: curve.samples,
        min_hz: Response::MIN_HZ,
        max_hz: Response::MAX_HZ,
        range_db: Response::RANGE_DB,
        sample_rate: Response::RATE,
        mode: response.mode().to_owned(),
        cascade: response.cascade(),
        negative_feedback: response.negative_feedback(),
        cutoff_x: handle.x,
        resonance: handle.resonance,
        peak_db: curve.peak_db,
        peak_x: curve.peak_x,
        positive_peak_clamped: curve.positive_peak_clamped,
        direct_manipulation_enabled,
        accessibility_label: format!("Filter {n} frequency response"),
        accessibility_help: "Canonical small-signal frequency response at 48 kHz. Horizontal position is logarithmic frequency; positive vertical response is gain in decibels. Drag the response horizontally for cutoff and vertically for resonance while the filter is not off.".into(),
    };
    Ok(FilterResponseSectionView {
        number: n,
        title: format!("{} / RESPONSE", section.title().to_ascii_uppercase()),
        status_text,
        gain_text,
        axis_text: "20 Hz – 20 kHz · ±36 dB · canonical small-signal response at 48 kHz".into(),
        accessibility_status,
        frame,
        preview,
        cutoff,
        resonance,
        mode,
        cascade,
        negative,
    })
}

/// Stable Filter 1 entry point over the generic cohesive response contract.
pub fn filter1_response_view(
    draft: &Draft,
    width: f32,
    height: f32,
) -> Result<FilterResponseSectionView, String> {
    filter_response_view(draft, 1, width, height)
}

impl FilterKeys {
    /// Resolve the canonical keys for filter `n` (`1..=2`). Keeping this
    /// table shared prevents every host from duplicating fixed key strings.
    pub fn for_filter(n: usize) -> Option<Self> {
        match n {
            1 => Some(Self {
                cutoff: "filter1.cutoff",
                resonance: "filter1.resonance",
            }),
            2 => Some(Self {
                cutoff: "filter2.cutoff",
                resonance: "filter2.resonance",
            }),
            _ => None,
        }
    }

    pub fn accessibility_caption(self) -> &'static str {
        "cutoff frequency and resonance"
    }
}

/// One direct-manipulation gesture on a filter frequency response.
///
/// `change` receives cumulative deltas measured from pointer-down. Horizontal
/// delta is normalized travel across the canonical log-frequency response
/// axis; positive moves cutoff upward. Vertical delta is normalized resonance
/// amount; positive increases resonance. Both scalars are validated and then
/// written in one draft revision. Values saturate at descriptor range ends.
/// Exact zero deltas use the captured baseline wire values directly, so
/// taper round-trips cannot make an exact reversal look changed.
///
/// Cutoff is a canonical matrix destination, so the drag also maintains the
/// draft's last-touched destination feedback while active and restores the
/// pre-gesture or newer unrelated feedback on cancel/no-op commit.
///
/// The drag is unavailable while the filter mode is `off`: a flat response
/// must not present a handle whose motion cannot affect the current sound.
#[derive(Clone, Debug)]
pub struct FilterDrag {
    target: Target,
    cutoff: DirectScalar,
    resonance: DirectScalar,
    restore_last: Option<&'static str>,
    touched_destination: bool,
}

impl FilterDrag {
    pub fn begin(draft: &Draft, n: usize) -> Option<Self> {
        let keys = FilterKeys::for_filter(n)?;
        if draft.value(&format!("filter{n}.mode"))?.as_str()? == "off" {
            return None;
        }
        Some(Self {
            target: draft.target(),
            cutoff: DirectScalar::bind(draft, keys.cutoff)?,
            resonance: DirectScalar::bind(draft, keys.resonance)?,
            restore_last: draft.last_touched(),
            touched_destination: false,
        })
    }

    fn validate_draft(&self, draft: &Draft) -> Result<(), String> {
        if draft.target() != self.target {
            return Err("Stale Forge filter drag target".into());
        }
        self.cutoff
            .validate(draft, "Stale Forge filter drag control")?;
        self.resonance
            .validate(draft, "Stale Forge filter drag control")?;
        Ok(())
    }

    fn restore_representation(&self, draft: &mut Draft) -> Result<bool, String> {
        restore_scalar_representation(draft, &[&self.cutoff, &self.resonance])
    }

    fn observe_external_touch(&mut self, draft: &Draft) {
        // Before the drag first writes cutoff, the visible last-touched value
        // is the state cancellation must return to. Afterwards, a different
        // value means an unrelated control was touched between drag updates;
        // preserve that newer host feedback rather than rewinding it.
        if !self.touched_destination || draft.last_touched() != Some(self.cutoff.control.key()) {
            self.restore_last = draft.last_touched();
        }
    }

    fn restore_metadata(&self, draft: &mut Draft) {
        if self.touched_destination
            && draft.last_touched() == Some(self.cutoff.control.key())
            && draft.last_touched() != self.restore_last
        {
            draft.last = self.restore_last;
            draft.bumped();
        }
    }

    fn finish_noop(&self, draft: &mut Draft) -> Result<(), String> {
        self.restore_representation(draft)?;
        self.restore_metadata(draft);
        Ok(())
    }

    /// Apply cumulative normalized deltas from the beginning of the drag.
    /// Returns whether either canonical wire value changed.
    pub fn change(
        &mut self,
        draft: &mut Draft,
        cutoff_delta: f64,
        resonance_delta: f64,
    ) -> Result<bool, String> {
        self.validate_draft(draft)?;
        self.observe_external_touch(draft);
        let cutoff_next = self.cutoff.next_position_wire(cutoff_delta)?;
        let resonance_next = self.resonance.next_position_wire(resonance_delta)?;

        let cutoff_changed = cutoff_next != *self.cutoff.control.value();
        let resonance_changed = resonance_next != *self.resonance.control.value();
        if !cutoff_changed && !resonance_changed {
            return Ok(false);
        }

        let mut wires = Vec::new();
        if cutoff_changed {
            wires.push((&self.cutoff, cutoff_next));
        }
        if resonance_changed {
            wires.push((&self.resonance, resonance_next));
        }
        write_wires(draft, &wires)?;
        if cutoff_changed {
            self.touched_destination = true;
        }

        self.cutoff.refresh(draft)?;
        self.resonance.refresh(draft)?;
        Ok(true)
    }

    /// End the drag normally. Exact reversal restores the baseline
    /// representation, including originally implicit values.
    pub fn commit(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let changed = self.cutoff.control.value() != &self.cutoff.baseline
            || self.resonance.control.value() != &self.resonance.baseline;
        if !changed {
            self.finish_noop(draft)?;
        }
        Ok(ScalarGestureEnd::Commit { changed })
    }

    /// End the drag as a cancellation, restoring the exact filter scalar
    /// representation captured at `begin` without replacing unrelated draft edits.
    pub fn cancel(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.validate_draft(draft)?;
        let restored = self.restore_representation(draft)?;
        self.restore_metadata(draft);
        Ok(ScalarGestureEnd::Cancel { restored })
    }
}
