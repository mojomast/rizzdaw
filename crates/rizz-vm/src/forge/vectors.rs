//! Paired interaction vectors shared by Forge host adapters.
//!
//! These are deterministic, host-neutral scalar, direct-visual and structural
//! input scenarios. Plugin and Rune can replay the same vectors against their
//! native input plumbing and compare the canonical result instead of
//! duplicating expectations. The replay harness in this module uses only
//! editor drafts: focus routing, native event delivery, document ownership,
//! undo and publication remain host responsibilities.

use super::browser::{
    factory_browser_frame, factory_browser_view, factory_session_status,
    scoped_factory_metadata_query,
};
use super::control::{
    ControlSection, DiscreteStepAccumulator, Gesture, LogicalRect, ROTARY_CONTROL_COMPACT_SIZE,
    ROTARY_CONTROL_EXPANDED_SIZE, ROTARY_CONTROL_MINIMUM_SIZE, ROTARY_HOST_BACKED_KEYS, Role,
    RotaryControlFlowLayout, RotaryControlLayout, RotaryPlayableFlowLayout, ScalarControl,
    ScalarGestureEnd, ScalarSnapshot, ScalarTransaction, control_section, knob_position_delta,
    rotary_control_begin, rotary_control_caption, rotary_control_drag, rotary_control_drag_begin,
    rotary_control_drag_input, rotary_control_flow_layout, rotary_control_reset,
    rotary_control_step, rotary_control_type, rotary_control_view, rotary_input_modifiers,
    rotary_playable_flow_layout, rotary_playable_flow_layout_auto,
};
use super::editor::SlotEditor;
use super::embedding::physical_to_logical_points;
use super::envelope::{
    EnvelopeAdsrSectionView, EnvelopeAdsrTaper, env1_adsr_view, envelope_adsr_required_height,
};
use super::filter::{
    FilterResponseSectionView, FilterResponseTaper, filter_response_frame,
    filter_response_required_height, filter1_response_view,
};
use super::lfo::{
    LfoControlActivity, LfoPreviewKind, LfoScalarTaper, LfoSectionView, lfo_section_frame,
    lfo_section_required_height, lfo_section_view, lfo1_section_view,
};
use super::oscillator::{
    OscillatorScalarTaper, OscillatorSectionView, osc1_section_view, oscillator_section_frame,
    oscillator_section_required_height, oscillator_section_view,
};
use super::peak::{PeakIndicatorStatus, PeakIndicatorView};
use super::voice::{
    VoiceSectionView, voice_section_frame, voice_section_required_height, voice_section_view,
};
use super::{Draft, Preset, Target, json};
use rizz_core::{NativeInstrumentSlot, Rgb, Track};
use serde::Serialize;
use serde_json::Value;

/// Relative floating-point tolerance for vector normalized positions.
pub const VECTOR_EPSILON: f64 = 1e-12;

/// Scalar state before the transaction under test begins.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum VectorOpening {
    /// Start from the canonical empty patch, so the control uses its implicit
    /// descriptor default and cancellation must restore an absent override.
    ImplicitDefault,
    /// Commit one normalized-position opening value before the test gesture.
    Position(f64),
    /// Commit one typed opening value before the test gesture.
    Typed(&'static str),
}

/// One host-neutral input while a scalar transaction is active.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum ScalarVectorInput {
    /// Cumulative pointer travel from pointer-down, measured in physical
    /// pixels before conversion through the host scale. This is not an
    /// incremental event delta: hosts accumulate physical travel, convert to
    /// logical points and pass the cumulative position for every update.
    PointerCumulative {
        dx: f32,
        dy: f32,
        host_scale: Option<f32>,
        fine: bool,
    },
    /// Mouse-wheel detents or fractional detents after the host's canonical
    /// wheel-unit conversion. Continuous controls consume fractions directly;
    /// discrete controls replay through `DiscreteStepAccumulator` so sub-detent
    /// movement survives independent wheel transactions.
    Wheel { detents: f64, fine: bool },
    /// Keyboard step count after the host filters focus and reserved chords.
    Key { steps: f64, fine: bool },
    /// A host-reserved keyboard chord. The host must swallow it before the
    /// canonical control sees it, so replay intentionally applies no input.
    HostReservedKey { steps: f64, fine: bool },
    /// Direct numeric or exact-choice entry.
    Type(&'static str),
    /// Reset to the descriptor default.
    Reset,
    /// Host automation/session/preset state replaced the scalar outside the
    /// active editor transaction. Later transaction input and cancellation
    /// must not overwrite this newer value.
    SupersedePosition(f64),
}

/// How the host ends the active scalar transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ScalarVectorEnd {
    Commit,
    Cancel,
    /// Focus loss is host-routed cancellation. It uses the same canonical
    /// transaction restoration as an explicit cancel.
    FocusLost,
}

/// Expected terminal result of a vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ScalarTerminalExpectation {
    Commit {
        changed: bool,
    },
    Cancel {
        restored: bool,
    },
    /// A host supersession invalidated the transaction; the terminal operation
    /// must fail stale validation and leave the newer host value untouched.
    Superseded,
}

/// Expected scalar state after replaying the vector.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ScalarVectorExpectation {
    pub normalized: f64,
    /// Whether the canonical patch has an explicit `set` entry for the key.
    pub explicit: bool,
    pub terminal: ScalarTerminalExpectation,
    /// Canonical input error expected before the terminal operation. Hosts
    /// must reject malformed input without mutating the draft or poisoning
    /// the still-fresh transaction.
    pub input_error: Option<&'static str>,
}

/// One complete scalar vector. Every vector starts with the canonical empty
/// Forge patch plus its declared opening state, so Plugin and Rune compare the
/// same wire representation rather than screenshots or host-specific events.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ScalarInteractionVector {
    pub id: &'static str,
    pub title: &'static str,
    pub key: &'static str,
    pub opening: VectorOpening,
    pub inputs: &'static [ScalarVectorInput],
    pub end: ScalarVectorEnd,
    pub expect: ScalarVectorExpectation,
}

use ScalarVectorInput as I;

const POINTER_DPI_100: &[ScalarVectorInput] = &[
    I::PointerCumulative {
        dx: 90.,
        dy: 0.,
        host_scale: Some(1.),
        fine: false,
    },
    I::PointerCumulative {
        dx: 45.,
        dy: 0.,
        host_scale: Some(1.),
        fine: false,
    },
];
const POINTER_DPI_125: &[ScalarVectorInput] = &[
    I::PointerCumulative {
        dx: 112.5,
        dy: 0.,
        host_scale: Some(1.25),
        fine: false,
    },
    I::PointerCumulative {
        dx: 56.25,
        dy: 0.,
        host_scale: Some(1.25),
        fine: false,
    },
];
const POINTER_DPI_FALLBACK: &[ScalarVectorInput] = &[
    I::PointerCumulative {
        dx: 90.,
        dy: 0.,
        host_scale: Some(0.),
        fine: false,
    },
    I::PointerCumulative {
        dx: 45.,
        dy: 0.,
        host_scale: Some(0.),
        fine: false,
    },
];
const POINTER_NONFINITE_OUTPUT: &[ScalarVectorInput] = &[I::PointerCumulative {
    dx: 100.,
    dy: 0.,
    host_scale: Some(f32::MIN_POSITIVE),
    fine: false,
}];
const KEYBOARD: &[ScalarVectorInput] = &[
    I::Key {
        steps: 1.,
        fine: false,
    },
    I::Key {
        steps: 1.,
        fine: true,
    },
    I::HostReservedKey {
        steps: 3.,
        fine: false,
    },
    I::Key {
        steps: -1.,
        fine: false,
    },
];
const WHEEL: &[ScalarVectorInput] = &[
    I::Wheel {
        detents: 0.5,
        fine: false,
    },
    I::Wheel {
        detents: -0.25,
        fine: false,
    },
    I::Wheel {
        detents: 2.,
        fine: true,
    },
];
const TYPED: &[ScalarVectorInput] = &[I::Type("0,625")];
const TYPED_UNIT: &[ScalarVectorInput] = &[I::Type("2 kHz")];
const TYPED_INTEGER: &[ScalarVectorInput] = &[I::Type("7")];
const TYPED_INTEGER_RANGE: &[ScalarVectorInput] = &[I::Type("99")];
const TYPED_CHOICE_RETRY: &[ScalarVectorInput] = &[I::Type("bright"), I::Type("band")];
const RESET: &[ScalarVectorInput] = &[I::Reset];
const FOCUS_CANCEL: &[ScalarVectorInput] = &[I::Key {
    steps: 5.,
    fine: false,
}];
const CANCEL_EXPLICIT: &[ScalarVectorInput] = &[I::Wheel {
    detents: 2.,
    fine: false,
}];
const SUPERSESSION: &[ScalarVectorInput] = &[
    I::Key {
        steps: 1.,
        fine: false,
    },
    I::SupersedePosition(0.7),
    I::Key {
        steps: 1.,
        fine: false,
    },
];
const DISCRETE: &[ScalarVectorInput] = &[
    I::Key {
        steps: 1.,
        fine: true,
    },
    I::Key {
        steps: -2.,
        fine: false,
    },
];
const DISCRETE_WHEEL: &[ScalarVectorInput] = &[
    I::Wheel {
        detents: 0.25,
        fine: false,
    },
    I::Wheel {
        detents: 0.25,
        fine: false,
    },
    I::Wheel {
        detents: 0.25,
        fine: false,
    },
    I::Wheel {
        detents: 0.25,
        fine: false,
    },
];
const DISCRETE_WHEEL_BOUNDARY: &[ScalarVectorInput] = &[
    I::Wheel {
        detents: 0.75,
        fine: false,
    },
    I::Wheel {
        detents: -1.,
        fine: false,
    },
];

/// Canonical scalar vectors consumed by both Plugin and Rune test harnesses.
pub fn scalar_vectors() -> &'static [ScalarInteractionVector] {
    &[
        ScalarInteractionVector {
            id: "scalar-pointer-dpi-100",
            title: "cumulative logical knob drag at 100% scale",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: POINTER_DPI_100,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.5,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-pointer-dpi-125",
            title: "same logical knob travel through 125% physical pixels",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: POINTER_DPI_125,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.5,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-pointer-dpi-fallback",
            title: "same knob travel when malformed host scale falls back to one",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: POINTER_DPI_FALLBACK,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.5,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-pointer-rejects-nonfinite-dpi-output",
            title: "overflowing DPI conversion is rejected without editing or poisoning the transaction",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: POINTER_NONFINITE_OUTPUT,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.25,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: false },
                input_error: Some("Non-finite vector pointer"),
            },
        },
        ScalarInteractionVector {
            id: "scalar-keyboard-fine-and-reserved",
            title: "keyboard coarse and fine steps while host-reserved chords do not edit",
            key: "osc1.pos",
            opening: VectorOpening::Typed("0.5"),
            inputs: KEYBOARD,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.501,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-wheel-fractional-fine",
            title: "fractional wheel detents and fine movement",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: WHEEL,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.2545,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-typed-decimal-comma",
            title: "typed exact decimal-comma value",
            key: "osc1.pos",
            opening: VectorOpening::ImplicitDefault,
            inputs: TYPED,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.625,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-typed-unit-scaled",
            title: "typed exact value with a scaled physical unit",
            key: "filter1.cutoff",
            opening: VectorOpening::ImplicitDefault,
            inputs: TYPED_UNIT,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 2. / 3.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-typed-integer",
            title: "typed exact integer item",
            key: "osc1.unison",
            opening: VectorOpening::ImplicitDefault,
            inputs: TYPED_INTEGER,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 6. / 15.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-typed-integer-out-of-range",
            title: "out-of-range typed integer is rejected without mutation",
            key: "osc1.unison",
            opening: VectorOpening::ImplicitDefault,
            inputs: TYPED_INTEGER_RANGE,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.,
                explicit: false,
                terminal: ScalarTerminalExpectation::Commit { changed: false },
                input_error: Some("Outside control range"),
            },
        },
        ScalarInteractionVector {
            id: "scalar-typed-choice-retry",
            title: "invalid typed choice is rejected and a corrected choice still commits",
            key: "filter1.mode",
            opening: VectorOpening::ImplicitDefault,
            inputs: TYPED_CHOICE_RETRY,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 2. / 8.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: Some("Choose a listed value"),
            },
        },
        ScalarInteractionVector {
            id: "scalar-reset-explicit",
            title: "reset an explicit continuous value",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.625),
            inputs: RESET,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 0.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-focus-cancel-implicit",
            title: "focus-loss cancellation restores absent override representation",
            key: "osc1.pos",
            opening: VectorOpening::ImplicitDefault,
            inputs: FOCUS_CANCEL,
            end: ScalarVectorEnd::FocusLost,
            expect: ScalarVectorExpectation {
                normalized: 0.,
                explicit: false,
                terminal: ScalarTerminalExpectation::Cancel { restored: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-cancel-explicit",
            title: "explicit cancellation restores the opening wire representation",
            key: "osc1.pos",
            opening: VectorOpening::Typed("0.625"),
            inputs: CANCEL_EXPLICIT,
            end: ScalarVectorEnd::Cancel,
            expect: ScalarVectorExpectation {
                normalized: 0.625,
                explicit: true,
                terminal: ScalarTerminalExpectation::Cancel { restored: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-host-supersession-wins",
            title: "newer host scalar state wins over a stale edit and cancellation",
            key: "osc1.pos",
            opening: VectorOpening::Position(0.25),
            inputs: SUPERSESSION,
            end: ScalarVectorEnd::Cancel,
            expect: ScalarVectorExpectation {
                normalized: 0.7,
                explicit: true,
                terminal: ScalarTerminalExpectation::Superseded,
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-discrete-fine-step",
            title: "fine mode still moves a discrete control one whole item",
            key: "osc1.unison",
            opening: VectorOpening::Typed("4"),
            inputs: DISCRETE,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 2. / 15.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-discrete-wheel-accumulates",
            title: "fractional wheel detents accumulate across discrete control items",
            key: "osc1.unison",
            opening: VectorOpening::Typed("4"),
            inputs: DISCRETE_WHEEL,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 4. / 15.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
        ScalarInteractionVector {
            id: "scalar-discrete-wheel-boundary",
            title: "outward fractional wheel input at a bound does not swallow reverse movement",
            key: "osc1.unison",
            opening: VectorOpening::Typed("16"),
            inputs: DISCRETE_WHEEL_BOUNDARY,
            end: ScalarVectorEnd::Commit,
            expect: ScalarVectorExpectation {
                normalized: 14. / 15.,
                explicit: true,
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                input_error: None,
            },
        },
    ]
}

/// Result of replaying one scalar vector through canonical draft semantics.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ScalarVectorReport {
    pub vector_id: &'static str,
    pub key: &'static str,
    pub wire: Option<Value>,
    pub normalized: Option<f64>,
    pub explicit: bool,
    /// Canonical physical/exact value text after opening setup and after the
    /// terminal operation. Consumers derive editable value announcements from
    /// these strings instead of formatting duplicate units or choice labels.
    pub readout_before: String,
    pub readout_after: String,
    pub end: Option<ScalarGestureEnd>,
    pub errors: Vec<String>,
}

fn apply_opening(draft: &mut Draft, key: &str, opening: VectorOpening) -> Result<(), String> {
    let gesture = match opening {
        VectorOpening::ImplicitDefault => return Ok(()),
        VectorOpening::Position(x) => Gesture::SetPosition(x),
        VectorOpening::Typed(text) => Gesture::Type(text.into()),
    };
    let control = ScalarControl::bind(draft, key).ok_or("Missing vector control")?;
    control.apply(draft, gesture)?;
    Ok(())
}

fn pointer_gesture(
    tx: &ScalarTransaction,
    dx: f32,
    dy: f32,
    host_scale: Option<f32>,
    fine: bool,
) -> Result<Gesture, String> {
    let logical_dx =
        physical_to_logical_points(dx, host_scale).ok_or("Non-finite vector pointer dx")?;
    let logical_dy =
        physical_to_logical_points(dy, host_scale).ok_or("Non-finite vector pointer dy")?;
    let delta = knob_position_delta(logical_dx, logical_dy, fine)
        .ok_or("Non-finite vector pointer delta")?;
    Ok(Gesture::SetPosition(
        (tx.baseline_normalized() + delta).clamp(0., 1.),
    ))
}

/// Replay a vector against a fresh canonical empty patch. The report is data;
/// use [`validate_scalar_vector`] for the paired pass/fail comparison.
pub fn replay_scalar_vector(
    vector: &ScalarInteractionVector,
    target: Target,
) -> Result<ScalarVectorReport, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    apply_opening(&mut draft, vector.key, vector.opening)?;
    let readout_before = ScalarControl::bind(&draft, vector.key)
        .ok_or("Missing vector control")?
        .readout();
    let mut tx = ScalarTransaction::begin(&draft, vector.key).ok_or("Missing vector control")?;
    let mut discrete_wheel = DiscreteStepAccumulator::default();
    let mut errors = Vec::new();
    fn record(errors: &mut Vec<String>, result: Result<bool, String>) {
        if let Err(error) = result {
            errors.push(error);
        }
    }

    for input in vector.inputs {
        match *input {
            I::PointerCumulative {
                dx,
                dy,
                host_scale,
                fine,
            } => match pointer_gesture(&tx, dx, dy, host_scale, fine) {
                Ok(gesture) => record(&mut errors, tx.change(&mut draft, gesture)),
                Err(error) => errors.push(error),
            },
            I::Wheel { detents, fine } => {
                let discrete = !matches!(tx.control().role(), Role::Slider);
                let units = if discrete {
                    match discrete_wheel.push(tx.control(), detents) {
                        Ok(units) => units,
                        Err(error) => {
                            errors.push(error);
                            0.
                        }
                    }
                } else {
                    detents
                };
                if units != 0. {
                    let gesture = tx.control().step_gesture(units, fine);
                    record(&mut errors, tx.change(&mut draft, gesture));
                }
            }
            I::Key { steps, fine } => {
                let gesture = tx.control().step_gesture(steps, fine);
                record(&mut errors, tx.change(&mut draft, gesture));
            }
            I::HostReservedKey { .. } => {}
            I::Type(text) => record(
                &mut errors,
                tx.change(&mut draft, Gesture::Type(text.into())),
            ),
            I::Reset => record(&mut errors, tx.change(&mut draft, Gesture::Reset)),
            I::SupersedePosition(position) => {
                let control =
                    ScalarControl::bind(&draft, vector.key).ok_or("Missing vector control")?;
                record(
                    &mut errors,
                    control.apply(&mut draft, Gesture::SetPosition(position)),
                );
            }
        }
    }

    let end = match vector.end {
        ScalarVectorEnd::Commit => tx.commit(&mut draft),
        ScalarVectorEnd::Cancel | ScalarVectorEnd::FocusLost => tx.cancel(&mut draft),
    };
    let end = match end {
        Ok(end) => Some(end),
        Err(error) => {
            errors.push(error);
            None
        }
    };

    let wire = draft.patch()["set"].get(vector.key).cloned();
    let explicit = wire.is_some();
    let normalized = ScalarControl::bind(&draft, vector.key).map(|control| control.normalized());
    let readout_after = ScalarControl::bind(&draft, vector.key)
        .ok_or("Missing vector control")?
        .readout();
    Ok(ScalarVectorReport {
        vector_id: vector.id,
        key: vector.key,
        wire,
        normalized,
        explicit,
        readout_before,
        readout_after,
        end,
        errors,
    })
}

/// Replay and compare one vector with its canonical expectation.
pub fn validate_scalar_vector(
    vector: &ScalarInteractionVector,
    target: Target,
) -> Result<ScalarVectorReport, String> {
    let report = replay_scalar_vector(vector, target)?;
    let close = report
        .normalized
        .is_some_and(|x| (x - vector.expect.normalized).abs() <= VECTOR_EPSILON);
    if !close {
        return Err(format!(
            "{} normalized mismatch: got {:?}, expected {}",
            vector.id, report.normalized, vector.expect.normalized
        ));
    }
    if report.explicit != vector.expect.explicit {
        return Err(format!(
            "{} representation mismatch: explicit={}, expected {}",
            vector.id, report.explicit, vector.expect.explicit
        ));
    }
    let terminal_matches = match (vector.expect.terminal, report.end) {
        (
            ScalarTerminalExpectation::Commit { changed },
            Some(ScalarGestureEnd::Commit { changed: actual }),
        ) => changed == actual,
        (
            ScalarTerminalExpectation::Cancel { restored },
            Some(ScalarGestureEnd::Cancel { restored: actual }),
        ) => restored == actual,
        (ScalarTerminalExpectation::Superseded, None) => report
            .errors
            .iter()
            .any(|error| error.contains("Stale Forge scalar")),
        _ => false,
    };
    if !terminal_matches {
        return Err(format!(
            "{} terminal mismatch: got {:?}, errors {:?}, expected {:?}",
            vector.id, report.end, report.errors, vector.expect.terminal
        ));
    }
    match vector.expect.input_error {
        Some(expected) if !report.errors.iter().any(|error| error.contains(expected)) => {
            return Err(format!(
                "{} missing expected input error {expected:?}: {:?}",
                vector.id, report.errors
            ));
        }
        None if vector.expect.terminal != ScalarTerminalExpectation::Superseded
            && !report.errors.is_empty() =>
        {
            return Err(format!(
                "{} unexpected input errors: {:?}",
                vector.id, report.errors
            ));
        }
        _ => {}
    }
    Ok(report)
}

// ---------- Production rotary-control reference vectors ----------

fn rotary_typed_entry(key: &str) -> Option<&'static str> {
    match key {
        "filter1.cutoff" | "filter2.cutoff" => Some("1.25 kHz"),
        "osc1.pos" | "osc2.pos" => Some("0.625"),
        "osc1.level" => Some("0.75"),
        "osc2.level" => Some("0.5"),
        "glide.time" => Some("250 ms"),
        "macro1" => Some("0.75"),
        "env1.decay" => Some("0.5"),
        "env1.attack_curve" => Some("25"),
        "lfo1.rate" => Some("2.5"),
        "lfo1.phase" => Some("90"),
        "lfo1.step.1.value" => Some("0.25"),
        _ => None,
    }
}

/// Deterministic logical layout evidence for one size variant.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlGeometryVector {
    pub size_name: &'static str,
    pub bounds: LogicalRect,
    pub layout: RotaryControlLayout,
}

