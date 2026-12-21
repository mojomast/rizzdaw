//! Host-neutral pitch-bend display contract.
//!
//! Hosts own the physical pitch-bend input (MIDI wheel, touch strip, gestures)
//! and the actual pitch mapping; this shared display derives the canonical
//! presentation from a normalized input in `-1..=1` and the host's bend range
//! in semitones. Exact center (`0.0`, including negative zero) is the center
//! detent with no pitch offset. Semitone and cent decomposition reuses the
//! canonical signed pitch readout so a bent note reads identically wherever
//! pitch offsets appear. Nothing here synthesizes audio or mutates a patch.

use serde::Serialize;

use super::control::LogicalRect;
use super::pitch::pitch_readout;

/// Rejection for an unrepresentable bend display input.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BendRejection {
    pub reason: String,
}

/// Shared pitch-bend display. `semitone_offset` is the exact signed pitch
/// offset in semitones; `cents_offset` the same offset in cents. The
/// decomposition text comes from the canonical pitch readout, so fractional
/// cents are preserved exactly rather than quantized to whole semitones.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BendView {
    pub normalized: f64,
    pub range_semitones: f64,
    pub at_center_detent: bool,
    pub bending_up: bool,
    pub bending_down: bool,
    pub semitone_offset: f64,
    pub cents_offset: f64,
    pub offset_text: String,
    pub offset_accessibility_text: String,
    pub state_text: String,
    pub text: String,
    pub accessibility_text: String,
    pub bounds: LogicalRect,
}

/// Shared bend display for a normalized host input and the host's bend range
/// in semitones. Inputs outside `-1..=1` and non-positive or non-finite ranges
/// are rejected rather than clamped: a bend display that silently saturates
/// would misstate the performer's actual input.
pub fn bend_view(
    normalized: f64,
    range_semitones: f64,
    bounds: LogicalRect,
) -> Result<BendView, BendRejection> {
    if !normalized.is_finite() {
        return Err(BendRejection {
            reason: "normalized bend input is not finite".into(),
        });
    }
    if !(-1.0..=1.0).contains(&normalized) {
        return Err(BendRejection {
            reason: format!(
                "normalized bend input {normalized} is outside -1..=1; the display never clamps"
            ),
        });
    }
    if !range_semitones.is_finite() || range_semitones <= 0. {
        return Err(BendRejection {
            reason: format!("bend range {range_semitones} st is not a positive finite range"),
        });
    }
    // IEEE equality treats -0.0 as 0.0, so either signed zero rests in the
    // center detent. The detent is exact-zero only: no deadzone is invented.
    let at_center_detent = normalized == 0.;
    let semitone_offset = normalized * range_semitones;
    let cents_offset = semitone_offset * 100.;
    let readout = pitch_readout(cents_offset).map_err(|reason| BendRejection { reason })?;
    let bending_up = normalized > 0.;
    let bending_down = normalized < 0.;
    let state_text = if at_center_detent {
        "center detent".to_owned()
    } else if bending_up {
        format!("bent up {}", readout.text)
    } else {
        format!("bent down {}", readout.text)
    };
    let text = if at_center_detent {
        format!("bend · center detent · ±{range_semitones} st range")
    } else {
        format!(
            "bend {} · {} · ±{range_semitones} st range",
            if bending_up { "up" } else { "down" },
            readout.text
        )
    };
    let accessibility_text = if at_center_detent {
        format!(
            "Pitch bend is at the center detent with no pitch offset. The host bend range is plus or minus {range_semitones} semitones."
        )
    } else {
        format!(
            "Pitch bent {} {} from the center detent over a plus or minus {range_semitones} semitone host range.",
            if bending_up { "up" } else { "down" },
            readout.accessibility_text
        )
    };
    Ok(BendView {
        normalized,
        range_semitones,
        at_center_detent,
        bending_up,
        bending_down,
        semitone_offset,
        cents_offset,
        offset_text: readout.text,
        offset_accessibility_text: readout.accessibility_text,
        state_text,
        text,
        accessibility_text,
        bounds,
    })
}
