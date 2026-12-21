//! Host-neutral filter-response direct-manipulation contract.
//!
//! The canonical response uses a logarithmic frequency axis that exactly
//! matches the cutoff descriptor's normalized wire taper. Drag transactions
//! therefore receive normalized horizontal travel rather than physical Hz
//! travel. Vertical input is normalized resonance amount. Hosts own pixels,
//! input routing and drawing; this contract owns canonical keys, conversion,
//! atomic two-scalar mutation and exact cancellation.

use super::analysis::Response;
use super::control::{
    ControlSection, Gesture, LogicalRect, Role, ScalarControl, ScalarGestureEnd, ScalarTransaction,
    readout, wire,
};
use super::direct::{
    DirectScalar, restore_representation as restore_scalar_representation, write_wires,
};
use super::{Draft, Target};
use rizz_dsp::forge::params::{Descriptor, Taper, V1};
use serde::Serialize;
use serde_json::Value;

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

fn cutoff_descriptor(key: &str) -> Result<&'static Descriptor, String> {
    if !matches!(key, "filter1.cutoff" | "filter2.cutoff") {
        return Err(format!("{key} is not a Forge filter cutoff control"));
    }
    V1::get(key).ok_or_else(|| format!("Missing Forge cutoff descriptor {key}"))
}

fn cutoff_axis_x(x: f64) -> Result<f64, String> {
    if !x.is_finite() {
        return Err("Forge cutoff axis position must be finite".into());
    }
    Ok(x.clamp(0., 1.))
}

/// Physical cutoff frequency at a normalized horizontal position on the
/// canonical logarithmic response axis. Pointer positions outside the axis
/// saturate to the endpoint for readout/hover feedback. Direct manipulation
/// must still mutate the normalized wire position directly; it must not
/// round-trip edits through this physical Hz value.
pub fn filter_cutoff_hz_at_axis_x(key: &str, x: f64) -> Result<f64, String> {
    let x = cutoff_axis_x(x)?;
    cutoff_descriptor(key)?
        .denormalize(x)
        .ok_or_else(|| format!("Missing Forge cutoff conversion for {key}"))
}

/// Canonical normalized axis/wire position for a physical cutoff frequency.
/// Unlike pointer readout conversion, out-of-range frequencies are rejected
/// rather than clamped so callers cannot silently quantize invalid input.
pub fn filter_cutoff_axis_x_at_hz(key: &str, hz: f64) -> Result<f64, String> {
    let descriptor = cutoff_descriptor(key)?;
    if !hz.is_finite() || hz < f64::from(descriptor.min) || hz > f64::from(descriptor.max) {
        return Err(format!("Outside control range: {key}"));
    }
    descriptor
        .normalize(hz)
        .ok_or_else(|| format!("Outside control range: {key}"))
}

/// Canonical visible frequency readout at a normalized axis position. This
/// deliberately uses the shared scalar readout so hosts do not duplicate the
/// descriptor's Hz/kHz presentation rules.
pub fn filter_cutoff_text_at_axis_x(key: &str, x: f64) -> Result<String, String> {
    let x = cutoff_axis_x(x)?;
    Ok(readout(cutoff_descriptor(key)?, &serde_json::json!(x)))
}

pub const FILTER_RESPONSE_MINIMUM_WIDTH: f32 = 280.;
pub const FILTER_RESPONSE_COMPACT_WIDTH: f32 = 520.;
pub const FILTER_RESPONSE_TITLE_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_STATUS_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_AXIS_HEIGHT: f32 = 40.;
pub const FILTER_RESPONSE_FEEDBACK_HEIGHT: f32 = 18.;
pub const FILTER_RESPONSE_COMPACT_PREVIEW_HEIGHT: f32 = 144.;
pub const FILTER_RESPONSE_EXPANDED_PREVIEW_HEIGHT: f32 = 176.;
pub const FILTER_RESPONSE_CHOICE_HEIGHT: f32 = 28.;
pub const FILTER_RESPONSE_SPACING: f32 = 6.;
pub const FILTER_RESPONSE_CHOICE_SPACING: f32 = 8.;
pub const FILTER_RESPONSE_CONTROL_PAIR_SPACING: f32 = 16.;
/// Canonical octave command size exposed by the editable frequency landmark.
pub const FILTER_FREQUENCY_OCTAVE_STEP: f64 = 1.;
/// Canonical fine-cent command size exposed by the editable frequency landmark.
pub const FILTER_FREQUENCY_CENT_STEP: f64 = 1.;
/// Canonical keyboard pitch-step size in semitones. The normalized axis is
/// logarithmic, so exact semitone and octave steps preserve the starting
/// cents offset instead of rounding the frequency to a musical pitch.
pub const FILTER_FREQUENCY_SEMITONE_STEP: f64 = 1.;

const FILTER_FREQUENCY_LANDMARKS: [(f64, bool); 10] = [
    (20., true),
    (50., false),
    (100., true),
    (200., false),
    (500., false),
    (1_000., true),
    (2_000., false),
    (5_000., false),
    (10_000., true),
    (20_000., true),
];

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

fn ruler_frequency_label(hz: f64) -> String {
    if hz >= 1_000. {
        let khz = hz / 1_000.;
        if khz.fract() == 0. {
            format!("{} kHz", khz as u64)
        } else {
            format!("{khz:.1} kHz")
        }
    } else {
        format!("{} Hz", hz as u64)
    }
}

/// One fixed logarithmic frequency-ruler landmark. Positions are normalized
/// cutoff-wire/axis positions, not pixels; major labels are the sparse set a
/// host should prefer when width is limited.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyLandmarkView {
    pub hz: f64,
    pub x: f32,
    pub label: String,
    pub major: bool,
    pub show_label: bool,
}

/// Whether frequency inspection is available, inactive because its owning
/// control is disabled, or unavailable because the input has no meaningful
/// musical frequency representation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FrequencyInspectionState {
    Available,
    Disabled,
    Unavailable,
}

/// Exact octave-band placement anchored to the 1 kHz power-of-two series.
/// Centers are exact powers of two relative to 1 kHz; lower/upper are the
/// geometric band edges. A frequency exactly on an edge is presented in the
/// upper band. The label is condensed presentation only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrequencyOctaveBandView {
    pub center_hz: f64,
    pub lower_hz: f64,
    pub upper_hz: f64,
    pub label: String,
}

/// Deterministic nearest-pitch tie policy. Half-cent positions resolve to the
/// upper equal-tempered pitch, independent of the arbitrary sign of the
/// generalized MIDI-style position.
pub const FREQUENCY_PITCH_TIE_POLICY: &str =
    "exact half-cent ties resolve to the upper equal-tempered pitch";

/// Nearest equal-tempered musical pitch for a frequency. `midi_note` is the
/// continuous unrounded pitch position; `nearest_midi_note` and `cents` expose
/// the rounded inspection without changing the source frequency. The MIDI-style
/// indices are generalized mathematical positions and may lie outside the
/// 0..=127 MIDI wire range; they are presentation values, not note events.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrequencyPitchInspectionView {
    pub midi_note: f64,
    pub nearest_midi_note: i32,
    pub note_name: String,
    pub octave: i32,
    pub cents: f64,
    pub cents_text: String,
    pub nearest_tie: bool,
    pub tie_policy: &'static str,
    pub text: String,
}

/// Host-neutral frequency inspection readout. This is derived presentation:
/// it never writes or quantizes the source parameter. Disabled states retain
/// the mathematical readout but are explicitly inactive; non-finite or
/// non-positive input is unavailable rather than approximated.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrequencyInspectionView {
    pub state: FrequencyInspectionState,
    pub hz: Option<f64>,
    pub octave_band: Option<FrequencyOctaveBandView>,
    pub pitch: Option<FrequencyPitchInspectionView>,
    pub text: String,
    pub accessibility_text: String,
    pub disabled_reason: Option<String>,
    pub unavailable_reason: Option<String>,
}

fn trimmed_frequency_decimal(value: f64, decimals: usize) -> String {
    let mut text = format!("{value:.decimals$}");
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    text
}

fn inspection_frequency_text(hz: f64) -> String {
    if hz >= 1_000. {
        format!("{} kHz", trimmed_frequency_decimal(hz / 1_000., 3))
    } else {
        format!("{} Hz", trimmed_frequency_decimal(hz, 3))
    }
}

fn octave_band_label(center_hz: f64) -> String {
    if center_hz >= 1_000. {
        format!("{}k", trimmed_frequency_decimal(center_hz / 1_000., 2))
    } else {
        format!("{}Hz", trimmed_frequency_decimal(center_hz, 3))
    }
}

fn octave_band_view(hz: f64) -> Option<FrequencyOctaveBandView> {
    let exponent = hz.log2() - 1_000_f64.log2() + 0.5;
    if !exponent.is_finite() || exponent < f64::from(i32::MIN) || exponent > f64::from(i32::MAX) {
        return None;
    }
    let exponent = exponent.floor() as i32;
    let center_hz = 1_000. * 2_f64.powi(exponent);
    if !center_hz.is_finite() || center_hz <= 0. {
        return None;
    }
    let lower_hz = center_hz / 2_f64.sqrt();
    let upper_hz = center_hz * 2_f64.sqrt();
    if !lower_hz.is_finite() || !upper_hz.is_finite() {
        return None;
    }
    Some(FrequencyOctaveBandView {
        center_hz,
        lower_hz,
        upper_hz,
        label: octave_band_label(center_hz),
    })
}

fn pitch_inspection_view(hz: f64) -> FrequencyPitchInspectionView {
    const NAMES: [&str; 12] = [
        "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
    ];
    let midi_note = 69. + 12. * (hz / 440.).log2();
    let nearest_midi_note = (midi_note + 0.5).floor() as i32;
    let cents = (midi_note - f64::from(nearest_midi_note)) * 100.;
    let nearest_tie = (cents.abs() - 50.).abs() <= 1e-9;
    let octave = nearest_midi_note.div_euclid(12) - 1;
    let note_name = format!(
        "{}{octave}",
        NAMES[nearest_midi_note.rem_euclid(12) as usize]
    );
    let cents_text = format!("{cents:+.2}ct");
    FrequencyPitchInspectionView {
        midi_note,
        nearest_midi_note,
        note_name: note_name.clone(),
        octave,
        cents,
        cents_text: cents_text.clone(),
        nearest_tie,
        tie_policy: FREQUENCY_PITCH_TIE_POLICY,
        text: format!("{note_name} {cents_text}"),
    }
}

fn unavailable_frequency_inspection(reason: &'static str) -> FrequencyInspectionView {
    FrequencyInspectionView {
        state: FrequencyInspectionState::Unavailable,
        hz: None,
        octave_band: None,
        pitch: None,
        text: "frequency inspection unavailable".into(),
        accessibility_text: format!(
            "Frequency inspection is unavailable because the frequency {reason}. No octave band or nearest musical pitch is presented."
        ),
        disabled_reason: None,
        unavailable_reason: Some(format!("frequency {reason}")),
    }
}

/// Canonical pitch-class names in sharp spelling, indexed by semitone within
/// the octave. Cutoff note entry normalizes flats and cross-octave spellings
/// (`Cb4`, `B#3`) into these names for presentation.
pub(crate) const NOTE_NAMES: [&str; 12] = [
    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
];

pub(crate) fn cutoff_note_key(key: &str) -> bool {
    matches!(key, "filter1.cutoff" | "filter2.cutoff")
}

/// Parsed note-name-plus-cents cutoff input. `semitone_midi` is the integral
/// equal-tempered position before the cents offset; `midi_pitch` includes it.
/// `canonical_note`/`canonical_octave` are sharp-normalized, so entered
/// spellings such as `Cb4` present as `B3` without changing the pitch.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CutoffNoteParse {
    pub canonical_note: &'static str,
    pub canonical_octave: i64,
    pub semitone_midi: i64,
    pub cents: f64,
    pub midi_pitch: f64,
    pub exact_hz: f64,
}

fn cutoff_note_syntax_error() -> String {
    "Enter cutoff as a note name with an explicit octave and optional signed cents, such as A4+25ct or C#3-7.5ct".into()
}

/// Parse note-name cutoff input such as `A4`, `C#3-7.5ct` or `Bb2+10ct`.
/// Returns `None` when the input cannot be note-shaped at all (its first
/// non-whitespace character is not a note letter), so callers can fall back
/// to their generic numeric error. Inputs that look like notes but are
/// malformed return a specific error: a missing octave is ambiguous because
/// every octave is a different frequency, and unsigned trailing numbers are
/// consumed as part of the octave, never implicitly as cents. Octaves are
/// nonnegative; negative-octave spellings are rejected as ambiguous rather
/// than silently reinterpreted.
pub(crate) fn parse_cutoff_note(text: &str) -> Option<Result<CutoffNoteParse, String>> {
    let collapsed: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .replace('\u{266f}', "#")
        .replace('\u{266d}', "b")
        .replace('\u{2212}', "-")
        .to_ascii_lowercase();
    if collapsed.is_empty() || !matches!(collapsed.as_bytes()[0], b'a'..=b'g') {
        return None;
    }
    Some(parse_cutoff_note_ascii(&collapsed))
}