/// Canonical metadata and terminal readouts for one production rotary control.
/// The interaction scenarios are intentionally terminal-value evidence rather
/// than platform event replays: native routing remains consumer-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryControlVector {
    pub key: &'static str,
    pub caption: &'static str,
    pub default_readout: String,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub numeric_step: f64,
    pub typed_input: &'static str,
    pub compact: RotaryControlGeometryVector,
    pub minimum: RotaryControlGeometryVector,
    pub expanded: RotaryControlGeometryVector,
    pub keyboard_direction: f64,
    pub keyboard_changed: bool,
    pub keyboard_readout: String,
    pub drag_direction_logical_points: f32,
    pub drag_changed: bool,
    pub drag_readout: String,
    pub typed_changed: bool,
    pub typed_readout: String,
    pub cancel_restored: bool,
    pub cancel_readout: String,
    pub supersede_rejected: bool,
    pub superseded_readout: String,
}

/// Matrix-depth rotary evidence for the virtual implicit route representation.
/// This is the one continuous control whose opening canonical value can exist
/// without an explicit `set` entry, so cancellation representation matters to
/// every consumer rather than only to the reference harness.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryMatrixDepthVector {
    pub key: &'static str,
    pub caption: &'static str,
    pub opening_route_depth: f64,
    pub typed_input: &'static str,
    pub typed_changed: bool,
    pub explicit_representation_while_typed: bool,
    pub cancel_restored: bool,
    pub implicit_representation_restored: bool,
    pub restored_depth: f64,
    pub restored_readout: String,
}

/// Seven independent overlapping transactions over the same canonical draft.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotarySimultaneousGestureVector {
    pub keys: Vec<&'static str>,
    pub committed_changed: Vec<bool>,
    pub final_readouts: Vec<String>,
}

/// Same-key transactions in two independent editor instances.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryIndependentGestureVector {
    pub key: &'static str,
    pub first_normalized: f64,
    pub second_normalized: f64,
    pub both_committed_changed: bool,
}

/// Responsive row-major compact/expanded flow evidence at representative
/// logical widths. `compact_too_narrow` intentionally exceeds its 50pt input
/// width; hosts scroll instead of shrinking below the hit-target minimum.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryFlowVector {
    pub compact_wide: RotaryControlFlowLayout,
    pub compact_narrow: RotaryControlFlowLayout,
    pub compact_too_narrow: RotaryControlFlowLayout,
    pub expanded_wide: RotaryControlFlowLayout,
    pub playable_compact_narrow: RotaryPlayableFlowLayout,
    pub playable_expanded_wide: RotaryPlayableFlowLayout,
    pub playable_auto_compact_short: RotaryPlayableFlowLayout,
    pub playable_auto_expanded_wide: RotaryPlayableFlowLayout,
}

/// Dynamic fine/host-reserved drag continuity evidence. Positions are exact
/// normalized terminal states after each input boundary; the validation fails
/// if toggling Shift or resuming after reserved modifier noise applies skipped
/// travel retroactively.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryDragContinuityVector {
    pub key: &'static str,
    pub coarse_after_first_move: f64,
    pub shift_press_position: f64,
    pub fine_after_continued_move: f64,
    pub reserved_noise_position: f64,
    pub unreserved_resume_position: f64,
    pub coarse_after_final_move: f64,
    pub cancel_restored: bool,
    pub restored_position: f64,
}

/// Canonical rotary modifier classification evidence. Hosts map their native
/// bits onto the booleans and must preserve this split.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryModifierVector {
    pub unmodified: super::control::RotaryInputModifiers,
    pub shift: super::control::RotaryInputModifiers,
    pub control: super::control::RotaryInputModifiers,
    pub alternate: super::control::RotaryInputModifiers,
    pub command: super::control::RotaryInputModifiers,
}

/// Machine-readable production rotary-control evidence shared by consumers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryVectorReport {
    pub host_backed_keys: Vec<&'static str>,
    pub controls: Vec<RotaryControlVector>,
    /// Additional representative continuous coverage beyond the seven host-
    /// backed playable keys. This is evidence for the generalized production
    /// rotary family; it is not a list of host automation parameters.
    pub extended_reference_controls: Vec<RotaryControlVector>,
    pub matrix_depth_cancellation: RotaryMatrixDepthVector,
    pub modifiers: RotaryModifierVector,
    pub drag_continuity: RotaryDragContinuityVector,
    pub simultaneous: RotarySimultaneousGestureVector,
    pub independent_instances: RotaryIndependentGestureVector,
    pub flow: RotaryFlowVector,
}

const ROTARY_EXTENDED_REFERENCE_KEYS: &[&str] = &[
    "macro1",
    "env1.decay",
    "env1.attack_curve",
    "lfo1.rate",
    "lfo1.phase",
    "lfo1.step.1.value",
];

fn fresh_vector_draft(target: Target) -> Result<Draft, String> {
    Draft::new(target, json!({"version":1,"set":{}}))
}

fn rotary_readout(draft: &Draft, key: &str) -> Result<String, String> {
    ScalarControl::bind(draft, key)
        .ok_or_else(|| format!("missing rotary vector control {key}"))
        .map(|control| control.readout())
}

fn rotary_commit_readout(
    target: Target,
    key: &'static str,
    mutate: impl FnOnce(&mut ScalarTransaction, &mut Draft) -> Result<bool, String>,
) -> Result<(bool, String), String> {
    let mut draft = fresh_vector_draft(target)?;
    let mut transaction = rotary_control_begin(&draft, key)
        .ok_or_else(|| format!("missing rotary transaction {key}"))?;
    mutate(&mut transaction, &mut draft)?;
    let changed = matches!(
        transaction.commit(&mut draft)?,
        ScalarGestureEnd::Commit { changed: true }
    );
    Ok((changed, rotary_readout(&draft, key)?))
}

fn rotary_geometry_vector(
    size_name: &'static str,
    size: super::embedding::LogicalSize,
    snapshot: &ScalarSnapshot,
) -> Result<RotaryControlGeometryVector, String> {
    let bounds = LogicalRect::new(0., 0., size.width, size.height);
    let view = rotary_control_view(
        bounds,
        snapshot,
        false,
        super::control::ScalarGestureVisualState::Idle,
    )?;
    Ok(RotaryControlGeometryVector {
        size_name,
        bounds,
        layout: view.layout,
    })
}

fn validate_one_rotary_control(
    target: Target,
    key: &'static str,
) -> Result<RotaryControlVector, String> {
    let draft = fresh_vector_draft(target)?;
    let snapshot = ScalarSnapshot::bind(&draft, key)
        .ok_or_else(|| format!("missing rotary snapshot {key}"))?;
    let caption = rotary_control_caption(key)
        .ok_or_else(|| format!("missing canonical rotary caption {key}"))?;
    let compact = rotary_geometry_vector("compact", ROTARY_CONTROL_COMPACT_SIZE, &snapshot)?;
    let minimum = rotary_geometry_vector("minimum", ROTARY_CONTROL_MINIMUM_SIZE, &snapshot)?;
    let expanded = rotary_geometry_vector("expanded", ROTARY_CONTROL_EXPANDED_SIZE, &snapshot)?;
    let view = rotary_control_view(
        compact.bounds,
        &snapshot,
        true,
        super::control::ScalarGestureVisualState::Idle,
    )?;
    if view.text.caption != caption
        || !view.accessibility.label.starts_with(caption)
        || !view.accessibility.numeric_step.is_finite()
        || view.accessibility.numeric_step <= 0.
        || view.paint.focus_rect.is_none()
    {
        return Err(format!("invalid canonical rotary metadata for {key}"));
    }
    if !super::control::rotary_control_hit(&compact.layout, compact.layout.center) {
        return Err(format!("rotary center misses its hit region for {key}"));
    }

    let initial = ScalarControl::bind(&draft, key)
        .ok_or_else(|| format!("missing rotary control {key}"))?
        .normalized();
    let step_direction = if initial > 0.5 { -1. } else { 1. };
    let drag_direction = if initial > 0.5 { -36. } else { 36. };
    let (keyboard_changed, keyboard_readout) =
        rotary_commit_readout(target, key, |transaction, draft| {
            rotary_control_step(transaction, draft, step_direction, false)
        })?;
    let (drag_changed, drag_readout) = rotary_commit_readout(target, key, |transaction, draft| {
        rotary_control_drag(transaction, draft, drag_direction, 0., false)
    })?;
    let typed_input = rotary_typed_entry(key)
        .ok_or_else(|| format!("missing canonical rotary typed entry {key}"))?;
    let (typed_changed, typed_readout) =
        rotary_commit_readout(target, key, |transaction, draft| {
            rotary_control_type(transaction, draft, typed_input)
        })?;
    if !keyboard_changed || !drag_changed || !typed_changed {
        return Err(format!("rotary interaction did not mutate {key}"));
    }

    let mut cancel_draft = fresh_vector_draft(target)?;
    let cancel_before = rotary_readout(&cancel_draft, key)?;
    let mut cancel_transaction = rotary_control_begin(&cancel_draft, key)
        .ok_or_else(|| format!("missing rotary transaction {key}"))?;
    rotary_control_drag(
        &mut cancel_transaction,
        &mut cancel_draft,
        drag_direction,
        0.,
        false,
    )?;
    let cancel_end = cancel_transaction.cancel(&mut cancel_draft)?;
    let cancel_readout = rotary_readout(&cancel_draft, key)?;
    let cancel_restored = matches!(cancel_end, ScalarGestureEnd::Cancel { restored: true })
        && cancel_readout == cancel_before
        && cancel_draft.patch()["set"].get(key).is_none();
    if !cancel_restored {
        return Err(format!("rotary cancellation did not restore {key}"));
    }

    let mut superseded_draft = fresh_vector_draft(target)?;
    let mut superseded_transaction = rotary_control_begin(&superseded_draft, key)
        .ok_or_else(|| format!("missing rotary transaction {key}"))?;
    rotary_control_step(
        &mut superseded_transaction,
        &mut superseded_draft,
        step_direction,
        false,
    )?;
    let external_position = if initial < 0.65 { 0.7 } else { 0.3 };
    ScalarControl::bind(&superseded_draft, key)
        .ok_or_else(|| format!("missing rotary control {key}"))?
        .apply(
            &mut superseded_draft,
            Gesture::SetPosition(external_position),
        )?;
    let stale_input = rotary_control_step(
        &mut superseded_transaction,
        &mut superseded_draft,
        step_direction,
        false,
    )
    .is_err();
    let stale_commit = superseded_transaction
        .commit(&mut superseded_draft)
        .is_err();
    let superseded_readout = rotary_readout(&superseded_draft, key)?;
    let supersede_rejected = stale_input && stale_commit;
    if !supersede_rejected {
        return Err(format!(
            "superseded rotary transaction was not rejected for {key}"
        ));
    }

    Ok(RotaryControlVector {
        key,
        caption,
        default_readout: rotary_readout(&draft, key)?,
        accessibility_label: view.accessibility.label,
        accessibility_help: view.accessibility.help,
        numeric_step: view.accessibility.numeric_step,
        typed_input,
        compact,
        minimum,
        expanded,
        keyboard_direction: step_direction,
        keyboard_changed,
        keyboard_readout,
        drag_direction_logical_points: drag_direction,
        drag_changed,
        drag_readout,
        typed_changed,
        typed_readout,
        cancel_restored,
        cancel_readout,
        supersede_rejected,
        superseded_readout,
    })
}

fn validate_matrix_depth_rotary_cancellation(
    target: Target,
) -> Result<RotaryMatrixDepthVector, String> {
    let key = "matrix.1.depth";
    let opening_route_depth = 0.32;
    let mut draft = Draft::new(
        target,
        json!({
            "version":1,
            "set":{},
            "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":opening_route_depth}],
        }),
    )?;
    if draft.patch()["set"].get(key).is_some() {
        return Err("matrix depth vector unexpectedly starts explicit".into());
    }
    let mut transaction =
        rotary_control_begin(&draft, key).ok_or("missing matrix depth rotary transaction")?;
    let typed_input = "-0.25";
    let typed_changed = rotary_control_type(&mut transaction, &mut draft, typed_input)?;
    let explicit_representation_while_typed = draft.patch()["set"].get(key).is_some();
    let end = transaction.cancel(&mut draft)?;
    let cancel_restored = matches!(end, ScalarGestureEnd::Cancel { restored: true });
    let implicit_representation_restored = draft.patch()["set"].get(key).is_none();
    let restored_depth = draft
        .plain(key)
        .ok_or("missing restored matrix depth value")?;
    if !typed_changed
        || !explicit_representation_while_typed
        || !cancel_restored
        || !implicit_representation_restored
        || (restored_depth - opening_route_depth).abs() > VECTOR_EPSILON
    {
        return Err("matrix depth cancellation representation mismatch".into());
    }
    Ok(RotaryMatrixDepthVector {
        key,
        caption: rotary_control_caption(key).ok_or("missing matrix depth caption")?,
        opening_route_depth,
        typed_input,
        typed_changed,
        explicit_representation_while_typed,
        cancel_restored,
        implicit_representation_restored,
        restored_depth,
        restored_readout: rotary_readout(&draft, key)?,
    })
}

fn validate_simultaneous_rotary_gestures(
    target: Target,
) -> Result<RotarySimultaneousGestureVector, String> {
    let mut draft = fresh_vector_draft(target)?;
    let mut transactions = ROTARY_HOST_BACKED_KEYS
        .iter()
        .map(|key| {
            rotary_control_begin(&draft, key)
                .ok_or_else(|| format!("missing simultaneous rotary transaction {key}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    for (index, transaction) in transactions.iter_mut().enumerate() {
        let key = transaction.control().key();
        let initial = transaction.control().normalized();
        let direction = if initial > 0.5 { -1. } else { 1. };
        rotary_control_drag(
            transaction,
            &mut draft,
            direction * (18. + index as f32),
            0.,
            false,
        )
        .map_err(|error| format!("simultaneous rotary drag {key}: {error}"))?;
    }
    let mut committed_changed = Vec::new();
    let mut final_readouts = Vec::new();
    for transaction in transactions.into_iter().rev() {
        let key = transaction.control().key();
        let end = transaction
            .commit(&mut draft)
            .map_err(|error| format!("simultaneous rotary commit {key}: {error}"))?;
        committed_changed.push(matches!(end, ScalarGestureEnd::Commit { changed: true }));
        final_readouts.push(rotary_readout(&draft, key)?);
    }
    committed_changed.reverse();
    final_readouts.reverse();
    if committed_changed.iter().any(|changed| !changed) {
        return Err("simultaneous rotary vector contained a no-op commit".into());
    }
    Ok(RotarySimultaneousGestureVector {
        keys: ROTARY_HOST_BACKED_KEYS.to_vec(),
        committed_changed,
        final_readouts,
    })
}

fn validate_independent_rotary_instances(
    target: Target,
) -> Result<RotaryIndependentGestureVector, String> {
    let key = "osc1.pos";
    let mut first_draft = fresh_vector_draft(target)?;
    let mut second_draft = fresh_vector_draft(target)?;
    let mut first = rotary_control_begin(&first_draft, key)
        .ok_or("missing first independent rotary transaction")?;
    let mut second = rotary_control_begin(&second_draft, key)
        .ok_or("missing second independent rotary transaction")?;
    rotary_control_drag(&mut first, &mut first_draft, 36., 0., false)?;
    rotary_control_drag(&mut second, &mut second_draft, 54., 0., false)?;
    let first_changed = matches!(
        first.commit(&mut first_draft)?,
        ScalarGestureEnd::Commit { changed: true }
    );
    let second_changed = matches!(
        second.commit(&mut second_draft)?,
        ScalarGestureEnd::Commit { changed: true }
    );
    let first_normalized = ScalarControl::bind(&first_draft, key)
        .ok_or("missing first independent rotary control")?
        .normalized();
    let second_normalized = ScalarControl::bind(&second_draft, key)
        .ok_or("missing second independent rotary control")?
        .normalized();
    if !first_changed
        || !second_changed
        || (first_normalized - second_normalized).abs() <= VECTOR_EPSILON
    {
        return Err(format!(
            "independent rotary instances interfered: first_changed={first_changed}, second_changed={second_changed}, first={first_normalized}, second={second_normalized}"
        ));
    }
    Ok(RotaryIndependentGestureVector {
        key,
        first_normalized,
        second_normalized,
        both_committed_changed: first_changed && second_changed,
    })
}

fn validate_rotary_flow() -> Result<RotaryFlowVector, String> {
    let flow = RotaryFlowVector {
        compact_wide: rotary_control_flow_layout(1280., 7, true)?,
        compact_narrow: rotary_control_flow_layout(300., 7, true)?,
        compact_too_narrow: rotary_control_flow_layout(50., 7, true)?,
        expanded_wide: rotary_control_flow_layout(1280., 7, false)?,
        playable_compact_narrow: rotary_playable_flow_layout(300., true)?,
        playable_expanded_wide: rotary_playable_flow_layout(1280., false)?,
        playable_auto_compact_short: rotary_playable_flow_layout_auto(600., 110.)?,
        playable_auto_expanded_wide: rotary_playable_flow_layout_auto(600., 448.)?,
    };
    if flow.compact_wide.columns != 7
        || flow.compact_wide.rows != 1
        || flow.compact_wide.required_width != 468.
        || flow.compact_narrow.columns != 4
        || flow.compact_narrow.rows != 2
        || flow.compact_too_narrow.columns != 1
        || flow.compact_too_narrow.required_width <= 50.
        || flow.expanded_wide.columns != 7
        || flow.expanded_wide.required_width != 580.
        || flow.playable_compact_narrow.required_height != 220.
        || flow.playable_compact_narrow.controls[4].bounds.y != 114.
        || flow.playable_compact_narrow.controls[0].section_caption != "Filter 1"
        || flow.playable_expanded_wide.required_height != 122.
        || flow.playable_expanded_wide.controls[6].section_caption != "Voice"
        || !flow.playable_auto_compact_short.flow.compact
        || flow.playable_auto_expanded_wide.flow.compact
        || flow.playable_auto_expanded_wide.flow.rows != 1
    {
        return Err("rotary flow layout mismatch".into());
    }
    Ok(flow)
}

fn validate_rotary_drag_continuity(target: Target) -> Result<RotaryDragContinuityVector, String> {
    let key = "osc1.pos";
    let mut draft = fresh_vector_draft(target)?;
    let mut transaction =
        rotary_control_begin(&draft, key).ok_or("missing rotary drag continuity transaction")?;
    let plain = rotary_input_modifiers(false, false, false, false);
    let fine = rotary_input_modifiers(true, false, false, false);
    let reserved = rotary_input_modifiers(false, true, false, false);
    let mut drag = rotary_control_drag_begin(&transaction, plain);
    let position = |draft: &Draft| {
        ScalarControl::bind(draft, key)
            .map(|control| control.normalized())
            .ok_or_else(|| format!("missing rotary drag continuity control {key}"))
    };

    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 18., 0., plain)?;
    let coarse_first = position(&draft)?;
    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 18., 0., fine)?;
    let shift_press = position(&draft)?;
    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 36., 0., fine)?;
    let fine_move = position(&draft)?;
    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 72., 0., reserved)?;
    let reserved_noise = position(&draft)?;
    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 72., 0., plain)?;
    let resume = position(&draft)?;
    rotary_control_drag_input(&mut drag, &mut transaction, &mut draft, 90., 0., plain)?;
    let final_move = position(&draft)?;
    let cancel = transaction.cancel(&mut draft)?;
    let restored = position(&draft)?;
    let expected = [0.1, 0.1, 0.11, 0.11, 0.11, 0.21000000000000002, 0.];
    let actual = [
        coarse_first,
        shift_press,
        fine_move,
        reserved_noise,
        resume,
        final_move,
        restored,
    ];
    if actual
        .iter()
        .zip(expected)
        .any(|(actual, expected)| (*actual - expected).abs() > VECTOR_EPSILON)
        || cancel != (ScalarGestureEnd::Cancel { restored: true })
    {
        return Err(format!(
            "rotary drag continuity mismatch: {actual:?}, cancel {cancel:?}"
        ));
    }
    Ok(RotaryDragContinuityVector {
        key,
        coarse_after_first_move: coarse_first,
        shift_press_position: shift_press,
        fine_after_continued_move: fine_move,
        reserved_noise_position: reserved_noise,
        unreserved_resume_position: resume,
        coarse_after_final_move: final_move,
        cancel_restored: true,
        restored_position: restored,
    })
}

fn validate_rotary_modifiers() -> Result<RotaryModifierVector, String> {
    let vector = RotaryModifierVector {
        unmodified: rotary_input_modifiers(false, false, false, false),
        shift: rotary_input_modifiers(true, false, false, false),
        control: rotary_input_modifiers(false, true, false, false),
        alternate: rotary_input_modifiers(false, false, true, false),
        command: rotary_input_modifiers(false, false, false, true),
    };
    if vector.unmodified.fine
        || vector.unmodified.host_reserved
        || !vector.shift.fine
        || vector.shift.host_reserved
        || !vector.control.host_reserved
        || !vector.alternate.host_reserved
        || !vector.command.host_reserved
    {
        return Err("rotary modifier classification mismatch".into());
    }
    Ok(vector)
}

/// Validate production rotary-control geometry, metadata, keyboard/pointer/
/// typed input, cancellation, external supersession, simultaneous independent
/// transactions and responsive compact/expanded flow. Native focus/event
/// routing remains consumer-owned, but these are the exact shared semantics
/// consumers compare rather than duplicating expectations.
pub fn validate_rotary_control_vectors(target: Target) -> Result<RotaryVectorReport, String> {
    let controls = ROTARY_HOST_BACKED_KEYS
        .iter()
        .map(|key| validate_one_rotary_control(target, key))
        .collect::<Result<Vec<_>, _>>()?;
    let extended_reference_controls = ROTARY_EXTENDED_REFERENCE_KEYS
        .iter()
        .map(|key| validate_one_rotary_control(target, key))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RotaryVectorReport {
        host_backed_keys: ROTARY_HOST_BACKED_KEYS.to_vec(),
        matrix_depth_cancellation: validate_matrix_depth_rotary_cancellation(target)?,
        modifiers: validate_rotary_modifiers()?,
        drag_continuity: validate_rotary_drag_continuity(target)?,
        simultaneous: validate_simultaneous_rotary_gestures(target)?,
        independent_instances: validate_independent_rotary_instances(target)?,
        flow: validate_rotary_flow()?,
        controls,
        extended_reference_controls,
    })
}

// ---------- Factory preset/session workflow witness ----------

/// Deterministic compact or expanded browser geometry summary. Full row
/// content remains available through `factory_browser_view`; this vector keeps
/// only the dimensions and edge rows needed for byte-stable host comparison.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserResizeVector {
    pub width: f32,
    pub height: f32,
    pub compact: bool,
    pub row_height: f32,
    pub search_bounds: LogicalRect,
    pub clear_bounds: LogicalRect,
    pub list_bounds: LogicalRect,
    pub status_bounds: LogicalRect,
    pub list_content_height: f32,
    pub row_count: usize,
    pub group_count: usize,
    pub first_row_bounds: LogicalRect,
    pub last_row_bounds: LogicalRect,
    pub first_row_focus_order: usize,
    pub status_text: String,
}

fn browser_resize_vector(
    width: f32,
    height: f32,
    browser: &super::browser::PresetBrowser,
    presets: &[Preset],
    draft: &Draft,
) -> Result<FactoryBrowserResizeVector, String> {
    let frame = factory_browser_frame(width, height)?;
    let view = factory_browser_view(browser, presets, draft, frame);
    let first = view
        .rows
        .first()
        .ok_or("factory browser vector expected a first row")?;
    let last = view
        .rows
        .last()
        .ok_or("factory browser vector expected a last row")?;
    if view.rows.windows(2).any(|pair| {
        pair[0].focus_order >= pair[1].focus_order || pair[0].bounds.y > pair[1].bounds.y
    }) {
        return Err("factory browser rows are not in deterministic focus/paint order".into());
    }
    if view.groups.iter().any(|group| group.row_count == 0) {
        return Err("factory browser emitted an empty hierarchy group".into());
    }
    Ok(FactoryBrowserResizeVector {
        width,
        height,
        compact: frame.compact,
        row_height: frame.row_height,
        search_bounds: frame.search_bounds,
        clear_bounds: frame.clear_bounds,
        list_bounds: frame.list_bounds,
        status_bounds: frame.status_bounds,
        list_content_height: view.list_content_height,
        row_count: view.rows.len(),
        group_count: view.groups.len(),
        first_row_bounds: first.bounds,
        last_row_bounds: last.bounds,
        first_row_focus_order: first.focus_order,
        status_text: view.status_text,
    })
}

/// Deterministic factory-browser selection, edited-state, cancellation and
/// resize evidence. It intentionally uses a three-preset library slice so
/// consumers can replay the same vectors without needing host program IDs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FactoryBrowserVectorReport {
    pub compact: FactoryBrowserResizeVector,
    pub expanded: FactoryBrowserResizeVector,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub scoped_query: String,
    pub scoped_match_names: Vec<String>,
    pub previewed_name: String,
    pub previewed_status: String,
    pub explicit_choice_cleared_query: bool,
    pub explicit_choice_cleared_cursor: bool,
    pub clear_restore_match_index: usize,
    pub clear_restored_selected_cursor: bool,
    pub clear_kept_draft_patch: bool,
    pub stale_out_of_range_rejected: bool,
    pub stale_mismatched_in_range_rejected: bool,
    pub stale_rejection_preserved_patch: bool,
    pub edited_status: String,
    pub cancel_restored_opening_patch: bool,
    pub canceled_status: String,
    pub focus_order: Vec<usize>,
    pub hierarchy: Vec<String>,
    pub preview_contract: &'static str,
    pub row_activation_contract: &'static str,
}

pub fn validate_factory_browser_vectors(
    target: Target,
) -> Result<FactoryBrowserVectorReport, String> {
    let names = ["Wobble 1/8T", "Deep Diction", "Cloud Map"];
    let presets = names
        .into_iter()
        .map(|name| {
            rizz_dsp::forge::presets::find(name)
                .ok_or_else(|| format!("factory browser fixture missing {name}"))
                .and_then(Preset::from_factory)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let opening_patch: Value = serde_json::from_str(
        &rizz_dsp::forge::presets::find("Wobble 1/8T")
            .ok_or("factory browser fixture missing Wobble 1/8T")?
            .patch_json(),
    )
    .map_err(|error| format!("factory browser opening patch JSON: {error}"))?;
    let mut draft = Draft::new(target, opening_patch.clone())?;
    let mut browser = super::browser::PresetBrowser::new();
    if browser.move_cursor(3, 1) != Some(0) {
        return Err("factory browser opening cursor mismatch".into());
    }

    let compact = browser_resize_vector(300., 180., &browser, &presets, &draft)?;
    let expanded = browser_resize_vector(640., 360., &browser, &presets, &draft)?;
    if !compact.compact
        || compact.row_height != super::browser::FACTORY_BROWSER_COMPACT_ROW_HEIGHT
        || compact.status_bounds.bottom() != 180.
        || compact.list_content_height <= compact.list_bounds.height
    {
        return Err("compact factory browser geometry mismatch".into());
    }
    if expanded.compact
        || expanded.row_height != super::browser::FACTORY_BROWSER_ROW_HEIGHT
        || expanded.status_bounds.bottom() != 360.
        || expanded.list_content_height >= expanded.list_bounds.height
    {
        return Err("expanded factory browser geometry mismatch".into());
    }

    let frame = factory_browser_frame(300., 180.)?;
    let view = factory_browser_view(&browser, &presets, &draft, frame);
    let focus_order = view
        .rows
        .iter()
        .map(|row| row.focus_order)
        .collect::<Vec<_>>();
    let hierarchy = view
        .rows
        .iter()
        .map(|row| row.hierarchy.clone())
        .collect::<Vec<_>>();
    if focus_order != [2, 3, 4] || hierarchy.iter().any(|path| !path.contains('/')) {
        return Err("factory browser hierarchy/focus vector mismatch".into());
    }

    let factory = rizz_dsp::forge::presets::find("Wobble 1/8T")
        .ok_or("factory browser fixture missing Wobble 1/8T")?;
    let scoped_query = scoped_factory_metadata_query("bank", factory.bank);
    browser.set_query(scoped_query.clone());
    let scoped_matches = browser.matching_indices(&presets);
    if scoped_matches.is_empty() {
        return Err("scoped factory metadata query matched no preset".into());
    }
    let scoped_match_names = scoped_matches
        .iter()
        .map(|index| presets[*index].name.clone())
        .collect::<Vec<_>>();
    if !scoped_match_names.iter().any(|name| name == "Wobble 1/8T") {
        return Err("scoped factory metadata query missed its source preset".into());
    }
    let previewed = browser
        .preview_key(
            &mut draft,
            &presets,
            super::browser::PresetBrowseKey::Submit,
        )?
        .ok_or("factory browser scoped preview missing")?;
    let previewed_name = previewed.name.clone();
    if previewed_name != scoped_match_names[0] {
        return Err("factory browser scoped preview order mismatch".into());
    }
    let previewed_status = factory_session_status(&draft).accessibility_text;
    if !previewed_status.contains("local changes") {
        return Err("factory browser preview did not remain local-edit state".into());
    }
    let chosen = browser.choose_match_named(&mut draft, &presets, 0, &scoped_match_names[0])?;
    if chosen.name != scoped_match_names[0] {
        return Err("factory browser explicit row choice mismatch".into());
    }
    let explicit_choice_cleared_query = browser.query().is_empty();
    let explicit_choice_cleared_cursor = browser.cursor().is_none();
    if !explicit_choice_cleared_query || !explicit_choice_cleared_cursor {
        return Err("factory browser explicit choice did not clear query/cursor".into());
    }

    browser.set_query("deep");
    if browser.matching_indices(&presets) != [1] {
        return Err("factory browser clear fixture query mismatch".into());
    }
    let patch_before_clear = draft.patch().clone();
    let clear_restore_match_index = browser
        .clear_query_to_selection(&presets, draft.name())
        .ok_or("factory browser clear did not restore selected identity")?;
    let clear_kept_draft_patch = draft.patch() == &patch_before_clear;
    let clear_view = factory_browser_view(&browser, &presets, &draft, frame);
    let clear_restored_selected_cursor = clear_view
        .rows
        .get(clear_restore_match_index)
        .is_some_and(|row| row.selected && row.cursor && row.name == draft.name());
    if !browser.query().is_empty() || !clear_kept_draft_patch || !clear_restored_selected_cursor {
        return Err("factory browser clear did not restore selection without mutation".into());
    }

    browser.set_query("deep");
    let stale_patch = draft.patch().clone();
    let stale_out_of_range_rejected = browser
        .choose_match_named(&mut draft, &presets, 1, "Deep Diction")
        .is_err();
    browser.set_query("cloud");
    let stale_mismatched_in_range_rejected = browser
        .choose_match_named(&mut draft, &presets, 0, "Deep Diction")
        .is_err();
    let stale_rejection_preserved_patch = draft.patch() == &stale_patch;
    if !stale_out_of_range_rejected
        || !stale_mismatched_in_range_rejected
        || !stale_rejection_preserved_patch
    {
        return Err("factory browser stale row activation was not rejected safely".into());
    }

    draft.set_plain("osc1.pos", 0.625)?;
    let edited_status = factory_session_status(&draft).accessibility_text;
    if !edited_status.contains("modified from factory") {
        return Err("factory browser edit did not mark factory modification".into());
    }
    draft.cancel();
    let cancel_restored_opening_patch = draft.patch() == &opening_patch;
    let canceled_status = factory_session_status(&draft).accessibility_text;
    if !cancel_restored_opening_patch || !canceled_status.contains("factory unmodified") {
        return Err("factory browser cancellation did not restore opening state".into());
    }

    Ok(FactoryBrowserVectorReport {
        compact,
        expanded,
        narrow_width_rejected: factory_browser_frame(239., 180.).is_err(),
        short_height_rejected: factory_browser_frame(300., 95.).is_err(),
        scoped_query,
        scoped_match_names,
        previewed_name,
        previewed_status,
        explicit_choice_cleared_query,
        explicit_choice_cleared_cursor,
        clear_restore_match_index,
        clear_restored_selected_cursor,
        clear_kept_draft_patch,
        stale_out_of_range_rejected,
        stale_mismatched_in_range_rejected,
        stale_rejection_preserved_patch,
        edited_status,
        cancel_restored_opening_patch,
        canceled_status,
        focus_order,
        hierarchy,
        preview_contract: "keyboard preview_move/preview_key preview locally; explicit choose/choose_match_named commits the editor selection",
        row_activation_contract: "row activation is immediate explicit choose_match_named selection with row identity validation, not hover preview",
    })
}

/// Deterministic cohesive ENV1 ADSR section evidence. The compact and
/// expanded views pin geometry, canonical tapers, editable readouts, preview
/// landmarks, retrigger/sustain feedback and stable keyboard focus order.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct EnvelopeAdsrVectorReport {
    pub compact: EnvelopeAdsrSectionView,
    pub expanded: EnvelopeAdsrSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order: Vec<usize>,
    pub focus_keys: Vec<String>,
    pub typed_attack_wire: Value,
    pub typed_attack_normalized: f64,
    pub fine_attack_wire: Value,
    pub fine_attack_delta: f64,
    pub sustain_cancel_restored_opening_patch: bool,
    pub retrigger_wire: Value,
    pub retrigger_mode: String,
    pub retrigger_feedback: String,
    pub sustain_feedback: String,
    pub preview_sample_count: usize,
    pub preview_peak: f32,
    pub preview_contract: &'static str,
    pub entry_contract: &'static str,
}

/// Validate the host-neutral ENV1 ADSR vectors. Exact entry and fine keyboard
/// movement replay through the same `ScalarTransaction` semantics used by all
/// scalar controls; no ADSR-specific parser or host parameter ID is involved.
pub fn validate_envelope_adsr_vectors(target: Target) -> Result<EnvelopeAdsrVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty.clone())?;
    let compact_height = envelope_adsr_required_height(true);
    let expanded_height = envelope_adsr_required_height(false);
    let compact = env1_adsr_view(&draft, 300., compact_height)?;
    let expanded = env1_adsr_view(&draft, 640., expanded_height)?;
    if !compact.frame.compact
        || compact.adsr_controls.len() != 4
        || compact.curve_controls.len() != 3
        || compact.preview.samples.len() != super::envelope::ENVELOPE_ADSR_PREVIEW_POINTS
    {
        return Err("compact ENV1 ADSR section shape mismatch".into());
    }
    if expanded.frame.compact
        || expanded.frame.preview_bounds.height <= compact.frame.preview_bounds.height
        || expanded.adsr_controls[0].bounds.width <= compact.adsr_controls[0].bounds.width
    {
        return Err("expanded ENV1 ADSR resize geometry mismatch".into());
    }
    if compact.adsr_controls[0].taper != EnvelopeAdsrTaper::Linear
        || compact.adsr_controls[1].taper != EnvelopeAdsrTaper::Log
        || compact.adsr_controls[3].taper != EnvelopeAdsrTaper::Log
        || compact
            .curve_controls
            .iter()
            .any(|control| control.taper != EnvelopeAdsrTaper::Linear)
    {
        return Err("ENV1 ADSR canonical taper mismatch".into());
    }

    let focus_keys = compact
        .adsr_controls
        .iter()
        .chain(compact.curve_controls.iter())
        .map(|control| control.key.clone())
        .chain(std::iter::once(compact.retrigger.key.clone()))
        .collect::<Vec<_>>();
    let focus_order = compact
        .adsr_controls
        .iter()
        .chain(compact.curve_controls.iter())
        .map(|control| control.focus_order)
        .chain(std::iter::once(compact.retrigger.focus_order))
        .collect::<Vec<_>>();
    let expected_keys = [
        "env1.attack",
        "env1.decay",
        "env1.sustain",
        "env1.release",
        "env1.attack_curve",
        "env1.decay_curve",
        "env1.release_curve",
        "env1.retrigger",
    ];
    if focus_order != [1, 2, 3, 4, 5, 6, 7, 8]
        || focus_keys.iter().map(String::as_str).ne(expected_keys)
    {
        return Err("ENV1 ADSR compact focus vector mismatch".into());
    }
    if compact
        .adsr_controls
        .iter()
        .any(|control| (control.keyboard_step - 0.01).abs() > VECTOR_EPSILON)
        || compact
            .adsr_controls
            .iter()
            .any(|control| (control.keyboard_fine_step - 0.001).abs() > VECTOR_EPSILON)
    {
        return Err("ENV1 ADSR keyboard precision vector mismatch".into());
    }

    let mut typed = rotary_control_begin(&draft, "env1.attack")
        .ok_or("ENV1 ADSR vector missing attack control")?;
    rotary_control_type(&mut typed, &mut draft, "0.25")?;
    typed.commit(&mut draft)?;
    let typed_attack_wire = draft.patch()["set"]
        .get("env1.attack")
        .cloned()
        .ok_or("ENV1 ADSR typed attack did not write canonical wire state")?;
    let typed_attack_normalized = ScalarControl::bind(&draft, "env1.attack")
        .ok_or("ENV1 ADSR typed attack control missing")?
        .normalized();
    if (typed_attack_normalized - 0.025).abs() > VECTOR_EPSILON {
        return Err(format!(
            "ENV1 ADSR typed attack mismatch: {typed_attack_normalized}"
        ));
    }

    let mut fine = rotary_control_begin(&draft, "env1.attack")
        .ok_or("ENV1 ADSR vector missing fine attack control")?;
    let gesture = fine.control().step_gesture(1., true);
    fine.change(&mut draft, gesture)?;
    fine.commit(&mut draft)?;
    let fine_attack_wire = draft.patch()["set"]
        .get("env1.attack")
        .cloned()
        .ok_or("ENV1 ADSR fine attack did not write canonical wire state")?;
    let fine_attack_normalized = ScalarControl::bind(&draft, "env1.attack")
        .ok_or("ENV1 ADSR fine attack control missing")?
        .normalized();
    let fine_attack_delta = fine_attack_normalized - typed_attack_normalized;
    if (fine_attack_delta - 0.001).abs() > VECTOR_EPSILON {
        return Err(format!(
            "ENV1 ADSR fine keyboard delta mismatch: {fine_attack_delta}"
        ));
    }

    let opening_after_attack = draft.patch().clone();
    let mut sustain_cancel = rotary_control_begin(&draft, "env1.sustain")
        .ok_or("ENV1 ADSR vector missing sustain control")?;
    let gesture = sustain_cancel.control().step_gesture(2., false);
    sustain_cancel.change(&mut draft, gesture)?;
    let end = sustain_cancel.cancel(&mut draft)?;
    let sustain_cancel_restored_opening_patch = draft.patch() == &opening_after_attack;
    if end != (ScalarGestureEnd::Cancel { restored: true })
        || !sustain_cancel_restored_opening_patch
    {
        return Err("ENV1 ADSR sustain cancellation did not restore exact state".into());
    }

    let mut retrigger = ScalarTransaction::begin(&draft, "env1.retrigger")
        .ok_or("ENV1 ADSR vector missing retrigger control")?;
    retrigger.change(&mut draft, Gesture::Type("legato".into()))?;
    retrigger.commit(&mut draft)?;
    let retrigger_wire = draft.patch()["set"]
        .get("env1.retrigger")
        .cloned()
        .ok_or("ENV1 ADSR retrigger did not write canonical wire state")?;
    let updated = env1_adsr_view(&draft, 300., compact_height)?;
    if updated.retrigger.value != "legato"
        || updated.preview.retrigger_mode != "legato"
        || !updated.retrigger_text.contains("continue attack progress")
    {
        return Err("ENV1 ADSR retrigger feedback mismatch".into());
    }
    let preview_peak = updated.preview.samples.iter().copied().fold(0., f32::max);
    if preview_peak < 0.95
        || updated.preview.sustain_start_x >= updated.preview.sustain_end_x
        || updated.preview.sustain_end_x > updated.preview.gate_off_x + 1e-6
    {
        return Err("ENV1 ADSR preview landmarks mismatch".into());
    }

    Ok(EnvelopeAdsrVectorReport {
        compact,
        expanded,
        narrow_width_rejected: super::envelope::envelope_adsr_frame(279., compact_height).is_err(),
        short_height_rejected: super::envelope::envelope_adsr_frame(300., compact_height - 1.)
            .is_err(),
        focus_order,
        focus_keys,
        typed_attack_wire,
        typed_attack_normalized,
        fine_attack_wire,
        fine_attack_delta,
        sustain_cancel_restored_opening_patch,
        retrigger_wire,
        retrigger_mode: updated.retrigger.value,
        retrigger_feedback: updated.retrigger_text,
        sustain_feedback: updated.sustain_text,
        preview_sample_count: updated.preview.samples.len(),
        preview_peak,
        preview_contract: "samples come from the canonical Forge envelope processor over gate-on/hold/gate-off; sustain markers and handles share normalized preview time",
        entry_contract: "exact entry is physical-unit canonical scalar input; coarse keyboard movement is 0.01 normalized and fine movement is exactly 0.001 normalized",
    })
}

/// Canonical machine-readable result of the cohesive filter-response section
/// vectors. The views are serializable host-neutral state; native painting,
/// scrolling, focus delivery, undo and publication remain consumer-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterResponseVectorReport {
    pub compact: FilterResponseSectionView,
    pub expanded: FilterResponseSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order: Vec<usize>,
    pub focus_keys: Vec<String>,
    pub typed_min_cutoff_wire: Value,
    pub typed_min_cutoff_normalized: f64,
    pub typed_max_cutoff_wire: Value,
    pub typed_max_cutoff_normalized: f64,
    pub min_cutoff_x: f32,
    pub max_cutoff_x: f32,
    pub fine_cutoff_delta: f64,
    pub typed_max_resonance_wire: Value,
    pub typed_max_resonance_normalized: f64,
    pub max_resonance_handle: f32,
    pub reset_cutoff_normalized: f64,
    pub reset_cutoff_text: String,
    pub reset_resonance_normalized: f64,
    pub reset_preserved_mode: String,
    pub reset_preserved_cascade: bool,
    pub resonance_cancel_restored_opening_patch: bool,
    pub off_preview_flat: bool,
    pub off_direct_manipulation_enabled: bool,
    pub stock_resonance_peak_db: f32,
    pub cascade_peak_db: f32,
    pub cascade_peak_delta_db: f32,
    pub extreme_peak_db: f32,
    pub extreme_peak_x: f32,
    pub extreme_positive_peak_clamped: bool,
    pub extreme_feedback: String,
    pub preview_sample_count: usize,
    pub preview_matches_canonical_analysis: bool,
    pub preview_contract: &'static str,
    pub entry_contract: &'static str,
}

fn commit_rotary_type(draft: &mut Draft, key: &str, text: &str) -> Result<f64, String> {
    let mut transaction = rotary_control_begin(draft, key)
        .ok_or_else(|| format!("filter response vector missing control {key}"))?;
    rotary_control_type(&mut transaction, draft, text)?;
    transaction.commit(draft)?;
    ScalarControl::bind(draft, key)
        .map(|control| control.normalized())
        .ok_or_else(|| format!("filter response vector missing committed control {key}"))
}

fn commit_rotary_reset(draft: &mut Draft, key: &str) -> Result<f64, String> {
    let mut transaction = rotary_control_begin(draft, key)
        .ok_or_else(|| format!("filter response vector missing control {key}"))?;
    transaction.change(draft, Gesture::Reset)?;
    transaction.commit(draft)?;
    ScalarControl::bind(draft, key)
        .map(|control| control.normalized())
        .ok_or_else(|| format!("filter response vector missing reset control {key}"))
}

fn commit_scalar_type(draft: &mut Draft, key: &str, text: &str) -> Result<(), String> {
    let mut transaction = ScalarTransaction::begin(draft, key)
        .ok_or_else(|| format!("filter response vector missing control {key}"))?;
    transaction.change(draft, Gesture::Type(text.into()))?;
    transaction.commit(draft)?;
    Ok(())
}