fn parse_cutoff_note_ascii(text: &str) -> Result<CutoffNoteParse, String> {
    if !text.is_ascii() {
        return Err(cutoff_note_syntax_error());
    }
    let bytes = text.as_bytes();
    let mut pos = 0;
    let base = match bytes[0] {
        b'c' => 0,
        b'd' => 2,
        b'e' => 4,
        b'f' => 5,
        b'g' => 7,
        b'a' => 9,
        b'b' => 11,
        _ => return Err(cutoff_note_syntax_error()),
    };
    pos += 1;
    let mut offset = base;
    if pos < bytes.len() && bytes[pos] == b'#' {
        offset += 1;
        pos += 1;
    } else if pos < bytes.len() && bytes[pos] == b'b' {
        offset -= 1;
        pos += 1;
    }
    let digit_start = pos;
    while pos < bytes.len() && bytes[pos].is_ascii_digit() {
        pos += 1;
    }
    if pos == digit_start {
        return Err(format!(
            "Forge cutoff note entry requires an explicit octave; `{text}` is ambiguous without one"
        ));
    }
    let octave: i64 = text[digit_start..pos]
        .parse()
        .map_err(|_| cutoff_note_syntax_error())?;
    let mut cents = 0.;
    if pos < bytes.len() {
        let rest = &text[pos..];
        let (sign, rest) = if let Some(rest) = rest.strip_prefix('+') {
            (1., rest)
        } else if let Some(rest) = rest.strip_prefix('-') {
            (-1., rest)
        } else {
            return Err(cutoff_note_syntax_error());
        };
        if rest.starts_with('+') || rest.starts_with('-') {
            return Err(cutoff_note_syntax_error());
        }
        let rest = rest
            .strip_suffix("ct")
            .or_else(|| rest.strip_suffix('c'))
            .unwrap_or(rest);
        if rest.is_empty() {
            return Err(cutoff_note_syntax_error());
        }
        let magnitude: f64 = rest
            .replace(',', ".")
            .parse()
            .ok()
            .filter(|value: &f64| value.is_finite())
            .ok_or_else(cutoff_note_syntax_error)?;
        cents = sign * magnitude;
    }
    // `octave` is an arbitrary user integer, so the semitone math uses
    // checked i64 arithmetic: even an i32-sized octave overflows 32 bits
    // here, and release-mode wrapping could otherwise land back inside the
    // audible range instead of rejecting.
    let semitone_midi = octave
        .checked_add(1)
        .and_then(|octave| 12_i64.checked_mul(octave))
        .and_then(|octave| octave.checked_add(i64::from(offset)))
        .ok_or_else(cutoff_note_syntax_error)?;
    let midi_pitch = semitone_midi as f64 + cents / 100.;
    let exact_hz = 440. * 2_f64.powf((midi_pitch - 69.) / 12.);
    let canonical_note = NOTE_NAMES[semitone_midi.rem_euclid(12) as usize];
    let canonical_octave = semitone_midi.div_euclid(12) - 1;
    Ok(CutoffNoteParse {
        canonical_note,
        canonical_octave,
        semitone_midi,
        cents,
        midi_pitch,
        exact_hz,
    })
}

/// Machine-readable note-name cutoff entry preview. `exact_frequency_hz` is
/// the ideal equal-tempered frequency for the requested note and cents;
/// `canonical_frequency_hz` is the frequency actually reproduced after the
/// canonical normalized-wire round trip, and `pitch_error_cents` is the
/// signed error that round trip introduces. Hosts can therefore present
/// entry results honestly instead of implying irrational frequencies are
/// stored exactly. This derivation is pure: committing or cancelling the
/// value uses the ordinary scalar transaction semantics.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CutoffNoteEntryView {
    pub key: String,
    pub input_text: String,
    pub canonical_entry_text: String,
    pub note_name: String,
    pub octave: i64,
    pub cents: f64,
    pub cents_text: String,
    pub semitone_midi: i64,
    pub midi_pitch: f64,
    pub exact_frequency_hz: f64,
    pub exact_frequency_text: String,
    pub canonical_frequency_hz: f64,
    pub canonical_frequency_text: String,
    pub pitch_error_cents: f64,
    pub pitch_error_text: String,
    pub normalized: f64,
    pub wire: Value,
    pub text: String,
    pub accessibility_text: String,
}

fn format_entry_hz(hz: f64) -> String {
    inspection_frequency_text(hz)
}

pub(crate) fn cutoff_note_range_error(key: &str, parsed: &CutoffNoteParse) -> String {
    let range = V1::get(key)
        .map(|d| {
            format!(
                "{} to {}",
                format_entry_hz(f64::from(d.min)),
                format_entry_hz(f64::from(d.max))
            )
        })
        .unwrap_or_else(|| "20 Hz to 20 kHz".into());
    format!(
        "Forge cutoff note entry {}{} is {} Hz, outside the {range} range for {key}",
        parsed.canonical_note,
        parsed.canonical_octave,
        trimmed_frequency_decimal(parsed.exact_hz, 2),
    )
}

/// Validate and preview a note-name-plus-cents cutoff entry without mutating
/// any draft. Out-of-range frequencies are rejected rather than clamped; the
/// f32 endpoint representation tolerance of the descriptor still applies, so
/// input landing within one endpoint epsilon snaps exactly as numeric entry
/// does.
pub fn cutoff_note_entry_view(key: &str, text: &str) -> Result<CutoffNoteEntryView, String> {
    if !cutoff_note_key(key) {
        return Err(format!(
            "Forge note entry is only defined for filter cutoffs, not {key}"
        ));
    }
    let descriptor = V1::get(key).ok_or_else(|| format!("Missing canonical {key} descriptor"))?;
    let parsed = match parse_cutoff_note(text) {
        Some(result) => result?,
        None => return Err(cutoff_note_syntax_error()),
    };
    cutoff_note_entry_from_parse(descriptor, key, text, parsed)
}

fn cutoff_note_entry_from_parse(
    descriptor: &rizz_dsp::forge::params::Descriptor,
    key: &str,
    text: &str,
    parsed: CutoffNoteParse,
) -> Result<CutoffNoteEntryView, String> {
    if !parsed.exact_hz.is_finite() || descriptor.normalize(parsed.exact_hz).is_none() {
        return Err(cutoff_note_range_error(key, &parsed));
    }
    let normalized = descriptor
        .normalize(parsed.exact_hz)
        .ok_or_else(|| cutoff_note_range_error(key, &parsed))?;
    let wire_value = wire(descriptor, normalized);
    let readback_normalized = wire_value
        .as_f64()
        .ok_or("Forge cutoff note entry wire round trip failed")?;
    let canonical_frequency_hz = descriptor
        .denormalize(readback_normalized)
        .ok_or("Forge cutoff note entry frequency round trip failed")?;
    let pitch_error_cents = if parsed.exact_hz > 0. && canonical_frequency_hz > 0. {
        1200. * (canonical_frequency_hz / parsed.exact_hz).log2()
    } else {
        0.
    };
    let note_name = format!("{}{}", parsed.canonical_note, parsed.canonical_octave);
    let cents_text = format!("{:+.2}ct", parsed.cents);
    let canonical_entry_text = if parsed.cents.abs() <= 1e-12 {
        note_name.clone()
    } else {
        format!("{note_name}{cents_text}")
    };
    let exact_frequency_text = format_entry_hz(parsed.exact_hz);
    let canonical_frequency_text = format_entry_hz(canonical_frequency_hz);
    let pitch_error_text = format!("{pitch_error_cents:+.4}ct");
    let note_word = format!(
        "{} octave {}",
        parsed.canonical_note, parsed.canonical_octave
    );
    let cents_spoken = if parsed.cents.abs() <= 1e-12 {
        "with no cents offset".to_owned()
    } else {
        format!(
            "{}{} cents",
            if parsed.cents < 0. { "minus " } else { "plus " },
            trimmed_frequency_decimal(parsed.cents.abs(), 2),
        )
    };
    Ok(CutoffNoteEntryView {
        key: key.to_owned(),
        input_text: text.trim().to_owned(),
        canonical_entry_text: canonical_entry_text.clone(),
        note_name: note_name.clone(),
        octave: parsed.canonical_octave,
        cents: parsed.cents,
        cents_text,
        semitone_midi: parsed.semitone_midi,
        midi_pitch: parsed.midi_pitch,
        exact_frequency_hz: parsed.exact_hz,
        exact_frequency_text: exact_frequency_text.clone(),
        canonical_frequency_hz,
        canonical_frequency_text: canonical_frequency_text.clone(),
        pitch_error_cents,
        pitch_error_text: pitch_error_text.clone(),
        normalized,
        wire: wire_value,
        text: format!("{canonical_entry_text} = {canonical_frequency_text}"),
        accessibility_text: format!(
            "Note entry {note_word} {cents_spoken} gives an exact equal-tempered frequency of {exact_frequency_text}. The canonical wire representation reproduces {canonical_frequency_text}, a signed pitch error of {pitch_error_text}. Committing or cancelling this entry uses ordinary scalar transaction semantics and cancellation restores the exact opening representation."
        ),
    })
}

/// Inspect a frequency as an octave band and nearest equal-tempered pitch.
/// This function performs no patch or parameter mutation. Exact band/pitch
/// values are machine-readable while their condensed text may be rounded for
/// presentation; the source frequency itself is never quantized.
pub fn frequency_inspection(
    hz: f64,
    enabled: bool,
    disabled_reason: Option<&str>,
) -> FrequencyInspectionView {
    if !hz.is_finite() {
        return unavailable_frequency_inspection("is not finite");
    }
    if hz <= 0. {
        return unavailable_frequency_inspection("is not positive");
    }
    let Some(octave_band) = octave_band_view(hz) else {
        return unavailable_frequency_inspection("is outside the presentable octave-band range");
    };
    let pitch = pitch_inspection_view(hz);
    let base_text = format!("band {} · {}", octave_band.label, pitch.text);
    let cents_abs = pitch.cents.abs();
    let pitch_sentence = if cents_abs <= 1e-9 {
        format!("{} exactly", pitch.note_name)
    } else if pitch.nearest_tie {
        format!(
            "exactly halfway between adjacent pitches; the deterministic tie resolves upward to {}",
            pitch.note_name
        )
    } else {
        format!(
            "{}, {:.2} cents {}",
            pitch.note_name,
            cents_abs,
            if pitch.cents < 0. { "flat" } else { "sharp" }
        )
    };
    let pitch_clause = if pitch.nearest_tie {
        format!("The frequency is {pitch_sentence}.")
    } else {
        format!("The nearest musical pitch is {pitch_sentence}.")
    };
    let detail = format!(
        "The octave band is centered at {}, spanning {} to {}. {pitch_clause} This readout is presentation only and does not quantize the frequency.",
        inspection_frequency_text(octave_band.center_hz),
        inspection_frequency_text(octave_band.lower_hz),
        inspection_frequency_text(octave_band.upper_hz),
    );
    if enabled {
        FrequencyInspectionView {
            state: FrequencyInspectionState::Available,
            hz: Some(hz),
            octave_band: Some(octave_band),
            pitch: Some(pitch),
            text: base_text,
            accessibility_text: format!("Frequency inspection: {detail}"),
            disabled_reason: None,
            unavailable_reason: None,
        }
    } else {
        let reason = disabled_reason
            .unwrap_or("the owning frequency control is disabled")
            .to_owned();
        FrequencyInspectionView {
            state: FrequencyInspectionState::Disabled,
            hz: Some(hz),
            octave_band: Some(octave_band),
            pitch: Some(pitch),
            text: format!("inactive · {base_text}"),
            accessibility_text: format!(
                "Frequency inspection is inactive because {reason}. The stored frequency would be inspected as follows: {detail}"
            ),
            disabled_reason: Some(reason),
            unavailable_reason: None,
        }
    }
}

/// Whether a two-filter interval readout is active, mathematically available
/// while one or both filters are bypassed, or unavailable because a cutoff is
/// not a finite positive frequency.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterPairIntervalState {
    Available,
    Inactive,
    Unavailable,
}