/// Validate compact/expanded geometry, focus order, canonical tapers, physical
/// endpoints, fine keyboard precision, safe reset/cancellation, off-state
/// preview truthfulness and unclamped cascade peak feedback for Filter 1.
pub fn validate_filter_response_vectors(
    target: Target,
) -> Result<FilterResponseVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty)?;
    let compact_height = filter_response_required_height(true);
    let expanded_height = filter_response_required_height(false);
    let compact = filter1_response_view(&draft, 300., compact_height)?;
    let expanded = filter1_response_view(&draft, 640., expanded_height)?;
    if !compact.frame.compact
        || compact.preview.samples.len() != super::analysis::Response::POINTS
        || compact.mode.choices.len() != 9
    {
        return Err("compact filter response section shape mismatch".into());
    }
    if expanded.frame.compact
        || expanded.frame.preview_bounds.height <= compact.frame.preview_bounds.height
        || expanded.cutoff.bounds.width <= compact.cutoff.bounds.width
        || (expanded.mode.bounds.y - expanded.cascade.bounds.y).abs() > 1e-6
        || (compact.mode.bounds.y - compact.cascade.bounds.y).abs() < 1.
        || compact.frame.axis_bounds.y < compact.frame.preview_bounds.bottom()
        || compact.frame.feedback_bounds.y < compact.frame.axis_bounds.bottom()
        || compact.frame.cutoff_control_bounds.y < compact.frame.feedback_bounds.bottom()
    {
        return Err("expanded filter response resize geometry mismatch".into());
    }
    if compact.cutoff.taper != FilterResponseTaper::Log
        || compact.resonance.taper != FilterResponseTaper::Linear
        || compact.cutoff.unit != "Hz"
        || compact.resonance.unit != "r"
    {
        return Err("filter response canonical taper/unit mismatch".into());
    }
    let focus_keys = [
        compact.cutoff.key.clone(),
        compact.resonance.key.clone(),
        compact.mode.key.clone(),
        compact.cascade.key.clone(),
        compact.negative.key.clone(),
    ]
    .into_iter()
    .collect::<Vec<_>>();
    let focus_order = [
        compact.cutoff.focus_order,
        compact.resonance.focus_order,
        compact.mode.focus_order,
        compact.cascade.focus_order,
        compact.negative.focus_order,
    ]
    .into_iter()
    .collect::<Vec<_>>();
    if focus_keys
        != [
            "filter1.cutoff",
            "filter1.resonance",
            "filter1.mode",
            "filter1.cascade",
            "filter1.negative",
        ]
        || focus_order != [1, 2, 3, 4, 5]
    {
        return Err("filter response compact focus vector mismatch".into());
    }
    if (compact.cutoff.keyboard_step - 0.01).abs() > VECTOR_EPSILON
        || (compact.cutoff.keyboard_fine_step - 0.001).abs() > VECTOR_EPSILON
        || (compact.resonance.keyboard_step - 0.01).abs() > VECTOR_EPSILON
        || (compact.resonance.keyboard_fine_step - 0.001).abs() > VECTOR_EPSILON
    {
        return Err("filter response keyboard precision vector mismatch".into());
    }

    let default_cutoff = compact.cutoff.normalized;
    let mut fine = rotary_control_begin(&draft, "filter1.cutoff")
        .ok_or("filter response vector missing fine cutoff control")?;
    let gesture = fine.control().step_gesture(1., true);
    fine.change(&mut draft, gesture)?;
    fine.commit(&mut draft)?;
    let fine_cutoff_delta = ScalarControl::bind(&draft, "filter1.cutoff")
        .ok_or("filter response vector missing fine cutoff result")?
        .normalized()
        - default_cutoff;
    if (fine_cutoff_delta - 0.001).abs() > VECTOR_EPSILON {
        return Err(format!(
            "filter response fine cutoff delta mismatch: {fine_cutoff_delta}"
        ));
    }
    commit_rotary_reset(&mut draft, "filter1.cutoff")?;

    let typed_min_cutoff_normalized = commit_rotary_type(&mut draft, "filter1.cutoff", "20 Hz")?;
    let typed_min_cutoff_wire = draft.patch()["set"]
        .get("filter1.cutoff")
        .cloned()
        .ok_or("filter response minimum cutoff did not write canonical wire state")?;
    let min_view = filter1_response_view(&draft, 300., compact_height)?;
    let min_cutoff_x = min_view.preview.cutoff_x;
    if typed_min_cutoff_normalized != 0. || min_cutoff_x != 0. {
        return Err("filter response minimum cutoff endpoint mismatch".into());
    }

    let typed_max_cutoff_normalized = commit_rotary_type(&mut draft, "filter1.cutoff", "20 kHz")?;
    let typed_max_cutoff_wire = draft.patch()["set"]
        .get("filter1.cutoff")
        .cloned()
        .ok_or("filter response maximum cutoff did not write canonical wire state")?;
    let max_view = filter1_response_view(&draft, 300., compact_height)?;
    let max_cutoff_x = max_view.preview.cutoff_x;
    if typed_max_cutoff_normalized != 1. || max_cutoff_x != 1. {
        return Err("filter response maximum cutoff endpoint mismatch".into());
    }
    commit_rotary_reset(&mut draft, "filter1.cutoff")?;

    let typed_max_resonance_normalized = commit_rotary_type(&mut draft, "filter1.resonance", "1")?;
    let typed_max_resonance_wire = draft.patch()["set"]
        .get("filter1.resonance")
        .cloned()
        .ok_or("filter response maximum resonance did not write canonical wire state")?;
    let resonance_view = filter1_response_view(&draft, 300., compact_height)?;
    let max_resonance_handle = resonance_view.preview.resonance;
    if typed_max_resonance_normalized != 1. || max_resonance_handle != 1. {
        return Err("filter response maximum resonance endpoint mismatch".into());
    }

    let opening_after_endpoints = draft.patch().clone();
    let mut cancel = rotary_control_begin(&draft, "filter1.resonance")
        .ok_or("filter response vector missing resonance cancellation control")?;
    let gesture = cancel.control().step_gesture(-2., false);
    cancel.change(&mut draft, gesture)?;
    let end = cancel.cancel(&mut draft)?;
    let resonance_cancel_restored_opening_patch = draft.patch() == &opening_after_endpoints;
    if end != (ScalarGestureEnd::Cancel { restored: true })
        || !resonance_cancel_restored_opening_patch
    {
        return Err("filter response resonance cancellation did not restore exact state".into());
    }

    commit_scalar_type(&mut draft, "filter1.mode", "off")?;
    let off_view = filter1_response_view(&draft, 300., compact_height)?;
    let off_preview_flat = off_view.preview.samples.iter().all(|sample| *sample == 0.);
    if !off_preview_flat
        || off_view.preview.direct_manipulation_enabled
        || off_view.preview.peak_db.is_some()
    {
        return Err("filter response off preview is not truthful".into());
    }
    commit_scalar_type(&mut draft, "filter1.mode", "low")?;

    commit_rotary_type(&mut draft, "filter1.resonance", "0.47")?;
    let stock_view = filter1_response_view(&draft, 300., compact_height)?;
    let stock_resonance_peak_db = stock_view
        .preview
        .peak_db
        .ok_or("filter response stock resonance peak missing")?;

    let mut cascade = ScalarTransaction::begin(&draft, "filter1.cascade")
        .ok_or("filter response vector missing cascade control")?;
    cascade.change(&mut draft, Gesture::SetPosition(1.))?;
    cascade.commit(&mut draft)?;
    let cascade_view = filter1_response_view(&draft, 300., compact_height)?;
    let cascade_peak_db = cascade_view
        .preview
        .peak_db
        .ok_or("filter response cascade peak missing")?;
    let cascade_peak_delta_db = cascade_peak_db - stock_resonance_peak_db;
    if cascade_peak_db < stock_resonance_peak_db * 1.9
        || cascade_peak_db > stock_resonance_peak_db * 2.1
    {
        return Err(format!(
            "filter response cascade peak mismatch: {stock_resonance_peak_db} -> {cascade_peak_db}"
        ));
    }

    commit_rotary_type(&mut draft, "filter1.resonance", "1")?;
    let extreme_view = filter1_response_view(&draft, 300., compact_height)?;
    let extreme_peak_db = extreme_view
        .preview
        .peak_db
        .ok_or("filter response extreme peak missing")?;
    let extreme_peak_x = extreme_view
        .preview
        .peak_x
        .ok_or("filter response extreme peak position missing")?;
    if extreme_peak_db <= super::analysis::Response::RANGE_DB as f32
        || !extreme_view.preview.positive_peak_clamped
        || !extreme_view
            .gain_text
            .contains("display clamps above +36 dB")
    {
        return Err("filter response extreme cascade peak feedback mismatch".into());
    }
    let canonical = super::analysis::Response::read(&draft, 1).curve();
    let preview_matches_canonical_analysis = extreme_view.preview.samples == canonical;
    if !preview_matches_canonical_analysis {
        return Err("filter response preview diverged from canonical analysis".into());
    }

    let reset_cutoff_normalized = commit_rotary_reset(&mut draft, "filter1.cutoff")?;
    let reset_resonance_normalized = commit_rotary_reset(&mut draft, "filter1.resonance")?;
    let reset_view = filter1_response_view(&draft, 300., compact_height)?;
    if (reset_cutoff_normalized - default_cutoff).abs() > VECTOR_EPSILON
        || reset_resonance_normalized != 0.
        || reset_view.mode.value != "low"
        || !reset_view.cascade.value
    {
        return Err("filter response safe reset did not preserve independent state".into());
    }

    Ok(FilterResponseVectorReport {
        compact,
        expanded,
        narrow_width_rejected: filter_response_frame(279., compact_height).is_err(),
        short_height_rejected: filter_response_frame(300., compact_height - 1.).is_err(),
        focus_order,
        focus_keys,
        typed_min_cutoff_wire,
        typed_min_cutoff_normalized,
        typed_max_cutoff_wire,
        typed_max_cutoff_normalized,
        min_cutoff_x,
        max_cutoff_x,
        fine_cutoff_delta,
        typed_max_resonance_wire,
        typed_max_resonance_normalized,
        max_resonance_handle,
        reset_cutoff_normalized,
        reset_cutoff_text: reset_view.cutoff.value_text,
        reset_resonance_normalized,
        reset_preserved_mode: reset_view.mode.value,
        reset_preserved_cascade: reset_view.cascade.value,
        resonance_cancel_restored_opening_patch,
        off_preview_flat,
        off_direct_manipulation_enabled: off_view.preview.direct_manipulation_enabled,
        stock_resonance_peak_db,
        cascade_peak_db,
        cascade_peak_delta_db,
        extreme_peak_db,
        extreme_peak_x,
        extreme_positive_peak_clamped: extreme_view.preview.positive_peak_clamped,
        extreme_feedback: extreme_view.gain_text,
        preview_sample_count: extreme_view.preview.samples.len(),
        preview_matches_canonical_analysis,
        preview_contract: "samples come from the canonical Forge filter analysis at 48 kHz over a 20 Hz–20 kHz log axis; samples are normalized to ±36 dB while peak_db/peak_x remain unclamped truthful gain feedback",
        entry_contract: "exact entry is physical-unit canonical scalar input; coarse keyboard movement is 0.01 normalized and fine movement is exactly 0.001 normalized",
    })
}

/// Canonical machine-readable result of the cohesive oscillator section
/// vectors. The views are serializable host-neutral state; native painting,
/// scrolling, focus delivery, undo and publication remain consumer-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct OscillatorSectionVectorReport {
    pub compact: OscillatorSectionView,
    pub expanded: OscillatorSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order: Vec<usize>,
    pub focus_keys: Vec<String>,
    pub table_choice_count: usize,
    pub default_status: String,
    pub default_osc1_level: String,
    pub default_osc2_level: String,
    pub typed_min_position_wire: Value,
    pub typed_min_position_normalized: f64,
    pub typed_max_position_wire: Value,
    pub typed_max_position_normalized: f64,
    pub fine_position_delta: f64,
    pub typed_min_detune_normalized: f64,
    pub typed_max_detune_normalized: f64,
    pub typed_min_curve_normalized: f64,
    pub typed_max_curve_normalized: f64,
    pub typed_max_unison_wire: Value,
    pub typed_max_unison_normalized: f64,
    pub independent_positions: [f64; 2],
    pub independent_levels: [f64; 2],
    pub active_frames_follow_independent_positions: bool,
    pub preview_matches_canonical_analysis: bool,
    pub preview_sample_count: usize,
    pub preview_frame_count: usize,
    pub position_cancel_restored_opening_patch: bool,
    pub reset_position_normalized: f64,
    pub reset_detune_normalized: f64,
    pub reset_detune_text: String,
    pub reset_preserved_table: String,
    pub reset_preserved_warp_mode: String,
    pub reset_preserved_curve_normalized: f64,
    pub pitch_feedback: String,
    pub pitch_detune_normalized: f64,
    pub pitch_curve_normalized: f64,
    pub stale_frame_bank_rejected: bool,
    pub preview_contract: &'static str,
    pub entry_contract: &'static str,
}

fn commit_type_normalized(draft: &mut Draft, key: &str, text: &str) -> Result<f64, String> {
    commit_scalar_type(draft, key, text)?;
    ScalarControl::bind(draft, key)
        .map(|control| control.normalized())
        .ok_or_else(|| format!("oscillator vector missing committed control {key}"))
}

fn commit_scalar_reset(draft: &mut Draft, key: &str) -> Result<f64, String> {
    let mut transaction = ScalarTransaction::begin(draft, key)
        .ok_or_else(|| format!("oscillator vector missing control {key}"))?;
    transaction.change(draft, Gesture::Reset)?;
    transaction.commit(draft)?;
    ScalarControl::bind(draft, key)
        .map(|control| control.normalized())
        .ok_or_else(|| format!("oscillator vector missing reset control {key}"))
}

/// Validate compact/expanded geometry, focus order, canonical source/tuning
/// metadata, exact endpoints, independent Osc 1/Osc 2 state, active-frame
/// analysis, safe reset/cancellation and pitch-unit feedback.
pub fn validate_oscillator_section_vectors(
    target: Target,
) -> Result<OscillatorSectionVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty)?;
    let compact_height = oscillator_section_required_height(true);
    let expanded_height = oscillator_section_required_height(false);
    let compact = osc1_section_view(&draft, 300., compact_height)?;
    let expanded = osc1_section_view(&draft, 640., expanded_height)?;
    if !compact.frame.compact
        || expanded.frame.compact
        || compact.preview.samples.len() != rizz_dsp::forge::tables::CYCLE
        || compact.table.choices.len() != rizz_dsp::forge::recipes::ALL.len()
    {
        return Err("compact oscillator section shape mismatch".into());
    }
    let compact_tuning_rows = {
        let mut rows = compact
            .frame
            .tuning_control_bounds
            .iter()
            .map(|bounds| bounds.y.to_bits())
            .collect::<Vec<_>>();
        rows.sort_unstable();
        rows.dedup();
        rows.len()
    };
    if compact_tuning_rows < 2 {
        return Err("compact oscillator tuning rows did not wrap".into());
    }
    if expanded
        .frame
        .tuning_control_bounds
        .iter()
        .any(|bounds| bounds.y != expanded.frame.tuning_control_bounds[0].y)
    {
        return Err("expanded oscillator tuning controls should share one row".into());
    }
    let hit_bounds = Vec::from_iter(
        [
            compact.table.bounds,
            compact.warp_mode.bounds,
            compact.preview.bounds,
        ]
        .into_iter()
        .chain(
            compact
                .primary_controls
                .iter()
                .map(|control| control.bounds),
        )
        .chain(compact.tuning_controls.iter().map(|control| control.bounds)),
    );
    let overlaps = |a: LogicalRect, b: LogicalRect| {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    };
    if hit_bounds.iter().any(|bounds| {
        bounds.width < ROTARY_CONTROL_MINIMUM_SIZE.width
            || bounds.right() > compact.frame.width
            || bounds.bottom() > compact.frame.required_height
    }) || hit_bounds.iter().enumerate().any(|(index, bounds)| {
        hit_bounds
            .iter()
            .skip(index + 1)
            .any(|other| overlaps(*bounds, *other))
    }) {
        return Err("compact oscillator logical hit geometry mismatch".into());
    }
    if compact.primary_controls[0].taper != OscillatorScalarTaper::Linear
        || compact.tuning_controls[0].taper != OscillatorScalarTaper::Integer
        || compact.tuning_controls[2].taper != OscillatorScalarTaper::Log
        || compact.tuning_controls[1].unit != "cents"
        || compact.tuning_controls[2].unit != "r"
    {
        return Err("oscillator canonical taper/unit mismatch".into());
    }
    let focus_keys = vec![
        compact.table.key.clone(),
        compact.warp_mode.key.clone(),
        compact.primary_controls[0].key.clone(),
        compact.primary_controls[1].key.clone(),
        compact.primary_controls[2].key.clone(),
        compact.tuning_controls[0].key.clone(),
        compact.tuning_controls[1].key.clone(),
        compact.tuning_controls[2].key.clone(),
        compact.tuning_controls[3].key.clone(),
        compact.tuning_controls[4].key.clone(),
        compact.tuning_controls[5].key.clone(),
    ];
    let focus_order = vec![
        compact.table.focus_order,
        compact.warp_mode.focus_order,
        compact.primary_controls[0].focus_order,
        compact.primary_controls[1].focus_order,
        compact.primary_controls[2].focus_order,
        compact.tuning_controls[0].focus_order,
        compact.tuning_controls[1].focus_order,
        compact.tuning_controls[2].focus_order,
        compact.tuning_controls[3].focus_order,
        compact.tuning_controls[4].focus_order,
        compact.tuning_controls[5].focus_order,
    ];
    if focus_keys
        != [
            "osc1.table",
            "osc1.warp.mode",
            "osc1.pos",
            "osc1.level",
            "osc1.warp.amount",
            "osc1.unison",
            "osc1.detune",
            "osc1.curve",
            "osc1.spread",
            "osc1.blend",
            "osc1.random",
        ]
        || focus_order != (1..=11).collect::<Vec<_>>()
    {
        return Err("oscillator focus vector mismatch".into());
    }
    if (compact.primary_controls[0].keyboard_step - 0.01).abs() > VECTOR_EPSILON
        || (compact.primary_controls[0].keyboard_fine_step - 0.001).abs() > VECTOR_EPSILON
    {
        return Err("oscillator keyboard precision vector mismatch".into());
    }
    let default_status = compact.status_text.clone();
    let default_osc1_level = compact.primary_controls[1].value_text.clone();
    let default_osc2_level = oscillator_section_view(&draft, 2, 300., compact_height)?
        .primary_controls[1]
        .value_text
        .clone();

    let default_position = compact.primary_controls[0].normalized;
    let mut fine = rotary_control_begin(&draft, "osc1.pos")
        .ok_or("oscillator vector missing fine position control")?;
    let gesture = fine.control().step_gesture(1., true);
    fine.change(&mut draft, gesture)?;
    fine.commit(&mut draft)?;
    let fine_position_delta = ScalarControl::bind(&draft, "osc1.pos")
        .ok_or("oscillator vector missing fine position result")?
        .normalized()
        - default_position;
    if (fine_position_delta - 0.001).abs() > VECTOR_EPSILON {
        return Err(format!(
            "oscillator fine position delta mismatch: {fine_position_delta}"
        ));
    }
    commit_scalar_reset(&mut draft, "osc1.pos")?;

    let typed_min_position_normalized = commit_type_normalized(&mut draft, "osc1.pos", "0")?;
    let typed_min_position_wire = draft.patch()["set"]
        .get("osc1.pos")
        .cloned()
        .ok_or("oscillator minimum position did not write canonical wire state")?;
    let typed_max_position_normalized = commit_type_normalized(&mut draft, "osc1.pos", "1")?;
    let typed_max_position_wire = draft.patch()["set"]
        .get("osc1.pos")
        .cloned()
        .ok_or("oscillator maximum position did not write canonical wire state")?;
    if typed_min_position_normalized != 0. || typed_max_position_normalized != 1. {
        return Err("oscillator position endpoint mismatch".into());
    }

    let typed_min_detune_normalized = commit_type_normalized(&mut draft, "osc1.detune", "0 cents")?;
    let typed_max_detune_normalized =
        commit_type_normalized(&mut draft, "osc1.detune", "100 cents")?;
    let typed_min_curve_normalized = commit_type_normalized(&mut draft, "osc1.curve", "0.25 r")?;
    let typed_max_curve_normalized = commit_type_normalized(&mut draft, "osc1.curve", "4 r")?;
    commit_scalar_type(&mut draft, "osc1.unison", "16")?;
    let typed_max_unison_wire = draft.patch()["set"]
        .get("osc1.unison")
        .cloned()
        .ok_or("oscillator maximum unison did not write canonical wire state")?;
    let typed_max_unison_normalized = ScalarControl::bind(&draft, "osc1.unison")
        .ok_or("oscillator vector missing maximum unison")?
        .normalized();
    if typed_min_detune_normalized != 0.
        || typed_max_detune_normalized != 1.
        || typed_min_curve_normalized != 0.
        || typed_max_curve_normalized != 1.
        || typed_max_unison_normalized != 1.
    {
        return Err("oscillator tuning endpoint mismatch".into());
    }

    commit_type_normalized(&mut draft, "osc1.pos", "0.75")?;
    commit_type_normalized(&mut draft, "osc2.pos", "0.25")?;
    commit_type_normalized(&mut draft, "osc1.level", "0.8")?;
    commit_type_normalized(&mut draft, "osc2.level", "0.2")?;
    let osc1_view = oscillator_section_view(&draft, 1, 300., compact_height)?;
    let osc2_view = oscillator_section_view(&draft, 2, 300., compact_height)?;
    let independent_positions = [
        osc1_view.primary_controls[0].normalized,
        osc2_view.primary_controls[0].normalized,
    ];
    let independent_levels = [
        osc1_view.primary_controls[1].normalized,
        osc2_view.primary_controls[1].normalized,
    ];
    if (independent_positions[0] - 0.75).abs() > VECTOR_EPSILON
        || (independent_positions[1] - 0.25).abs() > VECTOR_EPSILON
        || (independent_levels[0] - 0.8).abs() > VECTOR_EPSILON
        || (independent_levels[1] - 0.2).abs() > VECTOR_EPSILON
    {
        return Err("oscillator independent A/B state mismatch".into());
    }
    let active_frames_follow_independent_positions = osc1_view.preview.position == 0.75
        && osc2_view.preview.position == 0.25
        && osc1_view.preview.samples != osc2_view.preview.samples;
    if !active_frames_follow_independent_positions {
        return Err("oscillator active frames do not follow independent positions".into());
    }
    let recipe = rizz_dsp::forge::recipes::find(&osc1_view.table.value)
        .ok_or("oscillator vector missing canonical table recipe")?;
    let canonical_frames = super::analysis::Frames::build(recipe);
    let canonical_samples = canonical_frames.samples(osc1_view.preview.position);
    let preview_matches_canonical_analysis = osc1_view.preview.samples == canonical_samples
        && osc1_view.preview.frame_count == canonical_frames.frame_count();
    if !preview_matches_canonical_analysis {
        return Err("oscillator active frame diverged from canonical analysis".into());
    }

    let opening_after_independent = draft.patch().clone();
    let mut cancel = rotary_control_begin(&draft, "osc1.pos")
        .ok_or("oscillator vector missing cancellation control")?;
    let gesture = cancel.control().step_gesture(-2., false);
    cancel.change(&mut draft, gesture)?;
    let end = cancel.cancel(&mut draft)?;
    let position_cancel_restored_opening_patch = draft.patch() == &opening_after_independent;
    if end != (ScalarGestureEnd::Cancel { restored: true })
        || !position_cancel_restored_opening_patch
    {
        return Err("oscillator cancellation did not restore exact state".into());
    }

    commit_scalar_type(&mut draft, "osc1.table", "Felt Tooth")?;
    commit_scalar_type(&mut draft, "osc1.warp.mode", "bend")?;
    commit_type_normalized(&mut draft, "osc1.detune", "25 cents")?;
    let pitch_curve_normalized = commit_type_normalized(&mut draft, "osc1.curve", "2 r")?;
    let pitch_view = oscillator_section_view(&draft, 1, 300., compact_height)?;
    let pitch_detune_normalized = pitch_view.tuning_controls[1].normalized;
    let pitch_feedback = pitch_view.tuning_text.clone();
    if (pitch_detune_normalized - 0.25).abs() > VECTOR_EPSILON
        || (pitch_curve_normalized - 0.75).abs() > VECTOR_EPSILON
        || !pitch_feedback.contains("detune 25.00 cents")
        || !pitch_feedback.contains("curve 2.000 r")
    {
        return Err("oscillator pitch-unit feedback mismatch".into());
    }

    let reset_position_normalized = commit_scalar_reset(&mut draft, "osc1.pos")?;
    let reset_detune_normalized = commit_scalar_reset(&mut draft, "osc1.detune")?;
    let reset_view = oscillator_section_view(&draft, 1, 300., compact_height)?;
    let reset_preserved_curve_normalized = reset_view.tuning_controls[2].normalized;
    let reset_preserved_table = reset_view.table.value.clone();
    let reset_preserved_warp_mode = reset_view.warp_mode.value.clone();
    if reset_position_normalized != 0.
        || (reset_detune_normalized - 0.1).abs() > VECTOR_EPSILON
        || reset_view.tuning_controls[1].value_text != "10.00 cents"
        || reset_preserved_table != "Felt Tooth"
        || reset_preserved_warp_mode != "bend"
        || (reset_preserved_curve_normalized - 0.75).abs() > VECTOR_EPSILON
    {
        return Err("oscillator safe reset did not preserve independent state".into());
    }
    let stale_frame_bank_rejected = super::oscillator::oscillator_section_view_with_frames(
        &draft,
        1,
        300.,
        compact_height,
        &canonical_frames,
    )
    .is_err();

    Ok(OscillatorSectionVectorReport {
        compact,
        expanded,
        narrow_width_rejected: oscillator_section_frame(279., compact_height).is_err(),
        short_height_rejected: oscillator_section_frame(300., compact_height - 1.).is_err(),
        focus_order,
        focus_keys,
        table_choice_count: rizz_dsp::forge::recipes::ALL.len(),
        default_status,
        default_osc1_level,
        default_osc2_level,
        typed_min_position_wire,
        typed_min_position_normalized,
        typed_max_position_wire,
        typed_max_position_normalized,
        fine_position_delta,
        typed_min_detune_normalized,
        typed_max_detune_normalized,
        typed_min_curve_normalized,
        typed_max_curve_normalized,
        typed_max_unison_wire,
        typed_max_unison_normalized,
        independent_positions,
        independent_levels,
        active_frames_follow_independent_positions,
        preview_matches_canonical_analysis,
        preview_sample_count: osc1_view.preview.samples.len(),
        preview_frame_count: osc1_view.preview.frame_count,
        position_cancel_restored_opening_patch,
        reset_position_normalized,
        reset_detune_normalized,
        reset_detune_text: reset_view.tuning_controls[1].value_text.clone(),
        reset_preserved_table,
        reset_preserved_warp_mode,
        reset_preserved_curve_normalized,
        pitch_feedback,
        pitch_detune_normalized,
        pitch_curve_normalized,
        stale_frame_bank_rejected,
        preview_contract: "samples are the canonical interpolated wavetable frame for the selected table and position; horizontal direct manipulation edits oscN.pos through the canonical scalar transaction",
        entry_contract: "exact entry is physical-unit canonical scalar input; continuous coarse keyboard movement is 0.01 normalized and fine movement is exactly 0.001 normalized",
    })
}

/// Canonical machine-readable result of the factory preset/session journey.
/// This witness uses the same editor binding hosts use, but document mutation,
/// undo publication, focus routing, persistence and native presentation remain
/// consumer-owned. The exact strings are semantic evidence, not localized UI
/// copy requirements.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SessionWorkflowReport {
    pub opening_name: String,
    pub opening_status: String,
    pub opening_factory_status: String,
    pub edited_status: String,
    pub edited_factory_status: String,
    pub edited_scalar_normalized: f64,
    pub switched_name: String,
    pub switched_status: String,
    pub switched_factory_status: String,
    pub cancel_restored_opening_patch: bool,
    pub canceled_status: String,
    pub canceled_factory_status: String,
    pub apply_replaced_patch: bool,
    pub apply_preset_token: String,
    pub apply_scalar_normalized: f64,
    pub reopened_name: String,
    pub reopened_status: String,
    pub reopened_factory_status: String,
    pub reopened_scalar_normalized: f64,
    pub reopened_revision: u64,
    pub stale_editor_apply_rejected: bool,
}

fn workflow_factory_preset(name: &str) -> Result<Preset, String> {
    let factory = rizz_dsp::forge::presets::find(name)
        .ok_or_else(|| format!("missing workflow factory preset {name}"))?;
    Ok(Preset {
        name: factory.name.into(),
        patch: serde_json::from_str(&factory.patch_json())
            .map_err(|error| format!("invalid workflow factory patch {name}: {error}"))?,
        mappings: Vec::new(),
    })
}

fn workflow_track(target: Target, patch_json: String) -> Track {
    Track::new(target.track, "Forge bass", Rgb::new(30, 180, 200)).with_native_instrument(Some(
        NativeInstrumentSlot {
            id: target.slot,
            enabled: true,
            patch_json,
        },
    ))
}

fn type_scalar_position(draft: &mut Draft, key: &str, text: &str) -> Result<f64, String> {
    let mut transaction = rotary_control_begin(draft, key)
        .ok_or_else(|| format!("missing workflow rotary control {key}"))?;
    rotary_control_type(&mut transaction, draft, text)?;
    transaction.commit(draft)?;
    ScalarControl::bind(draft, key)
        .map(|control| control.normalized())
        .ok_or_else(|| format!("missing workflow scalar after commit {key}"))
}

/// Validate the compact factory preset/session journey: open a factory sound,
/// expose its clean name/state, adjust one scalar, switch sounds, prove cancel
/// is local and lossless, then apply and reopen the committed session state.
/// `opening`/`edited`/`reopened` statuses are the canonical accessible state
/// pairs hosts should expose; actual focus order and platform focus delivery
/// remain consumer-owned and are covered by the accessibility focus contract.
pub fn validate_session_workflow(target: Target) -> Result<SessionWorkflowReport, String> {
    let opening = workflow_factory_preset("Wobble 1/8T")?;
    let switched = workflow_factory_preset("Deep Diction")?;
    let mut track = workflow_track(target, opening.patch.to_string());
    let mut editor = SlotEditor::open(&track, target.revision)?;

    let opening_name = editor.draft().name().to_owned();
    let opening_status = editor.draft().accessibility_status();
    let opening_factory_status = editor.draft().factory_accessibility_status();
    if opening_name != "Wobble 1/8T"
        || opening_status != "Wobble 1/8T · saved patch"
        || opening_factory_status != "Wobble 1/8T · factory unmodified"
    {
        return Err("session workflow opening state mismatch".into());
    }

    let edited_scalar = type_scalar_position(editor.draft_mut(), "osc1.pos", "0.75")?;
    let edited_status = editor.draft().accessibility_status();
    let edited_factory_status = editor.draft().factory_accessibility_status();
    if (edited_scalar - 0.75).abs() > VECTOR_EPSILON
        || edited_status != "Wobble 1/8T · local changes"
        || edited_factory_status != "Wobble 1/8T · modified from factory"
    {
        return Err("session workflow scalar edit state mismatch".into());
    }

    editor.draft_mut().select(&switched)?;
    let switched_name = editor.draft().name().to_owned();
    let switched_status = editor.draft().accessibility_status();
    let switched_factory_status = editor.draft().factory_accessibility_status();
    if switched_name != "Deep Diction"
        || switched_status != "Deep Diction · local changes"
        || switched_factory_status != "Deep Diction · factory unmodified"
    {
        return Err("session workflow switched preset state mismatch".into());
    }

    editor.cancel()?;
    let canceled_status = editor.draft().accessibility_status();
    let canceled_factory_status = editor.draft().factory_accessibility_status();
    let cancel_restored = editor.draft().patch() == &opening.patch;
    if !cancel_restored
        || canceled_status != opening_status
        || canceled_factory_status != opening_factory_status
    {
        return Err("session workflow cancellation did not restore opening sound".into());
    }

    editor.draft_mut().select(&switched)?;
    let apply_scalar = type_scalar_position(editor.draft_mut(), "osc1.pos", "0.625")?;
    let request = editor
        .apply_request(&track, target.revision)?
        .ok_or("session workflow edit produced no apply request")?;
    if !request.replace
        || request.body["preset"] != json!("Deep Diction")
        || (apply_scalar - 0.625).abs() > VECTOR_EPSILON
    {
        return Err("session workflow apply request mismatch".into());
    }

    let reopen_revision = target.revision + 1;
    let mut slot = track.native_instrument().unwrap().clone();
    slot.patch_json = request.body.to_string();
    track = track.with_native_instrument(Some(slot));
    let reopened_editor = SlotEditor::open(&track, reopen_revision)?;
    let reopened_name = reopened_editor.draft().name().to_owned();
    let reopened_status = reopened_editor.draft().accessibility_status();
    let reopened_factory_status = reopened_editor.draft().factory_accessibility_status();
    let reopened_scalar = ScalarControl::bind(reopened_editor.draft(), "osc1.pos")
        .map(|control| control.normalized())
        .ok_or("missing reopened workflow scalar")?;
    if reopened_name != "Deep Diction"
        || reopened_status != "Deep Diction · saved patch"
        || reopened_factory_status != "Deep Diction · modified from factory"
        || (reopened_scalar - 0.625).abs() > VECTOR_EPSILON
    {
        return Err("session workflow reopened state mismatch".into());
    }
    let stale_rejected = editor
        .apply_request(&track, reopen_revision)
        .is_err_and(|error| error.contains("revision"));
    if !stale_rejected {
        return Err("session workflow stale editor was not rejected".into());
    }

    Ok(SessionWorkflowReport {
        opening_name,
        opening_status,
        opening_factory_status,
        edited_status,
        edited_factory_status,
        edited_scalar_normalized: edited_scalar,
        switched_name,
        switched_status,
        switched_factory_status,
        cancel_restored_opening_patch: cancel_restored,
        canceled_status,
        canceled_factory_status,
        apply_replaced_patch: request.replace,
        apply_preset_token: request.body["preset"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        apply_scalar_normalized: apply_scalar,
        reopened_name,
        reopened_status,
        reopened_factory_status,
        reopened_scalar_normalized: reopened_scalar,
        reopened_revision: reopen_revision,
        stale_editor_apply_rejected: stale_rejected,
    })
}

// ---------- Accessibility reference vectors ----------

/// Canonical keyboard-roving membership for one deep-editor section. Visual
/// layout remains responsive and host-owned; this is the semantic order a
/// host exposes to keyboard and assistive-technology navigation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilitySectionVector {
    pub index: usize,
    pub title: &'static str,
    pub caption: &'static str,
    pub control_keys: Vec<&'static str>,
}

/// Representative accessibility metadata for one scalar flavor. The values
/// are validated against canonical descriptors instead of copied into host
/// harnesses by hand.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilityControlVector {
    pub key: &'static str,
    pub section_caption: Option<&'static str>,
    pub role: &'static str,
    pub fallback_label: String,
    pub help: &'static str,
    pub default_readout: String,
    pub default_normalized: f64,
    pub normalized_step: f64,
}

/// Before/after editable value text for one successful scalar interaction.
/// `value_announcement` is intentionally the canonical readout after the
/// terminal mutation; consumers must not reformat physical units or labels.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilityEditableValueVector {
    pub vector_id: &'static str,
    pub key: &'static str,
    pub fallback_label: String,
    pub before_readout: String,
    pub after_readout: String,
    pub value_announcement: String,
}

/// Canonical keyboard, precision, exact-entry and announcement evidence for
/// one control in the seven-control playable rotary surface. The vector uses
/// logical host-neutral operations; native key delivery and focus objects are
/// still consumer-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryAccessibilityVector {
    pub key: &'static str,
    pub caption: &'static str,
    pub focus_index: usize,
    pub previous_focus_key: &'static str,
    pub next_focus_key: &'static str,
    pub accessibility_label: String,
    pub accessibility_help: String,
    pub normalized_step: f64,
    pub default_readout: String,
    pub typed_input: &'static str,
    pub typed_readout: String,
    pub value_announcement: String,
    pub invalid_input: &'static str,
    pub invalid_rejected: bool,
    pub invalid_error: String,
    pub invalid_readout: String,
    pub invalid_retry_committed: bool,
    pub invalid_retry_readout: String,
    pub coarse_step_delta: f64,
    pub coarse_step_readout: String,
    pub fine_step_delta: f64,
    pub fine_step_readout: String,
    pub fine_step_is_tighter: bool,
    pub escape_cancel_restored: bool,
    pub escape_restored_readout: String,
    pub reset_committed: bool,
    pub reset_readout: String,
    pub reset_restored_default: bool,
}

/// Canonical cyclic traversal order for the seven-control playable rotary
/// surface. Hosts construct native tab chains, but must preserve this order
/// and wrap at both ends.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct RotaryAccessibilitySurfaceVector {
    pub ordered_keys: Vec<&'static str>,
    pub tab_order: &'static str,
    pub controls: Vec<RotaryAccessibilityVector>,
}

/// Boundary statement for host navigation implementations.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilityFocusContract {
    pub section_order: &'static str,
    pub within_section_order: &'static str,
    pub matrix_slots: &'static str,
    pub host_owned: &'static [&'static str],
}

/// Canonical assistive-technology action semantics. Platform bridge exposure
/// remains host-owned, but the value domain and mutation behavior are shared.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilityActionContract {
    pub range_value: &'static str,
    pub increment_decrement: &'static str,
    pub exact_entry: &'static str,
    pub reset: &'static str,
    pub editable_value: &'static str,
}

/// Machine-readable accessibility evidence shared by consumer probes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AccessibilityVectorReport {
    pub sections: Vec<AccessibilitySectionVector>,
    pub controls: Vec<AccessibilityControlVector>,
    pub typed_entry_vectors: Vec<&'static str>,
    pub editable_value_vectors: Vec<AccessibilityEditableValueVector>,
    pub rotary_surface: RotaryAccessibilitySurfaceVector,
    pub focus_contract: AccessibilityFocusContract,
    pub action_contract: AccessibilityActionContract,
    pub patch_fixture: &'static str,
}

fn accessibility_role(role: Role) -> &'static str {
    match role {
        Role::Slider => "slider",
        Role::SpinButton => "spin-button",
        Role::CheckBox => "check-box",
        Role::Choice => "choice",
    }
}

const ACCESSIBILITY_REPRESENTATIVES: &[(&str, Role, &str)] = &[
    ("osc1.pos", Role::Slider, "Oscillator 1 · osc1.pos"),
    ("filter1.cutoff", Role::Slider, "Filter 1 · filter1.cutoff"),
    ("env1.decay", Role::Slider, "Envelope 1 · env1.decay"),
    (
        "osc1.unison",
        Role::SpinButton,
        "Oscillator 1 · osc1.unison",
    ),
    ("filter1.mode", Role::Choice, "Filter 1 · filter1.mode"),
    ("lfo1.global", Role::CheckBox, "LFO 1 · lfo1.global"),
    ("macro1", Role::Slider, "Performance macros · macro1"),
    (
        "matrix.1.depth",
        Role::Slider,
        "Modulation matrix · matrix.1.depth",
    ),
];

const TYPED_ENTRY_VECTOR_IDS: &[&str] = &[
    "scalar-typed-decimal-comma",
    "scalar-typed-unit-scaled",
    "scalar-typed-integer",
    "scalar-typed-integer-out-of-range",
    "scalar-typed-choice-retry",
];

const EDITABLE_VALUE_VECTOR_IDS: &[&str] = &[
    "scalar-keyboard-fine-and-reserved",
    "scalar-typed-unit-scaled",
    "scalar-typed-integer",
    "scalar-typed-choice-retry",
    "scalar-reset-explicit",
];

fn rotary_step_accessibility_state(
    target: Target,
    key: &'static str,
    steps: f64,
    fine: bool,
) -> Result<(bool, String, f64), String> {
    let mut draft = fresh_vector_draft(target)?;
    let before = ScalarControl::bind(&draft, key)
        .ok_or_else(|| format!("missing rotary accessibility control {key}"))?
        .normalized();
    let mut transaction = rotary_control_begin(&draft, key)
        .ok_or_else(|| format!("missing rotary accessibility transaction {key}"))?;
    rotary_control_step(&mut transaction, &mut draft, steps, fine)?;
    let changed = matches!(
        transaction.commit(&mut draft)?,
        ScalarGestureEnd::Commit { changed: true }
    );
    let control = ScalarControl::bind(&draft, key)
        .ok_or_else(|| format!("missing rotary accessibility control {key}"))?;
    Ok((
        changed,
        control.readout(),
        (control.normalized() - before).abs(),
    ))
}