/// Read-only interval between the two canonical filter cutoff frequencies.
/// Signed octaves/semitones and ratio always use filter 2 relative to filter
/// 1, so swapping the frequencies deterministically negates the musical
/// interval and inverts the ratio. Bypassed filters retain their stored
/// mathematical comparison but are explicitly inactive; invalid frequencies
/// are never approximated.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterPairIntervalView {
    pub state: FilterPairIntervalState,
    pub first_hz: Option<f64>,
    pub second_hz: Option<f64>,
    pub first_active: bool,
    pub second_active: bool,
    pub ratio: Option<f64>,
    pub octaves: Option<f64>,
    pub semitones: Option<f64>,
    pub text: String,
    pub accessibility_text: String,
    pub state_reason: Option<String>,
    pub bounds: LogicalRect,
}

fn pair_decimal_text(value: f64, decimals: usize) -> (String, bool) {
    let scale = 10_f64.powi(decimals as i32);
    let rounded = (value * scale).round() / scale;
    let exact = (value - rounded).abs() <= 1e-9;
    let mut text = format!("{:.*}", decimals, rounded);
    while text.contains('.') && text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    (text, exact)
}

fn signed_pair_decimal_texts(
    value: f64,
    decimals: usize,
    visual_unit: &str,
    spoken_unit: &str,
) -> (String, String) {
    let sign = if value.is_sign_negative() { "-" } else { "+" };
    let (digits, exact_display) = pair_decimal_text(value.abs(), decimals);
    let spoken_unit = if digits == "1" {
        spoken_unit.strip_suffix('s').unwrap_or(spoken_unit)
    } else {
        spoken_unit
    };
    let sign_text = if value.is_sign_negative() {
        "minus"
    } else {
        "plus"
    };
    let visual = if exact_display {
        format!("{sign}{digits} {visual_unit}")
    } else {
        format!("≈{sign}{digits} {visual_unit}")
    };
    let spoken = if exact_display {
        format!("{sign_text} {digits} {spoken_unit}")
    } else {
        format!("approximately {sign_text} {digits} {spoken_unit}")
    };
    (visual, spoken)
}

fn pair_ratio_texts(ratio: f64) -> (String, String) {
    let (digits, exact_display) = pair_decimal_text(ratio, 3);
    let visual = if exact_display {
        format!("×{digits}")
    } else {
        format!("≈×{digits}")
    };
    let spoken = if exact_display {
        format!("exactly {digits} to 1")
    } else {
        format!("approximately {digits} to 1")
    };
    (visual, spoken)
}

fn pair_frequency_text(hz: f64) -> String {
    if hz >= 1_000. {
        let (digits, _) = pair_decimal_text(hz / 1_000., 3);
        format!("{digits} kHz")
    } else {
        let (digits, _) = pair_decimal_text(hz, 3);
        format!("{digits} Hz")
    }
}

fn bypass_reason(first_active: bool, second_active: bool) -> Option<&'static str> {
    match (first_active, second_active) {
        (false, false) => Some("filters 1 and 2 are bypassed"),
        (false, true) => Some("filter 1 is bypassed"),
        (true, false) => Some("filter 2 is bypassed"),
        (true, true) => None,
    }
}

fn bypass_suffix(first_active: bool, second_active: bool) -> &'static str {
    match (first_active, second_active) {
        (false, false) => " · F1+F2 bypassed",
        (false, true) => " · F1 bypassed",
        (true, false) => " · F2 bypassed",
        (true, true) => "",
    }
}

fn unavailable_pair_interval(
    reason: String,
    first_hz: f64,
    second_hz: f64,
    first_active: bool,
    second_active: bool,
    bounds: LogicalRect,
) -> FilterPairIntervalView {
    FilterPairIntervalView {
        state: FilterPairIntervalState::Unavailable,
        first_hz: first_hz.is_finite().then_some(first_hz),
        second_hz: second_hz.is_finite().then_some(second_hz),
        first_active,
        second_active,
        ratio: None,
        octaves: None,
        semitones: None,
        text: "filter interval unavailable · invalid cutoff".into(),
        accessibility_text: format!(
            "Filter interval is unavailable because {reason}. No frequency ratio, octave distance or semitone distance is approximated. This readout is presentation only and does not modify the patch."
        ),
        state_reason: Some(reason),
        bounds,
    }
}

/// Pure two-filter interval presentation. Inputs are physical cutoff Hz and
/// whether each filter is currently active (`off` means bypassed). The
/// function never edits state and can represent invalid host input explicitly.
pub fn filter_pair_interval(
    first_hz: f64,
    second_hz: f64,
    first_active: bool,
    second_active: bool,
    bounds: LogicalRect,
) -> FilterPairIntervalView {
    let mut invalid = Vec::new();
    if !first_hz.is_finite() {
        invalid.push("filter 1 cutoff is not finite");
    } else if first_hz <= 0. {
        invalid.push("filter 1 cutoff is not positive");
    }
    if !second_hz.is_finite() {
        invalid.push("filter 2 cutoff is not finite");
    } else if second_hz <= 0. {
        invalid.push("filter 2 cutoff is not positive");
    }
    if !invalid.is_empty() {
        return unavailable_pair_interval(
            invalid.join(" and "),
            first_hz,
            second_hz,
            first_active,
            second_active,
            bounds,
        );
    }

    let ratio = second_hz / first_hz;
    let octaves = ratio.log2();
    let semitones = octaves * 12.;
    if !ratio.is_finite() || ratio <= 0. || !octaves.is_finite() || !semitones.is_finite() {
        return unavailable_pair_interval(
            "the interval exceeds the finite presentation range".into(),
            first_hz,
            second_hz,
            first_active,
            second_active,
            bounds,
        );
    }

    let inactive_reason = bypass_reason(first_active, second_active);
    let state = if inactive_reason.is_some() {
        FilterPairIntervalState::Inactive
    } else {
        FilterPairIntervalState::Available
    };
    let (octave_text, spoken_octaves) = signed_pair_decimal_texts(octaves, 3, "oct", "octaves");
    let (semitone_text, spoken_semitones) =
        signed_pair_decimal_texts(semitones, 2, "st", "semitones");
    let (ratio_text, spoken_ratio) = pair_ratio_texts(ratio);
    let suffix = bypass_suffix(first_active, second_active);
    let text = format!("F2/F1 {octave_text} · {semitone_text} · {ratio_text}{suffix}");
    let relation = if octaves.abs() <= 1e-12 {
        "filter 2 is at the same frequency as filter 1"
    } else if octaves.is_sign_positive() {
        "filter 2 is above filter 1"
    } else {
        "filter 2 is below filter 1"
    };
    let bypass_sentence = inactive_reason
        .map(|reason| {
            format!(" Because {reason}, this is an inactive mathematical comparison of the stored cutoff values.")
        })
        .unwrap_or_default();
    FilterPairIntervalView {
        state,
        first_hz: Some(first_hz),
        second_hz: Some(second_hz),
        first_active,
        second_active,
        ratio: Some(ratio),
        octaves: Some(octaves),
        semitones: Some(semitones),
        text,
        accessibility_text: format!(
            "Filter interval: the signed interval is {spoken_octaves} and {spoken_semitones}; {relation}. The frequency ratio is {spoken_ratio}. Filter 1 cutoff is {}; filter 2 cutoff is {}.{bypass_sentence} This readout is presentation only and does not modify the patch.",
            pair_frequency_text(first_hz),
            pair_frequency_text(second_hz),
        ),
        state_reason: inactive_reason.map(str::to_owned),
        bounds,
    }
}

/// Resolve the canonical two-filter interval from real Forge patch state.
/// `filterN.mode == off` is represented as bypassed/inactive without hiding
/// the stored cutoff comparison.
pub fn filter_pair_interval_view(
    draft: &Draft,
    bounds: LogicalRect,
) -> Result<FilterPairIntervalView, String> {
    let first_control = ScalarControl::bind(draft, "filter1.cutoff")
        .ok_or("Missing Forge control filter1.cutoff")?;
    let second_control = ScalarControl::bind(draft, "filter2.cutoff")
        .ok_or("Missing Forge control filter2.cutoff")?;
    let first_hz = first_control
        .plain()
        .ok_or("Missing Forge cutoff conversion for filter1.cutoff")?;
    let second_hz = second_control
        .plain()
        .ok_or("Missing Forge cutoff conversion for filter2.cutoff")?;
    let first_active = draft
        .value("filter1.mode")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Missing Forge control filter1.mode")?
        != "off";
    let second_active = draft
        .value("filter2.mode")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Missing Forge control filter2.mode")?
        != "off";
    Ok(filter_pair_interval(
        first_hz,
        second_hz,
        first_active,
        second_active,
        bounds,
    ))
}

/// Whether a linked two-filter transpose preview is presentable.
/// Bypassed filters keep their stored mathematical span but are explicitly
/// inactive, matching the interval readout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterLinkedTransposeState {
    Available,
    Inactive,
    Unavailable,
}

/// Read-only admissible joint transpose span for the two canonical filter
/// cutoffs. A linked transpose scales both frequencies by the same ratio, so
/// the signed interval (detuning) between them is preserved. The bounds are
/// the semitone interval inside which both frequencies stay within the
/// canonical 20 Hz to 20 kHz cutoff descriptor range. Bounds are display
/// guidance; authoritative validation always re-computes the exact resulting
/// frequencies in `filter_linked_transpose_edit`, which returns either both
/// edits or neither.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterLinkedTransposeView {
    pub state: FilterLinkedTransposeState,
    pub first_hz: Option<f64>,
    pub second_hz: Option<f64>,
    pub first_active: bool,
    pub second_active: bool,
    pub interval_semitones: Option<f64>,
    pub min_semitones: Option<f64>,
    pub max_semitones: Option<f64>,
    pub lower_limited_by: Option<String>,
    pub upper_limited_by: Option<String>,
    pub identity_included: bool,
    pub admissible_nonempty: bool,
    pub text: String,
    pub accessibility_text: String,
    pub state_reason: Option<String>,
    pub bounds: LogicalRect,
}

/// One atomically validated linked transpose result: both new cutoff
/// frequencies or neither. `detune_error_cents` is the exact floating-point
/// difference between the pre- and post-transpose signed interval; one shared
/// multiplication per frequency keeps it at representation error only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterLinkedTransposeEdit {
    pub semitones: f64,
    pub ratio: f64,
    pub first_new_hz: f64,
    pub second_new_hz: f64,
    pub interval_before_semitones: f64,
    pub interval_after_semitones: f64,
    pub detune_error_cents: f64,
}

/// Atomic linked-transpose rejection. No partial edit ever exists beside it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterLinkedTransposeRejection {
    pub semitones: f64,
    pub reason: String,
}

const FILTER_CUTOFF_MIN_HZ: f64 = 20.;
const FILTER_CUTOFF_MAX_HZ: f64 = 20_000.;

fn semitone_bounds_for(hz: f64) -> (f64, f64) {
    (
        12. * (FILTER_CUTOFF_MIN_HZ / hz).log2(),
        12. * (FILTER_CUTOFF_MAX_HZ / hz).log2(),
    )
}

fn unavailable_linked_transpose(
    reason: String,
    first_hz: f64,
    second_hz: f64,
    first_active: bool,
    second_active: bool,
    bounds: LogicalRect,
) -> FilterLinkedTransposeView {
    FilterLinkedTransposeView {
        state: FilterLinkedTransposeState::Unavailable,
        first_hz: first_hz.is_finite().then_some(first_hz),
        second_hz: second_hz.is_finite().then_some(second_hz),
        first_active,
        second_active,
        interval_semitones: None,
        min_semitones: None,
        max_semitones: None,
        lower_limited_by: None,
        upper_limited_by: None,
        identity_included: false,
        admissible_nonempty: false,
        text: "linked transpose unavailable · invalid cutoff".into(),
        accessibility_text: format!(
            "Linked filter transpose is unavailable because {reason}. No transpose bounds are approximated. This preview is presentation only and does not modify the patch."
        ),
        state_reason: Some(reason),
        bounds,
    }
}