fn validate_rotary_accessibility_surface(
    target: Target,
) -> Result<RotaryAccessibilitySurfaceVector, String> {
    let keys = ROTARY_HOST_BACKED_KEYS;
    let mut controls = Vec::with_capacity(keys.len());
    for (index, &key) in keys.iter().enumerate() {
        let draft = fresh_vector_draft(target)?;
        let control = ScalarControl::bind(&draft, key)
            .ok_or_else(|| format!("missing rotary accessibility control {key}"))?;
        let caption = rotary_control_caption(key)
            .ok_or_else(|| format!("missing rotary accessibility caption {key}"))?;
        let default_readout = control.readout();
        let default_normalized = control.normalized();
        let snapshot = ScalarSnapshot::bind(&draft, key)
            .ok_or_else(|| format!("missing rotary accessibility snapshot {key}"))?;
        let view = rotary_control_view(
            LogicalRect::new(
                0.,
                0.,
                ROTARY_CONTROL_COMPACT_SIZE.width,
                ROTARY_CONTROL_COMPACT_SIZE.height,
            ),
            &snapshot,
            true,
            super::control::ScalarGestureVisualState::Idle,
        )?;
        if view.text.caption != caption || !view.accessibility.label.starts_with(caption) {
            return Err(format!("invalid rotary accessibility metadata for {key}"));
        }

        let typed_input = rotary_typed_entry(key)
            .ok_or_else(|| format!("missing rotary accessibility typed input {key}"))?;
        let (typed_changed, typed_readout) =
            rotary_commit_readout(target, key, |transaction, draft| {
                rotary_control_type(transaction, draft, typed_input)
            })?;
        if !typed_changed {
            return Err(format!(
                "rotary accessibility typed input did not mutate {key}"
            ));
        }

        let invalid_input = "not a number";
        let mut invalid_draft = fresh_vector_draft(target)?;
        let mut invalid_transaction = rotary_control_begin(&invalid_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility transaction {key}"))?;
        let invalid_result =
            rotary_control_type(&mut invalid_transaction, &mut invalid_draft, invalid_input);
        let invalid_error = match invalid_result {
            Ok(_) => String::new(),
            Err(error) => error,
        };
        let invalid_control = ScalarControl::bind(&invalid_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility control {key}"))?;
        let invalid_readout = invalid_control.readout();
        let invalid_rejected = !invalid_error.is_empty()
            && invalid_readout == default_readout
            && (invalid_control.normalized() - default_normalized).abs() < VECTOR_EPSILON;
        if !invalid_rejected {
            return Err(format!(
                "rotary accessibility invalid input was not rejected without mutation for {key}"
            ));
        }
        let retry_mutated =
            rotary_control_type(&mut invalid_transaction, &mut invalid_draft, typed_input)?;
        let retry_end = invalid_transaction.commit(&mut invalid_draft)?;
        let invalid_retry_readout = rotary_readout(&invalid_draft, key)?;
        let invalid_retry_committed = retry_mutated
            && matches!(retry_end, ScalarGestureEnd::Commit { changed: true })
            && invalid_retry_readout == typed_readout;
        if !invalid_retry_committed {
            return Err(format!(
                "rotary accessibility invalid input was not retryable for {key}"
            ));
        }

        let step_direction = if default_normalized > 0.5 { -1. } else { 1. };
        let (coarse_changed, coarse_step_readout, coarse_step_delta) =
            rotary_step_accessibility_state(target, key, step_direction, false)?;
        let (fine_changed, fine_step_readout, fine_step_delta) =
            rotary_step_accessibility_state(target, key, step_direction, true)?;
        let fine_step_is_tighter = fine_step_delta < coarse_step_delta;
        if !coarse_changed || !fine_changed || !fine_step_is_tighter {
            return Err(format!(
                "rotary accessibility coarse/fine keyboard steps invalid for {key}"
            ));
        }

        let mut escape_draft = fresh_vector_draft(target)?;
        let mut escape_transaction = rotary_control_begin(&escape_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility transaction {key}"))?;
        rotary_control_type(&mut escape_transaction, &mut escape_draft, typed_input)?;
        let escape_end = escape_transaction.cancel(&mut escape_draft)?;
        let escape_control = ScalarControl::bind(&escape_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility control {key}"))?;
        let escape_restored_readout = escape_control.readout();
        let escape_cancel_restored =
            matches!(escape_end, ScalarGestureEnd::Cancel { restored: true })
                && escape_restored_readout == default_readout
                && escape_draft.patch()["set"].get(key).is_none();
        if !escape_cancel_restored {
            return Err(format!(
                "rotary accessibility Escape cancellation did not restore {key}"
            ));
        }

        let mut reset_draft = fresh_vector_draft(target)?;
        let mut typed_transaction = rotary_control_begin(&reset_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility transaction {key}"))?;
        rotary_control_type(&mut typed_transaction, &mut reset_draft, typed_input)?;
        typed_transaction.commit(&mut reset_draft)?;
        let mut reset_transaction = rotary_control_begin(&reset_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility transaction {key}"))?;
        rotary_control_reset(&mut reset_transaction, &mut reset_draft)?;
        let reset_end = reset_transaction.commit(&mut reset_draft)?;
        let reset_control = ScalarControl::bind(&reset_draft, key)
            .ok_or_else(|| format!("missing rotary accessibility control {key}"))?;
        let reset_readout = reset_control.readout();
        let reset_committed = matches!(reset_end, ScalarGestureEnd::Commit { changed: true });
        let reset_restored_default = reset_readout == default_readout
            && (reset_control.normalized() - default_normalized).abs() < VECTOR_EPSILON;
        if !reset_committed || !reset_restored_default {
            return Err(format!(
                "rotary accessibility reset did not restore the canonical default for {key}"
            ));
        }

        controls.push(RotaryAccessibilityVector {
            key,
            caption,
            focus_index: index,
            previous_focus_key: keys[(index + keys.len() - 1) % keys.len()],
            next_focus_key: keys[(index + 1) % keys.len()],
            accessibility_label: view.accessibility.label,
            accessibility_help: view.accessibility.help,
            normalized_step: view.accessibility.numeric_step,
            default_readout,
            typed_input,
            value_announcement: typed_readout.clone(),
            typed_readout,
            invalid_input,
            invalid_rejected,
            invalid_error,
            invalid_readout,
            invalid_retry_committed,
            invalid_retry_readout,
            coarse_step_delta,
            coarse_step_readout,
            fine_step_delta,
            fine_step_readout,
            fine_step_is_tighter,
            escape_cancel_restored,
            escape_restored_readout,
            reset_committed,
            reset_readout,
            reset_restored_default,
        });
    }
    Ok(RotaryAccessibilitySurfaceVector {
        ordered_keys: keys.to_vec(),
        tab_order: "ROTARY_HOST_BACKED_KEYS ascending; reverse traversal uses the reverse order; both directions wrap at the ends; Escape leaves the surface when no edit is active",
        controls,
    })
}

/// Validate and emit canonical accessibility vectors. This covers fallback
/// labels, semantic focus membership/order and the typed-entry scalar vector
/// ids; native focus delivery, tab-chain construction, platform events and
/// visual placement remain host-owned.
pub fn validate_accessibility_vectors(target: Target) -> Result<AccessibilityVectorReport, String> {
    let draft = Draft::new(
        target,
        json!({"version":1,"set":{},"route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.0}]}),
    )?;
    let mut sections = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for (index, section) in ControlSection::ALL.into_iter().enumerate() {
        let control_keys: Vec<_> = section
            .controls()
            .map(|descriptor| descriptor.key)
            .collect();
        if control_keys.is_empty() {
            return Err(format!("{} has no scalar controls", section.title()));
        }
        for key in &control_keys {
            if key.starts_with("matrix.") {
                return Err(format!("matrix slot {key} leaked into deep-section roving"));
            }
            if !seen.insert(*key) {
                return Err(format!("duplicate deep-section roving key {key}"));
            }
        }
        sections.push(AccessibilitySectionVector {
            index,
            title: section.title(),
            caption: section.accessibility_caption(),
            control_keys,
        });
    }

    let mut controls = Vec::new();
    for &(key, expected_role, expected_label) in ACCESSIBILITY_REPRESENTATIVES {
        let control = ScalarControl::bind(&draft, key)
            .ok_or_else(|| format!("missing accessibility vector control {key}"))?;
        if control.role() != expected_role {
            return Err(format!(
                "{key} role mismatch: got {:?}, expected {expected_role:?}",
                control.role()
            ));
        }
        let fallback_label = control.accessibility_fallback_label();
        if fallback_label != expected_label {
            return Err(format!(
                "{key} fallback label mismatch: got {fallback_label:?}, expected {expected_label:?}"
            ));
        }
        controls.push(AccessibilityControlVector {
            key,
            section_caption: control_section(key).map(|section| section.accessibility_caption()),
            role: accessibility_role(control.role()),
            fallback_label,
            help: control.accessibility_help(),
            default_readout: control.readout(),
            default_normalized: control.normalized(),
            normalized_step: control.normalized_step(),
        });
    }

    let typed_entry_vectors: Vec<_> = scalar_vectors()
        .iter()
        .filter(|vector| {
            vector
                .inputs
                .iter()
                .any(|input| matches!(input, ScalarVectorInput::Type(_)))
        })
        .map(|vector| vector.id)
        .collect();
    if typed_entry_vectors != TYPED_ENTRY_VECTOR_IDS {
        return Err(format!(
            "typed-entry vector ids mismatch: got {typed_entry_vectors:?}, expected {TYPED_ENTRY_VECTOR_IDS:?}"
        ));
    }

    let mut editable_value_vectors = Vec::new();
    for id in EDITABLE_VALUE_VECTOR_IDS {
        let vector = scalar_vectors()
            .iter()
            .find(|vector| vector.id == *id)
            .ok_or_else(|| format!("missing editable-value scalar vector {id}"))?;
        let report = validate_scalar_vector(vector, target)?;
        let control = ScalarControl::bind(&draft, vector.key)
            .ok_or_else(|| format!("missing editable-value control {}", vector.key))?;
        if report.readout_before == report.readout_after {
            return Err(format!(
                "{id} readout did not change: {:?}",
                report.readout_after
            ));
        }
        editable_value_vectors.push(AccessibilityEditableValueVector {
            vector_id: vector.id,
            key: vector.key,
            fallback_label: control.accessibility_fallback_label(),
            before_readout: report.readout_before,
            after_readout: report.readout_after.clone(),
            value_announcement: report.readout_after,
        });
    }

    Ok(AccessibilityVectorReport {
        sections,
        controls,
        typed_entry_vectors,
        editable_value_vectors,
        rotary_surface: validate_rotary_accessibility_surface(target)?,
        focus_contract: AccessibilityFocusContract {
            section_order: "ControlSection::ALL ascending",
            within_section_order: "canonical descriptor registry order",
            matrix_slots: "excluded from deep-section roving; matrix surface order is host-owned",
            host_owned: &[
                "native focus delivery and visual focus indication",
                "tab-chain construction and platform key routing",
                "screen-reader/braille bridge implementation",
                "responsive visual layout and hit testing",
            ],
        },
        action_contract: AccessibilityActionContract {
            range_value: concat!(
                "programmatic SetValue uses normalized wire position 0..=1; ",
                "readout carries the physical or exact discrete value"
            ),
            increment_decrement: concat!(
                "Increment/Decrement move by normalized_step; continuous fine input uses ",
                "FINE_STEP_RATIO while discrete controls move one item"
            ),
            exact_entry: concat!(
                "typed entry uses canonical physical units or exact discrete labels; ",
                "malformed input is non-mutating and retryable"
            ),
            reset: concat!(
                "reset uses the descriptor default through the same scalar ",
                "transaction semantics"
            ),
            editable_value: concat!(
                "editable value announcements derive from canonical readout text ",
                "after successful mutation; malformed or superseded input leaves ",
                "the prior value and must not be announced as a change"
            ),
        },
        patch_fixture: concat!(
            "canonical empty scalar patch plus occupied slot 1 ",
            "lfo1→filter1.cutoff at zero depth so the matrix-depth control exists"
        ),
    })
}

// ---------- Playable direct-manipulation vectors ----------

/// Direct-visual normalized comparison tolerance. Physical/log-taper visual
/// witnesses use canonical descriptors and can differ at the last few ulps.
pub const DIRECT_VECTOR_EPSILON: f64 = 1e-9;

/// Which playable visualization a direct-manipulation vector exercises.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum DirectVectorKind {
    /// Horizontal travel on the oscillator waveform/table preview moves the
    /// canonical `oscN.pos` wire position.
    OscillatorPosition { n: usize },
    /// Direct manipulation of one canonical envelope junction.
    EnvelopeHandle {
        n: usize,
        handle: super::envelope::EnvelopeHandle,
    },
    /// Horizontal/vertical travel on the canonical filter response moves
    /// cutoff and resonance together.
    FilterResponse { n: usize },
}

/// Patch topology needed by a direct vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum DirectPatchSetup {
    Empty,
    /// Slot 1 routes LFO 1 to filter 1 cutoff with depth +0.4.
    RoutedFilterCutoff,
}

/// One cumulative direct-manipulation input. As with scalar pointer input,
/// deltas are measured from pointer-down, not incrementally from the previous
/// event; hosts convert their pixels/geometry into these canonical units.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub enum DirectVectorInput {
    /// Cumulative normalized oscillator-position travel.
    OscillatorPositionDelta(f64),
    /// Cumulative envelope time seconds and normalized amplitude travel.
    EnvelopeDelta { seconds: f64, level: f64 },
    /// Cumulative normalized filter cutoff-axis and resonance travel.
    FilterDelta { cutoff: f64, resonance: f64 },
    /// Physical-pointer witness for an envelope graph in a fixture geometry.
    /// `dy_physical` is positive downward, the fixture width/height are logical
    /// points, and host scale conversion happens before dividing by geometry.
    /// Horizontal travel uses the opening canonical preview time span.
    EnvelopePhysicalDelta {
        dx_physical: f32,
        dy_physical: f32,
        host_scale: Option<f32>,
        width_logical: f32,
        height_logical: f32,
    },
    /// Physical-pointer witness for a filter response in a fixture geometry.
    /// Horizontal logical travel is divided by width for normalized cutoff
    /// travel; upward vertical logical travel is divided by height for
    /// normalized resonance. The geometry is conformance-only, not a layout.
    FilterPhysicalDelta {
        dx_physical: f32,
        dy_physical: f32,
        host_scale: Option<f32>,
        width_logical: f32,
        height_logical: f32,
    },
    /// Newer host/session state replaced one scalar outside the active direct
    /// drag. Later drag input or cancellation must fail stale validation and
    /// must not overwrite this value.
    ExternalSetPosition { key: &'static str, normalized: f64 },
}

/// Expected route feedback visible while or after a vector runs.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ModulationExpectation {
    pub destination: &'static str,
    pub source: &'static str,
    pub depth: f64,
}

/// Expected direct-vector result. Wire positions are normalized canonical
/// control positions; physical units can be derived through descriptors.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DirectVectorExpectation {
    pub normalized: &'static [(&'static str, f64)],
    pub terminal: ScalarTerminalExpectation,
    pub last_touched: Option<&'static str>,
    pub modulation: Option<ModulationExpectation>,
    /// True means the canonical visual witness must differ from opening state;
    /// false means exact cancellation must make it identical again.
    pub visual_change: bool,
}

/// One playable direct-manipulation vector shared by Plugin and Rune.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct DirectInteractionVector {
    pub id: &'static str,
    pub title: &'static str,
    pub kind: DirectVectorKind,
    pub patch: DirectPatchSetup,
    pub inputs: &'static [DirectVectorInput],
    pub end: ScalarVectorEnd,
    pub expect: DirectVectorExpectation,
}

use DirectVectorInput as D;

const OSC_DRAG: &[DirectVectorInput] = &[D::OscillatorPositionDelta(0.625)];
const ENV_DRAG: &[DirectVectorInput] = &[D::EnvelopeDelta {
    seconds: 0.3,
    level: -0.2,
}];
const FILTER_DRAG: &[DirectVectorInput] = &[D::FilterDelta {
    cutoff: 0.1,
    resonance: 0.35,
}];
const ENV_PHYSICAL_DRAG: &[DirectVectorInput] = &[D::EnvelopePhysicalDelta {
    dx_physical: 375.,
    dy_physical: 40.,
    host_scale: Some(1.25),
    width_logical: 655.,
    height_logical: 160.,
}];
const FILTER_PHYSICAL_DRAG: &[DirectVectorInput] = &[D::FilterPhysicalDelta {
    dx_physical: 40.,
    dy_physical: -70.,
    host_scale: Some(1.25),
    width_logical: 320.,
    height_logical: 160.,
}];
const FILTER_STALE_OWNER: &[DirectVectorInput] = &[
    D::FilterDelta {
        cutoff: 0.1,
        resonance: 0.35,
    },
    D::ExternalSetPosition {
        key: "filter1.cutoff",
        normalized: 0.8,
    },
    D::ExternalSetPosition {
        key: "filter1.resonance",
        normalized: 0.1,
    },
    D::FilterDelta {
        cutoff: 0.2,
        resonance: 0.1,
    },
];
const ENV_STALE_OWNER: &[DirectVectorInput] = &[
    D::EnvelopeDelta {
        seconds: 0.3,
        level: -0.2,
    },
    D::ExternalSetPosition {
        key: "env1.decay",
        normalized: 0.7,
    },
    D::ExternalSetPosition {
        key: "env1.sustain",
        normalized: 0.3,
    },
    D::EnvelopeDelta {
        seconds: 0.1,
        level: 0.1,
    },
];

/// Canonical playable drag vectors. The scalar vector catalog covers generic
/// focus/DPI/typing/host-supersession semantics; these vectors pin the visual
/// direct-manipulation mappings and modulation feedback witnesses.
pub fn direct_vectors() -> &'static [DirectInteractionVector] {
    &[
        DirectInteractionVector {
            id: "direct-osc1-waveform-drag",
            title: "oscillator waveform drag moves the canonical table position",
            kind: DirectVectorKind::OscillatorPosition { n: 1 },
            patch: DirectPatchSetup::Empty,
            inputs: OSC_DRAG,
            end: ScalarVectorEnd::Commit,
            expect: DirectVectorExpectation {
                normalized: &[("osc1.pos", 0.625)],
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                last_touched: Some("osc1.pos"),
                modulation: None,
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-env1-decay-sustain-drag",
            title: "envelope decay junction atomically drags time and sustain",
            kind: DirectVectorKind::EnvelopeHandle {
                n: 1,
                handle: super::envelope::EnvelopeHandle::DecayEnd,
            },
            patch: DirectPatchSetup::Empty,
            inputs: ENV_DRAG,
            end: ScalarVectorEnd::Commit,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("env1.decay", 0.62751713),
                    ("env1.sustain", 0.600000011920929),
                ],
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                last_touched: None,
                modulation: None,
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-filter1-response-drag-routed",
            title: "filter response drag moves cutoff and resonance with route feedback",
            kind: DirectVectorKind::FilterResponse { n: 1 },
            patch: DirectPatchSetup::RoutedFilterCutoff,
            inputs: FILTER_DRAG,
            end: ScalarVectorEnd::Commit,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("filter1.cutoff", 0.6663233347786729),
                    ("filter1.resonance", 0.35),
                ],
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                last_touched: Some("filter1.cutoff"),
                modulation: Some(ModulationExpectation {
                    destination: "filter1.cutoff",
                    source: "lfo1",
                    depth: 0.4,
                }),
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-filter1-response-cancel-routed",
            title: "filter response cancellation restores patch, visual and feedback state",
            kind: DirectVectorKind::FilterResponse { n: 1 },
            patch: DirectPatchSetup::RoutedFilterCutoff,
            inputs: FILTER_DRAG,
            end: ScalarVectorEnd::Cancel,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("filter1.cutoff", 0.5663233347786729),
                    ("filter1.resonance", 0.),
                ],
                terminal: ScalarTerminalExpectation::Cancel { restored: true },
                last_touched: None,
                modulation: Some(ModulationExpectation {
                    destination: "filter1.cutoff",
                    source: "lfo1",
                    depth: 0.4,
                }),
                visual_change: false,
            },
        },
        DirectInteractionVector {
            id: "direct-env1-decay-sustain-cancel",
            title: "envelope decay/sustain cancellation restores patch and visual state",
            kind: DirectVectorKind::EnvelopeHandle {
                n: 1,
                handle: super::envelope::EnvelopeHandle::DecayEnd,
            },
            patch: DirectPatchSetup::Empty,
            inputs: ENV_DRAG,
            end: ScalarVectorEnd::Cancel,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("env1.decay", 0.5349951053547011),
                    ("env1.sustain", 0.800000011920929),
                ],
                terminal: ScalarTerminalExpectation::Cancel { restored: true },
                last_touched: None,
                modulation: None,
                visual_change: false,
            },
        },
        DirectInteractionVector {
            id: "direct-env1-decay-sustain-scaled-pointer",
            title: "scaled physical pointer travel maps to the canonical envelope preview",
            kind: DirectVectorKind::EnvelopeHandle {
                n: 1,
                handle: super::envelope::EnvelopeHandle::DecayEnd,
            },
            patch: DirectPatchSetup::Empty,
            inputs: ENV_PHYSICAL_DRAG,
            end: ScalarVectorEnd::Commit,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("env1.decay", 0.6275171274276365),
                    ("env1.sustain", 0.600000011920929),
                ],
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                last_touched: None,
                modulation: None,
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-filter1-response-scaled-pointer",
            title: "scaled physical pointer travel maps to canonical log-frequency and resonance axes",
            kind: DirectVectorKind::FilterResponse { n: 1 },
            patch: DirectPatchSetup::RoutedFilterCutoff,
            inputs: FILTER_PHYSICAL_DRAG,
            end: ScalarVectorEnd::Commit,
            expect: DirectVectorExpectation {
                normalized: &[
                    ("filter1.cutoff", 0.6663233347786729),
                    ("filter1.resonance", 0.35),
                ],
                terminal: ScalarTerminalExpectation::Commit { changed: true },
                last_touched: Some("filter1.cutoff"),
                modulation: Some(ModulationExpectation {
                    destination: "filter1.cutoff",
                    source: "lfo1",
                    depth: 0.4,
                }),
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-filter1-response-stale-owner-refusal",
            title: "newer host state wins over stale filter-drag cancellation",
            kind: DirectVectorKind::FilterResponse { n: 1 },
            patch: DirectPatchSetup::RoutedFilterCutoff,
            inputs: FILTER_STALE_OWNER,
            end: ScalarVectorEnd::Cancel,
            expect: DirectVectorExpectation {
                normalized: &[("filter1.cutoff", 0.8), ("filter1.resonance", 0.1)],
                terminal: ScalarTerminalExpectation::Superseded,
                last_touched: Some("filter1.cutoff"),
                modulation: Some(ModulationExpectation {
                    destination: "filter1.cutoff",
                    source: "lfo1",
                    depth: 0.4,
                }),
                visual_change: true,
            },
        },
        DirectInteractionVector {
            id: "direct-env1-decay-sustain-stale-owner-refusal",
            title: "newer host state wins over stale envelope-drag cancellation",
            kind: DirectVectorKind::EnvelopeHandle {
                n: 1,
                handle: super::envelope::EnvelopeHandle::DecayEnd,
            },
            patch: DirectPatchSetup::Empty,
            inputs: ENV_STALE_OWNER,
            end: ScalarVectorEnd::Cancel,
            expect: DirectVectorExpectation {
                normalized: &[("env1.decay", 0.7), ("env1.sustain", 0.3)],
                terminal: ScalarTerminalExpectation::Superseded,
                last_touched: None,
                modulation: None,
                visual_change: true,
            },
        },
    ]
}

/// Replay evidence for one direct vector, including the patch and canonical
/// visual witnesses before and after the input.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DirectVectorReport {
    pub vector_id: &'static str,
    pub patch_before: Value,
    pub patch_after: Value,
    pub wires: std::collections::BTreeMap<String, Value>,
    pub normalized: std::collections::BTreeMap<String, f64>,
    pub visual_before: Value,
    pub visual_after: Value,
    pub last_touched: Option<&'static str>,
    pub routes: Vec<Value>,
    pub end: Option<ScalarGestureEnd>,
    pub errors: Vec<String>,
}

fn direct_patch(setup: DirectPatchSetup) -> Value {
    match setup {
        DirectPatchSetup::Empty => json!({"version":1,"set":{}}),
        DirectPatchSetup::RoutedFilterCutoff => json!({
            "version":1,
            "set":{},
            "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4}]
        }),
    }
}

fn probes(samples: &[f32]) -> Vec<f32> {
    if samples.is_empty() {
        return Vec::new();
    }
    let last = samples.len() - 1;
    [0, last / 4, last / 2, last * 3 / 4, last]
        .into_iter()
        .map(|i| samples[i])
        .collect()
}

fn visual_witness(draft: &Draft, kind: DirectVectorKind) -> Value {
    use super::analysis;
    match kind {
        DirectVectorKind::OscillatorPosition { n } => {
            let prefix = format!("osc{n}");
            let table = draft
                .value(&format!("{prefix}.table"))
                .and_then(|value| value.as_str().map(str::to_owned))
                .unwrap_or_default();
            let position = draft.plain(&format!("{prefix}.pos")).unwrap_or_default() as f32;
            let Some(recipe) = rizz_dsp::forge::recipes::find(&table) else {
                return json!({"kind":"oscillator-waveform","table":table,"error":"unknown table"});
            };
            let frames = analysis::Frames::build(recipe);
            let samples = frames.samples(position);
            let mean_abs = samples.iter().map(|x| x.abs()).sum::<f32>() / samples.len() as f32;
            json!({
                "kind":"oscillator-waveform",
                "table":frames.name,
                "position":position,
                "mean_abs":mean_abs,
                "probes":probes(&samples),
            })
        }
        DirectVectorKind::EnvelopeHandle { n, handle } => {
            let shape = analysis::EnvelopeShape::read(draft, n);
            let samples = shape.samples(64);
            let layout = super::envelope::handle_layout(&shape)
                .into_iter()
                .find(|item| item.handle == handle)
                .map(|item| json!({"x":item.x,"level":item.level}));
            json!({
                "kind":"envelope",
                "attack_s":shape.attack_s,
                "decay_s":shape.decay_s,
                "sustain":shape.sustain,
                "release_s":shape.release_s,
                "handle":layout,
                "probes":probes(&samples),
            })
        }
        DirectVectorKind::FilterResponse { n } => {
            let response = analysis::Response::read(draft, n);
            let samples = response.curve();
            let layout = super::filter::handle_layout(&response);
            json!({
                "kind":"filter-response",
                "cutoff_x":layout.x,
                "resonance":layout.resonance,
                "probes":probes(&samples),
            })
        }
    }
}

enum ActiveDirectDrag {
    Oscillator { tx: ScalarTransaction },
    Envelope(super::envelope::EnvelopeDrag),
    Filter(super::filter::FilterDrag),
}

fn scaled_physical_xy(
    dx_physical: f32,
    dy_physical: f32,
    host_scale: Option<f32>,
    width_logical: f32,
    height_logical: f32,
) -> Result<(f64, f64), String> {
    if !width_logical.is_finite()
        || width_logical <= 0.
        || !height_logical.is_finite()
        || height_logical <= 0.
    {
        return Err("Invalid direct vector fixture geometry".into());
    }
    let logical_dx = physical_to_logical_points(dx_physical, host_scale)
        .ok_or("Non-finite direct pointer dx")?;
    let logical_dy = physical_to_logical_points(dy_physical, host_scale)
        .ok_or("Non-finite direct pointer dy")?;
    let x = f64::from(logical_dx) / f64::from(width_logical);
    let y = f64::from(-logical_dy) / f64::from(height_logical);
    if !x.is_finite() || !y.is_finite() {
        return Err("Non-finite direct pointer delta".into());
    }
    Ok((x, y))
}

/// Replay one direct vector against its declared patch setup.
pub fn replay_direct_vector(
    vector: &DirectInteractionVector,
    target: Target,
) -> Result<DirectVectorReport, String> {
    let mut draft = Draft::new(target, direct_patch(vector.patch))?;
    let patch_before = draft.patch().clone();
    let visual_before = visual_witness(&draft, vector.kind);
    let envelope_preview_seconds = match vector.kind {
        DirectVectorKind::EnvelopeHandle { n, .. } => {
            f64::from(super::analysis::EnvelopeShape::read(&draft, n).preview_total_seconds())
        }
        _ => 1.,
    };

    let mut active = match vector.kind {
        DirectVectorKind::OscillatorPosition { n } => {
            let key = match n {
                1 => "osc1.pos",
                2 => "osc2.pos",
                _ => return Err("Unsupported oscillator vector".into()),
            };
            ActiveDirectDrag::Oscillator {
                tx: ScalarTransaction::begin(&draft, key).ok_or("Missing oscillator control")?,
            }
        }
        DirectVectorKind::EnvelopeHandle { n, handle } => ActiveDirectDrag::Envelope(
            super::envelope::EnvelopeDrag::begin(&draft, handle, n)
                .ok_or("Missing envelope drag control")?,
        ),
        DirectVectorKind::FilterResponse { n } => ActiveDirectDrag::Filter(
            super::filter::FilterDrag::begin(&draft, n).ok_or("Missing or disabled filter drag")?,
        ),
    };

    let mut errors = Vec::new();
    fn record(errors: &mut Vec<String>, result: Result<bool, String>) {
        if let Err(error) = result {
            errors.push(error);
        }
    }
    for input in vector.inputs {
        let result = match (&mut active, *input) {
            (ActiveDirectDrag::Oscillator { tx }, D::OscillatorPositionDelta(delta))
                if delta.is_finite() =>
            {
                tx.change(
                    &mut draft,
                    Gesture::SetPosition((tx.baseline_normalized() + delta).clamp(0., 1.)),
                )
            }
            (ActiveDirectDrag::Envelope(drag), D::EnvelopeDelta { seconds, level }) => {
                drag.change(&mut draft, seconds, level)
            }
            (
                ActiveDirectDrag::Envelope(drag),
                D::EnvelopePhysicalDelta {
                    dx_physical,
                    dy_physical,
                    host_scale,
                    width_logical,
                    height_logical,
                },
            ) => scaled_physical_xy(
                dx_physical,
                dy_physical,
                host_scale,
                width_logical,
                height_logical,
            )
            .and_then(|(x, level)| drag.change(&mut draft, x * envelope_preview_seconds, level)),
            (ActiveDirectDrag::Filter(drag), D::FilterDelta { cutoff, resonance }) => {
                drag.change(&mut draft, cutoff, resonance)
            }
            (
                ActiveDirectDrag::Filter(drag),
                D::FilterPhysicalDelta {
                    dx_physical,
                    dy_physical,
                    host_scale,
                    width_logical,
                    height_logical,
                },
            ) => scaled_physical_xy(
                dx_physical,
                dy_physical,
                host_scale,
                width_logical,
                height_logical,
            )
            .and_then(|(cutoff, resonance)| drag.change(&mut draft, cutoff, resonance)),
            (_, D::ExternalSetPosition { key, normalized }) => ScalarControl::bind(&draft, key)
                .ok_or("Missing direct vector external control".into())
                .and_then(|control| control.apply(&mut draft, Gesture::SetPosition(normalized))),
            _ => Err("Direct vector input does not match its visualization".into()),
        };
        record(&mut errors, result);
    }

    let end = match (vector.end, active) {
        (ScalarVectorEnd::Commit, ActiveDirectDrag::Oscillator { tx }) => tx.commit(&mut draft),
        (
            ScalarVectorEnd::Cancel | ScalarVectorEnd::FocusLost,
            ActiveDirectDrag::Oscillator { tx },
        ) => tx.cancel(&mut draft),
        (ScalarVectorEnd::Commit, ActiveDirectDrag::Envelope(drag)) => drag.commit(&mut draft),
        (
            ScalarVectorEnd::Cancel | ScalarVectorEnd::FocusLost,
            ActiveDirectDrag::Envelope(drag),
        ) => drag.cancel(&mut draft),
        (ScalarVectorEnd::Commit, ActiveDirectDrag::Filter(drag)) => drag.commit(&mut draft),
        (ScalarVectorEnd::Cancel | ScalarVectorEnd::FocusLost, ActiveDirectDrag::Filter(drag)) => {
            drag.cancel(&mut draft)
        }
    };
    let end = match end {
        Ok(end) => Some(end),
        Err(error) => {
            errors.push(error);
            None
        }
    };

    let mut wires = std::collections::BTreeMap::new();
    let mut normalized = std::collections::BTreeMap::new();
    for (key, _) in vector.expect.normalized {
        if let Some(wire) = draft.patch()["set"].get(*key).cloned() {
            wires.insert((*key).into(), wire);
        }
        if let Some(control) = ScalarControl::bind(&draft, key) {
            normalized.insert((*key).into(), control.normalized());
        }
    }
    let routes = vector
        .expect
        .modulation
        .map(|expect| {
            draft
                .routes_to(expect.destination)
                .into_iter()
                .map(|row| {
                    json!({
                        "slot":row.slot,
                        "source":row.source,
                        "via":row.via,
                        "destination":row.destination,
                        "base_depth":row.base_depth,
                        "depth":row.depth,
                        "depth_overridden":row.depth_overridden,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let patch_after = draft.patch().clone();
    let visual_after = visual_witness(&draft, vector.kind);
    Ok(DirectVectorReport {
        vector_id: vector.id,
        patch_before,
        patch_after,
        wires,
        normalized,
        visual_before,
        visual_after,
        last_touched: draft.last_touched(),
        routes,
        end,
        errors,
    })
}

/// Replay and compare one direct vector with its canonical expectation.
pub fn validate_direct_vector(
    vector: &DirectInteractionVector,
    target: Target,
) -> Result<DirectVectorReport, String> {
    let report = replay_direct_vector(vector, target)?;
    for (key, expected) in vector.expect.normalized {
        let actual = report.normalized.get(*key).copied();
        if !actual.is_some_and(|actual| (actual - expected).abs() <= DIRECT_VECTOR_EPSILON) {
            return Err(format!(
                "{} {key} normalized mismatch: got {:?}, expected {expected}",
                vector.id, actual
            ));
        }
    }
    let terminal_matches = match (vector.expect.terminal, report.end) {
        (
            ScalarTerminalExpectation::Commit { changed },
            Some(ScalarGestureEnd::Commit { changed: actual }),
        ) => changed == actual,
        (
            ScalarTerminalExpectation::Cancel { restored },
            Some(ScalarGestureEnd::Cancel { restored: actual }),
        ) => restored == actual,
        (ScalarTerminalExpectation::Superseded, None) => report
            .errors
            .iter()
            .any(|error| error.contains("Stale Forge")),
        _ => false,
    };
    if !terminal_matches {
        return Err(format!(
            "{} terminal mismatch: got {:?}, errors {:?}, expected {:?}",
            vector.id, report.end, report.errors, vector.expect.terminal
        ));
    }
    if report.last_touched != vector.expect.last_touched {
        return Err(format!(
            "{} last-touched mismatch: got {:?}, expected {:?}",
            vector.id, report.last_touched, vector.expect.last_touched
        ));
    }
    if let Some(expect) = vector.expect.modulation {
        let found = report.routes.iter().any(|row| {
            row["source"] == expect.source
                && row["destination"] == expect.destination
                && row["depth"]
                    .as_f64()
                    .is_some_and(|depth| (depth - expect.depth).abs() <= DIRECT_VECTOR_EPSILON)
        });
        if !found {
            return Err(format!(
                "{} modulation feedback missing: {:?}",
                vector.id, report.routes
            ));
        }
    }
    if (report.visual_before != report.visual_after) != vector.expect.visual_change {
        return Err(format!(
            "{} visual witness mismatch: before {:?}, after {:?}, expected change {}",
            vector.id, report.visual_before, report.visual_after, vector.expect.visual_change
        ));
    }
    if vector.expect.terminal != ScalarTerminalExpectation::Superseded && !report.errors.is_empty()
    {
        return Err(format!(
            "{} unexpected direct input errors: {:?}",
            vector.id, report.errors
        ));
    }
    Ok(report)
}

/// Canonical machine-readable result of the cohesive LFO section vectors.
/// The views are serializable host-neutral state; native painting, focus
/// delivery, undo and publication remain consumer-owned.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSectionVectorReport {
    pub compact: LfoSectionView,
    pub expanded: LfoSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order: Vec<usize>,
    pub focus_keys: Vec<String>,
    pub default_rate_label: String,
    pub default_division_label: Option<String>,
    pub default_inactive_summary: Vec<String>,
    pub default_origin_free_enabled: bool,
    pub default_origin_note_enabled: bool,
    pub free_rate_enabled_after_free_sync: bool,
    pub free_origin_enabled_after_free_sync: bool,
    pub division_disabled_while_origin_free: bool,
    pub free_rate_text: String,
    pub triplet_division_label: Option<String>,
    pub typed_min_phase_normalized: f64,
    pub typed_max_phase_normalized: f64,
    pub fine_phase_delta: f64,
    pub width_enabled_for_pulse: bool,
    pub width_disabled_for_square: bool,
    pub count_enabled_for_steps: bool,
    pub count_disabled_for_sine: bool,
    pub global_on_disabled_for_note_origin: bool,
    pub pattern_preview_kind: LfoPreviewKind,
    pub pattern_step_count: usize,
    pub pattern_total_ticks: i64,
    pub waveform_hidden_for_pattern: bool,
    pub sync_free_disabled_with_pattern: bool,
    pub pattern_disabled_reason: Option<String>,
    pub independent_rate_labels: [String; 2],
    pub preview_matches_canonical_analysis: bool,
    pub gate_matches_canonical_analysis: bool,
    pub phase_cancel_restored_opening_patch: bool,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub preview_contract: &'static str,
    pub entry_contract: &'static str,
}

fn choice_option<'a>(
    view: &'a super::lfo::LfoChoiceView,
    value: &str,
) -> Result<&'a super::lfo::LfoChoiceOptionView, String> {
    view.choices
        .iter()
        .find(|choice| choice.value == value)
        .ok_or_else(|| format!("missing LFO choice {value} in {}", view.key))
}

fn hit_geometry_valid(frame: &super::lfo::LfoSectionFrame, scalar_width: f32) -> bool {
    let all_bounds = Vec::from_iter(
        [
            frame.shape_bounds,
            frame.sync_bounds,
            frame.origin_bounds,
            frame.global_bounds,
            frame.bipolar_bounds,
            frame.preview_bounds,
        ]
        .into_iter()
        .chain(frame.scalar_control_bounds),
    );
    let overlaps = |a: LogicalRect, b: LogicalRect| {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    };
    !all_bounds.iter().any(|bounds| {
        bounds.width < scalar_width
            || bounds.right() > frame.width + 0.01
            || bounds.bottom() > frame.required_height + 0.01
    }) && !all_bounds.iter().enumerate().any(|(index, bounds)| {
        all_bounds
            .iter()
            .skip(index + 1)
            .any(|other| overlaps(*bounds, *other))
    })
}

/// Validate compact/expanded geometry, focus order, division labels,
/// free/sync conditional truth, note/transport/free origin constraints,
/// canonical modulation preview, inactive scalar states, exact endpoints,
/// independent LFOs and cancellation semantics.
pub fn validate_lfo_section_vectors(target: Target) -> Result<LfoSectionVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty)?;
    let compact_height = lfo_section_required_height(true);
    let expanded_height = lfo_section_required_height(false);
    let compact = lfo1_section_view(&draft, 300., compact_height)?;
    let expanded = lfo1_section_view(&draft, 640., expanded_height)?;
    if !compact.frame.compact
        || expanded.frame.compact
        || compact.preview.samples.len() != super::lfo::LFO_PREVIEW_POINTS
        || compact.sync.choices.len() != 22
    {
        return Err("compact LFO section shape mismatch".into());
    }
    if compact.scalar_controls[0].taper != LfoScalarTaper::Log
        || compact.scalar_controls[2].taper != LfoScalarTaper::Linear
        || compact.scalar_controls[6].taper != LfoScalarTaper::Integer
        || compact.scalar_controls[0].unit != "Hz"
        || compact.scalar_controls[2].unit != "degrees"
    {
        return Err("LFO canonical taper/unit mismatch".into());
    }
    if (compact.scalar_controls[2].keyboard_step - 0.01).abs() > VECTOR_EPSILON
        || (compact.scalar_controls[2].keyboard_fine_step - 0.001).abs() > VECTOR_EPSILON
    {
        return Err("LFO keyboard precision vector mismatch".into());
    }
    let focus_keys = vec![
        compact.shape.key.clone(),
        compact.sync.key.clone(),
        compact.origin.key.clone(),
        compact.global.key.clone(),
        compact.bipolar.key.clone(),
        compact.scalar_controls[0].key.clone(),
        compact.scalar_controls[1].key.clone(),
        compact.scalar_controls[2].key.clone(),
        compact.scalar_controls[3].key.clone(),
        compact.scalar_controls[4].key.clone(),
        compact.scalar_controls[5].key.clone(),
        compact.scalar_controls[6].key.clone(),
    ];
    let focus_order = vec![
        compact.shape.focus_order,
        compact.sync.focus_order,
        compact.origin.focus_order,
        compact.global.focus_order,
        compact.bipolar.focus_order,
        compact.scalar_controls[0].focus_order,
        compact.scalar_controls[1].focus_order,
        compact.scalar_controls[2].focus_order,
        compact.scalar_controls[3].focus_order,
        compact.scalar_controls[4].focus_order,
        compact.scalar_controls[5].focus_order,
        compact.scalar_controls[6].focus_order,
    ];
    if focus_keys
        != [
            "lfo1.shape",
            "lfo1.sync",
            "lfo1.origin",
            "lfo1.global",
            "lfo1.bipolar",
            "lfo1.rate",
            "lfo1.fine",
            "lfo1.phase",
            "lfo1.delay",
            "lfo1.fade",
            "lfo1.width",
            "lfo1.count",
        ]
        || focus_order != (1..=12).collect::<Vec<_>>()
    {
        return Err("LFO focus vector mismatch".into());
    }
    let default_rate_label = compact.rate_label.clone();
    let default_division_label = compact.division_label.clone();
    let default_inactive_summary = compact.inactive_summary.clone();
    if default_rate_label != "1/4"
        || default_division_label.as_deref() != Some("1/4")
        || compact.scalar_controls[0].enabled
        || compact.scalar_controls[5].enabled
        || compact.scalar_controls[6].enabled
        || compact.scalar_controls[0].activity != LfoControlActivity::Inactive
    {
        return Err(format!(
            "default LFO rate/inactive state mismatch: {default_rate_label} {:?} {:?}",
            default_division_label, default_inactive_summary
        ));
    }
    let default_origin_free_enabled = choice_option(&compact.origin, "free")?.enabled;
    let default_origin_note_enabled = choice_option(&compact.origin, "note")?.enabled;
    if default_origin_free_enabled || !default_origin_note_enabled {
        return Err("default LFO origin availability mismatch".into());
    }

    commit_scalar_type(&mut draft, "lfo1.sync", "free")?;
    let free_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let free_rate_enabled_after_free_sync = free_view.scalar_controls[0].enabled;
    let free_origin_enabled_after_free_sync = choice_option(&free_view.origin, "free")?.enabled;
    if !free_rate_enabled_after_free_sync || !free_origin_enabled_after_free_sync {
        return Err("free sync did not activate free rate/free origin state".into());
    }
    commit_scalar_type(&mut draft, "lfo1.rate", "2 Hz")?;
    commit_scalar_type(&mut draft, "lfo1.origin", "free")?;
    let free_rate_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let free_rate_text = free_rate_view.rate_label.clone();
    let division_disabled_while_origin_free = !choice_option(&free_rate_view.sync, "1/4")?.enabled;
    if free_rate_text != "2.00 Hz" || !division_disabled_while_origin_free {
        return Err(format!(
            "free rate/origin conditional mismatch: {free_rate_text}, division disabled {division_disabled_while_origin_free}"
        ));
    }

    commit_scalar_type(&mut draft, "lfo1.origin", "transport")?;
    commit_scalar_type(&mut draft, "lfo1.sync", "1/8T")?;
    let triplet_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let triplet_division_label = triplet_view.division_label.clone();
    if triplet_division_label.as_deref() != Some("1/8T") || triplet_view.scalar_controls[0].enabled
    {
        return Err("triplet division label/free-rate inactive mismatch".into());
    }

    commit_scalar_type(&mut draft, "lfo1.shape", "pulse")?;
    let pulse_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let width_enabled_for_pulse = pulse_view.scalar_controls[5].enabled;
    commit_scalar_type(&mut draft, "lfo1.shape", "square")?;
    let square_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let width_disabled_for_square = !square_view.scalar_controls[5].enabled;
    commit_scalar_type(&mut draft, "lfo1.shape", "steps")?;
    let steps_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let count_enabled_for_steps = steps_view.scalar_controls[6].enabled;
    commit_scalar_type(&mut draft, "lfo1.shape", "sine")?;
    let sine_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let count_disabled_for_sine = !sine_view.scalar_controls[6].enabled;
    if !width_enabled_for_pulse
        || !width_disabled_for_square
        || !count_enabled_for_steps
        || !count_disabled_for_sine
    {
        return Err("LFO shape-dependent inactive scalar state mismatch".into());
    }

    let typed_min_phase_normalized = commit_type_normalized(&mut draft, "lfo1.phase", "0")?;
    let typed_max_phase_normalized = commit_type_normalized(&mut draft, "lfo1.phase", "360")?;
    if typed_min_phase_normalized != 0. || typed_max_phase_normalized != 1. {
        return Err("LFO phase endpoint mismatch".into());
    }
    commit_scalar_reset(&mut draft, "lfo1.phase")?;
    let mut fine = rotary_control_begin(&draft, "lfo1.phase")
        .ok_or("LFO vector missing fine phase control")?;
    let gesture = fine.control().step_gesture(1., true);
    fine.change(&mut draft, gesture)?;
    fine.commit(&mut draft)?;
    let fine_phase_delta = ScalarControl::bind(&draft, "lfo1.phase")
        .ok_or("LFO vector missing fine phase result")?
        .normalized();
    if (fine_phase_delta - 0.001).abs() > VECTOR_EPSILON {
        return Err(format!("LFO fine phase delta mismatch: {fine_phase_delta}"));
    }

    let opening_after_phase = draft.patch().clone();
    let mut cancel = rotary_control_begin(&draft, "lfo1.phase")
        .ok_or("LFO vector missing cancellation control")?;
    let gesture = cancel.control().step_gesture(2., false);
    cancel.change(&mut draft, gesture)?;
    let end = cancel.cancel(&mut draft)?;
    let phase_cancel_restored_opening_patch = draft.patch() == &opening_after_phase;
    if end != (ScalarGestureEnd::Cancel { restored: true }) || !phase_cancel_restored_opening_patch
    {
        return Err("LFO cancellation did not restore exact state".into());
    }

    commit_scalar_type(&mut draft, "lfo1.delay", "0.5")?;
    commit_scalar_type(&mut draft, "lfo1.fade", "0.75")?;
    let canonical_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let analysis = super::analysis::LfoShape::read(&draft, 1)
        .ok_or("LFO vector missing canonical analysis")?;
    let canonical_waveform = analysis
        .waveform(super::lfo::LFO_PREVIEW_POINTS)
        .ok_or("LFO vector missing canonical waveform")?;
    let canonical_gate = analysis
        .gate(super::lfo::LFO_GATE_POINTS)
        .ok_or("LFO vector missing canonical gate")?;
    let preview_matches_canonical_analysis = canonical_view.preview.samples == canonical_waveform;
    let gate_matches_canonical_analysis =
        canonical_view.preview.gate_samples.as_ref() == Some(&canonical_gate);
    if !preview_matches_canonical_analysis || !gate_matches_canonical_analysis {
        return Err("LFO preview diverged from canonical DSP analysis".into());
    }

    commit_scalar_type(&mut draft, "lfo1.global", "on")?;
    let global_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let global_on_disabled_for_note_origin = !choice_option(&global_view.origin, "note")?.enabled;
    if !global_on_disabled_for_note_origin {
        return Err("global transport origin constraint mismatch".into());
    }
    commit_scalar_type(&mut draft, "lfo1.global", "off")?;

    let steps: Vec<_> = [("1/2", "1/4"), ("1/4", "hold"), ("1/8T", "1/16")]
        .into_iter()
        .map(|(length, rate)| json!({"length":length,"rate":rate}))
        .collect();
    draft.pattern(
        "lfo1.pattern",
        Some(json!({"mode":"continuous","steps":steps})),
    )?;
    let pattern_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let pattern = pattern_view
        .preview
        .pattern
        .as_ref()
        .ok_or("LFO vector missing structural pattern view")?;
    let pattern_preview_kind = pattern_view.preview.kind;
    let pattern_step_count = pattern.steps.len();
    let pattern_total_ticks = pattern.total_ticks;
    let waveform_hidden_for_pattern = pattern_view.preview.samples.is_empty();
    let sync_free_choice = choice_option(&pattern_view.sync, "free")?;
    let sync_free_disabled_with_pattern = !sync_free_choice.enabled;
    let pattern_disabled_reason = sync_free_choice.disabled_reason.clone();
    if pattern_preview_kind != LfoPreviewKind::RatePattern
        || pattern_step_count != 3
        || pattern_total_ticks != 3200
        || !waveform_hidden_for_pattern
        || !sync_free_disabled_with_pattern
        || !pattern_disabled_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("clear the rate pattern"))
    {
        return Err(format!(
            "LFO structural pattern preview/free-sync constraint mismatch: kind {pattern_preview_kind:?} count {pattern_step_count} ticks {pattern_total_ticks} hidden {waveform_hidden_for_pattern} disabled {sync_free_disabled_with_pattern} reason {pattern_disabled_reason:?}"
        ));
    }

    draft.pattern("lfo1.pattern", None)?;
    commit_scalar_type(&mut draft, "lfo1.sync", "free")?;
    commit_scalar_type(&mut draft, "lfo1.rate", "2 Hz")?;
    commit_scalar_type(&mut draft, "lfo2.sync", "free")?;
    commit_scalar_type(&mut draft, "lfo2.rate", "4 Hz")?;
    let lfo1_view = lfo_section_view(&draft, 1, 300., compact_height)?;
    let lfo2_view = lfo_section_view(&draft, 2, 300., compact_height)?;
    let independent_rate_labels = [lfo1_view.rate_label.clone(), lfo2_view.rate_label.clone()];
    if independent_rate_labels != ["2.00 Hz".to_owned(), "4.00 Hz".to_owned()] {
        return Err(format!(
            "independent LFO rate state mismatch: {independent_rate_labels:?}"
        ));
    }

    let compact_hit_geometry_valid = hit_geometry_valid(
        &compact.frame,
        super::control::ROTARY_CONTROL_COMPACT_SIZE.width,
    );
    let expanded_hit_geometry_valid = hit_geometry_valid(
        &expanded.frame,
        super::control::ROTARY_CONTROL_EXPANDED_SIZE.width,
    );
    if !compact_hit_geometry_valid || !expanded_hit_geometry_valid {
        return Err("LFO logical hit geometry mismatch".into());
    }

    Ok(LfoSectionVectorReport {
        compact,
        expanded,
        narrow_width_rejected: lfo_section_frame(279., compact_height).is_err(),
        short_height_rejected: lfo_section_frame(300., compact_height - 1.).is_err(),
        focus_order,
        focus_keys,
        default_rate_label,
        default_division_label,
        default_inactive_summary,
        default_origin_free_enabled,
        default_origin_note_enabled,
        free_rate_enabled_after_free_sync,
        free_origin_enabled_after_free_sync,
        division_disabled_while_origin_free,
        free_rate_text,
        triplet_division_label,
        typed_min_phase_normalized,
        typed_max_phase_normalized,
        fine_phase_delta,
        width_enabled_for_pulse,
        width_disabled_for_square,
        count_enabled_for_steps,
        count_disabled_for_sine,
        global_on_disabled_for_note_origin,
        pattern_preview_kind,
        pattern_step_count,
        pattern_total_ticks,
        waveform_hidden_for_pattern,
        sync_free_disabled_with_pattern,
        pattern_disabled_reason,
        independent_rate_labels,
        preview_matches_canonical_analysis,
        gate_matches_canonical_analysis,
        phase_cancel_restored_opening_patch,
        compact_hit_geometry_valid,
        expanded_hit_geometry_valid,
        preview_contract: "waveform and gate samples come from analysis::LfoShape using the canonical DSP modulator at the fixed 120 BPM analysis fixture; structural rate patterns hide the waveform rather than approximating a second clock",
        entry_contract: "exact entry is canonical scalar input; coarse keyboard movement is 0.01 normalized and continuous fine movement is exactly 0.001 normalized",
    })
}