/// Pure admissible linked-transpose span presentation. Inputs are physical
/// cutoff Hz and whether each filter is active. The function never edits
/// state and can represent invalid host input explicitly.
pub fn filter_linked_transpose(
    first_hz: f64,
    second_hz: f64,
    first_active: bool,
    second_active: bool,
    bounds: LogicalRect,
) -> FilterLinkedTransposeView {
    let mut invalid = Vec::new();
    if !first_hz.is_finite() {
        invalid.push("filter 1 cutoff is not finite");
    } else if first_hz <= 0. {
        invalid.push("filter 1 cutoff is not positive");
    }
    if !second_hz.is_finite() {
        invalid.push("filter 2 cutoff is not finite");
    } else if second_hz <= 0. {
        invalid.push("filter 2 cutoff is not positive");
    }
    if !invalid.is_empty() {
        return unavailable_linked_transpose(
            invalid.join(" and "),
            first_hz,
            second_hz,
            first_active,
            second_active,
            bounds,
        );
    }

    let interval_semitones = 12. * (second_hz / first_hz).log2();
    if !interval_semitones.is_finite() {
        return unavailable_linked_transpose(
            "the interval exceeds the finite presentation range".into(),
            first_hz,
            second_hz,
            first_active,
            second_active,
            bounds,
        );
    }

    let (lo1, hi1) = semitone_bounds_for(first_hz);
    let (lo2, hi2) = semitone_bounds_for(second_hz);
    let min_semitones = lo1.max(lo2);
    let max_semitones = hi1.min(hi2);
    let admissible_nonempty = min_semitones <= max_semitones;
    let identity_included = admissible_nonempty && min_semitones <= 0. && 0. <= max_semitones;
    let lower_limited_by = if lo1 == lo2 {
        "both filters".to_owned()
    } else if lo1 > lo2 {
        "filter 1".to_owned()
    } else {
        "filter 2".to_owned()
    };
    let upper_limited_by = if hi1 == hi2 {
        "both filters".to_owned()
    } else if hi1 < hi2 {
        "filter 1".to_owned()
    } else {
        "filter 2".to_owned()
    };

    let inactive_reason = bypass_reason(first_active, second_active);
    let state = if inactive_reason.is_some() {
        FilterLinkedTransposeState::Inactive
    } else {
        FilterLinkedTransposeState::Available
    };
    let (interval_text, spoken_interval) =
        signed_pair_decimal_texts(interval_semitones, 2, "st", "semitones");
    let span_text = if admissible_nonempty {
        let (lo_text, _) = signed_pair_decimal_texts(min_semitones, 2, "st", "semitones");
        let (hi_text, _) = signed_pair_decimal_texts(max_semitones, 2, "st", "semitones");
        format!("linked {lo_text}..{hi_text}")
    } else {
        "linked transpose empty · no shared semitone keeps both in range".to_owned()
    };
    let suffix = bypass_suffix(first_active, second_active);
    let text = format!("F2/F1 {interval_text} · {span_text}{suffix}");
    let (spoken_lo, spoken_hi) = if admissible_nonempty {
        let (_, lo) = signed_pair_decimal_texts(min_semitones, 2, "st", "semitones");
        let (_, hi) = signed_pair_decimal_texts(max_semitones, 2, "st", "semitones");
        (lo, hi)
    } else {
        (String::new(), String::new())
    };
    let span_sentence = if admissible_nonempty {
        format!(
            "A linked transpose preserves this interval exactly because both cutoffs scale by the same ratio. The admissible joint range is {spoken_lo} to {spoken_hi}; the lower edge is limited by {lower_limited_by} and the upper edge by {upper_limited_by} within the canonical 20 Hz to 20 kHz cutoff range."
        )
    } else {
        "No joint transpose keeps both cutoffs inside the canonical 20 Hz to 20 kHz range because at least one stored cutoff already lies outside it.".to_owned()
    };
    let bypass_sentence = inactive_reason
        .map(|reason| {
            format!(" Because {reason}, this is an inactive mathematical preview of the stored cutoff values.")
        })
        .unwrap_or_default();
    FilterLinkedTransposeView {
        state,
        first_hz: Some(first_hz),
        second_hz: Some(second_hz),
        first_active,
        second_active,
        interval_semitones: Some(interval_semitones),
        min_semitones: admissible_nonempty.then_some(min_semitones),
        max_semitones: admissible_nonempty.then_some(max_semitones),
        lower_limited_by: admissible_nonempty.then_some(lower_limited_by),
        upper_limited_by: admissible_nonempty.then_some(upper_limited_by),
        identity_included,
        admissible_nonempty,
        text,
        accessibility_text: format!(
            "Linked filter transpose: the signed interval is {spoken_interval}. {span_sentence} Edits are validated atomically: a transpose that would push either cutoff out of range is rejected before either edit is returned.{bypass_sentence} This preview is presentation only and does not modify the patch.",
        ),
        state_reason: inactive_reason.map(str::to_owned),
        bounds,
    }
}

/// Atomically validate a linked transpose request. Both resulting frequencies
/// are computed with one shared exact ratio first; if either lands outside the
/// canonical 20 Hz to 20 kHz descriptor range, the request is rejected before
/// either edit exists. A zero transpose returns the inputs unchanged.
pub fn filter_linked_transpose_edit(
    first_hz: f64,
    second_hz: f64,
    semitones: f64,
) -> Result<FilterLinkedTransposeEdit, FilterLinkedTransposeRejection> {
    let reject = |reason: String| FilterLinkedTransposeRejection { semitones, reason };
    if !semitones.is_finite() {
        return Err(reject("transpose amount is not finite".into()));
    }
    if !first_hz.is_finite() || !second_hz.is_finite() {
        return Err(reject("a cutoff frequency is not finite".into()));
    }
    if first_hz <= 0. || second_hz <= 0. {
        return Err(reject("a cutoff frequency is not positive".into()));
    }
    let ratio = 2_f64.powf(semitones / 12.);
    if !ratio.is_finite() || ratio <= 0. {
        return Err(reject("transpose ratio exceeds the finite range".into()));
    }
    let first_new_hz = first_hz * ratio;
    let second_new_hz = second_hz * ratio;
    let mut out_of_range = Vec::new();
    if !(FILTER_CUTOFF_MIN_HZ..=FILTER_CUTOFF_MAX_HZ).contains(&first_new_hz) {
        out_of_range.push(format!(
            "filter 1 would land at {} outside 20 Hz to 20 kHz",
            pair_frequency_text(first_new_hz)
        ));
    }
    if !(FILTER_CUTOFF_MIN_HZ..=FILTER_CUTOFF_MAX_HZ).contains(&second_new_hz) {
        out_of_range.push(format!(
            "filter 2 would land at {} outside 20 Hz to 20 kHz",
            pair_frequency_text(second_new_hz)
        ));
    }
    if !out_of_range.is_empty() {
        return Err(reject(format!(
            "{}; neither edit is returned",
            out_of_range.join(" and ")
        )));
    }
    let interval_before = 12. * (second_hz / first_hz).log2();
    let interval_after = 12. * (second_new_hz / first_new_hz).log2();
    Ok(FilterLinkedTransposeEdit {
        semitones,
        ratio,
        first_new_hz,
        second_new_hz,
        interval_before_semitones: interval_before,
        interval_after_semitones: interval_after,
        detune_error_cents: (interval_after - interval_before) * 100.,
    })
}

/// Resolve the canonical linked-transpose span from real Forge patch state.
pub fn filter_linked_transpose_view(
    draft: &Draft,
    bounds: LogicalRect,
) -> Result<FilterLinkedTransposeView, String> {
    let first_control = ScalarControl::bind(draft, "filter1.cutoff")
        .ok_or("Missing Forge control filter1.cutoff")?;
    let second_control = ScalarControl::bind(draft, "filter2.cutoff")
        .ok_or("Missing Forge control filter2.cutoff")?;
    let first_hz = first_control
        .plain()
        .ok_or("Missing Forge cutoff conversion for filter1.cutoff")?;
    let second_hz = second_control
        .plain()
        .ok_or("Missing Forge cutoff conversion for filter2.cutoff")?;
    let first_active = draft
        .value("filter1.mode")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Missing Forge control filter1.mode")?
        != "off";
    let second_active = draft
        .value("filter2.mode")
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or("Missing Forge control filter2.mode")?
        != "off";
    Ok(filter_linked_transpose(
        first_hz,
        second_hz,
        first_active,
        second_active,
        bounds,
    ))
}

/// Whether keyboard tracking presentation for one filter cutoff is tracked,
/// flat or unavailable. `PerformanceDependent` is not a separate state: via
/// gated key routes are disclosed through explicit counts and excluded from
/// the exact slope rather than approximated.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterKeyTrackState {
    Tracked,
    Untracked,
    Unavailable,
}

/// Read-only keyboard tracking presentation for one canonical filter cutoff.
/// Canonical playback evaluates the key source as `(midi_key - 48) / 79` and
/// adds `key × effective depth` to the normalized logarithmic cutoff axis, so
/// the signed tracking slope is exact semitones of cutoff shift per key
/// semitone and MIDI note 48 is the shared zero reference where the cutoff
/// equals its stored base. Key routes gated by a `via` perform live in
/// playback and are therefore counted and disclosed but excluded from the
/// exact slope and frequencies. Frequencies follow the canonical destination
/// resolve exactly, including the zero-sum identity and endpoint clamping.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterKeyTrackView {
    pub state: FilterKeyTrackState,
    pub filter: usize,
    pub filter_active: bool,
    pub base_hz: Option<f64>,
    pub reference_note: u8,
    pub low_note: u8,
    pub high_note: u8,
    pub direct_route_count: usize,
    pub via_route_count: usize,
    pub performance_dependent: bool,
    pub direct_depth: Option<f64>,
    pub slope_semitones: Option<f64>,
    pub unity_tracking_depth: Option<f64>,
    pub low_hz: Option<f64>,
    pub high_hz: Option<f64>,
    pub reference_hz: Option<f64>,
    pub low_clamped: bool,
    pub high_clamped: bool,
    pub text: String,
    pub accessibility_text: String,
    pub state_reason: Option<String>,
    pub bounds: LogicalRect,
}

/// Canonical key-source normalization: playback is `(midi_key - 48) / 79`.
pub const FILTER_KEY_TRACK_REFERENCE_NOTE: u8 = 48;

fn key_track_resolve_hz(base_hz: f64, depth: f64, note: u8) -> (f64, bool) {
    let sum = depth * (f64::from(note) - 48.) / 79.;
    if sum == 0. {
        return (base_hz, false);
    }
    let lo = FILTER_CUTOFF_MIN_HZ;
    let hi = FILTER_CUTOFF_MAX_HZ;
    let ratio = hi / lo;
    let x = (base_hz / lo).ln() / ratio.ln() + sum;
    if x >= 1. {
        return (hi, true);
    }
    if x <= 0. {
        return (lo, true);
    }
    (lo * ratio.powf(x), false)
}