/// Serializable measured-output peak vector evidence. The levels in this
/// report are deterministic host-input fixtures, not synthesized audio and
/// not patch/DSP inference.
#[derive(Clone, Debug, Serialize)]
pub struct PeakIndicatorVectorReport {
    pub compact: PeakIndicatorView,
    pub expanded: PeakIndicatorView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub initial_status: PeakIndicatorStatus,
    pub initial_value_text: String,
    pub initial_reset_enabled: bool,
    pub quiet_status: PeakIndicatorStatus,
    pub quiet_status_text: String,
    pub quiet_value_text: String,
    pub over_then_low_status: PeakIndicatorStatus,
    pub over_then_low_value_text: String,
    pub over_latch_survives_lower_current: bool,
    pub reset_status: PeakIndicatorStatus,
    pub reset_status_text: String,
    pub reset_cleared_over_latch: bool,
    pub reset_does_not_hide_current_over: bool,
    pub reset_over_baseline_survives_quieter_input: bool,
    pub full_scale_status: PeakIndicatorStatus,
    pub full_scale_status_text: String,
    pub invalid_negative_rejected: bool,
    pub invalid_nonfinite_rejected: bool,
    pub invalid_input_preserved_state: bool,
    pub unavailable_after_mark: bool,
    pub unavailable_positions_zero: bool,
    pub current_left_position: f32,
    pub current_right_position: f32,
    pub held_position: f32,
    pub full_scale_position: f32,
    pub reset_focus_order: u8,
    pub reset_enabled_after_observe: bool,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub measurement_contract: &'static str,
}

/// Validate unavailable, within-range, over-range, held-peak, reset,
/// full-scale, invalid-input and compact/expanded presentation semantics.
/// The validator never renders audio and never derives levels from patch
/// parameters; every level is an explicit host-input fixture.
pub fn validate_peak_indicator_vectors() -> Result<PeakIndicatorVectorReport, String> {
    use super::peak::{
        OutputLevelMeasurement, OutputPeakMeter, PeakIndicatorStatus, peak_indicator_frame,
        peak_indicator_required_height, peak_indicator_view,
    };

    let compact_height = peak_indicator_required_height(true);
    let expanded_height = peak_indicator_required_height(false);
    let mut meter = OutputPeakMeter::default();
    let initial_compact = peak_indicator_view(&meter, 300., compact_height)?;
    let initial_expanded = peak_indicator_view(&meter, 640., expanded_height)?;
    if initial_compact.status != PeakIndicatorStatus::Unavailable
        || initial_compact.reset.enabled
        || initial_compact.value_text != "no host output levels supplied"
        || !initial_compact.frame.compact
        || initial_expanded.frame.compact
    {
        return Err("initial peak unavailable/compact state mismatch".into());
    }
    let narrow_width_rejected = peak_indicator_frame(279., compact_height).is_err();
    let short_height_rejected = peak_indicator_frame(300., compact_height - 1.).is_err();
    if !narrow_width_rejected || !short_height_rejected {
        return Err("peak indicator geometry rejection mismatch".into());
    }

    let quiet = OutputLevelMeasurement::new(0.5, 0.25)?;
    meter.observe(quiet)?;
    let quiet_view = peak_indicator_view(&meter, 300., compact_height)?;
    let quiet_status = quiet_view.status;
    let quiet_status_text = quiet_view.status_text.clone();
    let quiet_value_text = quiet_view.value_text.clone();
    if quiet_status != PeakIndicatorStatus::WithinFullScale
        || quiet_status_text != "held -6.0 dBFS · within full scale"
        || quiet_value_text != "now L -6.0 dBFS · R -12.0 dBFS · held -6.0 dBFS"
    {
        return Err(format!(
            "quiet peak text mismatch: {quiet_status:?} {quiet_status_text} / {quiet_value_text}"
        ));
    }

    meter.observe(OutputLevelMeasurement::new(1.412_537_5, 0.25)?)?;
    meter.observe(OutputLevelMeasurement::new(0.25, 0.2)?)?;
    let over_then_low = peak_indicator_view(&meter, 300., compact_height)?;
    let over_latch_survives_lower_current = over_then_low.status
        == PeakIndicatorStatus::OverFullScale
        && over_then_low.value_text.contains("now L -12.0 dBFS")
        && over_then_low.value_text.contains("held +3.0 dBFS");
    if !over_latch_survives_lower_current {
        return Err(format!(
            "held over peak did not survive lower current: {:?} {}",
            over_then_low.status, over_then_low.value_text
        ));
    }

    meter.reset_held();
    let reset_view = peak_indicator_view(&meter, 300., compact_height)?;
    let reset_cleared_over_latch = reset_view.status == PeakIndicatorStatus::WithinFullScale
        && reset_view.status_text == "held -12.0 dBFS · within full scale";
    if !reset_cleared_over_latch {
        return Err(format!(
            "peak reset did not clear held over state: {:?} {}",
            reset_view.status, reset_view.status_text
        ));
    }

    let mut current_over = OutputPeakMeter::default();
    current_over.observe(OutputLevelMeasurement::new(1.412_537_5, 1.)?)?;
    current_over.reset_held();
    let reset_does_not_hide_current_over =
        current_over.status() == PeakIndicatorStatus::OverFullScale;
    if !reset_does_not_hide_current_over {
        return Err("reset incorrectly hid a currently over-range measurement".into());
    }
    current_over.observe(OutputLevelMeasurement::new(0.25, 0.2)?)?;
    let reset_over_baseline_survives_quieter_input =
        current_over.status() == PeakIndicatorStatus::OverFullScale;
    if !reset_over_baseline_survives_quieter_input {
        return Err(
            "reset-time over-range baseline was inconsistently reported within range after quieter input"
                .into(),
        );
    }

    meter.observe(OutputLevelMeasurement::new(1., 1.)?)?;
    let full_scale_view = peak_indicator_view(&meter, 300., compact_height)?;
    if full_scale_view.status != PeakIndicatorStatus::AtFullScale
        || full_scale_view.status_text != "held +0.0 dBFS · at full scale"
    {
        return Err(format!(
            "full-scale peak state mismatch: {:?} {}",
            full_scale_view.status, full_scale_view.status_text
        ));
    }

    let before_invalid = meter;
    let invalid_negative = OutputLevelMeasurement {
        left_peak: -0.1,
        right_peak: 0.5,
    };
    let invalid_nonfinite = OutputLevelMeasurement {
        left_peak: f32::NAN,
        right_peak: 0.5,
    };
    let invalid_negative_rejected = meter.observe(invalid_negative).is_err();
    let invalid_nonfinite_rejected = meter.observe(invalid_nonfinite).is_err();
    let invalid_input_preserved_state = meter == before_invalid;
    if !invalid_negative_rejected || !invalid_nonfinite_rejected || !invalid_input_preserved_state {
        return Err("invalid peak input handling mismatch".into());
    }

    let current_left_position = full_scale_view.current_left_position;
    let current_right_position = full_scale_view.current_right_position;
    let held_position = full_scale_view.held_position;
    let full_scale_position = full_scale_view.full_scale_position;
    if (current_left_position - full_scale_position).abs() > f32::EPSILON
        || (current_right_position - full_scale_position).abs() > f32::EPSILON
        || (held_position - full_scale_position).abs() > f32::EPSILON
    {
        return Err("peak meter canonical positions mismatch".into());
    }

    meter.mark_unavailable();
    let unavailable_view = peak_indicator_view(&meter, 300., compact_height)?;
    let unavailable_after_mark = unavailable_view.status == PeakIndicatorStatus::Unavailable;
    let unavailable_positions_zero = unavailable_view.current_left_position == 0.
        && unavailable_view.current_right_position == 0.
        && unavailable_view.held_left_position == 0.
        && unavailable_view.held_right_position == 0.
        && unavailable_view.held_position == 0.;
    if !unavailable_after_mark || !unavailable_positions_zero {
        return Err("peak unavailable clearing mismatch".into());
    }

    let display_bounds = [
        initial_compact.frame.title_bounds,
        initial_compact.frame.status_bounds,
        initial_compact.frame.meter_bounds,
        initial_compact.frame.value_bounds,
        initial_compact.frame.reset_bounds,
    ];
    let overlaps = |a: LogicalRect, b: LogicalRect| {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    };
    let compact_hit_geometry_valid = initial_compact.reset.bounds.width >= 56.
        && initial_compact.reset.bounds.height >= 28.
        && initial_compact.reset.bounds.right() <= initial_compact.frame.width
        && initial_compact.reset.bounds.bottom() <= initial_compact.frame.required_height
        && !display_bounds.iter().enumerate().any(|(index, bounds)| {
            display_bounds
                .iter()
                .skip(index + 1)
                .any(|other| overlaps(*bounds, *other))
        });
    let expanded_bounds = [
        initial_expanded.frame.title_bounds,
        initial_expanded.frame.status_bounds,
        initial_expanded.frame.meter_bounds,
        initial_expanded.frame.value_bounds,
        initial_expanded.frame.reset_bounds,
    ];
    let expanded_hit_geometry_valid = initial_expanded.reset.bounds.width >= 56.
        && initial_expanded.reset.bounds.height >= 28.
        && initial_expanded.reset.bounds.right() <= initial_expanded.frame.width
        && initial_expanded.reset.bounds.bottom() <= initial_expanded.frame.required_height
        && !expanded_bounds.iter().enumerate().any(|(index, bounds)| {
            expanded_bounds
                .iter()
                .skip(index + 1)
                .any(|other| overlaps(*bounds, *other))
        });
    if !compact_hit_geometry_valid || !expanded_hit_geometry_valid {
        return Err("peak logical hit geometry mismatch".into());
    }

    Ok(PeakIndicatorVectorReport {
        compact: initial_compact.clone(),
        expanded: initial_expanded,
        narrow_width_rejected,
        short_height_rejected,
        initial_status: initial_compact.status,
        initial_value_text: initial_compact.value_text.clone(),
        initial_reset_enabled: initial_compact.reset.enabled,
        quiet_status,
        quiet_status_text,
        quiet_value_text,
        over_then_low_status: over_then_low.status,
        over_then_low_value_text: over_then_low.value_text.clone(),
        over_latch_survives_lower_current,
        reset_status: reset_view.status,
        reset_status_text: reset_view.status_text.clone(),
        reset_cleared_over_latch,
        reset_does_not_hide_current_over,
        reset_over_baseline_survives_quieter_input,
        full_scale_status: full_scale_view.status,
        full_scale_status_text: full_scale_view.status_text.clone(),
        invalid_negative_rejected,
        invalid_nonfinite_rejected,
        invalid_input_preserved_state,
        unavailable_after_mark,
        unavailable_positions_zero,
        current_left_position,
        current_right_position,
        held_position,
        full_scale_position,
        reset_focus_order: initial_compact.reset.focus_order,
        reset_enabled_after_observe: quiet_view.reset.enabled,
        compact_hit_geometry_valid,
        expanded_hit_geometry_valid,
        measurement_contract: "linear host-measured output peak magnitudes; read-only presentation; no resonance threshold, gain change, audio callback or patch inference",
    })
}

mod matrix_evidence;
mod topology;

pub use matrix_evidence::{MatrixSectionVectorReport, validate_matrix_section_vectors};
pub use topology::{
    StaleApplyFixtureReport, TopologyInteractionVector, TopologyRouteWitness, TopologyStageReport,
    TopologyVectorInput, TopologyVectorKind, TopologyVectorOpening, TopologyVectorReport,
    replay_topology_vector, topology_vectors, validate_stale_apply_fixture,
    validate_topology_vector,
};

/// Canonical evidence for the cohesive Forge voice/polyphony/glide section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceSectionVectorReport {
    pub compact: VoiceSectionView,
    pub expanded: VoiceSectionView,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order: Vec<usize>,
    pub focus_keys: Vec<String>,
    pub default_status: String,
    pub default_polyphony_enabled: bool,
    pub glide_controls_inactive_at_zero: bool,
    pub mono_polyphony_enabled: bool,
    pub legato_polyphony_enabled: bool,
    pub glide_controls_enabled_at_nonzero: bool,
    pub modulated_zero_glide_controls_enabled: bool,
    pub negative_only_glide_modulation_stays_inactive: bool,
    pub modulated_zero_glide_status: String,
    pub typed_glide_normalized: f64,
    pub integer_keyboard_step: f64,
    pub reset_glide_normalized: f64,
    pub glide_cancel_restored_opening_patch: bool,
    pub bass_to_lead_patch: Value,
    pub bass_to_lead_changed_keys: Vec<String>,
    pub unrelated_routes_preserved: bool,
    pub unrelated_sound_state_preserved: bool,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
}

fn voice_hit_geometry_valid(view: &VoiceSectionView) -> bool {
    let items = &view.frame.items;
    items.len() == 6
        && items.iter().enumerate().all(|(index, item)| {
            item.bounds.width >= 56.
                && item.bounds.height >= 28.
                && item.bounds.x >= 0.
                && item.bounds.y >= 0.
                && item.bounds.right() <= view.frame.width + 0.01
                && item.bounds.bottom() <= view.frame.required_height + 0.01
                && item.focus_order == index + 1
                && items.iter().enumerate().all(|(other_index, other)| {
                    other_index == index
                        || item.bounds.right() <= other.bounds.x + 0.01
                        || other.bounds.right() <= item.bounds.x + 0.01
                        || item.bounds.bottom() <= other.bounds.y + 0.01
                        || other.bounds.bottom() <= item.bounds.y + 0.01
                })
        })
}

fn commit_choice(draft: &mut Draft, key: &str, value: &str) -> Result<(), String> {
    draft.set(key, Value::String(value.into()))
}

/// Validate compact/expanded voice geometry, canonical focus order, mode and
/// glide conditional enabled states, exact entry, integer stepping, safe
/// reset/cancellation and a playable bass-to-lead edit that preserves
/// unrelated modulation routes and sound state.
pub fn validate_voice_section_vectors(target: Target) -> Result<VoiceSectionVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty)?;
    let compact_height = voice_section_required_height(300.)?;
    let expanded_height = voice_section_required_height(640.)?;
    let compact = voice_section_view(&draft, 300., compact_height)?;
    let expanded = voice_section_view(&draft, 640., expanded_height)?;
    if !compact.frame.compact
        || expanded.frame.compact
        || compact.mode.choices.len() != 3
        || compact.routing.choices.len() != 2
        || compact.glide_trigger.choices.len() != 2
        || compact.glide_type.choices.len() != 2
    {
        return Err("voice section vector frame shape mismatch".into());
    }
    let focus_order: Vec<_> = compact
        .frame
        .items
        .iter()
        .map(|item| item.focus_order)
        .collect();
    let focus_keys: Vec<_> = compact
        .frame
        .items
        .iter()
        .map(|item| item.key.to_owned())
        .collect();
    let default_status = compact.status_text.clone();
    let default_polyphony_enabled = compact.polyphony.enabled;
    let glide_controls_inactive_at_zero =
        !compact.glide_trigger.enabled && !compact.glide_type.enabled;

    commit_choice(&mut draft, "mode", "mono")?;
    let mono = voice_section_view(&draft, 640., expanded_height)?;
    let mono_polyphony_enabled = mono.polyphony.enabled;
    commit_choice(&mut draft, "mode", "legato")?;
    let legato = voice_section_view(&draft, 640., expanded_height)?;
    let legato_polyphony_enabled = legato.polyphony.enabled;

    commit_scalar_type(&mut draft, "glide.time", "0.25")?;
    let typed_glide_normalized = ScalarControl::bind(&draft, "glide.time")
        .map(|control| control.normalized())
        .ok_or("missing voice vector glide control")?;
    let active = voice_section_view(&draft, 640., expanded_height)?;
    let glide_controls_enabled_at_nonzero =
        active.glide_trigger.enabled && active.glide_type.enabled;

    let modulated_patch = json!({
        "version":1,
        "set":{},
        "route":[{"slot":1,"source":"constant","dest":"glide.time","depth":0.2}]
    });
    let modulated_draft = Draft::new(target, modulated_patch)?;
    let modulated = voice_section_view(&modulated_draft, 640., expanded_height)?;
    let modulated_zero_glide_controls_enabled =
        modulated.glide_trigger.enabled && modulated.glide_type.enabled;
    let negative_patch = json!({
        "version":1,
        "set":{},
        "route":[{"slot":1,"source":"constant","dest":"glide.time","depth":-0.2}]
    });
    let negative_draft = Draft::new(target, negative_patch)?;
    let negative = voice_section_view(&negative_draft, 640., expanded_height)?;
    let negative_only_glide_modulation_stays_inactive =
        !negative.glide_trigger.enabled && !negative.glide_type.enabled;

    commit_choice(&mut draft, "mode", "poly")?;
    let reset_glide_normalized = commit_scalar_reset(&mut draft, "glide.time")?;

    let opening_patch = json!({
        "version":1,
        "set":{"glide.time":0.125,"filter1.cutoff":0.18,"osc1.level":0.35},
        "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4}]
    });
    let mut cancel_draft = Draft::new(target, opening_patch.clone())?;
    let mut transaction = ScalarTransaction::begin(&cancel_draft, "glide.time")
        .ok_or("missing voice vector glide transaction")?;
    transaction.change(&mut cancel_draft, Gesture::Type("1.50".into()))?;
    transaction.cancel(&mut cancel_draft)?;
    let glide_cancel_restored_opening_patch = cancel_draft.patch() == &opening_patch;

    let mut lead = Draft::new(target, opening_patch.clone())?;
    commit_choice(&mut lead, "mode", "mono")?;
    draft_set_integer(&mut lead, "polyphony", 1)?;
    commit_scalar_type(&mut lead, "glide.time", "0.18")?;
    commit_choice(&mut lead, "glide.trigger", "legato")?;
    commit_choice(&mut lead, "glide.type", "rate")?;
    commit_scalar_type(&mut lead, "filter1.cutoff", "4000")?;
    let bass_to_lead_patch = lead.patch().clone();
    let bass_to_lead_changed_keys = bass_to_lead_patch["set"]
        .as_object()
        .map(|set| {
            let mut keys: Vec<_> = set
                .iter()
                .filter(|(key, value)| opening_patch["set"].get(*key) != Some(*value))
                .map(|(key, _)| key.clone())
                .collect();
            keys.sort();
            keys
        })
        .unwrap_or_default();
    let unrelated_routes_preserved = bass_to_lead_patch["route"] == opening_patch["route"];
    let unrelated_sound_state_preserved =
        bass_to_lead_patch["set"]["osc1.level"] == opening_patch["set"]["osc1.level"];

    let report = VoiceSectionVectorReport {
        compact_hit_geometry_valid: voice_hit_geometry_valid(&compact),
        expanded_hit_geometry_valid: voice_hit_geometry_valid(&expanded),
        narrow_width_rejected: voice_section_frame(279., compact_height).is_err(),
        short_height_rejected: voice_section_frame(300., compact_height - 1.).is_err(),
        focus_order,
        focus_keys,
        default_status,
        default_polyphony_enabled,
        glide_controls_inactive_at_zero,
        mono_polyphony_enabled,
        legato_polyphony_enabled,
        glide_controls_enabled_at_nonzero,
        modulated_zero_glide_controls_enabled,
        negative_only_glide_modulation_stays_inactive,
        modulated_zero_glide_status: modulated.status_text.clone(),
        typed_glide_normalized,
        integer_keyboard_step: compact.polyphony.keyboard_step,
        reset_glide_normalized,
        glide_cancel_restored_opening_patch,
        bass_to_lead_patch,
        bass_to_lead_changed_keys,
        unrelated_routes_preserved,
        unrelated_sound_state_preserved,
        compact,
        expanded,
    };
    if !report.compact_hit_geometry_valid
        || !report.expanded_hit_geometry_valid
        || !report.narrow_width_rejected
        || !report.short_height_rejected
        || !report.default_polyphony_enabled
        || !report.glide_controls_inactive_at_zero
        || report.mono_polyphony_enabled
        || report.legato_polyphony_enabled
        || !report.glide_controls_enabled_at_nonzero
        || !report.modulated_zero_glide_controls_enabled
        || !report.negative_only_glide_modulation_stays_inactive
        || !report
            .modulated_zero_glide_status
            .contains("modulated glide")
        || !report.glide_cancel_restored_opening_patch
        || !report.unrelated_routes_preserved
        || !report.unrelated_sound_state_preserved
    {
        return Err("voice section vector semantic mismatch".into());
    }
    Ok(report)
}

fn draft_set_integer(draft: &mut Draft, key: &str, value: u64) -> Result<(), String> {
    draft.set(key, json!(value))
}