/// Resolve the canonical signed keyboard tracking slope and effective filter
/// frequencies across a selected keyboard interval from real patch state.
/// The inspection never mutates the patch and never simulates playback: it
/// presents the exact static key-route contribution only.
pub fn filter_key_track_view(
    draft: &Draft,
    filter: usize,
    low_note: u8,
    high_note: u8,
    bounds: LogicalRect,
) -> Result<FilterKeyTrackView, String> {
    if !(1..=2).contains(&filter) {
        return Err("Forge filter key tracking requires filter index 1 or 2".into());
    }
    if low_note > 127 || high_note > 127 {
        return Err("Forge filter key tracking requires MIDI notes 0..=127".into());
    }
    if low_note > high_note {
        return Err(format!(
            "Forge filter key tracking requires the interval low note {low_note} to be at or below the high note {high_note}"
        ));
    }
    let cutoff_key = format!("filter{filter}.cutoff");
    let control = ScalarControl::bind(draft, &cutoff_key)
        .ok_or_else(|| format!("Missing Forge control {cutoff_key}"))?;
    let base_hz = control
        .plain()
        .ok_or_else(|| format!("Missing Forge cutoff conversion for {cutoff_key}"))?;
    let filter_active = draft
        .value(format!("filter{filter}.mode").as_str())
        .and_then(|value| value.as_str().map(str::to_owned))
        .ok_or_else(|| format!("Missing Forge control filter{filter}.mode"))?
        != "off";

    let mut direct_depth = 0.;
    let mut direct_route_count = 0;
    let mut via_route_count = 0;
    for row in draft.routes() {
        if row["source"].as_str() != Some("key")
            || row["dest"].as_str() != Some(cutoff_key.as_str())
        {
            continue;
        }
        let slot = row["slot"].as_u64().unwrap_or(0);
        let preset_depth = row["depth"].as_f64().unwrap_or(0.);
        let override_key = format!("matrix.{slot}.depth");
        let effective = if draft.patch()["set"].get(&override_key).is_some() {
            ScalarControl::bind(draft, &override_key)
                .and_then(|control| control.plain())
                .unwrap_or(preset_depth)
        } else {
            preset_depth
        };
        if row.get("via").and_then(|value| value.as_str()).is_some() {
            via_route_count += 1;
        } else {
            direct_depth += effective;
            direct_route_count += 1;
        }
    }

    // Exact slope in semitones of cutoff per key semitone: the key source
    // moves 1/79 per semitone and the logarithmic axis spans log2(1000)
    // octaves, so slope = depth × 12·log2(1000) / 79.
    let slope_semitones =
        direct_depth * 12. * (FILTER_CUTOFF_MAX_HZ / FILTER_CUTOFF_MIN_HZ).log2() / 79.;
    let unity_tracking_depth = 79. / (12. * (FILTER_CUTOFF_MAX_HZ / FILTER_CUTOFF_MIN_HZ).log2());
    let (low_hz, low_clamped) = key_track_resolve_hz(base_hz, direct_depth, low_note);
    let (high_hz, high_clamped) = key_track_resolve_hz(base_hz, direct_depth, high_note);
    let (reference_hz, _) =
        key_track_resolve_hz(base_hz, direct_depth, FILTER_KEY_TRACK_REFERENCE_NOTE);

    let performance_dependent = via_route_count > 0;
    let state = if !base_hz.is_finite() || base_hz <= 0. {
        FilterKeyTrackState::Unavailable
    } else if direct_route_count == 0 {
        FilterKeyTrackState::Untracked
    } else {
        FilterKeyTrackState::Tracked
    };
    let (slope_text, spoken_slope) = signed_pair_decimal_texts(
        slope_semitones,
        2,
        "st/key st",
        "cutoff semitones per key semitone",
    );
    let direction = if slope_semitones.abs() <= 1e-12 {
        "flat"
    } else if slope_semitones > 0. {
        "rising"
    } else {
        "falling"
    };
    let via_sentence = if performance_dependent {
        format!(
            " {via_route_count} key route(s) are gated by a live via source, so playback tracking is performance dependent; they are disclosed but excluded from this exact static slope."
        )
    } else {
        String::new()
    };
    let clamp_note = match (low_clamped, high_clamped) {
        (true, true) => " Both interval ends clamp at the canonical 20 Hz to 20 kHz endpoints.",
        (true, false) => " The low end clamps at the canonical endpoint.",
        (false, true) => " The high end clamps at the canonical endpoint.",
        (false, false) => "",
    };
    let inactive_note = if filter_active {
        ""
    } else {
        " The filter is bypassed, so this is a stored-value mathematical preview."
    };
    let text = match state {
        FilterKeyTrackState::Unavailable => "key track unavailable · invalid cutoff".into(),
        FilterKeyTrackState::Untracked => format!(
            "F{filter} key track flat · no direct key routes · {}",
            pair_frequency_text(base_hz)
        ),
        FilterKeyTrackState::Tracked => format!(
            "F{filter} key track {slope_text} · {direction} · {}→{}",
            pair_frequency_text(low_hz),
            pair_frequency_text(high_hz),
        ),
    };
    let accessibility_text = match state {
        FilterKeyTrackState::Unavailable => format!(
            "Keyboard tracking is unavailable for filter {filter} because the stored cutoff is not a finite positive frequency.{inactive_note} This inspection is presentation only and does not modify the patch."
        ),
        FilterKeyTrackState::Untracked => format!(
            "Filter {filter} has no direct keyboard tracking routes: the cutoff stays at {} across the selected interval from note {low_note} to note {high_note}, identical to the shared reference note 48. Zero tracking means pitch changes do not move the cutoff.{via_sentence}{inactive_note} This inspection is presentation only and does not modify the patch.",
            pair_frequency_text(base_hz),
        ),
        FilterKeyTrackState::Tracked => format!(
            "Filter {filter} keyboard tracking slope is {spoken_slope}, so the cutoff is {direction} against the shared reference note 48 where it equals its stored base {}. Across the selected interval from note {low_note} to note {high_note} the effective cutoff moves from {} to {}.{clamp_note}{via_sentence}{inactive_note} Negative slopes invert the keyboard: higher notes close the filter. This inspection is presentation only and does not modify the patch.",
            pair_frequency_text(reference_hz),
            pair_frequency_text(low_hz),
            pair_frequency_text(high_hz),
        ),
    };
    Ok(FilterKeyTrackView {
        state,
        filter,
        filter_active,
        base_hz: Some(base_hz),
        reference_note: FILTER_KEY_TRACK_REFERENCE_NOTE,
        low_note,
        high_note,
        direct_route_count,
        via_route_count,
        performance_dependent,
        direct_depth: Some(direct_depth),
        slope_semitones: Some(slope_semitones),
        unity_tracking_depth: Some(unity_tracking_depth),
        low_hz: Some(low_hz),
        high_hz: Some(high_hz),
        reference_hz: Some(reference_hz),
        low_clamped,
        high_clamped,
        text,
        accessibility_text,
        state_reason: None,
        bounds,
    })
}

/// Musical interval unit for strict keyboard pitch steps. Semitone and
/// octave steps are exact normalized-axis moves; unlike continuous octave/cent
/// moves they refuse endpoint overflow rather than clamping, because clamping
/// would break the starting cents offset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterFrequencyPitchStepUnit {
    Semitone,
    Octave,
}

/// Editable cutoff landmark and fixed frequency ruler under the response
/// preview. The landmark writes the same canonical cutoff wire as the rotary
/// cutoff control; octave and fine-cent movement are semantic ratio edits,
/// while pointer travel remains normalized axis movement independent of host
/// scale. The control is unavailable while the filter is off because then the
/// edit cannot affect the current sound.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyRulerView {
    pub key: String,
    pub bounds: LogicalRect,
    pub landmarks: Vec<FilterFrequencyLandmarkView>,
    pub cutoff_x: f32,
    pub cutoff_hz: f64,
    pub cutoff_text: String,
    pub inspection: FrequencyInspectionView,
    pub octave_step: f64,
    pub semitone_step: f64,
    pub cent_step: f64,
    pub octave_normalized_step: f64,
    pub semitone_normalized_step: f64,
    pub cent_normalized_step: f64,
    pub editable: bool,
    pub disabled_reason: Option<String>,
    pub accessibility_label: String,
    pub accessibility_value: String,
    pub accessibility_help: String,
    pub focus_order: usize,
}

/// Fixed ruler landmarks resolved through the canonical logarithmic cutoff
/// descriptor. Frequencies outside the descriptor or non-cutoff keys are
/// rejected rather than silently clipped.
pub fn filter_frequency_landmarks(key: &str) -> Result<Vec<FilterFrequencyLandmarkView>, String> {
    FILTER_FREQUENCY_LANDMARKS
        .into_iter()
        .map(|(hz, major)| {
            let x = filter_cutoff_axis_x_at_hz(key, hz)?;
            Ok(FilterFrequencyLandmarkView {
                hz,
                x: x as f32,
                label: ruler_frequency_label(hz),
                major,
                show_label: major,
            })
        })
        .collect()
}

/// Scale-invariant normalized horizontal travel across the frequency ruler.
/// `dx` and `width` must use the same unit. They may be logical points or any
/// consistently scaled host unit; the ratio is unchanged by host scale.
pub fn filter_frequency_axis_travel(dx: f32, width: f32) -> Result<f64, String> {
    if !dx.is_finite() || !width.is_finite() || width <= 0. {
        return Err("Forge frequency ruler travel requires finite input and positive width".into());
    }
    Ok(f64::from(dx / width))
}

fn frequency_ruler_view(
    cutoff_control: &ScalarControl,
    n: usize,
    bounds: LogicalRect,
    direct_manipulation_enabled: bool,
) -> Result<FilterFrequencyRulerView, String> {
    let key = cutoff_control.key();
    let landmarks = filter_frequency_landmarks(key)?;
    let cutoff_hz = cutoff_control
        .plain()
        .ok_or_else(|| format!("Missing Forge cutoff conversion for {key}"))?;
    let cutoff_x = cutoff_control.normalized() as f32;
    let cutoff_text = cutoff_control.readout();
    let major_text = landmarks
        .iter()
        .filter(|landmark| landmark.show_label)
        .map(|landmark| landmark.label.as_str())
        .collect::<Vec<_>>()
        .join(", ");
    let disabled_reason = (!direct_manipulation_enabled).then(|| {
        "filter is off, so the frequency landmark cannot affect the current sound".to_owned()
    });
    let octave_normalized_step = 2_f64.ln()
        / (f64::from(cutoff_control.descriptor().max) / f64::from(cutoff_control.descriptor().min))
            .ln();
    let inspection = frequency_inspection(
        cutoff_hz,
        direct_manipulation_enabled,
        disabled_reason.as_deref(),
    );
    Ok(FilterFrequencyRulerView {
        key: key.to_owned(),
        bounds,
        landmarks,
        cutoff_x,
        cutoff_hz,
        cutoff_text: cutoff_text.clone(),
        inspection: inspection.clone(),
        octave_step: FILTER_FREQUENCY_OCTAVE_STEP,
        semitone_step: FILTER_FREQUENCY_SEMITONE_STEP,
        cent_step: FILTER_FREQUENCY_CENT_STEP,
        octave_normalized_step,
        semitone_normalized_step: octave_normalized_step / 12.,
        cent_normalized_step: octave_normalized_step / 1200.,
        editable: direct_manipulation_enabled,
        disabled_reason,
        accessibility_label: format!("Filter {n} cutoff frequency ruler landmark"),
        accessibility_value: format!(
            "Cutoff {cutoff_text} at {:.1}% of the logarithmic frequency axis. Labeled landmarks: {major_text}. {}",
            cutoff_x * 100.,
            inspection.accessibility_text,
        ),
        accessibility_help: "Drag horizontally across the logarithmic ruler to edit cutoff. Keyboard pitch steps move by semitones, shifted pitch steps move by octaves, and exact musical intervals preserve the starting cents offset. Fine-cent commands move one cent. Pitch steps refuse endpoint overflow instead of clamping; continuous movement saturates exactly at the descriptor endpoints, and cancellation restores the opening value.".into(),
        focus_order: 6,
    })
}

/// Validity of the rollback information captured by one frequency-ruler edit.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum FilterFrequencyRollbackStatus {
    /// The draft still contains the scalar state tracked by the gesture.
    Active,
    /// A newer host replacement or target change superseded the gesture. Any
    /// further input, commit or cancellation rejects instead of overwriting it.
    Stale,
}

/// Serializable rollback state for one cutoff frequency-ruler gesture.
///
/// The opening wire and explicit-entry representation are captured exactly.
/// In particular, an absent opening override means rollback removes the
/// gesture's override instead of materializing the descriptor default. Hosts
/// own focus routing; both focus escape and explicit cancellation route to the
/// same scalar-transaction restoration. Incoming replacement of the cutoff
/// state makes the gesture stale and is never rolled back over.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyRollbackState {
    pub key: String,
    pub status: FilterFrequencyRollbackStatus,
    pub status_reason: Option<String>,
    pub opening_wire: Value,
    pub opening_override: Option<Value>,
    pub opening_normalized: f64,
    pub opening_hz: f64,
    pub opening_text: String,
    pub current_wire: Option<Value>,
    pub current_override: Option<Value>,
    pub current_normalized: Option<f64>,
    pub current_hz: Option<f64>,
    pub current_text: Option<String>,
    pub wire_changed: Option<bool>,
    pub representation_changed: Option<bool>,
    pub commit_would_change: Option<bool>,
    pub cancel_would_restore: Option<bool>,
    pub focus_escape_is_host_cancellation: bool,
    pub incoming_host_replacement_invalidates: bool,
    pub accessibility_text: String,
}

/// One editable frequency-ruler gesture. Direct pointer movement adds
/// normalized axis travel to the opening wire position without a physical-Hz
/// round-trip. Octave and cent commands are ratio edits in physical frequency
/// and clamp at the exact descriptor endpoints. Cancellation delegates to the
/// scalar transaction and therefore restores the exact opening representation.
#[derive(Clone, Debug)]
pub struct FilterFrequencyEdit {
    transaction: ScalarTransaction,
    baseline_x: f64,
}

impl FilterFrequencyEdit {
    pub fn begin(draft: &Draft, n: usize) -> Option<Self> {
        if draft.value(&format!("filter{n}.mode"))?.as_str()? == "off" {
            return None;
        }
        let keys = FilterKeys::for_filter(n)?;
        let transaction = ScalarTransaction::begin(draft, keys.cutoff)?;
        let baseline_x = transaction.control().normalized();
        Some(Self {
            transaction,
            baseline_x,
        })
    }

    /// Apply cumulative normalized horizontal ruler travel measured from the
    /// beginning of this gesture. Hosts obtain the travel with
    /// [`filter_frequency_axis_travel`] after converting input into one
    /// consistent logical or scaled unit.
    pub fn drag_axis(&mut self, draft: &mut Draft, travel: f64) -> Result<bool, String> {
        if !travel.is_finite() {
            return Err("Forge frequency ruler travel must be finite".into());
        }
        self.transaction
            .change(draft, Gesture::SetPosition(self.baseline_x + travel))
    }

    /// Move by a signed number of octaves from the current value, clamping at
    /// exact descriptor endpoints when the interval would leave the range.
    pub fn move_octaves(&mut self, draft: &mut Draft, octaves: f64) -> Result<bool, String> {
        if !octaves.is_finite() {
            return Err("Forge frequency octave move must be finite".into());
        }
        let control = self.transaction.control();
        let descriptor = control.descriptor();
        let current = control
            .plain()
            .ok_or_else(|| format!("Missing Forge cutoff conversion for {}", control.key()))?;
        let minimum = f64::from(descriptor.min);
        let maximum = f64::from(descriptor.max);
        let target = if octaves >= (maximum / current).log2() {
            maximum
        } else if octaves <= (minimum / current).log2() {
            minimum
        } else {
            current * 2_f64.powf(octaves)
        };
        self.transaction.change(draft, Gesture::SetPlain(target))
    }

    /// Move by a signed number of cents from the current value, clamping at
    /// exact descriptor endpoints when the interval would leave the range.
    pub fn move_cents(&mut self, draft: &mut Draft, cents: f64) -> Result<bool, String> {
        if !cents.is_finite() {
            return Err("Forge frequency cent move must be finite".into());
        }
        self.move_octaves(draft, cents / 1200.)
    }

    /// Move by a signed whole number of strict musical pitch steps in
    /// normalized logarithmic axis space. Because the move is additive on the
    /// canonical axis, exact semitone and octave intervals preserve the
    /// starting cents offset and do not round through physical Hz. If the
    /// resulting position would pass either descriptor endpoint, the step
    /// rejects before mutation instead of clamping into a different cents
    /// offset. A step that lands exactly on an endpoint is accepted.
    pub fn step_pitch(
        &mut self,
        draft: &mut Draft,
        unit: FilterFrequencyPitchStepUnit,
        steps: i32,
    ) -> Result<bool, String> {
        self.transaction.validate(draft)?;
        let control = self.transaction.control();
        let descriptor = control.descriptor();
        let octave_normalized_step =
            2_f64.ln() / (f64::from(descriptor.max) / f64::from(descriptor.min)).ln();
        let steps_per_octave = match unit {
            FilterFrequencyPitchStepUnit::Semitone => 12.,
            FilterFrequencyPitchStepUnit::Octave => 1.,
        };
        let delta = octave_normalized_step * f64::from(steps) / steps_per_octave;
        let target = control.normalized() + delta;
        if !(0. ..=1.).contains(&target) {
            let upper = delta.is_sign_positive();
            let endpoint_wire = wire(descriptor, if upper { 1. } else { 0. });
            let endpoint_text = readout(descriptor, &endpoint_wire);
            let endpoint = if upper { "upper" } else { "lower" };
            let unit_text = match (unit, steps == 1 || steps == -1) {
                (FilterFrequencyPitchStepUnit::Semitone, true) => "semitone",
                (FilterFrequencyPitchStepUnit::Semitone, false) => "semitones",
                (FilterFrequencyPitchStepUnit::Octave, true) => "octave",
                (FilterFrequencyPitchStepUnit::Octave, false) => "octaves",
            };
            return Err(format!(
                "Forge {} pitch step by {steps} {unit_text} would pass the {endpoint} endpoint at {endpoint_text}; refusal is nonmutating",
                control.key()
            ));
        }
        self.transaction.change(draft, Gesture::SetPosition(target))
    }

    /// Strict signed whole-semitone pitch step.
    pub fn step_semitones(&mut self, draft: &mut Draft, steps: i32) -> Result<bool, String> {
        self.step_pitch(draft, FilterFrequencyPitchStepUnit::Semitone, steps)
    }

    /// Strict signed whole-octave pitch step.
    pub fn step_octaves(&mut self, draft: &mut Draft, steps: i32) -> Result<bool, String> {
        self.step_pitch(draft, FilterFrequencyPitchStepUnit::Octave, steps)
    }

    /// Inspect the exact rollback state without mutating the draft. The state
    /// is serializable so hosts can compare their native focus/input plumbing
    /// against the shared vectors without serializing the whole patch.
    pub fn rollback_state(&self, draft: &Draft) -> Result<FilterFrequencyRollbackState, String> {
        let key = self.transaction.control().key();
        let opening_wire = self.transaction.baseline().clone();
        let opening_override = self.transaction.baseline_override().cloned();
        let opening_normalized = self.transaction.baseline_normalized();
        let opening_hz = filter_cutoff_hz_at_axis_x(key, opening_normalized)?;
        let opening_text = readout(self.transaction.control().descriptor(), &opening_wire);
        let validation = self.transaction.validate(draft);
        let active = validation.is_ok();
        let current_control = ScalarControl::bind(draft, key);
        let current_override = draft.patch()["set"]
            .as_object()
            .and_then(|set| set.get(key).cloned());
        let current_wire = current_control
            .as_ref()
            .map(|control| control.value().clone());
        let current_normalized = current_control.as_ref().map(ScalarControl::normalized);
        let current_hz = current_control.as_ref().and_then(|control| control.plain());
        let current_text = current_control.as_ref().map(ScalarControl::readout);
        let wire_changed = current_control
            .as_ref()
            .map(|control| control.value() != &opening_wire);
        let representation_changed = current_control
            .as_ref()
            .map(|_| current_override != opening_override);
        let commit_would_change = if active { wire_changed } else { None };
        let cancel_would_restore = if active { representation_changed } else { None };
        let status_reason = validation.err();
        let current_spoken = current_text.as_deref().unwrap_or("unavailable");
        let accessibility_text = if active {
            let commit_text = match commit_would_change {
                Some(true) => "commit would keep a changed cutoff",
                Some(false) => "commit would be a no-op",
                None => "commit validity is unavailable",
            };
            let cancel_text = match cancel_would_restore {
                Some(true) => {
                    "cancellation or host-routed focus escape would restore the opening representation exactly"
                }
                Some(false) => {
                    "cancellation or host-routed focus escape would leave the already exact opening representation unchanged"
                }
                None => "cancellation validity is unavailable",
            };
            format!(
                "Cutoff rollback is active. The opening value is {opening_text}; the current value is {current_spoken}. {}. {}.",
                commit_text, cancel_text
            )
        } else {
            format!(
                "Cutoff rollback is stale: {}. The opening value is {opening_text}; the newer host value is {current_spoken}. Further input, commit and cancellation reject rather than overwriting it.",
                status_reason
                    .as_deref()
                    .unwrap_or("the host replaced the cutoff state")
            )
        };
        Ok(FilterFrequencyRollbackState {
            key: key.to_owned(),
            status: if active {
                FilterFrequencyRollbackStatus::Active
            } else {
                FilterFrequencyRollbackStatus::Stale
            },
            status_reason,
            opening_wire,
            opening_override,
            opening_normalized,
            opening_hz,
            opening_text,
            current_wire,
            current_override,
            current_normalized,
            current_hz,
            current_text,
            wire_changed,
            representation_changed,
            commit_would_change,
            cancel_would_restore,
            focus_escape_is_host_cancellation: true,
            incoming_host_replacement_invalidates: true,
            accessibility_text,
        })
    }

    /// Host-routed focus escape uses the same exact rollback as explicit
    /// cancellation. The host remains responsible for noticing focus loss or
    /// the platform cancellation key and for not routing a later stale gesture.
    pub fn focus_escape(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.cancel(draft)
    }

    pub fn commit(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.transaction.commit(draft)
    }

    pub fn cancel(self, draft: &mut Draft) -> Result<ScalarGestureEnd, String> {
        self.transaction.cancel(draft)
    }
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
    pub frequency_ruler: FilterFrequencyRulerView,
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

fn frequency_text(n: usize, x: f32) -> String {
    let Some(key) = FilterKeys::for_filter(n).map(|keys| keys.cutoff) else {
        return "outside response axis".into();
    };
    let Ok(hz) = filter_cutoff_hz_at_axis_x(key, f64::from(x)) else {
        return "outside response axis".into();
    };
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
        cutoff_control.clone(),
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
        let where_text = curve
            .peak_x
            .map(|x| frequency_text(n, x))
            .unwrap_or_default();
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
    let frequency_ruler = frequency_ruler_view(
        &cutoff_control,
        n,
        frame.axis_bounds,
        direct_manipulation_enabled,
    )?;
    Ok(FilterResponseSectionView {
        number: n,
        title: format!("{} / RESPONSE", section.title().to_ascii_uppercase()),
        status_text,
        gain_text,
        axis_text: "20 Hz – 20 kHz · editable cutoff landmark · ±36 dB · canonical small-signal response at 48 kHz".into(),
        accessibility_status,
        frame,
        preview,
        frequency_ruler,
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

/// Rejection for a target second-cutoff derivation that cannot be represented
/// in the canonical filter range. Out-of-range results are never clamped:
/// the requested signed interval either produces an in-range target or the
/// edit does not exist.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterMatchRejection {
    pub reason: String,
}

/// Read-only derivation of a target second filter cutoff from the first
/// filter cutoff and a signed pitch interval in semitones. Fractional
/// semitones (cents) are preserved exactly in the ideal result; the canonical
/// result is the same frequency after the normalized-wire roundtrip the patch
/// would store, with the roundtrip error reported in cents. The admissible
/// interval is bounded in both directions by the canonical 20 Hz–20 kHz
/// range, inclusive at the endpoints.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterMatchView {
    pub first_hz: f64,
    pub requested_semitones: f64,
    pub target_hz: Option<f64>,
    pub canonical_target_hz: Option<f64>,
    pub roundtrip_cent_error: Option<f64>,
    pub admissible_min_semitones: f64,
    pub admissible_max_semitones: f64,
    pub rejected: bool,
    pub rejection_reason: Option<String>,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Pure derivation: target cutoff for `first_hz` shifted by a signed pitch
/// interval in semitones, bounded by the canonical range in both directions.
/// Endpoints are inclusive; anything outside is rejected rather than clamped.
pub fn filter_match_target_hz(first_hz: f64, semitones: f64) -> Result<f64, FilterMatchRejection> {
    if !first_hz.is_finite() || !(FILTER_CUTOFF_MIN_HZ..=FILTER_CUTOFF_MAX_HZ).contains(&first_hz) {
        return Err(FilterMatchRejection {
            reason: format!(
                "first cutoff {first_hz} Hz is outside the canonical {FILTER_CUTOFF_MIN_HZ}..{FILTER_CUTOFF_MAX_HZ} Hz range"
            ),
        });
    }
    if !semitones.is_finite() {
        return Err(FilterMatchRejection {
            reason: "pitch interval is not finite".into(),
        });
    }
    let (min_st, max_st) = filter_match_admissible_interval(first_hz);
    if semitones < min_st || semitones > max_st {
        return Err(FilterMatchRejection {
            reason: format!(
                "requested interval {semitones:+.2} st is unrepresentable: admissible range is {min_st:+.2}..{max_st:+.2} st for a {first_hz} Hz first cutoff; the target is never clamped"
            ),
        });
    }
    Ok(first_hz * 2_f64.powf(semitones / 12.))
}

/// Inclusive admissible signed semitone interval for a first cutoff, bounded
/// in both directions by the canonical frequency range.
pub fn filter_match_admissible_interval(first_hz: f64) -> (f64, f64) {
    (
        12. * (FILTER_CUTOFF_MIN_HZ / first_hz).log2(),
        12. * (FILTER_CUTOFF_MAX_HZ / first_hz).log2(),
    )
}

/// Read-only view deriving the target second cutoff from the draft's filter1
/// cutoff and a signed pitch interval. The canonical target is roundtripped
/// through the normalized cutoff wire exactly as a commit would store it, and
/// the cent error between requested and canonical intervals is reported
/// without hiding representation error.
pub fn filter_match_view(
    draft: &Draft,
    semitones: f64,
    bounds: super::control::LogicalRect,
) -> Result<FilterMatchView, String> {
    let control = super::control::ScalarControl::bind(draft, "filter1.cutoff")
        .ok_or("Missing Forge control filter1.cutoff")?;
    let first_hz = control
        .plain()
        .ok_or("Missing Forge cutoff conversion for filter1.cutoff")?;
    let (min_st, max_st) = filter_match_admissible_interval(first_hz);
    let outcome = filter_match_target_hz(first_hz, semitones);
    let rejected = outcome.is_err();
    let (target_hz, canonical_target_hz, roundtrip_cent_error, rejection_reason) = match outcome {
        Ok(target) => {
            // Roundtrip through the canonical normalized wire exactly as a
            // patch commit would store it: x = ln(f/20)/ln(1000), and back.
            let wire = (target / FILTER_CUTOFF_MIN_HZ).ln() / 1000_f64.ln();
            let canonical = 20. * 1000_f64.powf(wire);
            let canonical_interval = 12. * (canonical / first_hz).log2();
            let cent_error = (canonical_interval - semitones) * 100.;
            (Some(target), Some(canonical), Some(cent_error), None)
        }
        Err(rejection) => (None, None, None, Some(rejection.reason)),
    };
    let text = match (target_hz, &rejection_reason) {
        (Some(target), _) => format!(
            "{first_hz:.2} Hz {semitones:+.2} st → {target:.2} Hz (canonical {canonical_target_hz:.10} Hz, roundtrip {roundtrip_cent_error:+.9} ct; admissible {min_st:+.2}..{max_st:+.2} st)",
            canonical_target_hz = canonical_target_hz.unwrap_or(0.),
            roundtrip_cent_error = roundtrip_cent_error.unwrap_or(0.)
        ),
        (None, Some(reason)) => format!("rejected · {reason}"),
        (None, None) => "unavailable".into(),
    };
    let accessibility_text = match (target_hz, &rejection_reason) {
        (Some(target), _) => format!(
            "A signed pitch interval of {semitones:+.2} semitones above the first cutoff of {first_hz:.2} Hertz targets {target:.2} Hertz for the second filter. The canonical stored value reproduces the interval within {roundtrip_cent_error:+.9} cents. The admissible interval is bounded in both directions: {min_st:+.2} to {max_st:+.2} semitones.",
            roundtrip_cent_error = roundtrip_cent_error.unwrap_or(0.)
        ),
        (None, Some(reason)) => format!("Target second cutoff rejected: {reason}."),
        (None, None) => "Target second cutoff unavailable.".into(),
    };
    Ok(FilterMatchView {
        first_hz,
        requested_semitones: semitones,
        target_hz,
        canonical_target_hz,
        roundtrip_cent_error,
        admissible_min_semitones: min_st,
        admissible_max_semitones: max_st,
        rejected,
        rejection_reason,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral cascade and negative-feedback readout for one filter.
///
/// Canonical engine semantics, never approximated: cascade inserts a second
/// state-variable section in series after the first — the second section
/// processes the first section's output with the same mode — but only for
/// the state-variable modes (low, band, high, notch, peak). Comb, ladder and
/// formant use dedicated algorithms where cascade is inert, and `off`
/// bypasses entirely; the readout discloses inert state honestly rather than
/// implying a doubled slope that does not exist. Negative feedback applies
/// only to the comb mode, where it inverts the feedback sign; it is inert in
/// every other mode.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterCascadeView {
    pub filter: usize,
    pub mode: String,
    pub cascade: bool,
    pub negative: bool,
    /// Cascade actually shapes the sound: SVF modes only.
    pub cascade_active: bool,
    /// Negative feedback actually shapes the sound: comb mode only.
    pub negative_active: bool,
    pub bypassed: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only cascade/negative readout exact across all mode combinations.
pub fn filter_cascade_view(
    draft: &Draft,
    filter: usize,
    bounds: super::control::LogicalRect,
) -> Result<FilterCascadeView, String> {
    let prefix = format!("filter{filter}");
    if !(1..=2).contains(&filter) {
        return Err("Forge cascade view missing filter".into());
    }
    let mode = draft.patch()["set"][format!("{prefix}.mode")]
        .as_str()
        .unwrap_or(if filter == 1 { "low" } else { "off" })
        .to_owned();
    // Boolean choice wires are canonical "true"/"false" strings; tolerate
    // the JSON boolean form as well rather than guessing.
    let wire_bool = |key: String, default: bool| match &draft.patch()["set"][&key] {
        serde_json::Value::Bool(value) => *value,
        serde_json::Value::String(name) => name == "true",
        _ => default,
    };
    let cascade = wire_bool(format!("{prefix}.cascade"), false);
    let negative = wire_bool(format!("{prefix}.negative"), false);
    let svf = matches!(mode.as_str(), "low" | "band" | "high" | "notch" | "peak");
    let bypassed = mode == "off";
    let cascade_active = cascade && svf;
    let negative_active = negative && mode == "comb";

    let cascade_text = if !cascade {
        "cascade off".to_owned()
    } else if cascade_active {
        // Series ordering stated exactly: second section after the first,
        // same mode — 24 dB/oct for low/high-pass.
        "cascade on · second section in series after the first".to_owned()
    } else {
        format!("cascade on · inert in {mode} mode")
    };
    let negative_text = if !negative {
        "negative off".to_owned()
    } else if negative_active {
        "negative on · comb feedback inverted".to_owned()
    } else {
        format!("negative on · inert in {mode} mode")
    };
    let bypass_text = if bypassed { " · bypassed" } else { "" };
    let text = format!("filter{filter} · {mode} · {cascade_text} · {negative_text}{bypass_text}");

    let accessibility_text = {
        let cascade_spoken = if !cascade {
            "Cascade is off: one filter section.".to_owned()
        } else if cascade_active {
            format!(
                "Cascade is on: a second state-variable section processes the output of the first in series, both in {mode} mode, doubling the slope."
            )
        } else {
            format!(
                "Cascade is on but inert: {mode} mode does not use the cascaded sections, so the slope is unchanged."
            )
        };
        let negative_spoken = if !negative {
            "Negative feedback is off.".to_owned()
        } else if negative_active {
            "Negative feedback is on: the comb feedback is inverted.".to_owned()
        } else {
            format!("Negative feedback is on but inert in {mode} mode.")
        };
        let bypass_spoken = if bypassed {
            " The filter is bypassed."
        } else {
            ""
        };
        format!(
            "Filter {filter} is in {mode} mode. {cascade_spoken} {negative_spoken}{bypass_spoken}"
        )
    };
    Ok(FilterCascadeView {
        filter,
        mode,
        cascade,
        negative,
        cascade_active,
        negative_active,
        bypassed,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral vowel formant presentation for one filter.
///
/// Canonical engine semantics: the vowel wire sweeps the Peterson & Barney
/// five-vowel table exactly — position 4 × vowel indexes the table with
/// linear interpolation, so 0.0 is exactly the first vowel, 1.0 exactly the
/// last, and 0.25/0.5/0.75 exactly the interior vowels. The interpolation
/// order is hod, head, heed, hawed, who'd (canonical fixed table order); the
/// presentation names the active pair and exact blend without approximation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterVowelView {
    pub filter: usize,
    /// Exact physical vowel value 0..=1.
    pub vowel: f64,
    /// Table position 4 × vowel, exact f64.
    pub position: f64,
    /// Base vowel index as the engine computes it: `min(3)` clamp applied.
    pub base_index: usize,
    pub base_name: &'static str,
    pub next_name: &'static str,
    /// Exact blend toward the next vowel; zero at exact vowel positions.
    pub blend: f64,
    /// True when the value lands exactly on a table vowel.
    pub exact_vowel: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Canonical fixed vowel table order (Peterson & Barney men).
pub const VOWEL_NAMES: [&str; 5] = ["hod", "head", "heed", "hawed", "who'd"];

/// Read-only vowel presentation exact across the canonical range.
pub fn filter_vowel_view(
    draft: &Draft,
    filter: usize,
    bounds: super::control::LogicalRect,
) -> Result<FilterVowelView, String> {
    if !(1..=2).contains(&filter) {
        return Err("Forge vowel view missing filter".into());
    }
    let key = format!("filter{filter}.vowel");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge vowel view missing control")?;
    let vowel = control.plain().ok_or("Forge vowel missing conversion")?;
    // Canonical engine interpolation, f64-exact mirror of the f32 DSP table
    // lookup: position 4 × vowel, base index min(3), blend = position − base.
    let position = 4. * vowel;
    let raw_base = (position as usize).min(3);
    let raw_blend = position - raw_base as f64;
    // Blend exactly 1.0 interpolates fully onto the next vowel — linear
    // interpolation at 1.0 is bit-exact the next vowel's formants — so the
    // presentation normalizes it onto that vowel with zero blend (this is
    // how the endpoint 1.0 lands exactly on who'd).
    let (base_index, blend) = if raw_blend == 1.0 {
        (raw_base + 1, 0.)
    } else {
        (raw_base, raw_blend)
    };
    let exact_vowel = blend == 0.;
    let base_name = VOWEL_NAMES[base_index];
    let next_name = VOWEL_NAMES[(base_index + 1).min(4)];
    let text = if exact_vowel {
        format!("filter{filter} vowel · {vowel} · exactly {base_name}")
    } else {
        format!("filter{filter} vowel · {vowel} · {base_name} → {next_name} blend {blend}")
    };
    let accessibility_text = if exact_vowel {
        format!("Filter {filter} vowel is exactly {base_name} at canonical value {vowel}.")
    } else {
        format!(
            "Filter {filter} vowel morphs from {base_name} toward {next_name} with exact blend {blend} at canonical value {vowel}."
        )
    };
    Ok(FilterVowelView {
        filter,
        vowel,
        position,
        base_index,
        base_name,
        next_name,
        blend,
        exact_vowel,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral filter drive gain-staging readout. Canonical engine
/// semantics: exactly 0 dB bypasses the gain multiplication entirely — no
/// gain is applied — while any nonzero drive applies exactly
/// `10^(db/20)` linear gain before saturation. The readout states exact
/// linear gain and headroom relative to the canonical 36 dB maximum
/// without approximation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterDriveStagingView {
    pub filter: usize,
    /// Exact drive in dB 0..=36.
    pub db: f64,
    /// Exact linear gain factor 10^(db/20); exactly 1.0 at zero drive.
    pub linear_gain: f64,
    /// Exact dB headroom remaining to the canonical maximum.
    pub headroom_db: f64,
    /// True only at exactly 0 dB: the engine bypasses gain staging.
    pub bypassed: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only drive gain-staging readout exact in dB and linear gain.
pub fn filter_drive_staging_view(
    draft: &Draft,
    filter: usize,
    bounds: super::control::LogicalRect,
) -> Result<FilterDriveStagingView, String> {
    if !(1..=2).contains(&filter) {
        return Err("Forge drive staging missing filter".into());
    }
    let key = format!("filter{filter}.drive");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge drive staging missing control")?;
    let db = control
        .plain()
        .ok_or("Forge drive staging missing conversion")?;
    let linear_gain = 10_f64.powf(db / 20.);
    let headroom_db = 36. - db;
    let bypassed = db == 0.;
    let implicit = draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
    let state = if bypassed {
        "bypassed · no gain applied".to_owned()
    } else {
        format!("gain ×{linear_gain}")
    };
    let text = format!("filter{filter} drive · {db} dB · {state} · {headroom_db} dB below maximum");
    let accessibility_text = if bypassed {
        format!(
            "Filter {filter} drive is exactly zero dB: gain staging is bypassed and the input reaches saturation unamplified. {headroom_db} dB of drive headroom remains to the canonical 36 dB maximum."
        )
    } else {
        format!(
            "Filter {filter} drive applies exactly {db} dB of gain, a linear factor of {linear_gain}, before saturation. {headroom_db} dB of headroom remains to the canonical 36 dB maximum."
        )
    };
    Ok(FilterDriveStagingView {
        filter,
        db,
        linear_gain,
        headroom_db,
        bypassed,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral filter routing presentation. Critical honesty constraint:
/// the canonical registry defines `routing` with choices serial/parallel,
/// but the canonical DSP never reads it — no code path in `rizz-dsp`
/// consumes the routing value, so the selection is inert and changing it
/// does not alter the sound. Presentation must say exactly that rather than
/// describing serial or parallel topology consequences that do not exist.
/// If the engine later implements routing this contract must be revised;
/// until then, implying an audible topology change is a simulated control.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterRoutingView {
    pub routing: String,
    /// Always true in the canonical engine: the routing selection is
    /// registered but never consumed by the DSP, so it is inert.
    pub inert: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only filter routing presentation honest about engine inertness.
pub fn filter_routing_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<FilterRoutingView, String> {
    let control = super::control::ScalarControl::bind(draft, "routing")
        .ok_or("Forge routing missing control")?;
    let routing = control
        .value()
        .as_str()
        .ok_or("Forge routing missing value")?
        .to_owned();
    let implicit =
        draft.patch()["set"].get("routing").is_none() || draft.patch()["set"]["routing"].is_null();
    let text = format!("filter routing · {routing} · inert · no audible effect");
    let accessibility_text = format!(
        "Filter routing is set to {routing}, but this control currently has no audible effect: the canonical Forge engine does not implement routing-dependent filter topology, so serial and parallel sound identical."
    );
    Ok(FilterRoutingView {
        routing,
        inert: true,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral filter drive-versus-output distinction readout. Canonical
/// truth: `filterN.drive` is pre-saturation gain staging applied before the
/// filter's saturation stage, and the canonical registry defines NO
/// post-filter level or mix parameter — there is no control that scales the
/// filter's output after processing. Presentation must never conflate drive
/// with output level and must state the absence of a post-filter control
/// rather than implying one exists.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterDriveMixView {
    pub filter: usize,
    pub drive_db: f64,
    /// Always true: drive is applied before saturation, not after.
    pub pre_saturation: bool,
    /// Always true in the canonical registry: no post-filter level exists.
    pub post_filter_level_absent: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only drive/output distinction exact per filter.
pub fn filter_drive_mix_view(
    draft: &Draft,
    filter: usize,
    bounds: super::control::LogicalRect,
) -> Result<FilterDriveMixView, String> {
    if !(1..=2).contains(&filter) {
        return Err("Forge drive mix missing filter".into());
    }
    let key = format!("filter{filter}.drive");
    let control = super::control::ScalarControl::bind(draft, &key)
        .ok_or("Forge drive mix missing control")?;
    let drive_db = control
        .plain()
        .ok_or("Forge drive mix missing conversion")?;
    // Registry truth check: any post-filter level parameter would surface as
    // a filterN output/level/mix descriptor; none exist canonically.
    let prefix = format!("filter{filter}.");
    let post_filter_level_absent = rizz_dsp::forge::params::DESCRIPTORS
        .iter()
        .all(|descriptor| {
            !(descriptor.key.starts_with(&prefix)
                && (descriptor.key.contains("level")
                    || descriptor.key.contains("output")
                    || descriptor.key.contains("mix")))
        });
    let text = format!(
        "filter{filter} drive · {drive_db} dB pre-saturation · no post-filter level control"
    );
    let accessibility_text = format!(
        "Filter {filter} drive of {drive_db} dB is pre-saturation gain staging applied before the filter saturates, not an output level. The canonical Forge registry defines no post-filter level or mix control, so this drive must not be read as loudness compensation."
    );
    Ok(FilterDriveMixView {
        filter,
        drive_db,
        pre_saturation: true,
        post_filter_level_absent,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral filter resonance pairing readout. Canonical ratio units
/// 0..=1 per filter, independent across the two filters. Exactly zero
/// resonance means no emphasis at the cutoff; presentation states the
/// absence honestly rather than implying a fixed baseline resonance.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResonancePairView {
    pub filter1_resonance: f64,
    pub filter2_resonance: f64,
    pub filter1_zero: bool,
    pub filter2_zero: bool,
    pub implicit: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only resonance pairing readout exact in canonical ratio units.
pub fn filter_resonance_pair_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<FilterResonancePairView, String> {
    let read = |filter: usize| -> Result<(f64, bool), String> {
        let key = format!("filter{filter}.resonance");
        let control = super::control::ScalarControl::bind(draft, &key)
            .ok_or("Forge resonance pair missing control")?;
        let plain = control
            .plain()
            .ok_or("Forge resonance pair missing conversion")?;
        let implicit =
            draft.patch()["set"].get(&key).is_none() || draft.patch()["set"][&key].is_null();
        Ok((plain, implicit))
    };
    let (first, first_implicit) = read(1)?;
    let (second, second_implicit) = read(2)?;
    let implicit = first_implicit && second_implicit;
    let text = format!("resonance · filter1 {first} filter2 {second}");
    let mut zero_parts = Vec::new();
    if first == 0. {
        zero_parts.push("filter one has zero resonance, so its cutoff is not emphasized");
    }
    if second == 0. {
        zero_parts.push("filter two has zero resonance, so its cutoff is not emphasized");
    }
    let accessibility_text = if zero_parts.is_empty() {
        format!("Filter resonance is {first} for filter one and {second} for filter two.")
    } else {
        format!("{}.", zero_parts.join("; "))
    };
    Ok(FilterResonancePairView {
        filter1_resonance: first,
        filter2_resonance: second,
        filter1_zero: first == 0.,
        filter2_zero: second == 0.,
        implicit,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral drive saturation onset presentation. Canonical DSP: the
/// filter input is clamped to ±16, scaled by `10^(drive_db/20)` and passed
/// through `tanh` in every state including zero drive — there is no hard
/// saturation knee and no zero-drive bypass of the tanh itself. At zero
/// drive the gain is exactly 1.0 but full-scale input still reads
/// tanh(1) ≈ 0.762, a real deviation from linear. Presentation states the
/// exact linear-region deviation rather than inventing a threshold.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DriveSaturationView {
    pub key: String,
    pub drive_db: f64,
    /// Exact linear gain `10^(db/20)`; exactly 1.0 at zero drive.
    pub gain: f64,
    /// tanh output at full-scale unity input after gain: the honest measure
    /// of saturation at nominal level.
    pub full_scale_output: f64,
    /// No hard knee exists: tanh is nonlinear at every nonzero input.
    pub hard_knee_absent: bool,
    /// True at zero drive: gain exactly 1, but tanh is NOT bypassed.
    pub zero_drive_tanh_active: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only drive saturation onset presentation exact per canonical DSP.
pub fn drive_saturation_view(
    draft: &Draft,
    filter: u8,
    bounds: super::control::LogicalRect,
) -> Result<DriveSaturationView, String> {
    if !(1..=2).contains(&filter) {
        return Err(format!("unknown filter {filter}"));
    }
    let key = format!("filter{filter}.drive");
    let drive_db = super::control::ScalarControl::bind(draft, &key)
        .and_then(|control| control.plain())
        .unwrap_or(0.)
        .clamp(0., 36.);
    let gain = if drive_db == 0. {
        1.
    } else {
        10_f64.powf(drive_db / 20.)
    };
    let full_scale_output = gain.tanh();
    let hard_knee_absent = true;
    let zero_drive_tanh_active = drive_db == 0.;
    let text = format!("drive saturation · {drive_db:.1} dB · {gain:.2}×");
    let accessibility_text = if zero_drive_tanh_active {
        format!(
            "Drive is zero: the gain is exactly unity, but the canonical saturator is tanh with no hard knee and is never bypassed — full-scale input still reads {:.3}, so loud signals saturate even at zero drive.",
            full_scale_output
        )
    } else {
        format!(
            "Drive {drive_db:.1} dB scales input exactly {gain:.2} times before tanh. There is no hard saturation threshold: tanh bends every nonzero input, with full-scale input reading {:.3}.",
            full_scale_output
        )
    };
    Ok(DriveSaturationView {
        key,
        drive_db,
        gain,
        full_scale_output,
        hard_knee_absent,
        zero_drive_tanh_active,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral cascade slope consequence readout. Canonical DSP: cascade
/// mode runs the filter sections in series, doubling the low/high pass
/// slope from 12 to 24 dB per octave. Comb, ladder and formant families do
/// not cascade — cascade is inert there and presentation must say so
/// rather than implying a doubled slope that does not exist.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterCascadeSlopeView {
    pub filter: u8,
    pub mode: String,
    pub cascade: bool,
    /// Exact slope in dB per octave when cascade is active; the base 12
    /// otherwise. None when the mode family does not cascade.
    pub slope_db_per_octave: Option<f64>,
    /// True for comb/ladder/formant families where cascade is inert.
    pub inert: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only cascade slope consequence exact per canonical DSP.
pub fn filter_cascade_slope_view(
    draft: &Draft,
    filter: u8,
    bounds: super::control::LogicalRect,
) -> Result<FilterCascadeSlopeView, String> {
    if !(1..=2).contains(&filter) {
        return Err(format!("unknown filter {filter}"));
    }
    let mode = super::control::ScalarControl::bind(draft, &format!("filter{filter}.mode"))
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "low".to_owned());
    let cascade = super::control::ScalarControl::bind(draft, &format!("filter{filter}.cascade"))
        .and_then(|control| control.value().as_bool())
        .unwrap_or(false);
    // Canonical cascade runs a second identical section in series for the
    // SVF family only. Low/high slopes double 12 to 24 dB per octave; band
    // doubles 6 to 12 per side; notch/peak double order without a simple
    // slope figure; off/ladder/comb/formant do not cascade at all.
    let inert = matches!(mode.as_str(), "off" | "ladder" | "comb" | "formant");
    let slope_db_per_octave = match mode.as_str() {
        "low" | "high" => Some(if cascade { 24. } else { 12. }),
        "band" => Some(if cascade { 12. } else { 6. }),
        _ => None,
    };
    let text = match slope_db_per_octave {
        Some(slope) => format!("cascade · {slope:.0} dB/oct"),
        None => format!("cascade inert in {mode}"),
    };
    let accessibility_text = if inert {
        format!(
            "Cascade has no audible effect in {mode} mode: off, ladder, comb and formant do not run cascaded sections, so no doubled slope exists."
        )
    } else if matches!(mode.as_str(), "notch" | "peak") {
        format!(
            "In {mode} mode cascade runs a second identical section in series, doubling the filter order; there is no single slope figure for this shape."
        )
    } else if cascade {
        format!(
            "Cascade is active in {mode} mode: the two filter sections run in series and the slope doubles exactly to {:.0} dB per octave{}.",
            slope_db_per_octave.unwrap_or(24.),
            if mode == "band" { " per side" } else { "" }
        )
    } else {
        format!(
            "Cascade is off in {mode} mode: the filter slope is the base {:.0} dB per octave{}.",
            slope_db_per_octave.unwrap_or(12.),
            if mode == "band" { " per side" } else { "" }
        )
    };
    Ok(FilterCascadeSlopeView {
        filter,
        mode,
        cascade,
        slope_db_per_octave,
        inert,
        text,
        accessibility_text,
        bounds,
    })
}

/// Host-neutral filter cutoff coupling visibility: both filter
/// frequencies exact in Hz with their ratio and octave separation.
/// Bypassed filters are disclosed as not participating.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CutoffCoupleView {
    pub filter1_hz: f64,
    pub filter2_hz: f64,
    /// Exact ratio filter2/filter1 when both active.
    pub ratio: Option<f64>,
    /// Exact octave separation, signed filter2 relative to filter1.
    pub octave_separation: Option<f64>,
    pub filter1_bypassed: bool,
    pub filter2_bypassed: bool,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: super::control::LogicalRect,
}

/// Read-only cutoff coupling exact per canonical frequencies.
pub fn cutoff_couple_view(
    draft: &Draft,
    bounds: super::control::LogicalRect,
) -> Result<CutoffCoupleView, String> {
    let read_hz = |key: &str| -> f64 {
        super::control::ScalarControl::bind(draft, key)
            .and_then(|control| control.plain())
            .unwrap_or(0.)
    };
    let filter1_hz = read_hz("filter1.cutoff");
    let filter2_hz = read_hz("filter2.cutoff");
    let mode1 = super::control::ScalarControl::bind(draft, "filter1.mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "low".to_owned());
    let mode2 = super::control::ScalarControl::bind(draft, "filter2.mode")
        .and_then(|control| control.value().as_str().map(str::to_owned))
        .unwrap_or_else(|| "off".to_owned());
    let filter1_bypassed = mode1 == "off";
    let filter2_bypassed = mode2 == "off";
    let both_active = !filter1_bypassed && !filter2_bypassed && filter1_hz > 0. && filter2_hz > 0.;
    let ratio = both_active.then_some(filter2_hz / filter1_hz);
    let octave_separation = both_active.then_some((filter2_hz / filter1_hz).log2());
    let text = match octave_separation {
        Some(octaves) => format!("cutoff coupling · {:.2} octaves apart", octaves.abs()),
        None => "cutoff coupling · single filter".to_owned(),
    };
    let accessibility_text = if filter1_bypassed && filter2_bypassed {
        "Both filters are off: no cutoff coupling exists.".to_owned()
    } else if !both_active {
        format!(
            "Only one filter is active (filter1 {}, filter2 {}): no coupling relationship exists.",
            if filter1_bypassed { "off" } else { "on" },
            if filter2_bypassed { "off" } else { "on" }
        )
    } else {
        format!(
            "Filter 1 at {} Hz and filter 2 at {} Hz sit exactly {:.2} octaves apart, ratio {:.4}.",
            super::control::precision_label(filter1_hz, 1),
            super::control::precision_label(filter2_hz, 1),
            octave_separation.unwrap_or(0.).abs(),
            ratio.unwrap_or(1.)
        )
    };
    Ok(CutoffCoupleView {
        filter1_hz,
        filter2_hz,
        ratio,
        octave_separation,
        filter1_bypassed,
        filter2_bypassed,
        text,
        accessibility_text,
        bounds,
    })
}
