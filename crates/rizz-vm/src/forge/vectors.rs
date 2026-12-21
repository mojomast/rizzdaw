//! Paired interaction vectors shared by Forge host adapters.
//!
//! These are deterministic, host-neutral scalar, direct-visual and structural
//! input scenarios. Plugin and Rune can replay the same vectors against their
//! native input plumbing and compare the canonical result instead of
//! duplicating expectations. The replay harness in this module uses only
//! editor drafts: focus routing, native event delivery, document ownership,
//! undo and publication remain host responsibilities.

use super::bank::{
    PortableBank, PortableBankEntryInput, PortableBankSet, PortableEntryKind, PortablePatch,
    PortablePatchProvenance, PortableReferenceTarget, portable_entry_identity_key,
    portable_entry_matches_text, portable_sound_semantically_equal,
};
use super::browser::{
    factory_browser_frame, factory_browser_view, factory_session_status,
    scoped_factory_metadata_query,
};
use super::compare::{DraftCompare, DraftComparePhase};
use super::control::{
    ControlSection, DiscreteStepAccumulator, Gesture, LogicalPoint, LogicalRect,
    ROTARY_CONTROL_COMPACT_SIZE, ROTARY_CONTROL_EXPANDED_SIZE, ROTARY_CONTROL_MINIMUM_SIZE,
    ROTARY_HOST_BACKED_KEYS, Role, RotaryControlFlowLayout, RotaryControlLayout,
    RotaryPlayableFlowLayout, ScalarControl, ScalarGestureEnd, ScalarSnapshot, ScalarTransaction,
    control_section, knob_position_delta, rotary_control_begin, rotary_control_caption,
    rotary_control_drag, rotary_control_drag_begin, rotary_control_drag_input,
    rotary_control_flow_layout, rotary_control_reset, rotary_control_step, rotary_control_type,
    rotary_control_view, rotary_input_modifiers, rotary_playable_flow_layout,
    rotary_playable_flow_layout_auto,
};
use super::editor::SlotEditor;
use super::embedding::physical_to_logical_points;
use super::envelope::{
    EnvelopeAdsrSectionView, EnvelopeAdsrTaper, env1_adsr_view, envelope_adsr_required_height,
    envelope_adsr_view,
};
use super::filter::{
    CutoffNoteEntryView, FREQUENCY_PITCH_TIE_POLICY, FilterDrag, FilterFrequencyEdit,
    FilterFrequencyPitchStepUnit, FilterFrequencyRollbackState, FilterFrequencyRollbackStatus,
    FilterPairIntervalState, FilterResponseSectionView, FilterResponseTaper,
    FrequencyInspectionState, cutoff_note_entry_view, filter_cutoff_axis_x_at_hz,
    filter_cutoff_hz_at_axis_x, filter_cutoff_text_at_axis_x, filter_frequency_axis_travel,
    filter_linked_transpose, filter_linked_transpose_edit, filter_linked_transpose_view,
    filter_pair_interval, filter_pair_interval_view, filter_response_frame,
    filter_response_required_height, filter_response_view, filter1_response_view,
    frequency_inspection,
};
use super::keybed::{
    Keybed, KeybedHoldState, KeybedHoldToken, KeybedIntent, KeybedKeyMarker, KeybedKeyMarkerFrame,
    KeybedKeyView, KeybedKeyVisualState, KeybedOwner, KeybedPhysicalKey, KeybedPointerButton,
    KeybedView, keybed_focus_order_valid, keybed_frame, keybed_hit_geometry_valid, keybed_hit_key,
    keybed_required_height, keybed_view,
};
use super::lfo::{
    LfoChoiceCycleDirection, LfoControlActivity, LfoPeriodRatioPrecision, LfoPreviewKind,
    LfoRateContext, LfoRateDisplayKind, LfoRateIncrementDirection, LfoRateIncrementLane,
    LfoRateIncrementStripContext, LfoScalarTaper, LfoSectionView, LfoSyncDivisionTempoState,
    LfoSyncFitPairPreview, LfoSyncFitPairRequest, LfoSyncFitPairState, LfoSyncFitState,
    LfoSyncFitView, LfoSyncPreviewState, LfoSyncRatioState, LfoSyncSpanPairState,
    LfoSyncToFreeConversion, LfoTransportState, lfo_choice_cycle_view,
    lfo_division_rate_conversion, lfo_nearest_sync_preview,
    lfo_rate_increment_strip_view_with_sync_tempo, lfo_section_frame, lfo_section_required_height,
    lfo_section_tempo_unavailable, lfo_section_view, lfo_sync_fit_view, lfo_sync_ratio_pair_view,
    lfo_sync_ratio_view, lfo_sync_span_pair_view, lfo1_section_view,
};
use super::macro_base::{
    MacroAutomationCursor, MacroBaseDescription, MacroBaseDriveState, MacroBaseInputSource,
    MacroBaseObservation, forge_macro_target_mapping, macro_base_description,
};
use super::macro_strip::{
    MACRO_KEYS, MacroStripView, macro_strip_focus_order_valid, macro_strip_hit_geometry_valid,
    macro_strip_layout, macro_strip_required_height, macro_strip_view,
};
use super::oscillator::{
    OscillatorScalarTaper, OscillatorSectionView, osc1_section_view, oscillator_section_frame,
    oscillator_section_required_height, oscillator_section_view,
};
use super::peak::{PeakIndicatorStatus, PeakIndicatorView};
use super::performance::{
    PerformanceMappingKind, PerformanceMappingView, performance_mapping_position,
    performance_mapping_set_position, performance_mapping_step,
    performance_mapping_transaction_begin, performance_mapping_transaction_set_position,
    performance_mapping_type, performance_mapping_view,
};
use super::pitch::{parse_pitch_cents, pitch_readout};
use super::touch::{
    AUDITION_DEFAULT_KEY, AUDITION_DEFAULT_VELOCITY, AUDITION_HARD_VELOCITY,
    AUDITION_SOFT_VELOCITY, AuditionHoldToken, AuditionIntent, AuditionTouch, audition_note_name,
    audition_touch_focus_order_valid, audition_touch_frame, audition_touch_hit_geometry_valid,
    audition_touch_required_height, audition_touch_view,
};
use super::voice::{
    VoiceLaneInput, VoiceSectionView, voice_section_frame, voice_section_required_height,
    voice_section_view,
};
use super::{Draft, Preset, Target, json};
use rizz_core::{DeviceId, NativeInstrumentSlot, Rgb, Track};
use rizz_dsp::forge::params::V1;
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

/// Deterministic auxiliary ENV2/ENV3 section evidence. This pins independent
/// per-envelope state, target-assignment visualization (including via use),
/// and the scope/exactness of the current-envelope reset action.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuxiliaryEnvelopeVectorReport {
    pub target_selection: super::envelope::EnvelopeTargetSelectionView,
    pub env2: EnvelopeAdsrSectionView,
    pub env3: EnvelopeAdsrSectionView,
    pub independent_focus_keys: [String; 2],
    pub independent_previews_differ: bool,
    pub env2_assigned_slots: Vec<u64>,
    pub env3_assigned_slots: Vec<u64>,
    pub via_assignment_visualized: bool,
    pub reset_changed: bool,
    pub reset_revision_delta: u64,
    pub reset_changed_control_count: usize,
    pub reset_only_current_envelope: bool,
    pub reset_preserves_routes_and_depth_overrides: bool,
    pub second_reset_disabled_and_nonmutating: bool,
}

fn envelope_assigned_routes_len_for_vector(draft: &Draft, n: usize) -> usize {
    let source = format!("env{n}");
    draft.routes_from(&source).len() + draft.routes_via(&source).len()
}

/// Validate host-neutral auxiliary envelope behavior. Route creation remains
/// matrix-owned here; this evidence only proves that the envelope section
/// independently inspects ENV2/ENV3, exposes their already assigned targets,
/// and resets no more than the selected envelope's eight scalar controls.
pub fn validate_auxiliary_envelope_vectors(
    target: Target,
) -> Result<AuxiliaryEnvelopeVectorReport, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    draft.set_plain("env1.attack", 0.75)?;
    draft.set_plain("env2.attack", 0.5)?;
    draft.set_plain("env2.sustain", 0.4)?;
    draft.set_plain("env3.release", 2.0)?;
    draft.route(
        2,
        Some(json!({"slot":2,"source":"env2","dest":"osc1.pos","depth":0.35})),
    )?;
    draft.route(
        3,
        Some(json!({"slot":3,"source":"lfo1","via":"env2","dest":"filter1.cutoff","depth":-0.25})),
    )?;
    draft.route(
        4,
        Some(json!({"slot":4,"source":"env3","dest":"osc2.level","depth":0.2})),
    )?;
    draft.set_plain("matrix.3.depth", -0.5)?;

    let height = envelope_adsr_required_height(true);
    let target_selection = super::envelope::envelope_target_selection_view(&draft, 2)?;
    if target_selection.targets.len() != 3
        || !target_selection.targets[1].selected
        || target_selection.targets[0].assigned_target_count != 0
        || target_selection.targets[1].assigned_target_count != 2
        || target_selection.targets[2].assigned_target_count != 1
        || target_selection.targets[1].changed_control_count != 2
    {
        return Err("auxiliary envelope independent target selection mismatch".into());
    }
    let env2 = envelope_adsr_view(&draft, 2, 300., height)?;
    let env3 = envelope_adsr_view(&draft, 3, 300., height)?;
    if env2.adsr_controls[0].key != "env2.attack"
        || env2.retrigger.key != "env2.retrigger"
        || env3.adsr_controls[0].key != "env3.attack"
        || env3.retrigger.key != "env3.retrigger"
        || env2.reset.focus_order != 9
        || env3.reset.focus_order != 9
    {
        return Err("auxiliary envelope canonical keys or reset focus mismatch".into());
    }
    if env2.assigned_routes.len() != 2
        || env2.assigned_routes[0].slot != 2
        || env2.assigned_routes[1].slot != 3
        || env3.assigned_routes.len() != 1
        || env3.assigned_routes[0].slot != 4
    {
        return Err("auxiliary envelope assigned-route rows mismatch".into());
    }
    let via_assignment_visualized = env2.assigned_routes.iter().any(|row| {
        row.role == super::envelope::EnvelopeRouteRole::Via
            && row.summary.contains("env2 scales lfo1 → filter1.cutoff")
            && row.depth_overridden
    });
    if !via_assignment_visualized
        || env2.assigned_routes[0].destination != "osc1.pos"
        || env3.assigned_routes[0].destination != "osc2.level"
    {
        return Err("auxiliary envelope target visualization mismatch".into());
    }
    if env2.routes_text != "env2 assigned to 2 targets"
        || env3.routes_text != "env3 assigned to 1 target"
        || !env2.reset.enabled
        || env2.reset.changed_control_count != 2
        || !env3.reset.enabled
    {
        return Err("auxiliary envelope route/reset status mismatch".into());
    }

    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let reset_changed = super::envelope::reset_envelope(&mut draft, 2)?;
    let reset_revision_delta = draft.edit_revision().wrapping_sub(before_revision);
    if !reset_changed || reset_revision_delta != 1 {
        return Err("auxiliary envelope reset was not one mutating semantic edit".into());
    }
    let reset_only_current_envelope = (draft.plain("env1.attack").unwrap_or_default() - 0.75).abs()
        < 1e-6
        && (draft.plain("env3.release").unwrap_or_default() - 2.0).abs() < 1e-6
        && (draft.plain("env2.attack").unwrap_or_default() - 0.005).abs() < 1e-6
        && (draft.plain("env2.sustain").unwrap_or_default() - 0.8).abs() < 1e-6;
    if !reset_only_current_envelope {
        return Err(format!(
            "auxiliary envelope reset did not preserve the other envelopes: env1={:?} env3={:?} env2a={:?} env2s={:?}",
            draft.plain("env1.attack"),
            draft.plain("env3.release"),
            draft.plain("env2.attack"),
            draft.plain("env2.sustain")
        ));
    }
    let reset_preserves_routes_and_depth_overrides = draft.patch()["route"] == before["route"]
        && draft.patch()["set"].get("matrix.3.depth") == before["set"].get("matrix.3.depth")
        && envelope_assigned_routes_len_for_vector(&draft, 2) == 2
        && envelope_assigned_routes_len_for_vector(&draft, 3) == 1;
    if !reset_preserves_routes_and_depth_overrides {
        return Err("auxiliary envelope reset mutated matrix assignments".into());
    }
    let after_reset_view = envelope_adsr_view(&draft, 2, 300., height)?;
    let revision_before_second = draft.edit_revision();
    let second_reset_changed = super::envelope::reset_envelope(&mut draft, 2)?;
    let second_reset_disabled_and_nonmutating = !after_reset_view.reset.enabled
        && after_reset_view.reset.changed_control_count == 0
        && !second_reset_changed
        && draft.edit_revision() == revision_before_second;
    if !second_reset_disabled_and_nonmutating {
        return Err("auxiliary envelope second reset was not disabled/nonmutating".into());
    }

    Ok(AuxiliaryEnvelopeVectorReport {
        target_selection,
        independent_previews_differ: env2.preview.samples != env3.preview.samples,
        env2: env2.clone(),
        env3: env3.clone(),
        independent_focus_keys: [
            env2.adsr_controls[0].key.clone(),
            env2.retrigger.key.clone(),
        ],
        env2_assigned_slots: env2.assigned_routes.iter().map(|row| row.slot).collect(),
        env3_assigned_slots: env3.assigned_routes.iter().map(|row| row.slot).collect(),
        via_assignment_visualized,
        reset_changed,
        reset_revision_delta,
        reset_changed_control_count: 2,
        reset_only_current_envelope,
        reset_preserves_routes_and_depth_overrides,
        second_reset_disabled_and_nonmutating,
    })
}

/// One exact cutoff axis conversion case. `axis_x` is the normalized wire
/// position used for mutation; `hz` and `value_text` are presentation-only
/// physical-unit feedback derived through the canonical log taper.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterCutoffAxisMappingVector {
    pub input_x: f64,
    pub axis_x: f64,
    pub hz: f64,
    pub inverse_x: f64,
    pub inverse_error: f64,
    pub value_text: String,
}

/// One host-scale conversion case for frequency-ruler pointer travel. Width
/// and delta are in the same host unit; scale changes both together and the
/// normalized travel must remain invariant.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyScaleVector {
    pub scale: f32,
    pub width: f32,
    pub delta: f32,
    pub travel: f64,
}

/// One exact cutoff-ruler rollback vector. `pre_end_state` is the serializable
/// shared state observed after gesture input (and after host replacement for
/// stale cases) but before the terminal commit/cancel/focus-escape routing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyRollbackVectorCase {
    pub id: &'static str,
    pub action: &'static str,
    pub pre_end_state: FilterFrequencyRollbackState,
    pub end: Option<ScalarGestureEnd>,
    pub end_error: Option<String>,
    pub input_error: Option<String>,
    pub opening_patch_exact_final: bool,
    pub final_wire: Value,
    pub final_override_present: bool,
    pub final_hz: Option<f64>,
    pub host_replacement_preserved: Option<bool>,
    pub rejection_nonmutating: Option<bool>,
    pub rollback_state_view_nonmutating: bool,
}

/// One frequency-inspection vector case. Non-finite input is identified by
/// `input` rather than serialized as a lossy floating-point value. Band and
/// pitch fields are absent when inspection is unavailable.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FrequencyInspectionVectorCase {
    pub id: &'static str,
    pub input: &'static str,
    pub enabled: bool,
    pub state: FrequencyInspectionState,
    pub text: String,
    pub band_center_hz: Option<f64>,
    pub band_lower_hz: Option<f64>,
    pub band_upper_hz: Option<f64>,
    pub band_label: Option<String>,
    pub pitch_text: Option<String>,
    pub nearest_midi_note: Option<i32>,
    pub cents: Option<f64>,
    pub cents_text: Option<String>,
    pub nearest_tie: Option<bool>,
    pub tie_policy: Option<&'static str>,
    pub accessibility_text: String,
    pub disabled_reason: Option<String>,
    pub unavailable_reason: Option<String>,
}

fn frequency_inspection_vector_case(
    id: &'static str,
    input: &'static str,
    hz: f64,
    enabled: bool,
    disabled_reason: Option<&str>,
) -> FrequencyInspectionVectorCase {
    let view = frequency_inspection(hz, enabled, disabled_reason);
    FrequencyInspectionVectorCase {
        id,
        input,
        enabled,
        state: view.state,
        text: view.text,
        band_center_hz: view.octave_band.as_ref().map(|band| band.center_hz),
        band_lower_hz: view.octave_band.as_ref().map(|band| band.lower_hz),
        band_upper_hz: view.octave_band.as_ref().map(|band| band.upper_hz),
        band_label: view.octave_band.as_ref().map(|band| band.label.clone()),
        pitch_text: view.pitch.as_ref().map(|pitch| pitch.text.clone()),
        nearest_midi_note: view.pitch.as_ref().map(|pitch| pitch.nearest_midi_note),
        cents: view.pitch.as_ref().map(|pitch| pitch.cents),
        cents_text: view.pitch.as_ref().map(|pitch| pitch.cents_text.clone()),
        nearest_tie: view.pitch.as_ref().map(|pitch| pitch.nearest_tie),
        tie_policy: view.pitch.as_ref().map(|pitch| pitch.tie_policy),
        accessibility_text: view.accessibility_text,
        disabled_reason: view.disabled_reason,
        unavailable_reason: view.unavailable_reason,
    }
}

/// Canonical cutoff inspection for one filter in a sparse default patch.
/// Unlike the raw frequency-input cases above, this case is derived through
/// the real descriptor/default draft and the same ruler view hosts embed.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CanonicalCutoffInspectionVectorCase {
    pub id: &'static str,
    pub key: String,
    pub sparse_default_implicit: bool,
    pub cutoff_hz: f64,
    pub descriptor_default_hz: f64,
    pub state: FrequencyInspectionState,
    pub text: String,
    pub pitch_text: Option<String>,
    pub nearest_midi_note: Option<i32>,
    pub cents: Option<f64>,
    pub nearest_tie: Option<bool>,
    pub tie_policy: Option<&'static str>,
    pub accessibility_text: String,
    pub disabled_reason: Option<String>,
}

fn canonical_cutoff_inspection_vector_case(
    draft: &Draft,
    n: usize,
    width: f32,
    height: f32,
) -> Result<CanonicalCutoffInspectionVectorCase, String> {
    let key = format!("filter{n}.cutoff");
    let descriptor =
        V1::get(&key).ok_or_else(|| format!("missing canonical cutoff descriptor {key}"))?;
    let view = filter_response_view(draft, n, width, height)?;
    let inspection = &view.frequency_ruler.inspection;
    Ok(CanonicalCutoffInspectionVectorCase {
        id: if n == 1 {
            "sparse-default-filter1"
        } else {
            "sparse-default-filter2"
        },
        key: key.clone(),
        sparse_default_implicit: draft.patch()["set"].get(&key).is_none(),
        cutoff_hz: view.frequency_ruler.cutoff_hz,
        descriptor_default_hz: f64::from(descriptor.default),
        state: inspection.state,
        text: inspection.text.clone(),
        pitch_text: inspection.pitch.as_ref().map(|pitch| pitch.text.clone()),
        nearest_midi_note: inspection
            .pitch
            .as_ref()
            .map(|pitch| pitch.nearest_midi_note),
        cents: inspection.pitch.as_ref().map(|pitch| pitch.cents),
        nearest_tie: inspection.pitch.as_ref().map(|pitch| pitch.nearest_tie),
        tie_policy: inspection.pitch.as_ref().map(|pitch| pitch.tie_policy),
        accessibility_text: inspection.accessibility_text.clone(),
        disabled_reason: inspection.disabled_reason.clone(),
    })
}

/// One two-filter interval vector case. Invalid non-finite input is identified
/// by `input` rather than serialized as a lossy floating-point value.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterPairIntervalVectorCase {
    pub id: &'static str,
    pub input: &'static str,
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
    pub view_nonmutating: bool,
}

fn pair_interval_case_from_view(
    id: &'static str,
    input: &'static str,
    view: super::filter::FilterPairIntervalView,
    view_nonmutating: bool,
) -> FilterPairIntervalVectorCase {
    FilterPairIntervalVectorCase {
        id,
        input,
        state: view.state,
        first_hz: view.first_hz,
        second_hz: view.second_hz,
        first_active: view.first_active,
        second_active: view.second_active,
        ratio: view.ratio,
        octaves: view.octaves,
        semitones: view.semitones,
        text: view.text,
        accessibility_text: view.accessibility_text,
        state_reason: view.state_reason,
        view_nonmutating,
    }
}

fn filter_pair_interval_draft_case(
    target: Target,
    id: &'static str,
    input: &'static str,
    first_hz: f64,
    second_hz: f64,
    first_mode: Option<&str>,
    second_mode: Option<&str>,
) -> Result<FilterPairIntervalVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    draft.set_plain("filter1.cutoff", first_hz)?;
    draft.set_plain("filter2.cutoff", second_hz)?;
    if let Some(mode) = first_mode {
        draft.set("filter1.mode", json!(mode))?;
    }
    if let Some(mode) = second_mode {
        draft.set("filter2.mode", json!(mode))?;
    }
    let before = draft.edit_revision();
    let view = filter_pair_interval_view(&draft, LogicalRect::new(0., 0., 300., 18.))?;
    let nonmutating = draft.edit_revision() == before;
    Ok(pair_interval_case_from_view(id, input, view, nonmutating))
}

fn filter_pair_interval_pure_case(
    id: &'static str,
    input: &'static str,
    first_hz: f64,
    second_hz: f64,
) -> FilterPairIntervalVectorCase {
    pair_interval_case_from_view(
        id,
        input,
        filter_pair_interval(
            first_hz,
            second_hz,
            true,
            true,
            LogicalRect::new(0., 0., 300., 18.),
        ),
        true,
    )
}

/// Terminal routing used by a strict frequency pitch-step vector.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum FilterFrequencyPitchStepTerminal {
    Commit,
    Cancel,
}

/// Machine-readable evidence for one strict keyboard-style pitch step. The
/// patch itself is not embedded; exact sparse restoration is represented by
/// opening/final override presence and exact-patch booleans.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterFrequencyPitchStepVectorCase {
    pub id: &'static str,
    pub start_hz: Option<f64>,
    pub start_normalized: Option<f64>,
    pub unit: FilterFrequencyPitchStepUnit,
    pub steps: i32,
    pub terminal: FilterFrequencyPitchStepTerminal,
    pub opening_explicit_override: bool,
    pub opening_hz: f64,
    pub opening_normalized: f64,
    pub opening_cents_offset: Option<f64>,
    pub result_hz: Option<f64>,
    pub result_normalized: Option<f64>,
    pub result_cents_offset: Option<f64>,
    pub normalized_delta: Option<f64>,
    pub cents_offset_error: Option<f64>,
    pub changed: Option<bool>,
    pub error: Option<String>,
    pub endpoint_refusal: Option<String>,
    pub refusal_nonmutating: bool,
    pub terminal_end: Option<ScalarGestureEnd>,
    pub terminal_patch_exact: bool,
    pub final_override_present: bool,
}

fn frequency_pitch_cents_offset(hz: f64) -> Option<f64> {
    frequency_inspection(hz, true, None)
        .pitch
        .map(|pitch| pitch.cents)
}

fn filter_frequency_pitch_step_case(
    target: Target,
    id: &'static str,
    start_hz: Option<f64>,
    start_normalized: Option<f64>,
    unit: FilterFrequencyPitchStepUnit,
    steps: i32,
    terminal: FilterFrequencyPitchStepTerminal,
) -> Result<FilterFrequencyPitchStepVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    if let Some(hz) = start_hz {
        draft.set_plain("filter1.cutoff", hz)?;
    }
    if let Some(normalized) = start_normalized {
        draft.set("filter1.cutoff", json!(normalized))?;
    }
    let opening_patch = draft.patch().clone();
    let opening_revision = draft.edit_revision();
    let opening_control = ScalarControl::bind(&draft, "filter1.cutoff")
        .ok_or("frequency pitch-step opening control missing")?;
    let opening_hz = opening_control
        .plain()
        .ok_or("frequency pitch-step opening conversion missing")?;
    let opening_normalized = opening_control.normalized();
    let opening_cents_offset = frequency_pitch_cents_offset(opening_hz);
    let opening_explicit_override = opening_patch["set"]
        .as_object()
        .is_some_and(|set| set.contains_key("filter1.cutoff"));

    let mut edit =
        FilterFrequencyEdit::begin(&draft, 1).ok_or("frequency pitch-step edit unavailable")?;
    let result = edit.step_pitch(&mut draft, unit, steps);
    let after_step_patch = draft.patch().clone();
    let after_step_revision = draft.edit_revision();
    let result_control = ScalarControl::bind(&draft, "filter1.cutoff");
    let result_hz = result_control.as_ref().and_then(ScalarControl::plain);
    let result_normalized = result_control.as_ref().map(ScalarControl::normalized);
    let result_cents_offset = result_hz.and_then(frequency_pitch_cents_offset);
    let normalized_delta = result_normalized.map(|result| result - opening_normalized);
    let (changed, error) = match result {
        Ok(changed) => (Some(changed), None),
        Err(error) => (None, Some(error)),
    };
    let endpoint_refusal = error.as_ref().and_then(|error| {
        if error.contains("upper endpoint") {
            Some("upper".to_owned())
        } else if error.contains("lower endpoint") {
            Some("lower".to_owned())
        } else {
            None
        }
    });
    let refusal_nonmutating = error.is_some()
        && after_step_patch == opening_patch
        && after_step_revision == opening_revision;
    let terminal_end = match terminal {
        FilterFrequencyPitchStepTerminal::Commit => Some(edit.commit(&mut draft)?),
        FilterFrequencyPitchStepTerminal::Cancel => Some(edit.cancel(&mut draft)?),
    };
    let terminal_patch_exact = draft.patch() == &opening_patch;
    let final_override_present = draft.patch()["set"]
        .as_object()
        .is_some_and(|set| set.contains_key("filter1.cutoff"));
    let cents_offset_error = match (opening_cents_offset, result_cents_offset) {
        (Some(opening), Some(result)) => Some((result - opening).abs()),
        _ => None,
    };
    Ok(FilterFrequencyPitchStepVectorCase {
        id,
        start_hz,
        start_normalized,
        unit,
        steps,
        terminal,
        opening_explicit_override,
        opening_hz,
        opening_normalized,
        opening_cents_offset,
        result_hz,
        result_normalized,
        result_cents_offset,
        normalized_delta,
        cents_offset_error,
        changed,
        error,
        endpoint_refusal,
        refusal_nonmutating,
        terminal_end,
        terminal_patch_exact,
        final_override_present,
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
    pub cutoff_axis_mapping_case_count: usize,
    pub cutoff_axis_mapping_exact: bool,
    pub cutoff_axis_mapping_cases: Vec<FilterCutoffAxisMappingVector>,
    pub cutoff_axis_inverse_outside_rejected: bool,
    pub cutoff_axis_nonfinite_rejected: bool,
    pub cutoff_axis_wrong_key_rejected: bool,
    pub cutoff_axis_filter2_matches_filter1: bool,
    pub cutoff_axis_response_frequency_x_exact: bool,
    pub cutoff_axis_visible_units_exact: bool,
    pub cutoff_axis_mapping_contract: &'static str,
    pub frequency_ruler_landmark_count: usize,
    pub frequency_ruler_positions_exact: bool,
    pub frequency_ruler_labels_exact: bool,
    pub frequency_ruler_focus_order: usize,
    pub frequency_ruler_scale_cases: Vec<FilterFrequencyScaleVector>,
    pub frequency_ruler_scale_invariant: bool,
    pub frequency_ruler_octave_up_hz: f64,
    pub frequency_ruler_cent_up_hz: f64,
    pub frequency_ruler_interval_roundtrip_error_hz: f64,
    pub frequency_ruler_endpoint_moves_exact: bool,
    pub frequency_pitch_step_case_count: usize,
    pub frequency_pitch_step_cases_exact: bool,
    pub frequency_pitch_step_normalized_axis_exact: bool,
    pub frequency_pitch_step_cents_offset_preserved: bool,
    pub frequency_pitch_step_endpoint_refusals_exact: bool,
    pub frequency_pitch_step_exact_endpoints_accepted: bool,
    pub frequency_pitch_step_cancel_sparse_exact: bool,
    pub frequency_pitch_step_commit_noop_distinct: bool,
    pub frequency_pitch_step_accessibility_explicit: bool,
    pub frequency_pitch_step_max_cents_error: f64,
    pub frequency_pitch_step_contract: &'static str,
    pub frequency_pitch_step_cases: Vec<FilterFrequencyPitchStepVectorCase>,
    pub frequency_ruler_scale_endpoint_exact: bool,
    pub frequency_ruler_scale_cancel_exact: bool,
    pub frequency_ruler_cancel_restored_opening_patch: bool,
    pub frequency_ruler_off_edit_unavailable: bool,
    pub frequency_ruler_contract: &'static str,
    pub frequency_rollback_case_count: usize,
    pub frequency_rollback_cases_exact: bool,
    pub frequency_rollback_exact_opening_retained: bool,
    pub frequency_rollback_focus_escape_exact: bool,
    pub frequency_rollback_commit_noop_distinct: bool,
    pub frequency_rollback_host_replacement_wins: bool,
    pub frequency_rollback_views_nonmutating: bool,
    pub frequency_rollback_accessibility_explicit: bool,
    pub frequency_rollback_contract: &'static str,
    pub frequency_rollback_cases: Vec<FilterFrequencyRollbackVectorCase>,
    pub frequency_inspection_case_count: usize,
    pub frequency_inspection_cases_exact: bool,
    pub frequency_inspection_spoken_explicit: bool,
    pub frequency_inspection_disabled_explicit: bool,
    pub frequency_inspection_nonfinite_unavailable: bool,
    pub frequency_inspection_sparse_defaults_exact: bool,
    pub frequency_inspection_descriptor_endpoints_exact: bool,
    pub frequency_inspection_pitch_tie_explicit: bool,
    pub frequency_inspection_no_parameter_quantization: bool,
    pub frequency_inspection_contract: &'static str,
    pub frequency_inspection_cases: Vec<FrequencyInspectionVectorCase>,
    pub canonical_cutoff_case_count: usize,
    pub canonical_cutoff_cases_exact: bool,
    pub canonical_cutoff_cases: Vec<CanonicalCutoffInspectionVectorCase>,
    pub note_entry: CutoffNoteEntryVectorEvidence,
    pub pair_interval_case_count: usize,
    pub pair_interval_cases_exact: bool,
    pub pair_interval_signed_explicit: bool,
    pub pair_interval_bypass_explicit: bool,
    pub pair_interval_unavailable_explicit: bool,
    pub pair_interval_nonmutating: bool,
    pub pair_interval_contract: &'static str,
    pub pair_interval_cases: Vec<FilterPairIntervalVectorCase>,
    pub pointer_min_cutoff_normalized: f64,
    pub pointer_min_cutoff_hz: f64,
    pub pointer_min_cutoff_text: String,
    pub pointer_max_cutoff_normalized: f64,
    pub pointer_max_cutoff_hz: f64,
    pub pointer_max_cutoff_text: String,
    pub pointer_cutoff_endpoint_saturation_exact: bool,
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

fn cutoff_axis_mapping_vector(input_x: f64) -> Result<FilterCutoffAxisMappingVector, String> {
    let axis_x = input_x.clamp(0., 1.);
    let hz = filter_cutoff_hz_at_axis_x("filter1.cutoff", input_x)?;
    let inverse_x = filter_cutoff_axis_x_at_hz("filter1.cutoff", hz)?;
    Ok(FilterCutoffAxisMappingVector {
        input_x,
        axis_x,
        hz,
        inverse_x,
        inverse_error: (inverse_x - axis_x).abs(),
        value_text: filter_cutoff_text_at_axis_x("filter1.cutoff", input_x)?,
    })
}

fn validate_cutoff_axis_mapping()
-> Result<(Vec<FilterCutoffAxisMappingVector>, bool, bool, bool, bool), String> {
    let inputs = [-0.25, 0., 1. / 3., 0.5, 2. / 3., 1., 1.25];
    let cases = inputs
        .into_iter()
        .map(cutoff_axis_mapping_vector)
        .collect::<Result<Vec<_>, _>>()?;
    let expected = [
        (0., 20., "20.00 Hz"),
        (0., 20., "20.00 Hz"),
        (1. / 3., 200., "200.00 Hz"),
        (0.5, 632.4555320336759, "632.46 Hz"),
        (2. / 3., 2000., "2.000 kHz"),
        (1., 20_000., "20.000 kHz"),
        (1., 20_000., "20.000 kHz"),
    ];
    let exact = cases.len() == expected.len()
        && cases.iter().zip(expected).all(|(case, expected)| {
            case.axis_x == expected.0
                && (case.hz - expected.1).abs() < 1e-9
                && case.inverse_error < 1e-12
                && case.value_text == expected.2
        });
    if !exact {
        return Err(format!("filter cutoff axis mapping mismatch: {cases:?}"));
    }
    let inverse_outside_rejected = filter_cutoff_axis_x_at_hz("filter1.cutoff", 19.999).is_err()
        && filter_cutoff_axis_x_at_hz("filter1.cutoff", 20_000.001).is_err();
    let nonfinite_rejected = filter_cutoff_hz_at_axis_x("filter1.cutoff", f64::NAN).is_err()
        && filter_cutoff_axis_x_at_hz("filter1.cutoff", f64::INFINITY).is_err()
        && filter_cutoff_text_at_axis_x("filter1.cutoff", f64::NEG_INFINITY).is_err();
    let wrong_key_rejected = filter_cutoff_hz_at_axis_x("osc1.pos", 0.5).is_err()
        && filter_cutoff_axis_x_at_hz("filter1.resonance", 200.).is_err();
    let filter2_matches_filter1 = filter_cutoff_hz_at_axis_x("filter2.cutoff", 0.5)?
        == filter_cutoff_hz_at_axis_x("filter1.cutoff", 0.5)?
        && filter_cutoff_axis_x_at_hz("filter2.cutoff", 200.)?
            == filter_cutoff_axis_x_at_hz("filter1.cutoff", 200.)?
        && filter_cutoff_text_at_axis_x("filter2.cutoff", 0.5)?
            == filter_cutoff_text_at_axis_x("filter1.cutoff", 0.5)?;
    if !inverse_outside_rejected || !nonfinite_rejected || !wrong_key_rejected {
        return Err("filter cutoff axis rejection mismatch".into());
    }
    if !filter2_matches_filter1 {
        return Err("filter cutoff axis filters diverged".into());
    }
    Ok((
        cases,
        inverse_outside_rejected,
        nonfinite_rejected,
        wrong_key_rejected,
        filter2_matches_filter1,
    ))
}

#[derive(Clone, Copy)]
enum FrequencyRollbackVectorEnd {
    Commit,
    Cancel,
    FocusEscape,
}

#[allow(clippy::too_many_arguments)]
fn frequency_rollback_case(
    target: Target,
    id: &'static str,
    action: &'static str,
    opening_hz: Option<f64>,
    movements: &[f64],
    replacement_hz: Option<f64>,
    input_after_replacement: bool,
    end_kind: FrequencyRollbackVectorEnd,
) -> Result<FilterFrequencyRollbackVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    if let Some(hz) = opening_hz {
        draft.set_plain("filter1.cutoff", hz)?;
    }
    let opening_patch = draft.patch().clone();
    let mut edit =
        FilterFrequencyEdit::begin(&draft, 1).ok_or("frequency rollback edit unavailable")?;
    for travel in movements {
        edit.drag_axis(&mut draft, *travel)?;
    }

    let replacement_wire = if let Some(hz) = replacement_hz {
        draft.set_plain("filter1.cutoff", hz)?;
        Some(
            ScalarControl::bind(&draft, "filter1.cutoff")
                .ok_or("frequency replacement result missing")?
                .value()
                .clone(),
        )
    } else {
        None
    };

    let mut input_error = None;
    if input_after_replacement {
        let before_input = draft.patch().clone();
        match edit.drag_axis(&mut draft, 0.1) {
            Ok(_) => return Err("stale frequency rollback accepted input".into()),
            Err(error) => input_error = Some(error),
        }
        if draft.patch() != &before_input {
            return Err("stale frequency rollback input mutated the patch".into());
        }
    }

    let before_view_patch = draft.patch().clone();
    let before_view_revision = draft.edit_revision();
    let pre_end_state = edit.rollback_state(&draft)?;
    let rollback_state_view_nonmutating =
        draft.patch() == &before_view_patch && draft.edit_revision() == before_view_revision;
    let before_end_patch = draft.patch().clone();
    let end_result = match end_kind {
        FrequencyRollbackVectorEnd::Commit => edit.commit(&mut draft),
        FrequencyRollbackVectorEnd::Cancel => edit.cancel(&mut draft),
        FrequencyRollbackVectorEnd::FocusEscape => edit.focus_escape(&mut draft),
    };
    let (end, end_error) = match end_result {
        Ok(end) => (Some(end), None),
        Err(error) => (None, Some(error)),
    };
    let rejection_nonmutating = end_error
        .as_ref()
        .map(|_| draft.patch() == &before_end_patch);
    let final_control = ScalarControl::bind(&draft, "filter1.cutoff")
        .ok_or("frequency rollback final control missing")?;
    let final_wire = final_control.value().clone();
    let final_override_present = draft.patch()["set"]
        .as_object()
        .is_some_and(|set| set.contains_key("filter1.cutoff"));
    let final_hz = final_control.plain();
    let host_replacement_preserved = replacement_wire
        .as_ref()
        .map(|wire| final_wire == *wire && end_error.is_some());
    Ok(FilterFrequencyRollbackVectorCase {
        id,
        action,
        pre_end_state,
        end,
        end_error,
        input_error,
        opening_patch_exact_final: draft.patch() == &opening_patch,
        final_wire,
        final_override_present,
        final_hz,
        host_replacement_preserved,
        rejection_nonmutating,
        rollback_state_view_nonmutating,
    })
}

fn frequency_rollback_vector_case<'a>(
    cases: &'a [FilterFrequencyRollbackVectorCase],
    id: &str,
) -> Result<&'a FilterFrequencyRollbackVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing frequency rollback vector case {id}"))
}

fn validate_frequency_rollback_vectors(
    target: Target,
) -> Result<Vec<FilterFrequencyRollbackVectorCase>, String> {
    [
        frequency_rollback_case(
            target,
            "frequency-rollback-focus-escape-implicit",
            "drag then host-routed focus escape",
            None,
            &[0.35],
            None,
            false,
            FrequencyRollbackVectorEnd::FocusEscape,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-cancel-explicit",
            "drag then explicit cancellation",
            Some(1500.),
            &[-0.2],
            None,
            false,
            FrequencyRollbackVectorEnd::Cancel,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-noop-commit-exact-reversal",
            "drag away, return exactly to the opening axis, then commit",
            None,
            &[0.35, 0.],
            None,
            false,
            FrequencyRollbackVectorEnd::Commit,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-changed-commit",
            "drag then commit",
            None,
            &[0.35],
            None,
            false,
            FrequencyRollbackVectorEnd::Commit,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-host-replacement-cancel",
            "drag, host replaces cutoff, then cancellation rejects",
            None,
            &[0.2],
            Some(8800.),
            false,
            FrequencyRollbackVectorEnd::Cancel,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-host-replacement-commit",
            "drag, host replaces cutoff, then commit rejects",
            None,
            &[0.2],
            Some(8800.),
            false,
            FrequencyRollbackVectorEnd::Commit,
        ),
        frequency_rollback_case(
            target,
            "frequency-rollback-host-replacement-input",
            "drag, host replaces cutoff, then further input and commit reject",
            None,
            &[0.2],
            Some(8800.),
            true,
            FrequencyRollbackVectorEnd::Commit,
        ),
    ]
    .into_iter()
    .collect()
}

fn drag_cutoff_endpoint(
    draft: &mut Draft,
    height: f32,
    cutoff_delta: f64,
) -> Result<(f64, f64, String), String> {
    let mut drag = FilterDrag::begin(draft, 1).ok_or("filter endpoint drag is unavailable")?;
    let changed = drag.change(draft, cutoff_delta, 0.)?;
    let end = drag.commit(draft)?;
    if !changed || end != (ScalarGestureEnd::Commit { changed: true }) {
        return Err("filter endpoint drag did not commit one saturated change".into());
    }
    let view = filter1_response_view(draft, 300., height)?;
    Ok((
        view.cutoff.normalized,
        view.cutoff.physical_value,
        view.cutoff.value_text,
    ))
}

fn lfo_period_pair_case(
    target: Target,
    id: &'static str,
    edits: &[(&str, &str)],
    bpm: f64,
    pattern: bool,
) -> Result<LfoPeriodPairVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    for (key, text) in edits {
        commit_scalar_type(&mut draft, key, text)?;
    }
    if pattern {
        draft.pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )?;
    }
    let height = lfo_section_required_height(true);
    let view = lfo_section_view(
        &draft,
        1,
        300.,
        height,
        LfoRateContext::new(bpm, LfoTransportState::Stopped)?,
    )?;
    let periods = &view.rate_display.periods;
    Ok(LfoPeriodPairVectorCase {
        id,
        bpm,
        ticks: periods.ticks,
        seconds: periods.seconds,
        ratio_precision: periods.ratio_precision,
        ratio_text: periods.ratio_text.clone(),
        text: periods.text.clone(),
        accessibility_text: periods.accessibility_text.clone(),
    })
}

fn sync_preview_case_from_view(
    id: &'static str,
    preview: &super::lfo::LfoSyncPreviewView,
    view_nonmutating: bool,
) -> LfoSyncPreviewVectorCase {
    LfoSyncPreviewVectorCase {
        id,
        state: preview.state,
        bpm: preview.bpm,
        base_hz: preview.base_hz,
        fine: preview.fine,
        effective_hz: preview.effective_hz,
        free_period_ticks: preview.free_period_ticks,
        free_period_seconds: preview.free_period_seconds,
        division: preview.division.clone(),
        division_ticks: preview.division_ticks,
        division_hz: preview.division_hz,
        error_ticks: preview.error_ticks,
        error_seconds: preview.error_seconds,
        error_text: preview.error_text.clone(),
        exact_match: preview.exact_match,
        tie: preview.tie,
        tie_policy: preview.tie_policy.to_owned(),
        text: preview.text.clone(),
        accessibility_text: preview.accessibility_text.clone(),
        state_reason: preview.state_reason.clone(),
        view_nonmutating,
    }
}

fn lfo_sync_preview_case(
    target: Target,
    id: &'static str,
    edits: &[(&str, &str)],
    bpm: f64,
    pattern: bool,
) -> Result<LfoSyncPreviewVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    for (key, text) in edits {
        commit_scalar_type(&mut draft, key, text)?;
    }
    if pattern {
        draft.pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )?;
    }
    let before = draft.edit_revision();
    let height = lfo_section_required_height(true);
    let view = lfo_section_view(
        &draft,
        1,
        300.,
        height,
        LfoRateContext::new(bpm, LfoTransportState::Stopped)?,
    )?;
    let nonmutating = draft.edit_revision() == before;
    Ok(sync_preview_case_from_view(
        id,
        &view.rate_display.sync_preview,
        nonmutating,
    ))
}

fn lfo_sync_preview_minimum_wire_case(target: Target) -> Result<LfoSyncPreviewVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    commit_scalar_type(&mut draft, "lfo1.sync", "free")?;
    draft.set("lfo1.rate", json!(0.))?;
    let before = draft.edit_revision();
    let height = lfo_section_required_height(true);
    let view = lfo_section_view(
        &draft,
        1,
        300.,
        height,
        LfoRateContext::new(120., LfoTransportState::Stopped)?,
    )?;
    let nonmutating = draft.edit_revision() == before;
    Ok(sync_preview_case_from_view(
        "free-minimum-rate-descriptor-endpoint",
        &view.rate_display.sync_preview,
        nonmutating,
    ))
}

fn lfo_sync_preview_tempo_unavailable_case(
    target: Target,
) -> Result<LfoSyncPreviewVectorCase, String> {
    let draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let before = draft.edit_revision();
    let preview = lfo_nearest_sync_preview(
        2.,
        1.,
        None,
        LogicalRect::new(0., 0., 300., super::lfo::LFO_SECTION_SYNC_PREVIEW_HEIGHT),
    )?;
    Ok(sync_preview_case_from_view(
        "tempo-unavailable",
        &preview,
        draft.edit_revision() == before,
    ))
}

/// Validate compact/expanded geometry, focus order, canonical tapers, physical
/// endpoints, fine keyboard precision, safe reset/cancellation, off-state
/// preview truthfulness and unclamped cascade peak feedback for Filter 1.
/// One pure note-name cutoff entry parse/preview vector. The complete
/// serializable view is retained for accepted input so hosts can compare
/// canonical frequency, pitch error and accessibility text exactly.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CutoffNoteEntryParseVectorCase {
    pub id: &'static str,
    pub key: &'static str,
    pub input: &'static str,
    pub accepted: bool,
    pub view: Option<CutoffNoteEntryView>,
    pub error: Option<String>,
}

fn cutoff_note_parse_case(
    id: &'static str,
    key: &'static str,
    input: &'static str,
) -> CutoffNoteEntryParseVectorCase {
    match cutoff_note_entry_view(key, input) {
        Ok(view) => CutoffNoteEntryParseVectorCase {
            id,
            key,
            input,
            accepted: true,
            view: Some(view),
            error: None,
        },
        Err(error) => CutoffNoteEntryParseVectorCase {
            id,
            key,
            input,
            accepted: false,
            view: None,
            error: Some(error),
        },
    }
}

/// One note-entry scalar-transaction mutation vector. Cancellation cases
/// compare the complete patch byte representation and whether an explicit
/// cutoff override exists afterward, so sparse default restoration is exact
/// rather than approximate.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CutoffNoteEntryMutationVectorCase {
    pub id: &'static str,
    pub key: &'static str,
    pub input: &'static str,
    pub opening_hz: Option<f64>,
    pub action: &'static str,
    pub change_accepted: bool,
    pub change_error: Option<String>,
    pub changed: bool,
    pub hz_after: Option<f64>,
    pub explicit_override_after: bool,
    pub patch_restored_exactly: bool,
    pub nonmutating: bool,
}

fn cutoff_note_mutation_case(
    target: Target,
    id: &'static str,
    key: &'static str,
    input: &'static str,
    opening_hz: Option<f64>,
    action: &'static str,
) -> Result<CutoffNoteEntryMutationVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    if let Some(hz) = opening_hz {
        draft.set_plain(key, hz)?;
    }
    let opening = draft.patch().clone();
    let opening_revision = draft.edit_revision();
    let mut transaction = ScalarTransaction::begin(&draft, key)
        .ok_or_else(|| format!("note entry vector missing {key} transaction"))?;
    let outcome = transaction.change(&mut draft, Gesture::Type(input.into()));
    let (change_accepted, change_error, changed) = match outcome {
        Ok(changed) => (true, None, changed),
        Err(error) => (false, Some(error), false),
    };
    if change_accepted {
        match action {
            "commit" => {
                transaction.commit(&mut draft)?;
            }
            "cancel" => {
                transaction.cancel(&mut draft)?;
            }
            other => return Err(format!("unknown note entry vector action {other}")),
        }
    }
    let control = ScalarControl::bind(&draft, key)
        .ok_or_else(|| format!("note entry vector missing {key} control"))?;
    let explicit_override_after = draft.patch()["set"]
        .as_object()
        .is_some_and(|set| set.contains_key(key));
    let patch_restored_exactly = draft.patch() == &opening;
    Ok(CutoffNoteEntryMutationVectorCase {
        id,
        key,
        input,
        opening_hz,
        action,
        change_accepted,
        change_error,
        changed,
        hz_after: control.plain(),
        explicit_override_after,
        patch_restored_exactly,
        nonmutating: patch_restored_exactly && draft.edit_revision() == opening_revision,
    })
}

/// Machine-readable evidence for note-name-plus-cents cutoff entry.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CutoffNoteEntryVectorEvidence {
    pub parse_case_count: usize,
    pub parse_cases_exact: bool,
    pub exact_frequencies_exact: bool,
    pub accidental_normalization_exact: bool,
    pub cents_forms_exact: bool,
    pub boundary_notes_exact: bool,
    pub range_rejections_exact: bool,
    pub ambiguous_octave_rejected: bool,
    pub invalid_syntax_rejected: bool,
    pub key_scope_rejected: bool,
    pub pitch_error_explicit: bool,
    pub mutation_case_count: usize,
    pub mutation_cases_exact: bool,
    pub commit_exact: bool,
    pub commit_noop_distinct: bool,
    pub sparse_cancel_restored: bool,
    pub explicit_cancel_restored: bool,
    pub rejections_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub parse_cases: Vec<CutoffNoteEntryParseVectorCase>,
    pub mutation_cases: Vec<CutoffNoteEntryMutationVectorCase>,
}

fn cutoff_note_parse_ref<'a>(
    cases: &'a [CutoffNoteEntryParseVectorCase],
    id: &str,
) -> Result<&'a CutoffNoteEntryParseVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing cutoff note entry parse case {id}"))
}

fn cutoff_note_view_ref<'a>(
    cases: &'a [CutoffNoteEntryParseVectorCase],
    id: &str,
) -> Result<&'a CutoffNoteEntryView, String> {
    cutoff_note_parse_ref(cases, id)?
        .view
        .as_ref()
        .ok_or_else(|| format!("cutoff note entry case {id} rejected unexpectedly"))
}

fn cutoff_note_mutation_ref<'a>(
    cases: &'a [CutoffNoteEntryMutationVectorCase],
    id: &str,
) -> Result<&'a CutoffNoteEntryMutationVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing cutoff note entry mutation case {id}"))
}

fn validate_cutoff_note_entry_vectors(
    target: Target,
) -> Result<CutoffNoteEntryVectorEvidence, String> {
    let parse_cases = vec![
        cutoff_note_parse_case("a4-exact", "filter1.cutoff", "A4"),
        cutoff_note_parse_case("c4-middle", "filter1.cutoff", "C4"),
        cutoff_note_parse_case("sharp", "filter1.cutoff", "C#3"),
        cutoff_note_parse_case("flat-canonical-sharp", "filter1.cutoff", "Bb2"),
        cutoff_note_parse_case("flat-crosses-octave", "filter1.cutoff", "Cb4"),
        cutoff_note_parse_case("sharp-crosses-octave", "filter1.cutoff", "B#3"),
        cutoff_note_parse_case("positive-cents", "filter1.cutoff", "A4+25ct"),
        cutoff_note_parse_case("negative-cents", "filter1.cutoff", "A4-50ct"),
        cutoff_note_parse_case("decimal-comma-cents", "filter1.cutoff", "A4+12,5ct"),
        cutoff_note_parse_case("lowercase-whitespace", "filter1.cutoff", "a4 +25 ct"),
        cutoff_note_parse_case("unicode-accidentals", "filter1.cutoff", "B\u{266d}3"),
        cutoff_note_parse_case("cents-suffix-c", "filter1.cutoff", "A4+25c"),
        cutoff_note_parse_case("bare-signed-cents", "filter1.cutoff", "A4+25"),
        cutoff_note_parse_case("high-in-range", "filter1.cutoff", "D#10"),
        cutoff_note_parse_case("low-in-range", "filter1.cutoff", "E0"),
        cutoff_note_parse_case("filter2-lane", "filter2.cutoff", "G5"),
        cutoff_note_parse_case("compensated-high-octave", "filter1.cutoff", "A15-10000ct"),
        cutoff_note_parse_case("reject-high-range", "filter1.cutoff", "E10"),
        cutoff_note_parse_case("reject-low-range", "filter1.cutoff", "D#0"),
        cutoff_note_parse_case("reject-cents-pushed-low", "filter1.cutoff", "E0-60ct"),
        cutoff_note_parse_case("reject-huge-octave", "filter1.cutoff", "A425"),
        cutoff_note_parse_case("reject-no-octave", "filter1.cutoff", "A"),
        cutoff_note_parse_case("reject-accidental-no-octave", "filter1.cutoff", "C#"),
        cutoff_note_parse_case("reject-negative-octave", "filter1.cutoff", "C-1"),
        cutoff_note_parse_case("reject-trailing-garbage", "filter1.cutoff", "A4x"),
        cutoff_note_parse_case("reject-invalid-cents", "filter1.cutoff", "A4+xy"),
        cutoff_note_parse_case("reject-empty-cents", "filter1.cutoff", "A4+ct"),
        cutoff_note_parse_case("reject-octave-overflow", "filter1.cutoff", "C357913945"),
        cutoff_note_parse_case(
            "reject-octave-math-overflow",
            "filter1.cutoff",
            "C9223372036854775807",
        ),
        cutoff_note_parse_case("reject-double-minus", "filter1.cutoff", "A4--25ct"),
        cutoff_note_parse_case("reject-double-plus", "filter1.cutoff", "A4++25ct"),
        cutoff_note_parse_case("reject-mixed-signs", "filter1.cutoff", "A4+-25ct"),
        cutoff_note_parse_case("reject-key-scope", "osc1.detune", "A4"),
    ];
    let mutation_cases = vec![
        cutoff_note_mutation_case(
            target,
            "commit-sparse-a4",
            "filter1.cutoff",
            "A4",
            None,
            "commit",
        )?,
        cutoff_note_mutation_case(
            target,
            "commit-cents",
            "filter1.cutoff",
            "C#3-7.5ct",
            None,
            "commit",
        )?,
        cutoff_note_mutation_case(
            target,
            "commit-noop",
            "filter1.cutoff",
            "A4",
            Some(440.),
            "commit",
        )?,
        cutoff_note_mutation_case(
            target,
            "cancel-restores-sparse",
            "filter1.cutoff",
            "A4",
            None,
            "cancel",
        )?,
        cutoff_note_mutation_case(
            target,
            "cancel-restores-explicit",
            "filter1.cutoff",
            "A4",
            Some(500.),
            "cancel",
        )?,
        cutoff_note_mutation_case(
            target,
            "reject-nonmutating",
            "filter1.cutoff",
            "A4x",
            None,
            "commit",
        )?,
        cutoff_note_mutation_case(
            target,
            "commit-filter2",
            "filter2.cutoff",
            "G5",
            None,
            "commit",
        )?,
    ];
    let expected_parse_ids = [
        "a4-exact",
        "c4-middle",
        "sharp",
        "flat-canonical-sharp",
        "flat-crosses-octave",
        "sharp-crosses-octave",
        "positive-cents",
        "negative-cents",
        "decimal-comma-cents",
        "lowercase-whitespace",
        "unicode-accidentals",
        "cents-suffix-c",
        "bare-signed-cents",
        "high-in-range",
        "low-in-range",
        "filter2-lane",
        "compensated-high-octave",
        "reject-high-range",
        "reject-low-range",
        "reject-cents-pushed-low",
        "reject-huge-octave",
        "reject-no-octave",
        "reject-accidental-no-octave",
        "reject-negative-octave",
        "reject-trailing-garbage",
        "reject-invalid-cents",
        "reject-empty-cents",
        "reject-octave-overflow",
        "reject-octave-math-overflow",
        "reject-double-minus",
        "reject-double-plus",
        "reject-mixed-signs",
        "reject-key-scope",
    ];
    let parse_cases_exact = parse_cases.len() == expected_parse_ids.len()
        && parse_cases
            .iter()
            .zip(expected_parse_ids)
            .all(|(case, id)| case.id == id)
        && parse_cases[..17].iter().all(|case| case.accepted)
        && parse_cases[17..].iter().all(|case| !case.accepted);
    let a4 = cutoff_note_view_ref(&parse_cases, "a4-exact")?;
    let c4 = cutoff_note_view_ref(&parse_cases, "c4-middle")?;
    let positive = cutoff_note_view_ref(&parse_cases, "positive-cents")?;
    let negative = cutoff_note_view_ref(&parse_cases, "negative-cents")?;
    let high = cutoff_note_view_ref(&parse_cases, "high-in-range")?;
    let low = cutoff_note_view_ref(&parse_cases, "low-in-range")?;
    let exact_frequencies_exact = (a4.exact_frequency_hz - 440.).abs() < 1e-9
        && (c4.exact_frequency_hz - 261.6255653005986).abs() < 1e-9
        && (a4.midi_pitch - 69.).abs() < 1e-12
        && (positive.exact_frequency_hz / 440. - 2_f64.powf(25. / 1200.)).abs() < 1e-12
        && (negative.exact_frequency_hz / 440. - 2_f64.powf(-50. / 1200.)).abs() < 1e-12
        && (high.exact_frequency_hz / 440. - 2_f64.powf(5.5)).abs() < 1e-9
        && low.exact_frequency_hz > 20.
        && low.exact_frequency_hz < 21.
        && (low.exact_frequency_hz / 440. - 2_f64.powf((16. - 69.) / 12.)).abs() < 1e-12
        && cutoff_note_parse_ref(&parse_cases, "compensated-high-octave").is_ok_and(|case| {
            case.view.as_ref().is_some_and(|view| {
                view.semitone_midi == 201
                    && (view.cents + 10000.).abs() < 1e-12
                    && (view.midi_pitch - 101.).abs() < 1e-9
                    && (view.exact_frequency_hz / 440. - 2_f64.powf(32. / 12.)).abs() < 1e-9
            })
        });
    let flat = cutoff_note_view_ref(&parse_cases, "flat-canonical-sharp")?;
    let flat_cross = cutoff_note_view_ref(&parse_cases, "flat-crosses-octave")?;
    let sharp_cross = cutoff_note_view_ref(&parse_cases, "sharp-crosses-octave")?;
    let unicode = cutoff_note_view_ref(&parse_cases, "unicode-accidentals")?;
    let accidental_normalization_exact = flat.note_name == "A#2"
        && flat.octave == 2
        && flat_cross.note_name == "B3"
        && sharp_cross.note_name == "C4"
        && unicode.note_name == "A#3"
        && (flat.exact_frequency_hz / 440. - 2_f64.powf((46. - 69.) / 12.)).abs() < 1e-9;
    let comma = cutoff_note_view_ref(&parse_cases, "decimal-comma-cents")?;
    let spaced = cutoff_note_view_ref(&parse_cases, "lowercase-whitespace")?;
    let suffix_c = cutoff_note_view_ref(&parse_cases, "cents-suffix-c")?;
    let bare = cutoff_note_view_ref(&parse_cases, "bare-signed-cents")?;
    let cents_forms_exact = (comma.cents - 12.5).abs() < 1e-12
        && (spaced.cents - 25.).abs() < 1e-12
        && (suffix_c.cents - 25.).abs() < 1e-12
        && (bare.cents - 25.).abs() < 1e-12
        && (positive.cents - 25.).abs() < 1e-12
        && (negative.cents + 50.).abs() < 1e-12
        && positive.cents_text == "+25.00ct"
        && negative.cents_text == "-50.00ct"
        && positive.canonical_entry_text == "A4+25.00ct"
        && a4.canonical_entry_text == "A4";
    let boundary_notes_exact =
        high.exact_frequency_hz < 20_000. && high.note_name == "D#10" && low.note_name == "E0";
    let range_rejections_exact = [
        "reject-high-range",
        "reject-low-range",
        "reject-cents-pushed-low",
        "reject-huge-octave",
        "reject-octave-overflow",
    ]
    .into_iter()
    .map(|id| {
        cutoff_note_parse_ref(&parse_cases, id).map(|case| {
            !case.accepted
                && case
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("outside the 20 Hz to 20 kHz range"))
        })
    })
    .collect::<Result<Vec<_>, String>>()?
    .into_iter()
    .all(|valid| valid);
    let ambiguous_octave_rejected = [
        "reject-no-octave",
        "reject-accidental-no-octave",
        "reject-negative-octave",
    ]
    .into_iter()
    .map(|id| {
        cutoff_note_parse_ref(&parse_cases, id).map(|case| {
            !case.accepted
                && case.error.as_deref().is_some_and(|error| {
                    error.contains("requires an explicit octave") && error.contains("ambiguous")
                })
        })
    })
    .collect::<Result<Vec<_>, String>>()?
    .into_iter()
    .all(|valid| valid);
    let invalid_syntax_rejected = [
        "reject-trailing-garbage",
        "reject-invalid-cents",
        "reject-empty-cents",
        "reject-octave-math-overflow",
        "reject-double-minus",
        "reject-double-plus",
        "reject-mixed-signs",
    ]
    .into_iter()
    .map(|id| {
        cutoff_note_parse_ref(&parse_cases, id).map(|case| {
            !case.accepted
                && case
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("note name with an explicit octave"))
        })
    })
    .collect::<Result<Vec<_>, String>>()?
    .into_iter()
    .all(|valid| valid);
    let key_scope_rejected =
        cutoff_note_parse_ref(&parse_cases, "reject-key-scope").map(|case| {
            !case.accepted
                && case
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains("only defined for filter cutoffs"))
        })?;
    let pitch_error_explicit = parse_cases[..16].iter().all(|case| {
        case.view.as_ref().is_some_and(|view| {
            view.pitch_error_cents.abs() < 1e-6
                && view.pitch_error_text.ends_with("ct")
                && (view.canonical_frequency_hz - view.exact_frequency_hz).abs()
                    / view.exact_frequency_hz
                    < 1e-9
        })
    });
    let expected_mutation_ids = [
        "commit-sparse-a4",
        "commit-cents",
        "commit-noop",
        "cancel-restores-sparse",
        "cancel-restores-explicit",
        "reject-nonmutating",
        "commit-filter2",
    ];
    let mutation_cases_exact = mutation_cases.len() == expected_mutation_ids.len()
        && mutation_cases
            .iter()
            .zip(expected_mutation_ids)
            .all(|(case, id)| case.id == id);
    let commit_sparse = cutoff_note_mutation_ref(&mutation_cases, "commit-sparse-a4")?;
    let commit_cents = cutoff_note_mutation_ref(&mutation_cases, "commit-cents")?;
    let commit_f2 = cutoff_note_mutation_ref(&mutation_cases, "commit-filter2")?;
    let expected_cents_hz = 440. * 2_f64.powf((49. - 7.5 / 100. - 69.) / 12.);
    let commit_exact = commit_sparse.change_accepted
        && commit_sparse.changed
        && commit_sparse
            .hz_after
            .is_some_and(|hz| (hz - 440.).abs() < 1e-6)
        && commit_sparse.explicit_override_after
        && commit_cents
            .hz_after
            .is_some_and(|hz| (hz - expected_cents_hz).abs() < 1e-6)
        && commit_f2.change_accepted
        && commit_f2.changed
        && commit_f2
            .hz_after
            .is_some_and(|hz| (hz / 440. - 2_f64.powf(10. / 12.)).abs() < 1e-9);
    let noop = cutoff_note_mutation_ref(&mutation_cases, "commit-noop")?;
    let commit_noop_distinct = noop.change_accepted
        && !noop.changed
        && noop.hz_after.is_some_and(|hz| (hz - 440.).abs() < 1e-6);
    let sparse_cancel = cutoff_note_mutation_ref(&mutation_cases, "cancel-restores-sparse")?;
    let sparse_cancel_restored = sparse_cancel.change_accepted
        && sparse_cancel.patch_restored_exactly
        && !sparse_cancel.explicit_override_after;
    let explicit_cancel = cutoff_note_mutation_ref(&mutation_cases, "cancel-restores-explicit")?;
    let explicit_cancel_restored = explicit_cancel.change_accepted
        && explicit_cancel.patch_restored_exactly
        && explicit_cancel.explicit_override_after
        && explicit_cancel
            .hz_after
            .is_some_and(|hz| (hz - 500.).abs() < 1e-6);
    let rejected = cutoff_note_mutation_ref(&mutation_cases, "reject-nonmutating")?;
    let rejections_nonmutating = !rejected.change_accepted
        && rejected.change_error.is_some()
        && !rejected.changed
        && rejected.patch_restored_exactly
        && !rejected.explicit_override_after;
    let accessibility_explicit = parse_cases[..16].iter().all(|case| {
        case.view.as_ref().is_some_and(|view| {
            view.accessibility_text
                .contains("exact equal-tempered frequency")
                && view
                    .accessibility_text
                    .contains("canonical wire representation")
                && view.accessibility_text.contains("cancellation restores")
        })
    });
    let evidence = CutoffNoteEntryVectorEvidence {
        parse_case_count: parse_cases.len(),
        parse_cases_exact,
        exact_frequencies_exact,
        accidental_normalization_exact,
        cents_forms_exact,
        boundary_notes_exact,
        range_rejections_exact,
        ambiguous_octave_rejected,
        invalid_syntax_rejected,
        key_scope_rejected,
        pitch_error_explicit,
        mutation_case_count: mutation_cases.len(),
        mutation_cases_exact,
        commit_exact,
        commit_noop_distinct,
        sparse_cancel_restored,
        explicit_cancel_restored,
        rejections_nonmutating,
        accessibility_explicit,
        contract: "note-name cutoff entry accepts a note letter with optional sharp/flat accidental (ASCII or Unicode), a required nonnegative explicit octave and optional signed cents with ct/c suffix or bare signed decimal; it returns the exact equal-tempered frequency, the canonical wire frequency and the signed pitch error of the wire round trip, normalizes flats and cross-octave spellings to canonical sharps, rejects missing/ambiguous octaves, malformed input, non-cutoff keys and out-of-range frequencies without clamping, commits through ordinary scalar transactions, and cancellation restores the exact opening representation including sparse implicit defaults",
        parse_cases,
        mutation_cases,
    };
    if !evidence.parse_cases_exact
        || !evidence.exact_frequencies_exact
        || !evidence.accidental_normalization_exact
        || !evidence.cents_forms_exact
        || !evidence.boundary_notes_exact
        || !evidence.range_rejections_exact
        || !evidence.ambiguous_octave_rejected
        || !evidence.invalid_syntax_rejected
        || !evidence.key_scope_rejected
        || !evidence.pitch_error_explicit
        || !evidence.mutation_cases_exact
        || !evidence.commit_exact
        || !evidence.commit_noop_distinct
        || !evidence.sparse_cancel_restored
        || !evidence.explicit_cancel_restored
        || !evidence.rejections_nonmutating
        || !evidence.accessibility_explicit
    {
        return Err(format!("cutoff note entry vector mismatch: {evidence:?}"));
    }
    Ok(evidence)
}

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

    let (
        cutoff_axis_mapping_cases,
        cutoff_axis_inverse_outside_rejected,
        cutoff_axis_nonfinite_rejected,
        cutoff_axis_wrong_key_rejected,
        cutoff_axis_filter2_matches_filter1,
    ) = validate_cutoff_axis_mapping()?;
    let cutoff_axis_response_frequency_x_exact = cutoff_axis_mapping_cases.iter().all(|case| {
        (f64::from(super::analysis::Response::frequency_x(case.hz)) - case.inverse_x).abs() < 1e-6
    });
    let cutoff_axis_visible_units_exact = compact.cutoff.unit == "Hz"
        && compact.cutoff.value_text == "1.000 kHz"
        && compact.axis_text.starts_with("20 Hz – 20 kHz")
        && compact.preview.min_hz == 20.
        && compact.preview.max_hz == 20_000.
        && (compact.cutoff.physical_value - 1000.).abs() < 1e-9
        && (compact.cutoff.normalized - filter_cutoff_axis_x_at_hz("filter1.cutoff", 1000.)?).abs()
            < 1e-12;
    if !cutoff_axis_response_frequency_x_exact || !cutoff_axis_visible_units_exact {
        return Err("filter cutoff visible unit/default mapping mismatch".into());
    }

    let ruler = compact.frequency_ruler.clone();
    let expected_landmark_positions = [
        0.,
        0.1326466695573459,
        0.2329900014453396,
        1. / 3.,
        0.4659800028906792,
        0.5663233347786729,
        2. / 3.,
        0.7993133362240125,
        0.8996566681120063,
        1.,
    ];
    let expected_landmark_labels = [
        "20 Hz", "50 Hz", "100 Hz", "200 Hz", "500 Hz", "1 kHz", "2 kHz", "5 kHz", "10 kHz",
        "20 kHz",
    ];
    let frequency_ruler_positions_exact = ruler.landmarks.len()
        == expected_landmark_positions.len()
        && ruler
            .landmarks
            .iter()
            .zip(expected_landmark_positions)
            .all(|(landmark, expected)| (f64::from(landmark.x) - expected).abs() < 1e-6);
    let frequency_ruler_labels_exact = ruler
        .landmarks
        .iter()
        .map(|landmark| landmark.label.as_str())
        .eq(expected_landmark_labels)
        && ruler
            .landmarks
            .iter()
            .filter(|landmark| landmark.major)
            .count()
            == 5
        && ruler
            .landmarks
            .iter()
            .all(|landmark| landmark.show_label == landmark.major)
        && expanded
            .frequency_ruler
            .landmarks
            .iter()
            .all(|landmark| landmark.show_label == landmark.major);
    if !frequency_ruler_positions_exact
        || !frequency_ruler_labels_exact
        || ruler.focus_order != 6
        || !ruler.editable
        || ruler.octave_step != 1.
        || ruler.cent_step != 1.
        || (ruler.octave_normalized_step - 0.10034333188794373).abs() > 1e-12
        || (ruler.cent_normalized_step - 0.10034333188794373 / 1200.).abs() > 1e-15
        || (ruler.cutoff_hz - 1000.).abs() > 1e-9
    {
        return Err("filter frequency ruler landmark view mismatch".into());
    }

    let patch_before_frequency_inspection = draft.patch().clone();
    let frequency_inspection_cases = vec![
        frequency_inspection_vector_case("default-1k", "1000", 1_000., true, None),
        frequency_inspection_vector_case("a4-exact", "440", 440., true, None),
        frequency_inspection_vector_case("low-endpoint", "20", 20., true, None),
        frequency_inspection_vector_case("high-endpoint", "20000", 20_000., true, None),
        frequency_inspection_vector_case("flat-a4", "430", 430., true, None),
        frequency_inspection_vector_case(
            "pitch-half-cent-tie",
            "440*2^(1/24)",
            440. * 2_f64.powf(1. / 24.),
            true,
            None,
        ),
        frequency_inspection_vector_case(
            "upper-band-edge-tie",
            "500*sqrt2",
            500. * 2_f64.sqrt(),
            true,
            None,
        ),
        frequency_inspection_vector_case(
            "disabled-filter",
            "1000",
            1_000.,
            false,
            Some("filter is off, so the frequency landmark cannot affect the current sound"),
        ),
        frequency_inspection_vector_case("nan", "NaN", f64::NAN, true, None),
        frequency_inspection_vector_case("infinite", "+inf", f64::INFINITY, true, None),
        frequency_inspection_vector_case(
            "negative-infinite",
            "-inf",
            f64::NEG_INFINITY,
            true,
            None,
        ),
        frequency_inspection_vector_case("zero", "0", 0., true, None),
        frequency_inspection_vector_case("negative", "-20", -20., true, None),
    ];
    let frequency_inspection_cases_exact = {
        let default = &frequency_inspection_cases[0];
        let a4 = &frequency_inspection_cases[1];
        let low = &frequency_inspection_cases[2];
        let high = &frequency_inspection_cases[3];
        let flat = &frequency_inspection_cases[4];
        let tie = &frequency_inspection_cases[5];
        let edge = &frequency_inspection_cases[6];
        default.state == FrequencyInspectionState::Available
            && default.text == "band 1k · B5 +21.31ct"
            && default.band_center_hz == Some(1_000.)
            && (default.band_lower_hz.unwrap_or_default() - 707.1067811865474).abs() < 1e-9
            && (default.band_upper_hz.unwrap_or_default() - 1414.213562373095).abs() < 1e-9
            && default.nearest_midi_note == Some(83)
            && (default.cents.unwrap_or_default() - 21.30948536491246).abs() < 1e-9
            && a4.text == "band 500Hz · A4 +0.00ct"
            && a4.cents == Some(0.)
            && low.text == "band 15.625Hz · D#0 +48.68ct"
            && low.band_center_hz == Some(15.625)
            && low.nearest_midi_note == Some(15)
            && high.text == "band 16k · D#10 +7.62ct"
            && high.band_center_hz == Some(16_000.)
            && high.nearest_midi_note == Some(135)
            && flat.text == "band 500Hz · A4 -39.80ct"
            && (flat.cents.unwrap_or_default() + 39.800236722238935).abs() < 1e-9
            && tie.nearest_midi_note == Some(70)
            && tie.cents == Some(-50.)
            && tie.cents_text.as_deref() == Some("-50.00ct")
            && tie.nearest_tie == Some(true)
            && tie.tie_policy == Some(FREQUENCY_PITCH_TIE_POLICY)
            && tie.pitch_text.as_deref() == Some("A#4 -50.00ct")
            && edge.band_center_hz == Some(1_000.)
            && edge.text == "band 1k · F5 +21.31ct"
            && ruler.inspection.state == FrequencyInspectionState::Available
            && ruler.inspection.text == default.text
    };
    let frequency_inspection_spoken_explicit = frequency_inspection_cases[..5].iter().all(|case| {
        case.accessibility_text.contains("octave band")
            && case.accessibility_text.contains("nearest musical pitch")
            && case.accessibility_text.contains("does not quantize")
    }) && frequency_inspection_cases[1]
        .accessibility_text
        .contains("A4 exactly")
        && frequency_inspection_cases[4]
            .accessibility_text
            .contains("flat")
        && frequency_inspection_cases[5]
            .accessibility_text
            .contains("The frequency is exactly halfway between adjacent pitches")
        && frequency_inspection_cases[5]
            .accessibility_text
            .contains("deterministic tie resolves upward");
    let frequency_inspection_disabled_explicit = {
        let disabled = &frequency_inspection_cases[7];
        disabled.state == FrequencyInspectionState::Disabled
            && disabled.text == "inactive · band 1k · B5 +21.31ct"
            && disabled
                .accessibility_text
                .contains("inactive because filter is off")
            && disabled.band_center_hz == Some(1_000.)
            && disabled.nearest_midi_note == Some(83)
    };
    let frequency_inspection_nonfinite_unavailable =
        frequency_inspection_cases[8..].iter().all(|case| {
            case.state == FrequencyInspectionState::Unavailable
                && case.band_center_hz.is_none()
                && case.pitch_text.is_none()
                && case.text == "frequency inspection unavailable"
                && case.unavailable_reason.is_some()
                && case
                    .accessibility_text
                    .contains("No octave band or nearest musical pitch")
        });
    let filter1_descriptor = V1::get("filter1.cutoff")
        .ok_or("missing filter1 cutoff descriptor for frequency inspection vectors")?;
    let filter2_descriptor = V1::get("filter2.cutoff")
        .ok_or("missing filter2 cutoff descriptor for frequency inspection vectors")?;
    let sparse_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let sparse_defaults_absent = sparse_draft.patch()["set"].get("filter1.cutoff").is_none()
        && sparse_draft.patch()["set"].get("filter2.cutoff").is_none();
    let sparse_filter1 = filter_response_view(&sparse_draft, 1, 300., compact_height)?;
    let sparse_filter2 = filter_response_view(&sparse_draft, 2, 300., compact_height)?;
    let frequency_inspection_sparse_defaults_exact = sparse_defaults_absent
        && (sparse_draft.plain("filter1.cutoff").unwrap_or_default()
            - f64::from(filter1_descriptor.default))
        .abs()
            < 1e-9
        && (sparse_draft.plain("filter2.cutoff").unwrap_or_default()
            - f64::from(filter2_descriptor.default))
        .abs()
            < 1e-9
        && (sparse_draft.plain("filter1.cutoff").unwrap_or_default() - 1_000.).abs() < 1e-9
        && (sparse_draft.plain("filter2.cutoff").unwrap_or_default() - 1_000.).abs() < 1e-9
        && sparse_filter1.frequency_ruler.inspection.text == frequency_inspection_cases[0].text
        && sparse_filter2.frequency_ruler.inspection.text
            == format!("inactive · {}", frequency_inspection_cases[0].text);
    let canonical_cutoff_cases = vec![
        canonical_cutoff_inspection_vector_case(&sparse_draft, 1, 300., compact_height)?,
        canonical_cutoff_inspection_vector_case(&sparse_draft, 2, 300., compact_height)?,
    ];
    let canonical_cutoff_cases_exact = canonical_cutoff_cases.len() == 2
        && canonical_cutoff_cases.iter().all(|case| {
            case.sparse_default_implicit
                && (case.cutoff_hz - case.descriptor_default_hz).abs() < 1e-9
                && case.pitch_text.as_deref() == Some("B5 +21.31ct")
                && case.nearest_midi_note == Some(83)
                && case.tie_policy == Some(FREQUENCY_PITCH_TIE_POLICY)
                && case.accessibility_text.contains("nearest musical pitch")
        })
        && canonical_cutoff_cases[0].state == FrequencyInspectionState::Available
        && canonical_cutoff_cases[1].state == FrequencyInspectionState::Disabled
        && canonical_cutoff_cases[1].disabled_reason.is_some();
    if !canonical_cutoff_cases_exact {
        return Err("canonical sparse cutoff inspection vector mismatch".into());
    }
    let note_entry = validate_cutoff_note_entry_vectors(target)?;
    let frequency_inspection_descriptor_endpoints_exact = filter1_descriptor.min == 20.
        && filter1_descriptor.max == 20_000.
        && filter2_descriptor.min == filter1_descriptor.min
        && filter2_descriptor.max == filter1_descriptor.max
        && frequency_inspection_cases[2].input == "20"
        && frequency_inspection_cases[3].input == "20000";
    let frequency_inspection_pitch_tie_explicit = frequency_inspection_cases[5].nearest_tie
        == Some(true)
        && frequency_inspection_cases[5].tie_policy == Some(FREQUENCY_PITCH_TIE_POLICY)
        && frequency_inspection_cases[5]
            .accessibility_text
            .contains("deterministic tie resolves upward")
        && frequency_inspection_cases
            .iter()
            .filter_map(|case| case.tie_policy)
            .all(|policy| policy == FREQUENCY_PITCH_TIE_POLICY);
    let frequency_inspection_no_parameter_quantization =
        draft.patch() == &patch_before_frequency_inspection;
    if !frequency_inspection_cases_exact
        || !frequency_inspection_spoken_explicit
        || !frequency_inspection_disabled_explicit
        || !frequency_inspection_nonfinite_unavailable
        || !frequency_inspection_sparse_defaults_exact
        || !frequency_inspection_descriptor_endpoints_exact
        || !frequency_inspection_pitch_tie_explicit
        || !canonical_cutoff_cases_exact
        || !frequency_inspection_no_parameter_quantization
    {
        return Err(format!(
            "filter frequency inspection mismatch: exact={frequency_inspection_cases_exact} spoken={frequency_inspection_spoken_explicit} disabled={frequency_inspection_disabled_explicit} unavailable={frequency_inspection_nonfinite_unavailable} sparse={frequency_inspection_sparse_defaults_exact} endpoints={frequency_inspection_descriptor_endpoints_exact} pitch-tie={frequency_inspection_pitch_tie_explicit} canonical={canonical_cutoff_cases_exact} nonmutating={frequency_inspection_no_parameter_quantization}"
        ));
    }

    let pair_interval_cases = vec![
        filter_pair_interval_draft_case(
            target,
            "unison",
            "1000->1000",
            1_000.,
            1_000.,
            Some("low"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "octave-up",
            "1000->2000",
            1_000.,
            2_000.,
            Some("low"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "swapped-octave-down",
            "2000->1000",
            2_000.,
            1_000.,
            Some("low"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "approximate-fifth",
            "1000->1500",
            1_000.,
            1_500.,
            Some("low"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "descriptor-extrema",
            "20->20000",
            20.,
            20_000.,
            Some("low"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "filter1-bypass",
            "off:1000->2000",
            1_000.,
            2_000.,
            Some("off"),
            Some("low"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "filter2-bypass",
            "1000->off:2000",
            1_000.,
            2_000.,
            Some("low"),
            Some("off"),
        )?,
        filter_pair_interval_draft_case(
            target,
            "both-bypass",
            "off:1000->off:2000",
            1_000.,
            2_000.,
            Some("off"),
            Some("off"),
        )?,
        filter_pair_interval_pure_case("nan-first", "NaN->1000", f64::NAN, 1_000.),
        filter_pair_interval_pure_case("infinite-second", "1000->+inf", 1_000., f64::INFINITY),
        filter_pair_interval_pure_case("zero-first", "0->1000", 0., 1_000.),
        filter_pair_interval_pure_case("negative-second", "1000->-20", 1_000., -20.),
    ];
    let pair_close = |actual: Option<f64>, expected: f64| {
        actual.is_some_and(|value| (value - expected).abs() < 1e-9)
    };
    let pair_interval_cases_exact = pair_interval_cases.len() == 12
        && pair_interval_cases[0].state == FilterPairIntervalState::Available
        && pair_interval_cases[0].ratio == Some(1.)
        && pair_interval_cases[0].octaves == Some(0.)
        && pair_interval_cases[0].semitones == Some(0.)
        && pair_interval_cases[0].text == "F2/F1 +0 oct · +0 st · ×1"
        && pair_close(pair_interval_cases[1].ratio, 2.)
        && pair_close(pair_interval_cases[1].octaves, 1.)
        && pair_close(pair_interval_cases[1].semitones, 12.)
        && pair_interval_cases[1].text == "F2/F1 +1 oct · +12 st · ×2"
        && pair_close(pair_interval_cases[2].ratio, 0.5)
        && pair_close(pair_interval_cases[2].octaves, -1.)
        && pair_close(pair_interval_cases[2].semitones, -12.)
        && pair_interval_cases[2].text == "F2/F1 -1 oct · -12 st · ×0.5"
        && pair_close(pair_interval_cases[3].ratio, 1.5)
        && pair_close(pair_interval_cases[3].octaves, 0.5849625007211562)
        && pair_close(pair_interval_cases[3].semitones, 7.019550008653874)
        && pair_interval_cases[3].text == "F2/F1 ≈+0.585 oct · ≈+7.02 st · ×1.5"
        && pair_close(pair_interval_cases[4].ratio, 1_000.)
        && pair_close(pair_interval_cases[4].octaves, 9.965784284662087)
        && pair_close(pair_interval_cases[4].semitones, 119.58941141594504)
        && pair_interval_cases[4].text == "F2/F1 ≈+9.966 oct · ≈+119.59 st · ×1000";
    let pair_interval_signed_explicit = pair_interval_cases[1]
        .accessibility_text
        .contains("plus 1 octave")
        && pair_interval_cases[1]
            .accessibility_text
            .contains("plus 12 semitones")
        && pair_interval_cases[1]
            .accessibility_text
            .contains("filter 2 is above filter 1")
        && pair_interval_cases[2]
            .accessibility_text
            .contains("minus 1 octave")
        && pair_interval_cases[2]
            .accessibility_text
            .contains("filter 2 is below filter 1")
        && pair_interval_cases[0]
            .accessibility_text
            .contains("same frequency");
    let pair_interval_bypass_explicit = pair_interval_cases[5].state
        == FilterPairIntervalState::Inactive
        && pair_interval_cases[5].state_reason.as_deref() == Some("filter 1 is bypassed")
        && pair_interval_cases[5].text == "F2/F1 +1 oct · +12 st · ×2 · F1 bypassed"
        && pair_close(pair_interval_cases[5].ratio, 2.)
        && pair_interval_cases[6].state_reason.as_deref() == Some("filter 2 is bypassed")
        && pair_interval_cases[6].text == "F2/F1 +1 oct · +12 st · ×2 · F2 bypassed"
        && pair_interval_cases[7].state_reason.as_deref() == Some("filters 1 and 2 are bypassed")
        && pair_interval_cases[7].text == "F2/F1 +1 oct · +12 st · ×2 · F1+F2 bypassed"
        && pair_interval_cases[5..8].iter().all(|case| {
            case.accessibility_text
                .contains("inactive mathematical comparison")
        });
    let pair_interval_unavailable_explicit = pair_interval_cases[8..].iter().all(|case| {
        case.state == FilterPairIntervalState::Unavailable
            && case.ratio.is_none()
            && case.octaves.is_none()
            && case.semitones.is_none()
            && case.text == "filter interval unavailable · invalid cutoff"
            && case.state_reason.is_some()
            && case.accessibility_text.contains("No frequency ratio")
    }) && pair_interval_cases[8]
        .state_reason
        .as_deref()
        .is_some_and(|reason| reason.contains("filter 1 cutoff is not finite"))
        && pair_interval_cases[10]
            .state_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("filter 1 cutoff is not positive"))
        && pair_interval_cases[11]
            .state_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("filter 2 cutoff is not positive"));
    let pair_interval_nonmutating = pair_interval_cases.iter().all(|case| case.view_nonmutating);
    if !pair_interval_cases_exact
        || !pair_interval_signed_explicit
        || !pair_interval_bypass_explicit
        || !pair_interval_unavailable_explicit
        || !pair_interval_nonmutating
    {
        return Err(format!(
            "filter pair interval mismatch: exact={pair_interval_cases_exact} signed={pair_interval_signed_explicit} bypass={pair_interval_bypass_explicit} unavailable={pair_interval_unavailable_explicit} nonmutating={pair_interval_nonmutating} cases={pair_interval_cases:?}"
        ));
    }

    let frequency_ruler_scale_cases = [0.75, 1., 1.5, 2., 3.]
        .into_iter()
        .map(|scale| {
            let width = 300. * scale;
            let delta = 150. * scale;
            let travel = filter_frequency_axis_travel(delta, width)?;
            Ok(FilterFrequencyScaleVector {
                scale,
                width,
                delta,
                travel,
            })
        })
        .collect::<Result<Vec<_>, String>>()?;
    let frequency_ruler_scale_invariant = frequency_ruler_scale_cases
        .iter()
        .all(|case| (case.travel - 0.5).abs() < 1e-6)
        && filter_frequency_axis_travel(1., 0.).is_err()
        && filter_frequency_axis_travel(f32::NAN, 300.).is_err();
    if !frequency_ruler_scale_invariant {
        return Err("filter frequency ruler scale conversion mismatch".into());
    }

    let semitone_normalized_step = ruler.semitone_normalized_step;
    let octave_normalized_step = ruler.octave_normalized_step;
    let frequency_pitch_step_cases = vec![
        filter_frequency_pitch_step_case(
            target,
            "semitone-up-implicit-cancel",
            None,
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "semitone-down-explicit-cancel",
            Some(1_017.),
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            -1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "octave-up-explicit-commit",
            Some(440.),
            None,
            FilterFrequencyPitchStepUnit::Octave,
            1,
            FilterFrequencyPitchStepTerminal::Commit,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "octave-down-implicit-cancel",
            None,
            None,
            FilterFrequencyPitchStepUnit::Octave,
            -1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "semitone-upper-refusal",
            Some(19_000.),
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "semitone-lower-refusal",
            Some(21.),
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            -1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "octave-upper-refusal",
            Some(11_000.),
            None,
            FilterFrequencyPitchStepUnit::Octave,
            1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "octave-lower-refusal",
            Some(39.),
            None,
            FilterFrequencyPitchStepUnit::Octave,
            -1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "semitone-exact-upper-endpoint",
            None,
            Some(1. - semitone_normalized_step),
            FilterFrequencyPitchStepUnit::Semitone,
            1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "semitone-exact-lower-endpoint",
            None,
            Some(semitone_normalized_step),
            FilterFrequencyPitchStepUnit::Semitone,
            -1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "octave-exact-upper-endpoint",
            None,
            Some(1. - octave_normalized_step),
            FilterFrequencyPitchStepUnit::Octave,
            1,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "pitch-extreme-lower-refusal",
            None,
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            i32::MIN,
            FilterFrequencyPitchStepTerminal::Cancel,
        )?,
        filter_frequency_pitch_step_case(
            target,
            "pitch-zero-step-noop-commit",
            None,
            None,
            FilterFrequencyPitchStepUnit::Semitone,
            0,
            FilterFrequencyPitchStepTerminal::Commit,
        )?,
    ];
    let expected_pitch_step_ids = [
        "semitone-up-implicit-cancel",
        "semitone-down-explicit-cancel",
        "octave-up-explicit-commit",
        "octave-down-implicit-cancel",
        "semitone-upper-refusal",
        "semitone-lower-refusal",
        "octave-upper-refusal",
        "octave-lower-refusal",
        "semitone-exact-upper-endpoint",
        "semitone-exact-lower-endpoint",
        "octave-exact-upper-endpoint",
        "pitch-extreme-lower-refusal",
        "pitch-zero-step-noop-commit",
    ];
    let frequency_pitch_step_cases_exact = frequency_pitch_step_cases.len()
        == expected_pitch_step_ids.len()
        && frequency_pitch_step_cases
            .iter()
            .zip(expected_pitch_step_ids)
            .all(|(case, expected)| case.id == expected);
    let pitch_case = |id: &str| {
        frequency_pitch_step_cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("missing frequency pitch-step vector case {id}"))
    };
    let frequency_pitch_step_normalized_axis_exact = frequency_pitch_step_cases
        .iter()
        .filter(|case| case.error.is_none() && case.steps != 0)
        .all(|case| {
            let expected = match case.unit {
                FilterFrequencyPitchStepUnit::Semitone => {
                    semitone_normalized_step * f64::from(case.steps)
                }
                FilterFrequencyPitchStepUnit::Octave => {
                    octave_normalized_step * f64::from(case.steps)
                }
            };
            case.normalized_delta
                .is_some_and(|delta| (delta - expected).abs() < 1e-12)
        });
    let frequency_pitch_step_max_cents_error = frequency_pitch_step_cases
        .iter()
        .filter(|case| case.error.is_none() && case.steps != 0)
        .filter_map(|case| case.cents_offset_error)
        .fold(0., f64::max);
    let frequency_pitch_step_cents_offset_preserved = frequency_pitch_step_cases
        .iter()
        .filter(|case| case.error.is_none() && case.steps != 0)
        .all(|case| case.cents_offset_error.is_some_and(|error| error <= 1e-5));
    let frequency_pitch_step_endpoint_refusals_exact = [
        ("semitone-upper-refusal", "upper", "semitone"),
        ("semitone-lower-refusal", "lower", "semitone"),
        ("octave-upper-refusal", "upper", "octave"),
        ("octave-lower-refusal", "lower", "octave"),
        ("pitch-extreme-lower-refusal", "lower", "semitones"),
    ]
    .into_iter()
    .map(|(id, endpoint, unit)| {
        pitch_case(id).map(|case| {
            case.endpoint_refusal.as_deref() == Some(endpoint)
                && case.error.as_deref().is_some_and(|error| {
                    error.contains(endpoint)
                        && error.contains(unit)
                        && error.contains("refusal is nonmutating")
                })
                && case.changed.is_none()
                && case.refusal_nonmutating
                && case.terminal_patch_exact
        })
    })
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .all(|exact| exact);
    let frequency_pitch_step_exact_endpoints_accepted =
        pitch_case("semitone-exact-upper-endpoint")?.result_normalized == Some(1.)
            && pitch_case("semitone-exact-lower-endpoint")?.result_normalized == Some(0.)
            && pitch_case("octave-exact-upper-endpoint")?.result_normalized == Some(1.)
            && [
                "semitone-exact-upper-endpoint",
                "semitone-exact-lower-endpoint",
                "octave-exact-upper-endpoint",
            ]
            .into_iter()
            .map(pitch_case)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .all(|case| case.error.is_none() && case.terminal_patch_exact);
    let frequency_pitch_step_cancel_sparse_exact = pitch_case("semitone-up-implicit-cancel")?
        .terminal_patch_exact
        && !pitch_case("semitone-up-implicit-cancel")?.final_override_present
        && pitch_case("octave-down-implicit-cancel")?.terminal_patch_exact
        && !pitch_case("octave-down-implicit-cancel")?.final_override_present
        && pitch_case("semitone-down-explicit-cancel")?.terminal_patch_exact
        && pitch_case("semitone-down-explicit-cancel")?.final_override_present
        && pitch_case("semitone-down-explicit-cancel")?.opening_explicit_override;
    let frequency_pitch_step_commit_noop_distinct = pitch_case("octave-up-explicit-commit")?
        .terminal_end
        == Some(ScalarGestureEnd::Commit { changed: true })
        && pitch_case("octave-up-explicit-commit")?.final_override_present
        && pitch_case("pitch-zero-step-noop-commit")?.terminal_end
            == Some(ScalarGestureEnd::Commit { changed: false })
        && pitch_case("pitch-zero-step-noop-commit")?.terminal_patch_exact
        && !pitch_case("pitch-zero-step-noop-commit")?.final_override_present;
    let frequency_pitch_step_accessibility_explicit = ruler.semitone_step == 1.
        && (ruler.semitone_normalized_step - ruler.octave_normalized_step / 12.).abs() < 1e-15
        && ruler.accessibility_help.contains("semitones")
        && ruler.accessibility_help.contains("octaves")
        && ruler.accessibility_help.contains("cents offset")
        && ruler
            .accessibility_help
            .contains("refuse endpoint overflow");
    if !frequency_pitch_step_cases_exact
        || !frequency_pitch_step_normalized_axis_exact
        || !frequency_pitch_step_cents_offset_preserved
        || !frequency_pitch_step_endpoint_refusals_exact
        || !frequency_pitch_step_exact_endpoints_accepted
        || !frequency_pitch_step_cancel_sparse_exact
        || !frequency_pitch_step_commit_noop_distinct
        || !frequency_pitch_step_accessibility_explicit
    {
        return Err(format!(
            "filter frequency pitch-step vector mismatch: cases={frequency_pitch_step_cases_exact} axis={frequency_pitch_step_normalized_axis_exact} cents={frequency_pitch_step_cents_offset_preserved} refusals={frequency_pitch_step_endpoint_refusals_exact} endpoints={frequency_pitch_step_exact_endpoints_accepted} sparse={frequency_pitch_step_cancel_sparse_exact} commit={frequency_pitch_step_commit_noop_distinct} accessibility={frequency_pitch_step_accessibility_explicit} cases={frequency_pitch_step_cases:?}"
        ));
    }

    let ruler_opening_patch = draft.patch().clone();
    let mut interval_edit =
        FilterFrequencyEdit::begin(&draft, 1).ok_or("frequency ruler edit unavailable")?;
    interval_edit.move_octaves(&mut draft, 1.)?;
    let frequency_ruler_octave_up_hz = ScalarControl::bind(&draft, "filter1.cutoff")
        .and_then(|control| control.plain())
        .ok_or("frequency ruler octave result missing")?;
    interval_edit.move_cents(&mut draft, 1.)?;
    let frequency_ruler_cent_up_hz = ScalarControl::bind(&draft, "filter1.cutoff")
        .and_then(|control| control.plain())
        .ok_or("frequency ruler cent result missing")?;
    interval_edit.move_cents(&mut draft, -1.)?;
    interval_edit.move_octaves(&mut draft, -1.)?;
    let frequency_ruler_interval_roundtrip_error_hz =
        (ScalarControl::bind(&draft, "filter1.cutoff")
            .and_then(|control| control.plain())
            .ok_or("frequency ruler roundtrip result missing")?
            - 1000.)
            .abs();
    let interval_cancel = interval_edit.cancel(&mut draft)?;
    let frequency_ruler_cancel_restored_opening_patch = draft.patch() == &ruler_opening_patch;
    if (frequency_ruler_octave_up_hz - 2000.).abs() > 1e-6
        || (frequency_ruler_cent_up_hz - 2001.1555790131096).abs() > 1e-6
        || frequency_ruler_interval_roundtrip_error_hz > 1e-6
        || interval_cancel != (ScalarGestureEnd::Cancel { restored: true })
        || !frequency_ruler_cancel_restored_opening_patch
    {
        return Err(format!(
            "filter frequency ruler interval/cancel mismatch: octave={frequency_ruler_octave_up_hz} cent={frequency_ruler_cent_up_hz} roundtrip={frequency_ruler_interval_roundtrip_error_hz}"
        ));
    }

    let mut frequency_ruler_endpoint_moves_exact = true;
    for (octaves, cents, expected_normalized, expected_hz) in [
        (10_000., 0., 1., 20_000.),
        (-10_000., 0., 0., 20.),
        (0., 12_000_000., 1., 20_000.),
        (0., -12_000_000., 0., 20.),
    ] {
        let mut edit =
            FilterFrequencyEdit::begin(&draft, 1).ok_or("frequency endpoint edit unavailable")?;
        if octaves != 0. {
            edit.move_octaves(&mut draft, octaves)?;
        } else {
            edit.move_cents(&mut draft, cents)?;
        }
        edit.commit(&mut draft)?;
        let control = ScalarControl::bind(&draft, "filter1.cutoff")
            .ok_or("frequency endpoint result missing")?;
        frequency_ruler_endpoint_moves_exact &= control.normalized() == expected_normalized
            && (control.plain().unwrap_or_default() - expected_hz).abs() < 1e-9;
        commit_rotary_reset(&mut draft, "filter1.cutoff")?;
    }
    if !frequency_ruler_endpoint_moves_exact {
        return Err("filter frequency octave/cent endpoint mismatch".into());
    }

    let mut frequency_ruler_scale_endpoint_exact = true;
    let mut frequency_ruler_scale_cancel_exact = true;
    for scale in [0.75, 1., 1.5, 2., 3.] {
        for (direction, expected_normalized, expected_hz) in [(1., 1., 20_000.), (-1., 0., 20.)] {
            let opening = draft.patch().clone();
            let travel = filter_frequency_axis_travel(direction * 600. * scale, 300. * scale)?;
            let mut edit =
                FilterFrequencyEdit::begin(&draft, 1).ok_or("frequency scale edit unavailable")?;
            edit.drag_axis(&mut draft, travel)?;
            frequency_ruler_scale_endpoint_exact &= ScalarControl::bind(&draft, "filter1.cutoff")
                .is_some_and(|control| {
                    control.normalized() == expected_normalized
                        && control.plain() == Some(expected_hz)
                });
            let end = edit.cancel(&mut draft)?;
            frequency_ruler_scale_cancel_exact &=
                end == (ScalarGestureEnd::Cancel { restored: true }) && draft.patch() == &opening;
        }
    }
    if !frequency_ruler_scale_endpoint_exact || !frequency_ruler_scale_cancel_exact {
        return Err("filter frequency ruler scale endpoint/cancel mismatch".into());
    }

    let frequency_rollback_cases = validate_frequency_rollback_vectors(target)?;
    let rollback_focus = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-focus-escape-implicit",
    )?;
    let rollback_cancel = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-cancel-explicit",
    )?;
    let rollback_noop = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-noop-commit-exact-reversal",
    )?;
    let rollback_changed = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-changed-commit",
    )?;
    let rollback_replacement_cancel = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-host-replacement-cancel",
    )?;
    let rollback_replacement_commit = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-host-replacement-commit",
    )?;
    let rollback_replacement_input = frequency_rollback_vector_case(
        &frequency_rollback_cases,
        "frequency-rollback-host-replacement-input",
    )?;
    let frequency_rollback_case_count = frequency_rollback_cases.len();
    let frequency_rollback_cases_exact = frequency_rollback_case_count == 7
        && frequency_rollback_cases.iter().map(|case| case.id).eq([
            "frequency-rollback-focus-escape-implicit",
            "frequency-rollback-cancel-explicit",
            "frequency-rollback-noop-commit-exact-reversal",
            "frequency-rollback-changed-commit",
            "frequency-rollback-host-replacement-cancel",
            "frequency-rollback-host-replacement-commit",
            "frequency-rollback-host-replacement-input",
        ]);
    let frequency_rollback_exact_opening_retained = rollback_focus.opening_patch_exact_final
        && rollback_focus.final_wire == rollback_focus.pre_end_state.opening_wire
        && rollback_focus.pre_end_state.opening_override.is_none()
        && !rollback_focus.final_override_present
        && rollback_cancel.opening_patch_exact_final
        && rollback_cancel.final_wire == rollback_cancel.pre_end_state.opening_wire
        && rollback_cancel.pre_end_state.opening_override.is_some()
        && rollback_cancel.final_override_present
        && rollback_noop.opening_patch_exact_final
        && rollback_noop.final_wire == rollback_noop.pre_end_state.opening_wire
        && rollback_noop.pre_end_state.opening_override.is_none()
        && !rollback_noop.final_override_present;
    let frequency_rollback_focus_escape_exact = rollback_focus.end
        == Some(ScalarGestureEnd::Cancel { restored: true })
        && rollback_focus.pre_end_state.status == FilterFrequencyRollbackStatus::Active
        && rollback_focus.pre_end_state.commit_would_change == Some(true)
        && rollback_focus.pre_end_state.cancel_would_restore == Some(true)
        && rollback_focus
            .pre_end_state
            .focus_escape_is_host_cancellation
        && rollback_focus
            .pre_end_state
            .accessibility_text
            .contains("focus escape");
    let frequency_rollback_commit_noop_distinct = rollback_noop.end
        == Some(ScalarGestureEnd::Commit { changed: false })
        && rollback_noop.opening_patch_exact_final
        && rollback_noop.pre_end_state.commit_would_change == Some(false)
        && rollback_noop.pre_end_state.representation_changed == Some(true)
        && rollback_noop
            .pre_end_state
            .accessibility_text
            .contains("no-op")
        && rollback_changed.end == Some(ScalarGestureEnd::Commit { changed: true })
        && !rollback_changed.opening_patch_exact_final
        && rollback_changed.pre_end_state.commit_would_change == Some(true);
    let replacement_cases = [
        rollback_replacement_cancel,
        rollback_replacement_commit,
        rollback_replacement_input,
    ];
    let frequency_rollback_host_replacement_wins =
        replacement_cases.iter().all(|case| {
            case.pre_end_state.status == FilterFrequencyRollbackStatus::Stale
                && case.pre_end_state.incoming_host_replacement_invalidates
                && case.end_error.is_some()
                && case.rejection_nonmutating == Some(true)
                && case.host_replacement_preserved == Some(true)
        }) && rollback_replacement_input.input_error.is_some();
    let frequency_rollback_views_nonmutating = frequency_rollback_cases
        .iter()
        .all(|case| case.rollback_state_view_nonmutating);
    let frequency_rollback_accessibility_explicit = frequency_rollback_cases.iter().all(|case| {
        case.pre_end_state
            .accessibility_text
            .contains("Cutoff rollback")
            && case
                .pre_end_state
                .accessibility_text
                .contains("opening value")
    }) && replacement_cases.iter().all(|case| {
        case.pre_end_state
            .accessibility_text
            .contains("reject rather than overwriting")
    });
    if !frequency_rollback_cases_exact
        || !frequency_rollback_exact_opening_retained
        || !frequency_rollback_focus_escape_exact
        || !frequency_rollback_commit_noop_distinct
        || !frequency_rollback_host_replacement_wins
        || !frequency_rollback_views_nonmutating
        || !frequency_rollback_accessibility_explicit
    {
        return Err(format!(
            "filter frequency rollback mismatch: exact={frequency_rollback_cases_exact} opening={frequency_rollback_exact_opening_retained} focus={frequency_rollback_focus_escape_exact} noop={frequency_rollback_commit_noop_distinct} replacement={frequency_rollback_host_replacement_wins} views={frequency_rollback_views_nonmutating} accessibility={frequency_rollback_accessibility_explicit} cases={frequency_rollback_cases:?}"
        ));
    }

    let (pointer_min_cutoff_normalized, pointer_min_cutoff_hz, pointer_min_cutoff_text) =
        drag_cutoff_endpoint(&mut draft, compact_height, -2.)?;
    commit_rotary_reset(&mut draft, "filter1.cutoff")?;
    let (pointer_max_cutoff_normalized, pointer_max_cutoff_hz, pointer_max_cutoff_text) =
        drag_cutoff_endpoint(&mut draft, compact_height, 2.)?;
    commit_rotary_reset(&mut draft, "filter1.cutoff")?;
    let pointer_cutoff_endpoint_saturation_exact = pointer_min_cutoff_normalized == 0.
        && pointer_min_cutoff_hz == 20.
        && pointer_min_cutoff_text == "20.00 Hz"
        && pointer_max_cutoff_normalized == 1.
        && pointer_max_cutoff_hz == 20_000.
        && pointer_max_cutoff_text == "20.000 kHz";
    if !pointer_cutoff_endpoint_saturation_exact {
        return Err("filter cutoff pointer endpoint saturation mismatch".into());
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
    let frequency_ruler_off_edit_unavailable = FilterFrequencyEdit::begin(&draft, 1).is_none()
        && !off_view.frequency_ruler.editable
        && off_view
            .frequency_ruler
            .disabled_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("filter is off"));
    if !off_preview_flat
        || off_view.preview.direct_manipulation_enabled
        || off_view.preview.peak_db.is_some()
        || !frequency_ruler_off_edit_unavailable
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
        cutoff_axis_mapping_case_count: cutoff_axis_mapping_cases.len(),
        cutoff_axis_mapping_exact: true,
        cutoff_axis_mapping_cases,
        cutoff_axis_inverse_outside_rejected,
        cutoff_axis_nonfinite_rejected,
        cutoff_axis_wrong_key_rejected,
        cutoff_axis_filter2_matches_filter1,
        cutoff_axis_response_frequency_x_exact,
        cutoff_axis_visible_units_exact,
        cutoff_axis_mapping_contract: "normalized response-axis x is the cutoff wire position; physical Hz conversion is logarithmic descriptor readout only, pointer x saturates outside endpoints, physical-frequency inverse input rejects out-of-range values, and direct drags must mutate normalized x without a Hz round-trip",
        frequency_ruler_landmark_count: ruler.landmarks.len(),
        frequency_ruler_positions_exact,
        frequency_ruler_labels_exact,
        frequency_ruler_focus_order: ruler.focus_order,
        frequency_ruler_scale_cases,
        frequency_ruler_scale_invariant,
        frequency_ruler_octave_up_hz,
        frequency_ruler_cent_up_hz,
        frequency_ruler_interval_roundtrip_error_hz,
        frequency_ruler_endpoint_moves_exact,
        frequency_pitch_step_case_count: frequency_pitch_step_cases.len(),
        frequency_pitch_step_cases_exact,
        frequency_pitch_step_normalized_axis_exact,
        frequency_pitch_step_cents_offset_preserved,
        frequency_pitch_step_endpoint_refusals_exact,
        frequency_pitch_step_exact_endpoints_accepted,
        frequency_pitch_step_cancel_sparse_exact,
        frequency_pitch_step_commit_noop_distinct,
        frequency_pitch_step_accessibility_explicit,
        frequency_pitch_step_max_cents_error,
        frequency_pitch_step_contract: "strict keyboard pitch steps are whole semitone or octave moves in normalized logarithmic axis space, preserve the opening cents offset without physical-Hz round-trip or pitch quantization, accept exact endpoint landings, refuse endpoint overflow before mutation with explicit upper/lower nonmutating errors, and use scalar-transaction cancellation so implicit opening overrides are removed while explicit opening overrides are byte-exactly restored",
        frequency_pitch_step_cases,
        frequency_ruler_scale_endpoint_exact,
        frequency_ruler_scale_cancel_exact,
        frequency_ruler_cancel_restored_opening_patch,
        frequency_ruler_off_edit_unavailable,
        frequency_ruler_contract: "the editable cutoff landmark writes the canonical cutoff wire; fixed ruler landmarks are physical-frequency read-only references at exact logarithmic positions; octave and cent commands are physical-ratio edits clamped exactly at descriptor endpoints; pointer travel is scale-invariant normalized axis movement; endpoint drags and cancellation are exact across host scale factors; cancellation restores exact opening representation; the control is disabled while the filter is off",
        frequency_rollback_case_count,
        frequency_rollback_cases_exact,
        frequency_rollback_exact_opening_retained,
        frequency_rollback_focus_escape_exact,
        frequency_rollback_commit_noop_distinct,
        frequency_rollback_host_replacement_wins,
        frequency_rollback_views_nonmutating,
        frequency_rollback_accessibility_explicit,
        frequency_rollback_contract: "rollback state captures the exact opening cutoff wire and explicit-entry representation before the first gesture input; absent opening overrides are restored by removal rather than materialized defaults; host-routed focus escape and explicit cancellation use the same restoration; exact reversal commits as a no-op while changed movement commits as an edit; incoming replacement of the cutoff state makes the gesture stale and further input, cancellation or commit rejects without overwriting newer host state; rollback inspection itself is nonmutating",
        frequency_rollback_cases,
        frequency_inspection_case_count: frequency_inspection_cases.len(),
        frequency_inspection_cases_exact,
        frequency_inspection_spoken_explicit,
        frequency_inspection_disabled_explicit,
        frequency_inspection_nonfinite_unavailable,
        frequency_inspection_sparse_defaults_exact,
        frequency_inspection_descriptor_endpoints_exact,
        frequency_inspection_pitch_tie_explicit,
        frequency_inspection_no_parameter_quantization,
        frequency_inspection_contract: "frequency inspection is derived presentation only: octave bands use exact powers of two around 1 kHz with geometric edges and deterministic upper-band edge ties, nearest pitch exposes the continuous MIDI position rounded to a note plus signed cents with exact half-cent ties resolving upward, disabled controls are explicitly inactive while retaining the mathematical readout, non-finite or non-positive input is unavailable rather than approximated, sparse canonical cutoff defaults and descriptor endpoints are covered, and inspection never writes or quantizes the source parameter",
        frequency_inspection_cases,
        canonical_cutoff_case_count: canonical_cutoff_cases.len(),
        canonical_cutoff_cases_exact,
        canonical_cutoff_cases,
        note_entry,
        pair_interval_case_count: pair_interval_cases.len(),
        pair_interval_cases_exact,
        pair_interval_signed_explicit,
        pair_interval_bypass_explicit,
        pair_interval_unavailable_explicit,
        pair_interval_nonmutating,
        pair_interval_contract: "two-filter interval is read-only presentation of filter 2 relative to filter 1: ratio is second divided by first, signed octaves are log2(ratio), semitones are twelve times signed octaves, swapping filters negates the musical interval and inverts the ratio, bypassed filters remain mathematically inspectable but explicitly inactive, invalid frequencies are unavailable rather than approximated, and inspection never writes the patch",
        pair_interval_cases,
        pointer_min_cutoff_normalized,
        pointer_min_cutoff_hz,
        pointer_min_cutoff_text,
        pointer_max_cutoff_normalized,
        pointer_max_cutoff_hz,
        pointer_max_cutoff_text,
        pointer_cutoff_endpoint_saturation_exact,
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

/// One signed semitone/cent readout case. `roundtrip_cents` reparses the
/// exact canonical visible text so hosts can compare presentation and exact
/// entry without duplicating a formatter or parser.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PitchReadoutVector {
    pub input_cents: f64,
    pub negative: bool,
    pub semitones: u64,
    pub remainder_cents: f64,
    pub text: String,
    pub accessibility_text: String,
    pub roundtrip_cents: f64,
    pub roundtrip_error: f64,
}

/// Canonical detune exact-entry evidence. The base control remains the
/// canonical nonnegative outer-unison detune amount; negative composite input
/// is therefore rejected without mutation, while signed readouts remain
/// available for per-lane pitch display.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PitchExactEntryVectorReport {
    pub canonical_input: &'static str,
    pub canonical_normalized: f64,
    pub canonical_readout: String,
    pub semitone_input: &'static str,
    pub semitone_normalized: f64,
    pub semitone_readout: String,
    pub maximum_input: &'static str,
    pub maximum_normalized: f64,
    pub maximum_readout: String,
    pub localized_composite_input: &'static str,
    pub localized_composite_normalized: f64,
    pub negative_rejected_nonmutating: bool,
    pub ambiguous_grouping_rejected_nonmutating: bool,
    pub malformed_rejected_nonmutating: bool,
    pub retry_committed: bool,
    pub retry_normalized: f64,
    pub retry_readout: String,
    pub visible_text_reparse_matches: bool,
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
    pub detune_accessibility_value: String,
    pub pitch_readout_cases: Vec<PitchReadoutVector>,
    pub pitch_readout_exact: bool,
    pub pitch_exact_entry: PitchExactEntryVectorReport,
    pub pitch_exact_entry_exact: bool,
    pub stale_frame_bank_rejected: bool,
    pub default_stack_lane_count: usize,
    pub default_stack_single_centered: bool,
    pub max_stack_lane_count: usize,
    pub max_stack_outer_tuning: [f32; 2],
    pub max_stack_outer_pan: [f32; 2],
    pub max_stack_inner_tuning: f32,
    pub max_stack_center_lane_count: usize,
    pub zero_detune_all_centered: bool,
    pub zero_detune_spread_positions_distinct: bool,
    pub stack_accessibility_lists_all_lanes: bool,
    pub stack_geometry_valid: bool,
    pub stack_contract: &'static str,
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

fn pitch_readout_vector(cents: f64) -> Result<PitchReadoutVector, String> {
    let readout = pitch_readout(cents)?;
    let roundtrip_cents = parse_pitch_cents(&readout.text)?;
    Ok(PitchReadoutVector {
        input_cents: cents,
        negative: readout.negative,
        semitones: readout.semitones,
        remainder_cents: readout.remainder_cents,
        text: readout.text,
        accessibility_text: readout.accessibility_text,
        roundtrip_cents,
        roundtrip_error: (roundtrip_cents - cents).abs(),
    })
}

fn commit_fresh_detune_entry(target: Target, text: &str) -> Result<(f64, String), String> {
    let mut draft = fresh_vector_draft(target)?;
    let normalized = commit_type_normalized(&mut draft, "osc1.detune", text)?;
    let readout = ScalarControl::bind(&draft, "osc1.detune")
        .ok_or("pitch vector missing exact-entry control")?
        .readout();
    Ok((normalized, readout))
}

fn rejected_detune_entry_nonmutating(target: Target, text: &str) -> Result<bool, String> {
    let mut draft = fresh_vector_draft(target)?;
    let opening = draft.patch().clone();
    let mut transaction = ScalarTransaction::begin(&draft, "osc1.detune")
        .ok_or("pitch vector missing rejected exact-entry transaction")?;
    if transaction
        .change(&mut draft, Gesture::Type(text.into()))
        .is_ok()
    {
        return Err(format!("pitch exact entry unexpectedly accepted {text}"));
    }
    Ok(draft.patch() == &opening)
}

fn validate_pitch_exact_entry_vectors(
    target: Target,
) -> Result<PitchExactEntryVectorReport, String> {
    let canonical_input = "+0st25.00ct";
    let (canonical_normalized, canonical_readout) =
        commit_fresh_detune_entry(target, canonical_input)?;
    let semitone_input = "0.5 st";
    let (semitone_normalized, semitone_readout) =
        commit_fresh_detune_entry(target, semitone_input)?;
    let maximum_input = "1 st";
    let (maximum_normalized, maximum_readout) = commit_fresh_detune_entry(target, maximum_input)?;
    let localized_composite_input = "+0st25,125ct";
    let (localized_composite_normalized, _) =
        commit_fresh_detune_entry(target, localized_composite_input)?;
    let negative_rejected_nonmutating = rejected_detune_entry_nonmutating(target, "-0st1ct")?;
    let ambiguous_grouping_rejected_nonmutating =
        rejected_detune_entry_nonmutating(target, "1,000 cents")?;

    let mut retry_draft = fresh_vector_draft(target)?;
    let retry_opening = retry_draft.patch().clone();
    let mut retry_transaction = ScalarTransaction::begin(&retry_draft, "osc1.detune")
        .ok_or("pitch vector missing retry exact-entry transaction")?;
    if retry_transaction
        .change(&mut retry_draft, Gesture::Type("0st bananas ct".into()))
        .is_ok()
    {
        return Err("malformed pitch exact entry unexpectedly committed".into());
    }
    let malformed_rejected_nonmutating = retry_draft.patch() == &retry_opening;
    retry_transaction.change(&mut retry_draft, Gesture::Type("0.25 st".into()))?;
    let retry_end = retry_transaction.commit(&mut retry_draft)?;
    let retry_control = ScalarControl::bind(&retry_draft, "osc1.detune")
        .ok_or("pitch vector missing retry exact-entry control")?;
    let retry_normalized = retry_control.normalized();
    let retry_readout = retry_control.readout();
    let retry_committed = matches!(retry_end, ScalarGestureEnd::Commit { changed: true });
    let reparsed = parse_pitch_cents(&canonical_readout)?;
    let visible_text_reparse_matches = (reparsed - 25.).abs() <= VECTOR_EPSILON
        && rizz_dsp::forge::params::V1::get("osc1.detune")
            .and_then(|descriptor| descriptor.normalize(reparsed))
            .is_some_and(|x| (x - canonical_normalized).abs() <= VECTOR_EPSILON);

    Ok(PitchExactEntryVectorReport {
        canonical_input,
        canonical_normalized,
        canonical_readout,
        semitone_input,
        semitone_normalized,
        semitone_readout,
        maximum_input,
        maximum_normalized,
        maximum_readout,
        localized_composite_input,
        localized_composite_normalized,
        negative_rejected_nonmutating,
        ambiguous_grouping_rejected_nonmutating,
        malformed_rejected_nonmutating,
        retry_committed,
        retry_normalized,
        retry_readout,
        visible_text_reparse_matches,
    })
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
    let stack_geometry_contains = |view: &OscillatorSectionView| {
        view.frame.stack_bounds.width > 0.
            && view.frame.stack_bounds.height > 0.
            && view.frame.stack_bounds.right() <= view.frame.width
            && view.frame.stack_bounds.bottom() <= view.frame.required_height
            && view.frame.stack_plot_bounds.x >= view.frame.stack_bounds.x
            && view.frame.stack_plot_bounds.right() <= view.frame.stack_bounds.right()
            && view.frame.stack_plot_bounds.y >= view.frame.stack_bounds.y
            && view.frame.stack_plot_bounds.bottom() <= view.frame.stack_bounds.bottom()
            && view
                .frame
                .primary_control_bounds
                .iter()
                .chain(view.frame.tuning_control_bounds.iter())
                .all(|bounds| !overlaps(*bounds, view.frame.stack_bounds))
            && view.stack.lanes.iter().all(|lane| {
                lane.center.x >= view.frame.stack_plot_bounds.x
                    && lane.center.x <= view.frame.stack_plot_bounds.right()
                    && lane.center.y >= view.frame.stack_plot_bounds.y
                    && lane.center.y <= view.frame.stack_plot_bounds.bottom()
            })
    };
    let stack_geometry_valid = compact.frame.stack_bounds.width == compact.frame.width
        && expanded.frame.stack_bounds.x > expanded.frame.primary_control_bounds[2].right()
        && expanded.frame.stack_bounds.y == expanded.frame.primary_control_bounds[0].y
        && stack_geometry_contains(&compact)
        && stack_geometry_contains(&expanded);
    if !stack_geometry_valid {
        return Err("oscillator stack display geometry mismatch".into());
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

    let default_stack_lane_count = compact.stack.lanes.len();
    let default_stack_single_centered = default_stack_lane_count == 1
        && compact.stack.lane_count_text == "1 lane"
        && compact.stack.lanes[0].centre
        && compact.stack.lanes[0].detune_cents == 0.
        && compact.stack.lanes[0].pan == 0.
        && compact.stack.lanes[0].gain == 1.
        && compact.stack.lanes[0].tuning_text == "+0st0.00ct"
        && compact.stack.lanes[0].pan_text == "centre";
    if !default_stack_single_centered {
        return Err("single-lane oscillator stack is not centered".into());
    }
    commit_type_normalized(&mut draft, "osc1.blend", "1")?;
    let single_full_blend = osc1_section_view(&draft, 300., compact_height)?;
    if single_full_blend.stack.lanes[0].gain != 1. {
        return Err("single-lane oscillator stack display lost canonical unity gain".into());
    }
    commit_scalar_reset(&mut draft, "osc1.blend")?;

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
        || !pitch_feedback.contains("detune +0st25.00ct")
        || !pitch_feedback.contains("curve 2.000 r")
    {
        return Err("oscillator pitch-unit feedback mismatch".into());
    }

    let max_stack_outer_tuning = [
        pitch_view.stack.lanes[0].detune_cents,
        pitch_view.stack.lanes[15].detune_cents,
    ];
    let max_stack_outer_pan = [
        pitch_view.stack.lanes[0].pan,
        pitch_view.stack.lanes[15].pan,
    ];
    let max_stack_inner_tuning = pitch_view.stack.lanes[7].detune_cents;
    let max_stack_center_lane_count = pitch_view
        .stack
        .lanes
        .iter()
        .filter(|lane| lane.centre)
        .count();
    let expected_inner = -((1. / 15.0_f32).powi(2)) * 25.;
    if pitch_view.stack.lanes.len() != 16
        || pitch_view.stack.lane_count_text != "16 lanes"
        || (max_stack_outer_tuning[0] + 25.).abs() > 0.0001
        || (max_stack_outer_tuning[1] - 25.).abs() > 0.0001
        || (max_stack_outer_pan[0] + 0.5).abs() > 0.0001
        || (max_stack_outer_pan[1] - 0.5).abs() > 0.0001
        || (max_stack_inner_tuning - expected_inner).abs() > 0.0001
        || max_stack_center_lane_count != 2
    {
        return Err("oscillator per-lane tuning/spread vector mismatch".into());
    }
    let stack_accessibility_lists_all_lanes = pitch_view
        .stack
        .accessibility_help
        .contains("lane 1: minus 0 semitones and 25.00 cents, L 50%")
        && pitch_view
            .stack
            .accessibility_help
            .contains("lane 16: plus 0 semitones and 25.00 cents, R 50%")
        && pitch_view
            .stack
            .accessibility_help
            .contains("base patch values before time-varying modulation");
    if !stack_accessibility_lists_all_lanes {
        return Err("oscillator stack accessibility does not describe canonical lanes".into());
    }

    commit_type_normalized(&mut draft, "osc1.detune", "0 cents")?;
    let zero_detune_view = oscillator_section_view(&draft, 1, 300., compact_height)?;
    let zero_detune_all_centered = zero_detune_view.stack.lanes.iter().all(|lane| {
        lane.detune_cents == 0.
            && lane.tuning_text == "+0st0.00ct"
            && (lane.center.y - zero_detune_view.frame.stack_plot_bounds.center().y).abs()
                < VECTOR_EPSILON as f32
    });
    let zero_detune_spread_positions_distinct = zero_detune_view.stack.lanes[0].center.x
        < zero_detune_view.stack.lanes[7].center.x
        && zero_detune_view.stack.lanes[7].center.x < zero_detune_view.stack.lanes[15].center.x;
    if !zero_detune_all_centered || !zero_detune_spread_positions_distinct {
        return Err("zero-detune oscillator stack display mismatch".into());
    }

    let reset_position_normalized = commit_scalar_reset(&mut draft, "osc1.pos")?;
    let reset_detune_normalized = commit_scalar_reset(&mut draft, "osc1.detune")?;
    let reset_view = oscillator_section_view(&draft, 1, 300., compact_height)?;
    let reset_preserved_curve_normalized = reset_view.tuning_controls[2].normalized;
    let reset_preserved_table = reset_view.table.value.clone();
    let reset_preserved_warp_mode = reset_view.warp_mode.value.clone();
    if reset_position_normalized != 0.
        || (reset_detune_normalized - 0.1).abs() > VECTOR_EPSILON
        || reset_view.tuning_controls[1].value_text != "+0st10.00ct"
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

    let pitch_inputs = [-100., -25., 0., 10., 33.33, 100.];
    let mut pitch_readout_cases = Vec::with_capacity(pitch_inputs.len());
    for cents in pitch_inputs {
        pitch_readout_cases.push(pitch_readout_vector(cents)?);
    }
    let pitch_readout_exact = pitch_readout_cases
        .iter()
        .map(|case| case.text.as_str())
        .eq([
            "-1st0.00ct",
            "-0st25.00ct",
            "+0st0.00ct",
            "+0st10.00ct",
            "+0st33.33ct",
            "+1st0.00ct",
        ])
        && pitch_readout_cases
            .iter()
            .all(|case| case.roundtrip_error <= VECTOR_EPSILON)
        && pitch_readout_cases
            .iter()
            .map(|case| case.accessibility_text.as_str())
            .eq([
                "minus 1 semitone and 0.00 cents",
                "minus 0 semitones and 25.00 cents",
                "plus 0 semitones and 0.00 cents",
                "plus 0 semitones and 10.00 cents",
                "plus 0 semitones and 33.33 cents",
                "plus 1 semitone and 0.00 cents",
            ]);
    if !pitch_readout_exact {
        return Err("oscillator signed pitch readout vector mismatch".into());
    }
    let detune_accessibility_value = pitch_view.tuning_controls[1].accessibility_value.clone();
    let pitch_exact_entry = validate_pitch_exact_entry_vectors(target)?;
    let pitch_exact_entry_exact = (detune_accessibility_value
        == "plus 0 semitones and 25.00 cents")
        && (pitch_exact_entry.canonical_normalized - 0.25).abs() <= VECTOR_EPSILON
        && pitch_exact_entry.canonical_readout == "+0st25.00ct"
        && (pitch_exact_entry.semitone_normalized - 0.5).abs() <= VECTOR_EPSILON
        && pitch_exact_entry.semitone_readout == "+0st50.00ct"
        && pitch_exact_entry.maximum_normalized == 1.
        && pitch_exact_entry.maximum_readout == "+1st0.00ct"
        && (pitch_exact_entry.localized_composite_normalized - 0.25125).abs() <= VECTOR_EPSILON
        && pitch_exact_entry.negative_rejected_nonmutating
        && pitch_exact_entry.ambiguous_grouping_rejected_nonmutating
        && pitch_exact_entry.malformed_rejected_nonmutating
        && pitch_exact_entry.retry_committed
        && (pitch_exact_entry.retry_normalized - 0.25).abs() <= VECTOR_EPSILON
        && pitch_exact_entry.retry_readout == "+0st25.00ct"
        && pitch_exact_entry.visible_text_reparse_matches;
    if !pitch_exact_entry_exact {
        return Err("oscillator pitch exact-entry vector mismatch".into());
    }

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
        detune_accessibility_value,
        pitch_readout_cases,
        pitch_readout_exact,
        pitch_exact_entry,
        pitch_exact_entry_exact,
        stale_frame_bank_rejected,
        default_stack_lane_count,
        default_stack_single_centered,
        max_stack_lane_count: pitch_view.stack.lanes.len(),
        max_stack_outer_tuning,
        max_stack_outer_pan,
        max_stack_inner_tuning,
        max_stack_center_lane_count,
        zero_detune_all_centered,
        zero_detune_spread_positions_distinct,
        stack_accessibility_lists_all_lanes,
        stack_geometry_valid,
        stack_contract: "per-lane points use base canonical unison/detune/curve/spread/blend values before time-varying modulation; horizontal position is stereo pan and vertical position is signed tuning on the fixed ±100 cent scale; presentation performs no audio processing",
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
pub struct LfoRateConversionVectorCase {
    pub id: &'static str,
    pub division: String,
    pub bpm: f64,
    pub transport_state: LfoTransportState,
    pub ticks: i64,
    pub base_hz: f64,
    pub effective_hz: f64,
    pub text: String,
    pub choice_label: String,
    pub accessibility_text: String,
}

/// One paired musical/time period case. Values are effective periods after
/// the canonical fine multiplier; pattern cases intentionally carry no
/// numeric period rather than inventing one.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoPeriodPairVectorCase {
    pub id: &'static str,
    pub bpm: f64,
    pub ticks: Option<f64>,
    pub seconds: Option<f64>,
    pub ratio_precision: LfoPeriodRatioPrecision,
    pub ratio_text: String,
    pub text: String,
    pub accessibility_text: String,
}

/// One read-only nearest synchronized division preview case. Positive signed
/// error means the synchronized division is slower/longer than the effective
/// free rate; negative means faster/shorter. `view_nonmutating` compares the
/// edit revision immediately before and after constructing the host-neutral
/// view, not before and after arranging the test fixture.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncPreviewVectorCase {
    pub id: &'static str,
    pub state: LfoSyncPreviewState,
    pub bpm: Option<f64>,
    pub base_hz: Option<f64>,
    pub fine: Option<f64>,
    pub effective_hz: Option<f64>,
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
    pub tie_policy: String,
    pub text: String,
    pub accessibility_text: String,
    pub state_reason: Option<String>,
    pub view_nonmutating: bool,
}

/// One exact free-running LFO period entry case. `roundtrip_period_error_seconds`
/// measures the reciprocal of the committed canonical rate against the parsed
/// input period; rejection cases carry no numeric result and must be
/// non-mutating.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoPeriodEntryVectorCase {
    pub id: &'static str,
    pub input: &'static str,
    pub sync_mode: &'static str,
    pub pattern_active: bool,
    pub accepted: bool,
    pub changed: bool,
    pub period_seconds: Option<f64>,
    pub expected_rate_hz: Option<f64>,
    pub rate_hz: Option<f64>,
    pub normalized: Option<f64>,
    pub readout: Option<String>,
    pub roundtrip_period_seconds: Option<f64>,
    pub roundtrip_period_error_seconds: Option<f64>,
    pub error: Option<String>,
    pub nonmutating: bool,
}

fn lfo_period_entry_case(
    target: Target,
    id: &'static str,
    input: &'static str,
    sync_mode: &'static str,
    pattern_active: bool,
    expected_period_seconds: Option<f64>,
) -> Result<LfoPeriodEntryVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    if pattern_active {
        draft.pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )?;
    }
    draft.set("lfo1.sync", json!(sync_mode))?;
    draft.set_plain("lfo1.rate", 1.)?;
    let before = draft.patch().clone();
    let mut transaction = ScalarTransaction::begin(&draft, "lfo1.rate")
        .ok_or("LFO period vector missing lfo1.rate transaction")?;
    let outcome = transaction.change(&mut draft, Gesture::Type(input.into()));
    let control = ScalarControl::bind(&draft, "lfo1.rate")
        .ok_or("LFO period vector missing lfo1.rate control")?;
    let nonmutating = draft.patch() == &before;
    match outcome {
        Ok(changed) => {
            let rate_hz = control
                .plain()
                .ok_or("LFO period vector missing committed rate conversion")?;
            let expected_rate_hz = expected_period_seconds.map(|period| 1. / period);
            let roundtrip_period_seconds = (rate_hz > 0.).then_some(1. / rate_hz);
            Ok(LfoPeriodEntryVectorCase {
                id,
                input,
                sync_mode,
                pattern_active,
                accepted: true,
                changed,
                period_seconds: expected_period_seconds,
                expected_rate_hz,
                rate_hz: Some(rate_hz),
                normalized: Some(control.normalized()),
                readout: Some(control.readout()),
                roundtrip_period_seconds,
                roundtrip_period_error_seconds: expected_period_seconds
                    .zip(roundtrip_period_seconds)
                    .map(|(expected, actual)| (actual - expected).abs()),
                error: None,
                nonmutating,
            })
        }
        Err(error) => Ok(LfoPeriodEntryVectorCase {
            id,
            input,
            sync_mode,
            pattern_active,
            accepted: false,
            changed: false,
            period_seconds: expected_period_seconds,
            expected_rate_hz: expected_period_seconds.map(|period| 1. / period),
            rate_hz: None,
            normalized: None,
            readout: None,
            roundtrip_period_seconds: None,
            roundtrip_period_error_seconds: None,
            error: Some(error),
            nonmutating,
        }),
    }
}

/// Canonical machine-readable result of the cohesive LFO section vectors.
/// One synchronized-to-free conversion vector case. Capture rejection cases
/// never reach commit; commit cases record whether rejection kept the patch
/// byte-identical and synchronized rather than partially writing `free`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncToFreeVectorCase {
    pub id: &'static str,
    pub division: Option<String>,
    pub captured_bpm: Option<f64>,
    pub captured_fine: Option<f64>,
    pub capture_accepted: bool,
    pub capture_error: Option<String>,
    pub target_base_hz: Option<f64>,
    pub target_effective_hz: Option<f64>,
    pub target_period_seconds: Option<f64>,
    pub representation_period_error_seconds: Option<f64>,
    pub normalized_rate_wire: Option<f64>,
    pub commit_attempted: bool,
    pub commit_accepted: bool,
    pub commit_error: Option<String>,
    pub revision_delta: u64,
    pub sync_after: Option<String>,
    pub rate_hz_after: Option<f64>,
    pub fine_after: Option<f64>,
    pub outcome: &'static str,
    pub view_text: Option<String>,
    pub view_enabled: Option<bool>,
    pub capture_and_view_nonmutating: bool,
    pub commit_rejection_nonmutating: Option<bool>,
    pub sync_remains_synchronized_after_rejection: Option<bool>,
    pub accessibility_explicit: bool,
}

impl LfoSyncToFreeVectorCase {
    fn new(id: &'static str) -> Self {
        Self {
            id,
            division: None,
            captured_bpm: None,
            captured_fine: None,
            capture_accepted: false,
            capture_error: None,
            target_base_hz: None,
            target_effective_hz: None,
            target_period_seconds: None,
            representation_period_error_seconds: None,
            normalized_rate_wire: None,
            commit_attempted: false,
            commit_accepted: false,
            commit_error: None,
            revision_delta: 0,
            sync_after: None,
            rate_hz_after: None,
            fine_after: None,
            outcome: "not-run",
            view_text: None,
            view_enabled: None,
            capture_and_view_nonmutating: false,
            commit_rejection_nonmutating: None,
            sync_remains_synchronized_after_rejection: None,
            accessibility_explicit: false,
        }
    }
}

/// Machine-readable evidence for captured synchronized-to-free conversion.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncToFreeVectorEvidence {
    pub case_count: usize,
    pub cases_exact: bool,
    pub preserved_period_precision_exact: bool,
    pub fine_multiplier_preserved: bool,
    pub fast_endpoint_accepted: bool,
    pub range_overflow_rejected_before_write: bool,
    pub missing_capture_tempo_rejected: bool,
    pub invalid_capture_tempo_rejected: bool,
    pub already_free_rejected: bool,
    pub capture_rate_pattern_rejected: bool,
    pub changed_tempo_rejected_before_write: bool,
    pub changed_tempo_diagnostic_exact: bool,
    pub missing_commit_tempo_rejected_before_write: bool,
    pub stale_division_rejected_before_write: bool,
    pub stale_fine_rejected_before_write: bool,
    pub stale_rate_rejected_before_write: bool,
    pub commit_rate_pattern_rejected_before_write: bool,
    pub atomic_single_revision_exact: bool,
    pub rejections_nonmutating: bool,
    pub rejections_remain_synchronized: bool,
    pub capture_and_views_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub cases: Vec<LfoSyncToFreeVectorCase>,
}

/// One exact synchronized-LFO period-ratio case. Exact integers are decimal
/// strings so the serialized vector never rounds large rational components.
/// `view_nonmutating` is measured after fixture arrangement, immediately
/// around host-neutral view construction.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncRatioVectorCase {
    pub id: &'static str,
    pub lfo_a: usize,
    pub lfo_b: usize,
    pub bpm: Option<f64>,
    pub state: Option<LfoSyncRatioState>,
    pub division_a: Option<String>,
    pub division_b: Option<String>,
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
    pub tempo_supplied: Option<bool>,
    pub tempo_independent: Option<bool>,
    pub text: Option<String>,
    pub state_reason: Option<String>,
    pub accessibility_text: Option<String>,
    pub error: Option<String>,
    pub view_nonmutating: bool,
}

impl LfoSyncRatioVectorCase {
    fn from_view(
        id: &'static str,
        bpm: Option<f64>,
        view: super::lfo::LfoSyncRatioView,
        view_nonmutating: bool,
    ) -> Self {
        Self {
            id,
            lfo_a: view.lfo_a,
            lfo_b: view.lfo_b,
            bpm,
            state: Some(view.state),
            division_a: view.division_a,
            division_b: view.division_b,
            fine_a: view.fine_a,
            fine_b: view.fine_b,
            effective_period_ticks_a: view.effective_period_ticks_a,
            effective_period_ticks_b: view.effective_period_ticks_b,
            ratio_numerator: view.ratio_numerator,
            ratio_denominator: view.ratio_denominator,
            ratio_text: view.ratio_text,
            first_common_cycle_ticks: view.first_common_cycle_ticks,
            first_common_cycle_beats: view.first_common_cycle_beats,
            first_common_cycle_beats_text: view.first_common_cycle_beats_text,
            cycles_a: view.cycles_a,
            cycles_b: view.cycles_b,
            tempo_supplied: Some(view.tempo_supplied),
            tempo_independent: Some(view.tempo_independent),
            text: Some(view.text),
            state_reason: view.state_reason,
            accessibility_text: Some(view.accessibility_text),
            error: None,
            view_nonmutating,
        }
    }

    fn rejected(id: &'static str, bpm: Option<f64>, error: String) -> Self {
        Self {
            id,
            lfo_a: 1,
            lfo_b: 2,
            bpm,
            state: None,
            division_a: None,
            division_b: None,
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
            tempo_supplied: None,
            tempo_independent: None,
            text: None,
            state_reason: None,
            accessibility_text: None,
            error: Some(error),
            view_nonmutating: true,
        }
    }
}

/// Machine-readable evidence for exact synchronized-LFO period ratios.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncRatioVectorEvidence {
    pub case_count: usize,
    pub cases_exact: bool,
    pub reduced_ratios_exact: bool,
    pub first_common_cycles_exact: bool,
    pub straight_dotted_triplet_covered: bool,
    pub orientation_explicit: bool,
    pub fine_multiplier_included_exact: bool,
    pub free_modes_not_applicable: bool,
    pub rate_pattern_not_applicable: bool,
    pub unavailable_tempo_remains_tempo_independent: bool,
    pub invalid_inputs_rejected: bool,
    pub views_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub cases: Vec<LfoSyncRatioVectorCase>,
}

fn lfo_sync_ratio_draft_case(
    target: Target,
    id: &'static str,
    division_a: &'static str,
    division_b: &'static str,
    bpm: Option<f64>,
    mode: &'static str,
) -> Result<LfoSyncRatioVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    match mode {
        "fixed" => {
            draft.set("lfo1.sync", json!(division_a))?;
            draft.set("lfo2.sync", json!(division_b))?;
        }
        "free-first" => {
            draft.set("lfo1.sync", json!("free"))?;
            draft.set("lfo2.sync", json!(division_b))?;
        }
        "free-second" => {
            draft.set("lfo1.sync", json!(division_a))?;
            draft.set("lfo2.sync", json!("free"))?;
        }
        "pattern-first" => {
            draft.set("lfo1.sync", json!(division_a))?;
            draft.set("lfo2.sync", json!(division_b))?;
            draft.pattern(
                "lfo1.pattern",
                Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":division_a}]})),
            )?;
        }
        _ => return Err(format!("unknown synchronized ratio vector mode {mode}")),
    }
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    match lfo_sync_ratio_view(
        &draft,
        1,
        2,
        bpm,
        super::control::LogicalRect::new(0., 0., 300., 18.),
    ) {
        Ok(view) => {
            let nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
            Ok(LfoSyncRatioVectorCase::from_view(
                id,
                bpm,
                view,
                nonmutating,
            ))
        }
        Err(error) => {
            let nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
            let mut case = LfoSyncRatioVectorCase::rejected(id, bpm, error);
            case.view_nonmutating = nonmutating;
            Ok(case)
        }
    }
}

fn lfo_sync_ratio_pure_case(
    id: &'static str,
    division_a: &'static str,
    fine_a: f64,
    division_b: &'static str,
    fine_b: f64,
    bpm: Option<f64>,
) -> LfoSyncRatioVectorCase {
    match lfo_sync_ratio_pair_view(
        1,
        division_a,
        fine_a,
        2,
        division_b,
        fine_b,
        bpm,
        super::control::LogicalRect::new(0., 0., 300., 18.),
    ) {
        Ok(view) => LfoSyncRatioVectorCase::from_view(id, bpm, view, true),
        Err(error) => LfoSyncRatioVectorCase::rejected(id, bpm, error),
    }
}

fn validate_lfo_sync_ratio_vectors(target: Target) -> Result<LfoSyncRatioVectorEvidence, String> {
    let mut cases = vec![
        lfo_sync_ratio_draft_case(
            target,
            "straight-straight",
            "1/4",
            "1/8",
            Some(120.),
            "fixed",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "dotted-straight",
            "1/4D",
            "1/8",
            Some(120.),
            "fixed",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "triplet-straight",
            "1/4T",
            "1/8",
            Some(120.),
            "fixed",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "dotted-triplet",
            "1/2D",
            "1/4T",
            Some(120.),
            "fixed",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "reversed-orientation",
            "1/8",
            "1/4",
            Some(120.),
            "fixed",
        )?,
        lfo_sync_ratio_draft_case(target, "equal-triplet", "1/4T", "1/4T", Some(120.), "fixed")?,
        lfo_sync_ratio_pure_case("fine-included-exact", "1/4", 1.5, "1/8", 1., Some(120.)),
        lfo_sync_ratio_pure_case("fine-binary-exact", "1/4", 1.1, "1/8", 1., Some(120.)),
        lfo_sync_ratio_draft_case(target, "tempo-unavailable", "1/4", "1/8", None, "fixed")?,
        lfo_sync_ratio_draft_case(
            target,
            "free-first-not-applicable",
            "1/4",
            "1/8",
            Some(120.),
            "free-first",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "free-second-not-applicable",
            "1/4",
            "1/8",
            Some(120.),
            "free-second",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "rate-pattern-not-applicable",
            "1/4",
            "1/8",
            Some(120.),
            "pattern-first",
        )?,
        lfo_sync_ratio_draft_case(
            target,
            "invalid-tempo-rejected",
            "1/4",
            "1/8",
            Some(19.),
            "fixed",
        )?,
        lfo_sync_ratio_pure_case(
            "invalid-division-rejected",
            "1/3",
            1.,
            "1/8",
            1.,
            Some(120.),
        ),
    ];
    cases.push(
        match lfo_sync_ratio_pair_view(
            1,
            "1/4",
            1.,
            1,
            "1/4",
            1.,
            Some(120.),
            super::control::LogicalRect::new(0., 0., 300., 18.),
        ) {
            Ok(view) => {
                LfoSyncRatioVectorCase::from_view("same-lfo-rejected", Some(120.), view, true)
            }
            Err(error) => LfoSyncRatioVectorCase::rejected("same-lfo-rejected", Some(120.), error),
        },
    );
    let expected_ids = [
        "straight-straight",
        "dotted-straight",
        "triplet-straight",
        "dotted-triplet",
        "reversed-orientation",
        "equal-triplet",
        "fine-included-exact",
        "fine-binary-exact",
        "tempo-unavailable",
        "free-first-not-applicable",
        "free-second-not-applicable",
        "rate-pattern-not-applicable",
        "invalid-tempo-rejected",
        "invalid-division-rejected",
        "same-lfo-rejected",
    ];
    let cases_exact = cases.len() == expected_ids.len()
        && cases
            .iter()
            .zip(expected_ids)
            .all(|(case, expected)| case.id == expected);
    let case = |id: &str| {
        cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("missing synchronized ratio vector case {id}"))
    };
    let available = |id: &str, ratio: &str, beats: &str, cycles_a: &str, cycles_b: &str| {
        case(id).map(|case| {
            case.state == Some(LfoSyncRatioState::Available)
                && case.ratio_text.as_deref() == Some(ratio)
                && case.first_common_cycle_beats.as_deref() == Some(beats)
                && case.cycles_a.as_deref() == Some(cycles_a)
                && case.cycles_b.as_deref() == Some(cycles_b)
        })
    };
    let reduced_ratios_exact = available("straight-straight", "2:1", "1", "1", "2")?
        && available("dotted-straight", "3:1", "3/2", "1", "3")?
        && available("triplet-straight", "4:3", "2", "3", "4")?
        && available("dotted-triplet", "9:2", "6", "2", "9")?
        && available("equal-triplet", "1:1", "2/3", "1", "1")?;
    let first_common_cycles_exact = case("straight-straight")?
        .first_common_cycle_ticks
        .as_deref()
        == Some("960")
        && case("dotted-straight")?.first_common_cycle_ticks.as_deref() == Some("1440")
        && case("triplet-straight")?
            .first_common_cycle_ticks
            .as_deref()
            == Some("1920")
        && case("dotted-triplet")?.first_common_cycle_ticks.as_deref() == Some("5760")
        && case("equal-triplet")?.first_common_cycle_ticks.as_deref() == Some("640");
    let straight_dotted_triplet_covered = reduced_ratios_exact;
    let orientation_explicit = case("reversed-orientation")?.ratio_text.as_deref() == Some("1:2")
        && case("reversed-orientation")?
            .first_common_cycle_beats
            .as_deref()
            == Some("1")
        && case("reversed-orientation")?.cycles_a.as_deref() == Some("2")
        && case("reversed-orientation")?.cycles_b.as_deref() == Some("1");
    let fine_multiplier_included_exact = {
        let fine = case("fine-included-exact")?;
        let binary = case("fine-binary-exact")?;
        fine.state == Some(LfoSyncRatioState::Available)
            && fine.effective_period_ticks_a.as_deref() == Some("640")
            && fine.effective_period_ticks_b.as_deref() == Some("480")
            && fine.ratio_text.as_deref() == Some("4:3")
            && fine.first_common_cycle_beats.as_deref() == Some("2")
            && fine.cycles_a.as_deref() == Some("3")
            && fine.cycles_b.as_deref() == Some("4")
            && binary.state == Some(LfoSyncRatioState::Available)
            && binary.effective_period_ticks_a.as_deref()
                == Some("720575940379279360/825659931684591")
            && binary.effective_period_ticks_b.as_deref() == Some("480")
            && binary.ratio_text.as_deref() == Some("4503599627370496:2476979795053773")
            && binary.first_common_cycle_ticks.as_deref() == Some("2161727821137838080")
            && binary.first_common_cycle_beats.as_deref() == Some("2251799813685248")
            && binary.cycles_a.as_deref() == Some("2476979795053773")
            && binary.cycles_b.as_deref() == Some("4503599627370496")
    };
    let not_applicable = |id: &str, text: &str| {
        case(id).map(|case| {
            case.state == Some(LfoSyncRatioState::NotApplicable)
                && case.ratio_text.is_none()
                && case
                    .state_reason
                    .as_deref()
                    .is_some_and(|reason| reason.contains(text))
                && case
                    .accessibility_text
                    .as_deref()
                    .is_some_and(|accessibility| accessibility.contains("read-only"))
        })
    };
    let free_modes_not_applicable = not_applicable("free-first-not-applicable", "free-running")?
        && not_applicable("free-second-not-applicable", "free-running")?;
    let rate_pattern_not_applicable = not_applicable(
        "rate-pattern-not-applicable",
        "rate pattern owns step timing",
    )?;
    let unavailable_tempo_remains_tempo_independent = {
        let tempo = case("tempo-unavailable")?;
        tempo.state == Some(LfoSyncRatioState::Available)
            && tempo.tempo_supplied == Some(false)
            && tempo.tempo_independent == Some(true)
            && tempo.ratio_text.as_deref() == Some("2:1")
            && tempo.accessibility_text.as_deref().is_some_and(|text| {
                text.contains("Host tempo is unavailable") && text.contains("does not need it")
            })
    };
    let invalid_inputs_rejected = case("invalid-tempo-rejected")?
        .error
        .as_deref()
        .is_some_and(|error| error.contains("20..=999 BPM"))
        && case("invalid-division-rejected")?
            .error
            .as_deref()
            .is_some_and(|error| error.contains("division 1/3 is unavailable"))
        && case("same-lfo-rejected")?
            .error
            .as_deref()
            .is_some_and(|error| error.contains("two distinct LFOs"));
    let views_nonmutating = cases.iter().all(|case| case.view_nonmutating);
    let accessibility_explicit = cases
        .iter()
        .filter(|case| case.state.is_some())
        .all(|case| {
            case.accessibility_text
                .as_deref()
                .is_some_and(|text| text.contains("does not modify the patch"))
        });
    let evidence = LfoSyncRatioVectorEvidence {
        case_count: cases.len(),
        cases_exact,
        reduced_ratios_exact,
        first_common_cycles_exact,
        straight_dotted_triplet_covered,
        orientation_explicit,
        fine_multiplier_included_exact,
        free_modes_not_applicable,
        rate_pattern_not_applicable,
        unavailable_tempo_remains_tempo_independent,
        invalid_inputs_rejected,
        views_nonmutating,
        accessibility_explicit,
        contract: "synchronized pair ratios are exact effective-period ratios ordered first LFO to second LFO, include canonical fine through exact binary rational arithmetic, reduce by exact greatest common divisor, expose the first shared cycle in canonical ticks and beats with exact cycle counts, remain tempo independent when host tempo is unavailable, reject invalid supplied tempo or divisions, treat free-running and rate-pattern-owned LFOs as not applicable rather than inventing a grid relationship, and never mutate the patch",
        cases: std::mem::take(&mut cases),
    };
    if !evidence.cases_exact
        || !evidence.reduced_ratios_exact
        || !evidence.first_common_cycles_exact
        || !evidence.straight_dotted_triplet_covered
        || !evidence.orientation_explicit
        || !evidence.fine_multiplier_included_exact
        || !evidence.free_modes_not_applicable
        || !evidence.rate_pattern_not_applicable
        || !evidence.unavailable_tempo_remains_tempo_independent
        || !evidence.invalid_inputs_rejected
        || !evidence.views_nonmutating
        || !evidence.accessibility_explicit
    {
        return Err(format!(
            "LFO synchronized ratio vector mismatch: {evidence:?}"
        ));
    }
    Ok(evidence)
}

/// One exact synchronized-phase-pair vector. The serializable view fields are
/// flattened so hosts can compare exact rational phase and boundary evidence
/// without reparsing accessibility text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncPhasePairVectorCase {
    pub id: &'static str,
    pub project_tick: i64,
    pub bpm: Option<f64>,
    pub state: Option<super::lfo::LfoSyncPhasePairState>,
    pub negative_pickup: Option<bool>,
    pub division_a: Option<String>,
    pub division_b: Option<String>,
    pub fine_a: Option<f64>,
    pub fine_b: Option<f64>,
    pub fine_disclosed: Option<bool>,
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
    pub tempo_supplied: Option<bool>,
    pub text: Option<String>,
    pub state_reason: Option<String>,
    pub accessibility_text: Option<String>,
    pub error: Option<String>,
    pub view_nonmutating: bool,
}

impl LfoSyncPhasePairVectorCase {
    fn from_view(
        id: &'static str,
        bpm: Option<f64>,
        view: super::lfo::LfoSyncPhasePairView,
        view_nonmutating: bool,
    ) -> Self {
        Self {
            id,
            project_tick: view.project_tick,
            bpm,
            state: Some(view.state),
            negative_pickup: Some(view.negative_pickup),
            division_a: view.division_a,
            division_b: view.division_b,
            fine_a: view.fine_a,
            fine_b: view.fine_b,
            fine_disclosed: Some(view.fine_disclosed),
            effective_period_ticks_a: view.effective_period_ticks_a,
            effective_period_ticks_b: view.effective_period_ticks_b,
            phase_ticks_a: view.phase_ticks_a,
            phase_ticks_b: view.phase_ticks_b,
            phase_fraction_a: view.phase_fraction_a,
            phase_fraction_b: view.phase_fraction_b,
            common_cycle_ticks: view.common_cycle_ticks,
            distance_ticks: view.distance_ticks,
            distance_beats: view.distance_beats,
            at_boundary: view.at_boundary,
            tempo_supplied: Some(view.tempo_supplied),
            text: Some(view.text),
            state_reason: view.state_reason,
            accessibility_text: Some(view.accessibility_text),
            error: None,
            view_nonmutating,
        }
    }

    fn rejected(id: &'static str, project_tick: i64, bpm: Option<f64>, error: String) -> Self {
        Self {
            id,
            project_tick,
            bpm,
            state: None,
            negative_pickup: None,
            division_a: None,
            division_b: None,
            fine_a: None,
            fine_b: None,
            fine_disclosed: None,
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
            tempo_supplied: None,
            text: None,
            state_reason: None,
            accessibility_text: None,
            error: Some(error),
            view_nonmutating: true,
        }
    }
}

/// Machine-readable evidence for exact synchronized-LFO transport phase pairs.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncPhasePairVectorEvidence {
    pub case_count: usize,
    pub cases_exact: bool,
    pub phase_fractions_exact: bool,
    pub boundary_alignment_exact: bool,
    pub negative_pickup_exact: bool,
    pub long_timeline_exact: bool,
    pub fine_disclosure_exact: bool,
    pub free_and_pattern_not_applicable: bool,
    pub unavailable_tempo_remains_tempo_independent: bool,
    pub invalid_inputs_rejected: bool,
    pub views_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub cases: Vec<LfoSyncPhasePairVectorCase>,
}

#[allow(clippy::too_many_arguments)]
fn lfo_sync_phase_pair_case(
    target: Target,
    id: &'static str,
    division_a: &'static str,
    division_b: &'static str,
    fine_a: Option<f64>,
    project_tick: i64,
    bpm: Option<f64>,
    mode: &'static str,
) -> Result<LfoSyncPhasePairVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    match mode {
        "fixed" => {
            draft.set("lfo1.sync", json!(division_a))?;
            draft.set("lfo2.sync", json!(division_b))?;
        }
        "free-first" => {
            draft.set("lfo1.sync", json!("free"))?;
            draft.set("lfo2.sync", json!(division_b))?;
        }
        "pattern-first" => {
            draft.set("lfo1.sync", json!(division_a))?;
            draft.set("lfo2.sync", json!(division_b))?;
            draft.pattern(
                "lfo1.pattern",
                Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":division_a}]})),
            )?;
        }
        _ => {
            return Err(format!(
                "unknown synchronized phase pair vector mode {mode}"
            ));
        }
    }
    if let Some(fine) = fine_a {
        draft.set_plain("lfo1.fine", fine)?;
    }
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    match super::lfo::lfo_sync_phase_pair_view(
        &draft,
        1,
        2,
        project_tick,
        bpm,
        super::control::LogicalRect::new(0., 0., 300., 18.),
    ) {
        Ok(view) => {
            let nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
            Ok(LfoSyncPhasePairVectorCase::from_view(
                id,
                bpm,
                view,
                nonmutating,
            ))
        }
        Err(error) => {
            let nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
            let mut case = LfoSyncPhasePairVectorCase::rejected(id, project_tick, bpm, error);
            case.view_nonmutating = nonmutating;
            Ok(case)
        }
    }
}

fn validate_lfo_sync_phase_pair_vectors(
    target: Target,
) -> Result<LfoSyncPhasePairVectorEvidence, String> {
    let fixed = |id, project_tick, bpm| {
        lfo_sync_phase_pair_case(target, id, "1/4", "1/8", None, project_tick, bpm, "fixed")
    };
    let mut cases = vec![
        fixed("quarter-eighth-mid", 240, Some(120.))?,
        fixed("negative-pickup", -240, Some(120.))?,
        fixed("aligned-at-origin", 0, Some(120.))?,
        fixed("aligned-at-common-cycle", 960, Some(120.))?,
        fixed("long-timeline", 4_000_000_000_000, Some(120.))?,
        lfo_sync_phase_pair_case(
            target,
            "fine-disclosure",
            "1/4",
            "1/8",
            Some(1.5),
            240,
            Some(120.),
            "fixed",
        )?,
        lfo_sync_phase_pair_case(
            target,
            "fine-binary-exact",
            "1/4",
            "1/8",
            Some(1.1),
            240,
            Some(120.),
            "fixed",
        )?,
        fixed("tempo-unavailable", 240, None)?,
        lfo_sync_phase_pair_case(
            target,
            "free-first-not-applicable",
            "1/4",
            "1/8",
            None,
            240,
            Some(120.),
            "free-first",
        )?,
        lfo_sync_phase_pair_case(
            target,
            "rate-pattern-not-applicable",
            "1/4",
            "1/8",
            None,
            240,
            Some(120.),
            "pattern-first",
        )?,
        fixed("invalid-tempo-rejected", 240, Some(19.))?,
    ];
    cases.push({
        let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
        draft.set("lfo1.sync", json!("1/4"))?;
        draft.set("lfo2.sync", json!("1/8"))?;
        match super::lfo::lfo_sync_phase_pair_view(
            &draft,
            1,
            1,
            240,
            Some(120.),
            super::control::LogicalRect::new(0., 0., 300., 18.),
        ) {
            Ok(view) => {
                LfoSyncPhasePairVectorCase::from_view("same-lfo-rejected", Some(120.), view, true)
            }
            Err(error) => {
                LfoSyncPhasePairVectorCase::rejected("same-lfo-rejected", 240, Some(120.), error)
            }
        }
    });
    let expected_ids = [
        "quarter-eighth-mid",
        "negative-pickup",
        "aligned-at-origin",
        "aligned-at-common-cycle",
        "long-timeline",
        "fine-disclosure",
        "fine-binary-exact",
        "tempo-unavailable",
        "free-first-not-applicable",
        "rate-pattern-not-applicable",
        "invalid-tempo-rejected",
        "same-lfo-rejected",
    ];
    let cases_exact = cases.len() == expected_ids.len()
        && cases
            .iter()
            .zip(expected_ids)
            .all(|(case, expected)| case.id == expected);
    let case = |id: &str| {
        cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("missing synchronized phase pair vector case {id}"))
    };
    let base = case("quarter-eighth-mid")?;
    let negative = case("negative-pickup")?;
    let origin = case("aligned-at-origin")?;
    let common_case = case("aligned-at-common-cycle")?;
    let long = case("long-timeline")?;
    let fine = case("fine-disclosure")?;
    let binary = case("fine-binary-exact")?;
    let no_tempo = case("tempo-unavailable")?;
    let phase_fractions_exact = base.state == Some(super::lfo::LfoSyncPhasePairState::Available)
        && base.phase_fraction_a.as_deref() == Some("1/4")
        && base.phase_fraction_b.as_deref() == Some("1/2")
        && base.phase_ticks_a.as_deref() == Some("240")
        && base.phase_ticks_b.as_deref() == Some("240")
        && base.effective_period_ticks_a.as_deref() == Some("960")
        && base.effective_period_ticks_b.as_deref() == Some("480")
        && base.distance_ticks.as_deref() == Some("720")
        && base.distance_beats.as_deref() == Some("3/4")
        && base.at_boundary == Some(false)
        && base.common_cycle_ticks.as_deref() == Some("960");
    let negative_pickup_exact = negative.negative_pickup == Some(true)
        && negative.phase_fraction_a.as_deref() == Some("3/4")
        && negative.phase_fraction_b.as_deref() == Some("1/2")
        && negative.phase_ticks_a.as_deref() == Some("720")
        && negative.distance_ticks.as_deref() == Some("240")
        && negative.distance_beats.as_deref() == Some("1/4")
        && negative
            .accessibility_text
            .as_deref()
            .is_some_and(|text| text.contains("pickup position"));
    let boundary_alignment_exact = origin.phase_fraction_a.as_deref() == Some("0")
        && origin.phase_fraction_b.as_deref() == Some("0")
        && origin.distance_ticks.as_deref() == Some("0")
        && origin.at_boundary == Some(true)
        && origin
            .accessibility_text
            .as_deref()
            .is_some_and(|text| text.contains("exactly aligned"))
        && common_case.phase_fraction_a.as_deref() == Some("0")
        && common_case.at_boundary == Some(true);
    let long_timeline_exact = long.project_tick == 4_000_000_000_000
        && long.phase_fraction_a.as_deref() == Some("2/3")
        && long.phase_fraction_b.as_deref() == Some("1/3")
        && long.phase_ticks_a.as_deref() == Some("640")
        && long.phase_ticks_b.as_deref() == Some("160")
        && long.distance_ticks.as_deref() == Some("320")
        && long.distance_beats.as_deref() == Some("1/3");
    // Canonical scalar wires are normalized, so a musician-entered fine of
    // exactly 1.5 round-trips to 1.5000000000000002 in the actual patch
    // state; the exact arithmetic below is pinned against that honest wire
    // value rather than the intended decimal.
    let fine_disclosure_exact = fine.fine_disclosed == Some(true)
        && fine.effective_period_ticks_a.as_deref() == Some("864691128455135232/1351079888211149")
        && fine.phase_fraction_a.as_deref() == Some("6755399441055745/18014398509481984")
        && fine.phase_ticks_a.as_deref() == Some("240")
        && fine.common_cycle_ticks.as_deref() == Some("4323455642275676160")
        && fine.distance_ticks.as_deref() == Some("4323455642275675920")
        && fine.distance_beats.as_deref() == Some("18014398509481983/4")
        && fine
            .text
            .as_deref()
            .is_some_and(|text| text.contains("fine ×1.50"))
        && fine
            .accessibility_text
            .as_deref()
            .is_some_and(|text| text.contains("fine multiplier 1.50"))
        && binary.fine_disclosed == Some(true)
        && binary.effective_period_ticks_a.as_deref() == Some("720575940379279360/825659931684591")
        && binary.phase_fraction_a.as_deref() == Some("2476979795053773/9007199254740992")
        && binary.phase_ticks_a.as_deref() == Some("240")
        && binary.common_cycle_ticks.as_deref() == Some("2161727821137838080")
        && binary.distance_ticks.as_deref() == Some("2161727821137837840")
        && case("quarter-eighth-mid")?.fine_disclosed == Some(false);
    let free_and_pattern_not_applicable = case("free-first-not-applicable")?.state
        == Some(super::lfo::LfoSyncPhasePairState::NotApplicable)
        && case("free-first-not-applicable")?
            .state_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("free-running"))
        && case("rate-pattern-not-applicable")?.state
            == Some(super::lfo::LfoSyncPhasePairState::NotApplicable)
        && case("rate-pattern-not-applicable")?
            .state_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("rate pattern"));
    let unavailable_tempo_remains_tempo_independent = no_tempo.state
        == Some(super::lfo::LfoSyncPhasePairState::Available)
        && no_tempo.tempo_supplied == Some(false)
        && no_tempo.phase_fraction_a.as_deref() == Some("1/4");
    let invalid_inputs_rejected = case("invalid-tempo-rejected")?
        .error
        .as_deref()
        .is_some_and(|error| error.contains("tempo"))
        && case("same-lfo-rejected")?
            .error
            .as_deref()
            .is_some_and(|error| error.contains("distinct"));
    let views_nonmutating = cases.iter().all(|case| case.view_nonmutating);
    let accessibility_explicit = cases
        .iter()
        .filter(|case| case.state == Some(super::lfo::LfoSyncPhasePairState::Available))
        .all(|case| {
            case.accessibility_text.as_deref().is_some_and(|text| {
                text.contains("read-only")
                    && text
                        .contains("per-note phase performance parameters are not transport state")
            })
        });
    Ok(LfoSyncPhasePairVectorEvidence {
        case_count: cases.len(),
        cases_exact,
        phase_fractions_exact,
        boundary_alignment_exact,
        negative_pickup_exact,
        long_timeline_exact,
        fine_disclosure_exact,
        free_and_pattern_not_applicable,
        unavailable_tempo_remains_tempo_independent,
        invalid_inputs_rejected,
        views_nonmutating,
        accessibility_explicit,
        contract: "synchronized pair phases are exact effective-cycle fractions at one project tick derived from the shared transport grid origin with Euclidean wrapping for negative pickup positions, include canonical fine through exact binary rational arithmetic with explicit multiplier disclosure, report the inclusive exact distance to the next simultaneous cycle boundary (zero when aligned), remain tempo independent, exclude per-note phase performance parameters, make free-running and rate-pattern-owned LFOs explicitly not applicable, and never mutate the patch",
        cases,
    })
}

/// One exact synchronized-division-fit vector. The full serializable view is
/// retained so consumers can compare canonical wires, exact rational fields,
/// concise text and accessibility text without reconstructing them.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitVectorCase {
    pub id: &'static str,
    pub requested_cycles: u64,
    pub span_beats_numerator: u64,
    pub span_beats_denominator: u64,
    pub view: Option<LfoSyncFitView>,
    pub error: Option<String>,
    pub view_nonmutating: bool,
}

/// Machine-readable evidence for exact synchronized-division fitting.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitVectorEvidence {
    pub case_count: usize,
    pub cases_exact: bool,
    pub exact_matches_exact: bool,
    pub straight_dotted_triplet_covered: bool,
    pub no_match_explicit: bool,
    pub adjacent_alternatives_exact: bool,
    pub fractional_spans_exact: bool,
    pub boundaries_explicit: bool,
    pub invalid_inputs_rejected: bool,
    pub views_nonmutating: bool,
    pub wires_exposed_without_application: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub cases: Vec<LfoSyncFitVectorCase>,
}

fn lfo_sync_fit_case(
    target: Target,
    id: &'static str,
    requested_cycles: u64,
    span_beats_numerator: u64,
    span_beats_denominator: u64,
) -> Result<LfoSyncFitVectorCase, String> {
    let draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let result = lfo_sync_fit_view(
        requested_cycles,
        span_beats_numerator,
        span_beats_denominator,
        LogicalRect::new(0., 0., 300., 18.),
    );
    let view_nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
    let (view, error) = match result {
        Ok(view) => (Some(view), None),
        Err(error) => (None, Some(error)),
    };
    Ok(LfoSyncFitVectorCase {
        id,
        requested_cycles,
        span_beats_numerator,
        span_beats_denominator,
        view,
        error,
        view_nonmutating,
    })
}

fn lfo_sync_fit_vector_case<'a>(
    cases: &'a [LfoSyncFitVectorCase],
    id: &str,
) -> Result<&'a LfoSyncFitVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing synchronized division fit vector case {id}"))
}

fn lfo_sync_fit_vector_view<'a>(
    cases: &'a [LfoSyncFitVectorCase],
    id: &str,
) -> Result<&'a LfoSyncFitView, String> {
    lfo_sync_fit_vector_case(cases, id)?
        .view
        .as_ref()
        .ok_or_else(|| format!("synchronized division fit vector case {id} rejected unexpectedly"))
}

fn validate_lfo_sync_fit_vectors(target: Target) -> Result<LfoSyncFitVectorEvidence, String> {
    let mut cases = vec![
        lfo_sync_fit_case(target, "exact-quarter-4-in-1", 4, 1, 1)?,
        lfo_sync_fit_case(target, "exact-halfbeat-triplet", 3, 1, 2)?,
        lfo_sync_fit_case(target, "exact-fastest-boundary", 24, 1, 1)?,
        lfo_sync_fit_case(target, "exact-slowest-boundary", 1, 6, 1)?,
        lfo_sync_fit_case(target, "no-match-between-5-in-1", 5, 1, 1)?,
        lfo_sync_fit_case(target, "no-match-noninteger-7-in-1", 7, 1, 1)?,
        lfo_sync_fit_case(target, "no-match-fractional-span", 5, 3, 2)?,
        lfo_sync_fit_case(target, "no-match-too-fast", 32, 1, 1)?,
        lfo_sync_fit_case(target, "no-match-too-slow", 1, 8, 1)?,
        lfo_sync_fit_case(target, "invalid-zero-cycles", 0, 1, 1)?,
        lfo_sync_fit_case(target, "invalid-zero-span", 4, 0, 1)?,
        lfo_sync_fit_case(target, "invalid-zero-denominator", 4, 1, 0)?,
    ];
    let expected_ids = [
        "exact-quarter-4-in-1",
        "exact-halfbeat-triplet",
        "exact-fastest-boundary",
        "exact-slowest-boundary",
        "no-match-between-5-in-1",
        "no-match-noninteger-7-in-1",
        "no-match-fractional-span",
        "no-match-too-fast",
        "no-match-too-slow",
        "invalid-zero-cycles",
        "invalid-zero-span",
        "invalid-zero-denominator",
    ];
    let cases_exact = cases.len() == expected_ids.len()
        && cases
            .iter()
            .zip(expected_ids)
            .all(|(case, expected)| case.id == expected);
    let exact_case = |id: &str, division: &str, required_ticks: &str, cycles: &str| {
        lfo_sync_fit_vector_view(&cases, id).map(|view| {
            view.state == LfoSyncFitState::Exact
                && view.no_match_reason.is_none()
                && view.required_period_ticks_text == required_ticks
                && view.exact.as_ref().is_some_and(|exact| {
                    exact.division == division
                        && exact.ticks.to_string() == required_ticks
                        && exact.cycles_in_span_text == cycles
                        && exact.wire.as_str() == Some(division)
                })
        })
    };
    let exact_matches_exact = exact_case("exact-quarter-4-in-1", "1/16", "240", "4")?
        && exact_case("exact-halfbeat-triplet", "1/16T", "160", "3")?
        && exact_case("exact-fastest-boundary", "1/64T", "40", "24")?
        && exact_case("exact-slowest-boundary", "1/1D", "5760", "1")?;
    let straight_dotted_triplet_covered = exact_matches_exact;
    let no_match_explicit = [
        "no-match-between-5-in-1",
        "no-match-noninteger-7-in-1",
        "no-match-fractional-span",
        "no-match-too-fast",
        "no-match-too-slow",
    ]
    .into_iter()
    .map(|id| lfo_sync_fit_vector_view(&cases, id))
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .all(|view| {
        view.state == LfoSyncFitState::NoMatch
            && view.exact.is_none()
            && view.no_match_reason.as_deref().is_some_and(|reason| {
                reason.contains("required period")
                    && reason.contains("canonical synchronized division")
            })
            && view.text.starts_with("no exact sync fit")
    });
    let between = lfo_sync_fit_vector_view(&cases, "no-match-between-5-in-1")?;
    let noninteger = lfo_sync_fit_vector_view(&cases, "no-match-noninteger-7-in-1")?;
    let fractional = lfo_sync_fit_vector_view(&cases, "no-match-fractional-span")?;
    let adjacent_alternatives_exact =
        between.shorter_faster.as_ref().is_some_and(|division| {
            division.division == "1/32D"
                && division.ticks == 180
                && division.cycles_in_span_text == "16/3"
                && division.wire.as_str() == Some("1/32D")
        }) && between.longer_slower.as_ref().is_some_and(|division| {
            division.division == "1/16"
                && division.ticks == 240
                && division.cycles_in_span_text == "4"
                && division.wire.as_str() == Some("1/16")
        }) && noninteger.required_period_ticks_text == "960/7"
            && noninteger.shorter_faster.as_ref().is_some_and(|division| {
                division.division == "1/32" && division.cycles_in_span_text == "8"
            })
            && noninteger.longer_slower.as_ref().is_some_and(|division| {
                division.division == "1/16T" && division.cycles_in_span_text == "6"
            })
            && fractional.required_period_ticks_text == "288"
            && fractional.shorter_faster.as_ref().is_some_and(|division| {
                division.division == "1/16" && division.cycles_in_span_text == "6"
            })
            && fractional.longer_slower.as_ref().is_some_and(|division| {
                division.division == "1/8T" && division.cycles_in_span_text == "9/2"
            });
    let fractional_spans_exact =
        lfo_sync_fit_vector_view(&cases, "exact-halfbeat-triplet")?.span_beats_text == "1/2"
            && fractional.span_beats_text == "3/2"
            && fractional.span_ticks_text == "1440";
    let too_fast = lfo_sync_fit_vector_view(&cases, "no-match-too-fast")?;
    let too_slow = lfo_sync_fit_vector_view(&cases, "no-match-too-slow")?;
    let boundaries_explicit = too_fast.shorter_faster.is_none()
        && too_fast.longer_slower.as_ref().is_some_and(|division| {
            division.division == "1/64T" && division.cycles_in_span_text == "24"
        })
        && too_fast
            .no_match_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("shorter than every canonical"))
        && too_slow.longer_slower.is_none()
        && too_slow.shorter_faster.as_ref().is_some_and(|division| {
            division.division == "1/1D" && division.cycles_in_span_text == "4/3"
        })
        && too_slow
            .no_match_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("longer than every canonical"));
    let invalid_inputs_rejected = lfo_sync_fit_vector_case(&cases, "invalid-zero-cycles")?
        .error
        .as_deref()
        .is_some_and(|error| error.contains("cycle count must be positive"))
        && lfo_sync_fit_vector_case(&cases, "invalid-zero-span")?
            .error
            .as_deref()
            .is_some_and(|error| error.contains("beat span must be positive"))
        && lfo_sync_fit_vector_case(&cases, "invalid-zero-denominator")?
            .error
            .as_deref()
            .is_some_and(|error| error.contains("denominator must be positive"));
    let views_nonmutating = cases.iter().all(|case| case.view_nonmutating);
    let wires_exposed_without_application =
        cases
            .iter()
            .filter_map(|case| case.view.as_ref())
            .all(|view| {
                view.application_policy.contains("read-only")
                    && view
                        .application_policy
                        .contains("no exact or adjacent division is applied")
                    && view
                        .exact
                        .iter()
                        .chain(view.shorter_faster.iter())
                        .chain(view.longer_slower.iter())
                        .all(|division| division.wire.as_str() == Some(division.division.as_str()))
            });
    let accessibility_explicit = cases
        .iter()
        .filter_map(|case| case.view.as_ref())
        .all(|view| {
            view.accessibility_text.contains("tempo independent")
                && if view.state == LfoSyncFitState::Exact {
                    view.accessibility_text.contains("does not apply")
                } else {
                    view.accessibility_text.contains("No division is applied")
                }
                && view.accessibility_text.contains("patch")
        });
    let evidence = LfoSyncFitVectorEvidence {
        case_count: cases.len(),
        cases_exact,
        exact_matches_exact,
        straight_dotted_triplet_covered,
        no_match_explicit,
        adjacent_alternatives_exact,
        fractional_spans_exact,
        boundaries_explicit,
        invalid_inputs_rejected,
        views_nonmutating,
        wires_exposed_without_application,
        accessibility_explicit,
        contract: "synchronized division fitting derives exact canonical division periods from a positive requested cycle count and positive rational beat span on the 960-PPQ grid, exposes exact rational required periods and resulting cycle counts as decimal strings, returns explicit no-match with nearest shorter/faster and longer/slower adjacent canonical divisions at table boundaries or between choices, rejects invalid inputs, exposes canonical wires only for later explicit host activation, is tempo independent and never applies a division or mutates the patch",
        cases: std::mem::take(&mut cases),
    };
    if !evidence.cases_exact
        || !evidence.exact_matches_exact
        || !evidence.straight_dotted_triplet_covered
        || !evidence.no_match_explicit
        || !evidence.adjacent_alternatives_exact
        || !evidence.fractional_spans_exact
        || !evidence.boundaries_explicit
        || !evidence.invalid_inputs_rejected
        || !evidence.views_nonmutating
        || !evidence.wires_exposed_without_application
        || !evidence.accessibility_explicit
    {
        return Err(format!(
            "LFO synchronized division fit vector mismatch: {evidence:?}"
        ));
    }
    Ok(evidence)
}

/// One read-only paired common-span vector. The complete serializable view is
/// retained so hosts can compare exact spans, assignments and alternatives.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncSpanPairVectorCase {
    pub id: &'static str,
    pub request: LfoSyncFitPairRequest,
    pub view: Option<super::lfo::LfoSyncSpanPairView>,
    pub error: Option<String>,
    pub view_nonmutating: bool,
}

fn lfo_sync_span_pair_case(
    target: Target,
    id: &'static str,
    request: LfoSyncFitPairRequest,
) -> Result<LfoSyncSpanPairVectorCase, String> {
    let draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let result = lfo_sync_span_pair_view(request, LogicalRect::new(0., 0., 320., 36.));
    let view_nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
    let (view, error) = match result {
        Ok(view) => (Some(view), None),
        Err(error) => (None, Some(error)),
    };
    Ok(LfoSyncSpanPairVectorCase {
        id,
        request,
        view,
        error,
        view_nonmutating,
    })
}

fn lfo_sync_span_pair_vector_case<'a>(
    cases: &'a [LfoSyncSpanPairVectorCase],
    id: &str,
) -> Result<&'a LfoSyncSpanPairVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing synchronized span pair vector case {id}"))
}

fn lfo_sync_span_pair_vector_view<'a>(
    cases: &'a [LfoSyncSpanPairVectorCase],
    id: &str,
) -> Result<&'a super::lfo::LfoSyncSpanPairView, String> {
    lfo_sync_span_pair_vector_case(cases, id)?
        .view
        .as_ref()
        .ok_or_else(|| format!("synchronized span pair vector case {id} rejected unexpectedly"))
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncSpanPairVectorEvidence {
    pub case_count: usize,
    pub cases_exact: bool,
    pub all_common_spans_exact: bool,
    pub exact_span_explicit: bool,
    pub equal_count_all_divisions_exact: bool,
    pub fractional_exact_span_exact: bool,
    pub unavailable_neighbors_exact: bool,
    pub fractional_unavailable_neighbors_exact: bool,
    pub span_boundaries_explicit: bool,
    pub no_common_explicit: bool,
    pub large_counts_exact: bool,
    pub invalid_inputs_rejected: bool,
    pub views_nonmutating: bool,
    pub no_lfo_mutation: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub cases: Vec<LfoSyncSpanPairVectorCase>,
}

fn span_pair_assignment_exact(
    view: &super::lfo::LfoSyncSpanPairView,
    span: &super::lfo::LfoSyncSpanPairSpanView,
) -> bool {
    let Ok(span_ticks) = span.span_ticks.parse::<u128>() else {
        return false;
    };
    let cycles_a = view.requested_cycles_a.parse::<u128>().unwrap_or_default();
    let cycles_b = view.requested_cycles_b.parse::<u128>().unwrap_or_default();
    !span.assignments.is_empty()
        && span.assignments.iter().all(|assignment| {
            assignment.wire_a.as_str() == Some(assignment.division_a.as_str())
                && assignment.wire_b.as_str() == Some(assignment.division_b.as_str())
                && cycles_a * assignment.ticks_a as u128 == span_ticks
                && cycles_b * assignment.ticks_b as u128 == span_ticks
        })
}

fn validate_lfo_sync_span_pair_vectors(
    target: Target,
) -> Result<LfoSyncSpanPairVectorEvidence, String> {
    let large_cycles = u64::MAX - 3;
    let large_span_beats = large_cycles / 4;
    let cases = vec![
        lfo_sync_span_pair_case(
            target,
            "exact-basic-ratio",
            sync_fit_pair_request(1, 4, 2, 8, 1, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "exact-equal-counts",
            sync_fit_pair_request(1, 1, 2, 1, 1, 4),
        )?,
        lfo_sync_span_pair_case(
            target,
            "exact-fractional-span",
            sync_fit_pair_request(1, 3, 2, 6, 1, 2),
        )?,
        lfo_sync_span_pair_case(
            target,
            "unavailable-between",
            sync_fit_pair_request(1, 4, 2, 8, 7, 8),
        )?,
        lfo_sync_span_pair_case(
            target,
            "unavailable-fractional-between",
            sync_fit_pair_request(1, 3, 2, 6, 5, 8),
        )?,
        lfo_sync_span_pair_case(
            target,
            "unavailable-before-first",
            sync_fit_pair_request(1, 4, 2, 8, 1, 4),
        )?,
        lfo_sync_span_pair_case(
            target,
            "unavailable-after-last",
            sync_fit_pair_request(1, 4, 2, 8, 32, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "no-common-prime-ratio",
            sync_fit_pair_request(1, 1, 2, 5, 1, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "exact-large-counts",
            sync_fit_pair_request(3, large_cycles, 4, large_cycles, large_span_beats, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-zero-cycles-a",
            sync_fit_pair_request(1, 0, 2, 4, 1, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-zero-cycles-b",
            sync_fit_pair_request(1, 4, 2, 0, 1, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-zero-span",
            sync_fit_pair_request(1, 4, 2, 8, 0, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-zero-denominator",
            sync_fit_pair_request(1, 4, 2, 8, 1, 0),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-duplicate-lfo",
            sync_fit_pair_request(1, 4, 1, 8, 1, 1),
        )?,
        lfo_sync_span_pair_case(
            target,
            "invalid-lfo-index",
            sync_fit_pair_request(1, 4, 5, 8, 1, 1),
        )?,
    ];
    let expected_ids = [
        "exact-basic-ratio",
        "exact-equal-counts",
        "exact-fractional-span",
        "unavailable-between",
        "unavailable-fractional-between",
        "unavailable-before-first",
        "unavailable-after-last",
        "no-common-prime-ratio",
        "exact-large-counts",
        "invalid-zero-cycles-a",
        "invalid-zero-cycles-b",
        "invalid-zero-span",
        "invalid-zero-denominator",
        "invalid-duplicate-lfo",
        "invalid-lfo-index",
    ];
    let cases_exact = cases.len() == expected_ids.len()
        && cases
            .iter()
            .zip(expected_ids)
            .all(|(case, expected)| case.id == expected);
    let valid_views = cases
        .iter()
        .filter_map(|case| case.view.as_ref())
        .collect::<Vec<_>>();
    let all_common_spans_exact = valid_views.iter().all(|view| {
        view.common_span_count == view.common_spans.len()
            && view.common_spans.windows(2).all(|pair| {
                pair[0].span_ticks.parse::<u128>().unwrap_or(u128::MAX)
                    < pair[1].span_ticks.parse::<u128>().unwrap_or_default()
            })
            && view
                .common_spans
                .iter()
                .all(|span| span_pair_assignment_exact(view, span))
    });
    let basic = lfo_sync_span_pair_vector_view(&cases, "exact-basic-ratio")?;
    let basic_matching = basic
        .matching_span
        .as_ref()
        .ok_or("missing basic exact matching span")?;
    let exact_span_explicit = basic.state == LfoSyncSpanPairState::ExactSpan
        && basic.common_span_count == 18
        && basic.matching_span_index == Some(4)
        && basic_matching.span_ticks == "960"
        && basic_matching.span_beats_text == "1"
        && basic_matching.assignments.len() == 1
        && basic_matching.assignments[0].division_a == "1/16"
        && basic_matching.assignments[0].division_b == "1/32"
        && basic.smaller_span.is_none()
        && basic.larger_span.is_none()
        && basic.text.contains("exact common span");
    let equal = lfo_sync_span_pair_vector_view(&cases, "exact-equal-counts")?;
    let equal_matching = equal
        .matching_span
        .as_ref()
        .ok_or("missing equal-count matching span")?;
    let equal_count_all_divisions_exact = equal.state == LfoSyncSpanPairState::ExactSpan
        && equal.common_span_count == 21
        && equal_matching.span_ticks == "240"
        && equal_matching.assignments.len() == 1
        && equal_matching.assignments[0].division_a == "1/16"
        && equal_matching.assignments[0].division_b == "1/16"
        && equal.common_spans.iter().all(|span| {
            span.assignments.len() == 1
                && span.assignments[0].division_a == span.assignments[0].division_b
        });
    let fractional = lfo_sync_span_pair_vector_view(&cases, "exact-fractional-span")?;
    let fractional_matching = fractional
        .matching_span
        .as_ref()
        .ok_or("missing fractional matching span")?;
    let fractional_exact_span_exact = fractional.state == LfoSyncSpanPairState::ExactSpan
        && fractional.requested_span_beats_text == "1/2"
        && fractional_matching.span_ticks == "480"
        && fractional_matching.span_beats_text == "1/2"
        && fractional_matching.assignments[0].division_a == "1/16T"
        && fractional_matching.assignments[0].division_b == "1/32T";
    let between = lfo_sync_span_pair_vector_view(&cases, "unavailable-between")?;
    let between_smaller = between
        .smaller_span
        .as_ref()
        .ok_or("missing smaller common span")?;
    let between_larger = between
        .larger_span
        .as_ref()
        .ok_or("missing larger common span")?;
    let unavailable_neighbors_exact = between.state == LfoSyncSpanPairState::UnavailableSpan
        && between.matching_span.is_none()
        && between_smaller.span_ticks == "720"
        && between_smaller.span_beats_text == "3/4"
        && between_smaller.assignments[0].division_a == "1/32D"
        && between_smaller.assignments[0].division_b == "1/64D"
        && between_larger.span_ticks == "960"
        && between_larger.span_beats_text == "1"
        && between_larger.assignments[0].division_a == "1/16"
        && between_larger.assignments[0].division_b == "1/32";
    let fractional_between =
        lfo_sync_span_pair_vector_view(&cases, "unavailable-fractional-between")?;
    let fractional_unavailable_neighbors_exact = fractional_between.state
        == LfoSyncSpanPairState::UnavailableSpan
        && fractional_between
            .smaller_span
            .as_ref()
            .is_some_and(|span| span.span_ticks == "540" && span.span_beats_text == "9/16")
        && fractional_between
            .larger_span
            .as_ref()
            .is_some_and(|span| span.span_ticks == "720" && span.span_beats_text == "3/4");
    let before = lfo_sync_span_pair_vector_view(&cases, "unavailable-before-first")?;
    let after = lfo_sync_span_pair_vector_view(&cases, "unavailable-after-last")?;
    let span_boundaries_explicit = before.state == LfoSyncSpanPairState::UnavailableSpan
        && before.smaller_span.is_none()
        && before.larger_span.as_ref().is_some_and(|span| {
            span.span_ticks == "320"
                && span.span_beats_text == "1/3"
                && span.assignments[0].division_a == "1/32T"
                && span.assignments[0].division_b == "1/64T"
        })
        && after.state == LfoSyncSpanPairState::UnavailableSpan
        && after.larger_span.is_none()
        && after.smaller_span.as_ref().is_some_and(|span| {
            span.span_ticks == "23040"
                && span.span_beats_text == "24"
                && span.assignments[0].division_a == "1/1D"
                && span.assignments[0].division_b == "1/2D"
        });
    let no_common = lfo_sync_span_pair_vector_view(&cases, "no-common-prime-ratio")?;
    let no_common_explicit = no_common.state == LfoSyncSpanPairState::NoCommonSpan
        && no_common.common_span_count == 0
        && no_common.common_spans.is_empty()
        && no_common.matching_span.is_none()
        && no_common.smaller_span.is_none()
        && no_common.larger_span.is_none()
        && no_common.text == "no common exact span";
    let large = lfo_sync_span_pair_vector_view(&cases, "exact-large-counts")?;
    let large_matching = large
        .matching_span
        .as_ref()
        .ok_or("missing large-count matching span")?;
    let large_span_ticks = (u128::from(large_cycles) * 240).to_string();
    let large_counts_exact = large.state == LfoSyncSpanPairState::ExactSpan
        && large.common_span_count == 21
        && large.matching_span_index == Some(7)
        && large_matching.span_ticks == large_span_ticks
        && large_matching.assignments[0].division_a == "1/16"
        && large_matching.assignments[0].division_b == "1/16"
        && large.requested_span_beats_text == large_span_beats.to_string();
    let invalid_inputs_rejected = [
        ("invalid-zero-cycles-a", "cycle counts must be positive"),
        ("invalid-zero-cycles-b", "cycle counts must be positive"),
        ("invalid-zero-span", "beat span must be positive"),
        ("invalid-zero-denominator", "denominator must be positive"),
        ("invalid-duplicate-lfo", "two distinct LFOs"),
        ("invalid-lfo-index", "indices 1..=4"),
    ]
    .into_iter()
    .map(|(id, expected)| {
        lfo_sync_span_pair_vector_case(&cases, id).map(|case| {
            case.error
                .as_deref()
                .is_some_and(|error| error.contains(expected))
                && case.view.is_none()
        })
    })
    .collect::<Result<Vec<_>, String>>()?
    .into_iter()
    .all(|valid| valid);
    let views_nonmutating = cases.iter().all(|case| case.view_nonmutating);
    let no_lfo_mutation = valid_views.iter().all(|view| {
        view.application_policy.contains("read-only")
            && view.application_policy.contains("neither LFO")
            && view.tempo_independent
    });
    let accessibility_explicit = valid_views.iter().all(|view| {
        view.accessibility_text.contains("LFO")
            && view.accessibility_text.contains("read-only")
            && match view.state {
                LfoSyncSpanPairState::ExactSpan => {
                    view.accessibility_text.contains("Exact common beat span")
                }
                LfoSyncSpanPairState::UnavailableSpan => {
                    view.accessibility_text.contains("nearest")
                        && view.accessibility_text.contains("alternative")
                }
                LfoSyncSpanPairState::NoCommonSpan => view
                    .accessibility_text
                    .contains("No pair of canonical synchronized divisions"),
            }
    });
    let evidence = LfoSyncSpanPairVectorEvidence {
        case_count: cases.len(),
        cases_exact,
        all_common_spans_exact,
        exact_span_explicit,
        equal_count_all_divisions_exact,
        fractional_exact_span_exact,
        unavailable_neighbors_exact,
        fractional_unavailable_neighbors_exact,
        span_boundaries_explicit,
        no_common_explicit,
        large_counts_exact,
        invalid_inputs_rejected,
        views_nonmutating,
        no_lfo_mutation,
        accessibility_explicit,
        contract: "paired span derivation enumerates every exact common beat span over canonical base synchronized divisions on the 960-PPQ grid using exact integer/rational arithmetic, classifies the requested span as exact or unavailable, exposes nearest smaller/larger exact common-span alternatives without applying them, makes no-common and boundary states explicit, rejects invalid inputs, is tempo independent, read-only and never changes either LFO",
        cases,
    };
    if !evidence.cases_exact
        || !evidence.all_common_spans_exact
        || !evidence.exact_span_explicit
        || !evidence.equal_count_all_divisions_exact
        || !evidence.fractional_exact_span_exact
        || !evidence.unavailable_neighbors_exact
        || !evidence.fractional_unavailable_neighbors_exact
        || !evidence.span_boundaries_explicit
        || !evidence.no_common_explicit
        || !evidence.large_counts_exact
        || !evidence.invalid_inputs_rejected
        || !evidence.views_nonmutating
        || !evidence.no_lfo_mutation
        || !evidence.accessibility_explicit
    {
        return Err(format!(
            "LFO synchronized span pair vector mismatch: {evidence:?}"
        ));
    }
    Ok(evidence)
}

/// One capture-only paired synchronized-fit vector. The full serializable
/// preview is retained for exact consumer comparison.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairCaptureVectorCase {
    pub id: &'static str,
    pub request: LfoSyncFitPairRequest,
    pub preview: Option<LfoSyncFitPairPreview>,
    pub error: Option<String>,
    pub capture_nonmutating: bool,
    pub initial_commit_error: Option<String>,
}

fn sync_fit_pair_request(
    lfo_a: usize,
    requested_cycles_a: u64,
    lfo_b: usize,
    requested_cycles_b: u64,
    span_beats_numerator: u64,
    span_beats_denominator: u64,
) -> LfoSyncFitPairRequest {
    LfoSyncFitPairRequest {
        lfo_a,
        requested_cycles_a,
        lfo_b,
        requested_cycles_b,
        span_beats_numerator,
        span_beats_denominator,
    }
}

fn lfo_sync_fit_pair_capture_case(
    target: Target,
    id: &'static str,
    request: LfoSyncFitPairRequest,
) -> Result<LfoSyncFitPairCaptureVectorCase, String> {
    let draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let result =
        LfoSyncFitPairPreview::capture(&draft, request, LogicalRect::new(0., 0., 320., 36.));
    let capture_nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
    let (preview, error) = match result {
        Ok(preview) => (Some(preview), None),
        Err(error) => (None, Some(error)),
    };
    let initial_commit_error = preview
        .as_ref()
        .and_then(|preview| preview.commit_error(&draft));
    Ok(LfoSyncFitPairCaptureVectorCase {
        id,
        request,
        preview,
        error,
        capture_nonmutating,
        initial_commit_error,
    })
}

fn lfo_sync_fit_pair_capture_case_with_patch(
    target: Target,
    id: &'static str,
    request: LfoSyncFitPairRequest,
    initial_patch: Value,
) -> Result<LfoSyncFitPairCaptureVectorCase, String> {
    let draft = Draft::new(target, initial_patch)?;
    let before = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let result =
        LfoSyncFitPairPreview::capture(&draft, request, LogicalRect::new(0., 0., 320., 36.));
    let capture_nonmutating = draft.patch() == &before && draft.edit_revision() == before_revision;
    let (preview, error) = match result {
        Ok(preview) => (Some(preview), None),
        Err(error) => (None, Some(error)),
    };
    let initial_commit_error = preview
        .as_ref()
        .and_then(|preview| preview.commit_error(&draft));
    Ok(LfoSyncFitPairCaptureVectorCase {
        id,
        request,
        preview,
        error,
        capture_nonmutating,
        initial_commit_error,
    })
}

fn lfo_sync_fit_pair_capture_case_ref<'a>(
    cases: &'a [LfoSyncFitPairCaptureVectorCase],
    id: &str,
) -> Result<&'a LfoSyncFitPairCaptureVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing synchronized fit pair capture case {id}"))
}

fn lfo_sync_fit_pair_capture_preview<'a>(
    cases: &'a [LfoSyncFitPairCaptureVectorCase],
    id: &str,
) -> Result<&'a LfoSyncFitPairPreview, String> {
    lfo_sync_fit_pair_capture_case_ref(cases, id)?
        .preview
        .as_ref()
        .ok_or_else(|| format!("synchronized fit pair capture case {id} rejected unexpectedly"))
}

#[derive(Clone, Copy)]
enum SyncFitPairPrecommitEdit {
    None,
    SyncA,
    GlobalB,
    FineA,
    UnrelatedOscillator,
    PatternA,
}

/// One paired-fit commit vector. Patches are not embedded; exact mutation is
/// represented by revision/byte equality booleans, final canonical wires and
/// commit outcomes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairMutationVectorCase {
    pub id: &'static str,
    pub request: LfoSyncFitPairRequest,
    pub state: Option<LfoSyncFitPairState>,
    pub target_division_a: Option<String>,
    pub target_division_b: Option<String>,
    pub precommit_edit: &'static str,
    pub commit_changed: Option<bool>,
    pub commit_error: Option<String>,
    pub commit_nonmutating: bool,
    pub commit_single_revision: bool,
    pub final_sync_a: Option<Value>,
    pub final_sync_b: Option<Value>,
    pub partial_application_after_mutation: bool,
    pub second_commit_error: Option<String>,
    pub second_commit_nonmutating: Option<bool>,
}

fn lfo_sync_fit_pair_mutation_case(
    target: Target,
    id: &'static str,
    request: LfoSyncFitPairRequest,
    initial_patch: Value,
    precommit_edit: SyncFitPairPrecommitEdit,
) -> Result<LfoSyncFitPairMutationVectorCase, String> {
    let mut draft = Draft::new(target, initial_patch)?;
    let preview =
        LfoSyncFitPairPreview::capture(&draft, request, LogicalRect::new(0., 0., 320., 36.))?;
    let sync_key_a = format!("lfo{}.sync", request.lfo_a);
    let sync_key_b = format!("lfo{}.sync", request.lfo_b);
    let precommit_edit_name = match precommit_edit {
        SyncFitPairPrecommitEdit::None => "none",
        SyncFitPairPrecommitEdit::SyncA => {
            draft.set(&sync_key_a, json!("1/8"))?;
            "sync-a"
        }
        SyncFitPairPrecommitEdit::GlobalB => {
            draft.set(&format!("lfo{}.global", request.lfo_b), json!(true))?;
            "global-b"
        }
        SyncFitPairPrecommitEdit::FineA => {
            draft.set_plain(&format!("lfo{}.fine", request.lfo_a), 1.5)?;
            "fine-a"
        }
        SyncFitPairPrecommitEdit::UnrelatedOscillator => {
            draft.set("osc1.pos", json!(0.25))?;
            "unrelated-oscillator"
        }
        SyncFitPairPrecommitEdit::PatternA => {
            draft.pattern(
                &format!("lfo{}.pattern", request.lfo_a),
                Some(json!({"mode":"reset","steps":[{"length":"1/4","rate":"1/8"}]})),
            )?;
            "pattern-a"
        }
    };
    let before_patch = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let result = preview.commit(&mut draft);
    let after_patch = draft.patch().clone();
    let after_revision = draft.edit_revision();
    let (commit_changed, commit_error) = match result {
        Ok(changed) => (Some(changed), None),
        Err(error) => (None, Some(error)),
    };
    let commit_nonmutating = after_patch == before_patch && after_revision == before_revision;
    let commit_single_revision = after_revision == before_revision + 1;
    let final_sync_a = draft.value(&sync_key_a);
    let final_sync_b = draft.value(&sync_key_b);
    let partial_application_after_mutation = after_patch != before_patch
        && match (
            preview.target_sync_wire_a.as_ref(),
            preview.target_sync_wire_b.as_ref(),
            final_sync_a.as_ref(),
            final_sync_b.as_ref(),
        ) {
            (Some(target_a), Some(target_b), Some(final_a), Some(final_b)) => {
                (final_a == target_a) != (final_b == target_b)
            }
            _ => false,
        };
    let (second_commit_error, second_commit_nonmutating) = if commit_error.is_none() {
        let second_before_patch = draft.patch().clone();
        let second_before_revision = draft.edit_revision();
        let second = preview.commit(&mut draft);
        (
            second.err(),
            Some(
                draft.patch() == &second_before_patch
                    && draft.edit_revision() == second_before_revision,
            ),
        )
    } else {
        (None, None)
    };
    Ok(LfoSyncFitPairMutationVectorCase {
        id,
        request,
        state: Some(preview.state),
        target_division_a: preview
            .first
            .exact
            .as_ref()
            .map(|division| division.division.clone()),
        target_division_b: preview
            .second
            .exact
            .as_ref()
            .map(|division| division.division.clone()),
        precommit_edit: precommit_edit_name,
        commit_changed,
        commit_error,
        commit_nonmutating,
        commit_single_revision,
        final_sync_a,
        final_sync_b,
        partial_application_after_mutation,
        second_commit_error,
        second_commit_nonmutating,
    })
}

fn lfo_sync_fit_pair_mutation_case_ref<'a>(
    cases: &'a [LfoSyncFitPairMutationVectorCase],
    id: &str,
) -> Result<&'a LfoSyncFitPairMutationVectorCase, String> {
    cases
        .iter()
        .find(|case| case.id == id)
        .ok_or_else(|| format!("missing synchronized fit pair mutation case {id}"))
}

/// Machine-readable evidence for paired synchronized fitting and atomic
/// paired activation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoSyncFitPairVectorEvidence {
    pub capture_case_count: usize,
    pub capture_cases_exact: bool,
    pub exact_pairs_exact: bool,
    pub shortest_common_repeat_exact: bool,
    pub fractional_span_exact: bool,
    pub no_match_pair_explicit: bool,
    pub invalid_inputs_rejected: bool,
    pub captures_nonmutating: bool,
    pub mutation_case_count: usize,
    pub mutation_cases_exact: bool,
    pub atomic_commit_exact: bool,
    pub nonfirst_commit_exact: bool,
    pub commit_noop_exact: bool,
    pub stale_rechecks_exact: bool,
    pub unrelated_edit_not_stale: bool,
    pub incompatible_target_nonmutating: bool,
    pub partial_application_refused: bool,
    pub repeat_commit_stale_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub capture_cases: Vec<LfoSyncFitPairCaptureVectorCase>,
    pub mutation_cases: Vec<LfoSyncFitPairMutationVectorCase>,
}

fn validate_lfo_sync_fit_pair_vectors(
    target: Target,
) -> Result<LfoSyncFitPairVectorEvidence, String> {
    let mut capture_cases = vec![
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-exact-basic",
            sync_fit_pair_request(1, 4, 2, 8, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-exact-mixed-triplet",
            sync_fit_pair_request(1, 3, 2, 4, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-exact-nonfirst-pair",
            sync_fit_pair_request(3, 2, 4, 1, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-exact-fractional-span",
            sync_fit_pair_request(1, 3, 2, 6, 3, 2),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-first-no-match",
            sync_fit_pair_request(1, 5, 2, 4, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-second-no-match",
            sync_fit_pair_request(1, 4, 2, 5, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "capture-both-no-match",
            sync_fit_pair_request(1, 5, 2, 7, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case_with_patch(
            target,
            "capture-rate-pattern-a-rejected",
            sync_fit_pair_request(1, 4, 2, 8, 1, 1),
            json!({"version":1,"set":{"lfo1.pattern":{"mode":"reset","steps":[{"length":"1/4","rate":"1/8"}]}}}),
        )?,
        lfo_sync_fit_pair_capture_case_with_patch(
            target,
            "capture-rate-pattern-b-rejected",
            sync_fit_pair_request(1, 4, 2, 8, 1, 1),
            json!({"version":1,"set":{"lfo2.pattern":{"mode":"reset","steps":[{"length":"1/4","rate":"1/8"}]}}}),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-zero-cycles-a",
            sync_fit_pair_request(1, 0, 2, 4, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-zero-cycles-b",
            sync_fit_pair_request(1, 4, 2, 0, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-zero-span",
            sync_fit_pair_request(1, 4, 2, 8, 0, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-zero-denominator",
            sync_fit_pair_request(1, 4, 2, 8, 1, 0),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-same-lfo",
            sync_fit_pair_request(1, 4, 1, 8, 1, 1),
        )?,
        lfo_sync_fit_pair_capture_case(
            target,
            "invalid-lfo-index",
            sync_fit_pair_request(1, 4, 5, 8, 1, 1),
        )?,
    ];
    let expected_capture_ids = [
        "capture-exact-basic",
        "capture-exact-mixed-triplet",
        "capture-exact-nonfirst-pair",
        "capture-exact-fractional-span",
        "capture-first-no-match",
        "capture-second-no-match",
        "capture-both-no-match",
        "capture-rate-pattern-a-rejected",
        "capture-rate-pattern-b-rejected",
        "invalid-zero-cycles-a",
        "invalid-zero-cycles-b",
        "invalid-zero-span",
        "invalid-zero-denominator",
        "invalid-same-lfo",
        "invalid-lfo-index",
    ];
    let capture_cases_exact = capture_cases.len() == expected_capture_ids.len()
        && capture_cases
            .iter()
            .zip(expected_capture_ids)
            .all(|(case, expected)| case.id == expected);
    let exact_pair_case = |id: &str,
                           division_a: &str,
                           division_b: &str,
                           repeat_ticks: u64,
                           cycles_a: u64,
                           cycles_b: u64| {
        lfo_sync_fit_pair_capture_preview(&capture_cases, id).map(|preview| {
            preview.state == LfoSyncFitPairState::ExactPair
                && preview.first.exact.as_ref().is_some_and(|division| {
                    division.division == division_a && division.wire.as_str() == Some(division_a)
                })
                && preview.second.exact.as_ref().is_some_and(|division| {
                    division.division == division_b && division.wire.as_str() == Some(division_b)
                })
                && preview.target_sync_wire_a.as_ref().and_then(Value::as_str) == Some(division_a)
                && preview.target_sync_wire_b.as_ref().and_then(Value::as_str) == Some(division_b)
                && preview.common_repeat.as_ref().is_some_and(|repeat| {
                    repeat.ticks == repeat_ticks
                        && repeat.cycles_a == cycles_a
                        && repeat.cycles_b == cycles_b
                })
        })
    };
    let exact_pairs_exact = exact_pair_case("capture-exact-basic", "1/16", "1/32", 240, 1, 2)?
        && exact_pair_case("capture-exact-mixed-triplet", "1/8T", "1/16", 960, 3, 4)?
        && exact_pair_case("capture-exact-nonfirst-pair", "1/8", "1/4", 960, 2, 1)?;
    let shortest_common_repeat_exact = exact_pairs_exact
        && lfo_sync_fit_pair_capture_preview(&capture_cases, "capture-exact-basic")?
            .common_repeat
            .as_ref()
            .is_some_and(|repeat| repeat.beats_text == "1/4")
        && lfo_sync_fit_pair_capture_preview(&capture_cases, "capture-exact-mixed-triplet")?
            .common_repeat
            .as_ref()
            .is_some_and(|repeat| repeat.beats_text == "1");
    let fractional_span_exact =
        exact_pair_case("capture-exact-fractional-span", "1/8", "1/16", 480, 1, 2)?
            && lfo_sync_fit_pair_capture_preview(&capture_cases, "capture-exact-fractional-span")?
                .span_beats_text
                == "3/2";
    let no_match_pair_explicit = [
        ("capture-first-no-match", true, false),
        ("capture-second-no-match", false, true),
        ("capture-both-no-match", true, true),
    ]
    .into_iter()
    .map(|(id, first_missing, second_missing)| {
        lfo_sync_fit_pair_capture_preview(&capture_cases, id).map(|preview| {
            preview.state == LfoSyncFitPairState::NoExactPair
                && preview.first.exact.is_none() == first_missing
                && preview.second.exact.is_none() == second_missing
                && preview.common_repeat.is_none()
                && preview.target_sync_wire_a.is_none()
                && preview.target_sync_wire_b.is_none()
                && preview
                    .accessibility_text
                    .contains("Partial application is refused")
                && preview
                    .accessibility_text
                    .contains("neither side is applied")
        })
    })
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .all(|exact| exact);
    let invalid_inputs_rejected = [
        ("capture-rate-pattern-a-rejected", "rate pattern owns LFO 1"),
        ("capture-rate-pattern-b-rejected", "rate pattern owns LFO 2"),
        ("invalid-zero-cycles-a", "cycle count must be positive"),
        ("invalid-zero-cycles-b", "cycle count must be positive"),
        ("invalid-zero-span", "beat span must be positive"),
        ("invalid-zero-denominator", "denominator must be positive"),
        ("invalid-same-lfo", "distinct LFOs"),
        ("invalid-lfo-index", "LFO indices 1..=4"),
    ]
    .into_iter()
    .map(|(id, expected)| {
        lfo_sync_fit_pair_capture_case_ref(&capture_cases, id).map(|case| {
            case.preview.is_none()
                && case
                    .error
                    .as_deref()
                    .is_some_and(|error| error.contains(expected))
        })
    })
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .all(|exact| exact);
    let captures_nonmutating = capture_cases.iter().all(|case| case.capture_nonmutating);

    let basic_request = sync_fit_pair_request(1, 4, 2, 8, 1, 1);
    let no_match_request = sync_fit_pair_request(1, 5, 2, 4, 1, 1);
    let mut mutation_cases = vec![
        lfo_sync_fit_pair_mutation_case(
            target,
            "commit-basic-exact",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::None,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "commit-nonfirst-pair",
            sync_fit_pair_request(3, 2, 4, 1, 1, 1),
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::None,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "commit-noop-exact",
            basic_request,
            json!({"version":1,"set":{"lfo1.sync":"1/16","lfo2.sync":"1/32"}}),
            SyncFitPairPrecommitEdit::None,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "stale-sync-rejected",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::SyncA,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "stale-global-rejected",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::GlobalB,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "stale-fine-rejected",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::FineA,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "stale-pattern-rejected",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::PatternA,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "unrelated-edit-commits",
            basic_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::UnrelatedOscillator,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "no-match-partial-refused",
            no_match_request,
            json!({"version":1,"set":{}}),
            SyncFitPairPrecommitEdit::None,
        )?,
        lfo_sync_fit_pair_mutation_case(
            target,
            "incompatible-origin-rejected",
            basic_request,
            json!({"version":1,"set":{"lfo1.sync":"free","lfo1.origin":"free"}}),
            SyncFitPairPrecommitEdit::None,
        )?,
    ];
    let expected_mutation_ids = [
        "commit-basic-exact",
        "commit-nonfirst-pair",
        "commit-noop-exact",
        "stale-sync-rejected",
        "stale-global-rejected",
        "stale-fine-rejected",
        "stale-pattern-rejected",
        "unrelated-edit-commits",
        "no-match-partial-refused",
        "incompatible-origin-rejected",
    ];
    let mutation_cases_exact = mutation_cases.len() == expected_mutation_ids.len()
        && mutation_cases
            .iter()
            .zip(expected_mutation_ids)
            .all(|(case, expected)| case.id == expected);
    let basic = lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "commit-basic-exact")?;
    let nonfirst = lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "commit-nonfirst-pair")?;
    let noop = lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "commit-noop-exact")?;
    let atomic_commit_exact = basic.commit_changed == Some(true)
        && basic.commit_error.is_none()
        && basic.commit_single_revision
        && !basic.commit_nonmutating
        && basic.final_sync_a.as_ref().and_then(Value::as_str) == Some("1/16")
        && basic.final_sync_b.as_ref().and_then(Value::as_str) == Some("1/32")
        && !basic.partial_application_after_mutation;
    let nonfirst_commit_exact = nonfirst.commit_changed == Some(true)
        && nonfirst.commit_error.is_none()
        && nonfirst.commit_single_revision
        && nonfirst.final_sync_a.as_ref().and_then(Value::as_str) == Some("1/8")
        && nonfirst.final_sync_b.as_ref().and_then(Value::as_str) == Some("1/4")
        && !nonfirst.partial_application_after_mutation;
    let commit_noop_exact = noop.commit_changed == Some(false)
        && noop.commit_error.is_none()
        && noop.commit_nonmutating
        && !noop.commit_single_revision;
    let stale_rechecks_exact = [
        ("stale-sync-rejected", "changed since capture"),
        ("stale-global-rejected", "changed since capture"),
        ("stale-fine-rejected", "changed since capture"),
        ("stale-pattern-rejected", "changed since capture"),
    ]
    .into_iter()
    .map(|(id, expected)| {
        lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, id).map(|case| {
            case.commit_changed.is_none()
                && case
                    .commit_error
                    .as_deref()
                    .is_some_and(|error| error.contains(expected))
                && case.commit_nonmutating
                && !case.commit_single_revision
                && !case.partial_application_after_mutation
        })
    })
    .collect::<Result<Vec<_>, _>>()?
    .into_iter()
    .all(|exact| exact);
    let unrelated = lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "unrelated-edit-commits")?;
    let unrelated_edit_not_stale = unrelated.commit_changed == Some(true)
        && unrelated.commit_error.is_none()
        && unrelated.commit_single_revision
        && unrelated.final_sync_a.as_ref().and_then(Value::as_str) == Some("1/16")
        && unrelated.final_sync_b.as_ref().and_then(Value::as_str) == Some("1/32");
    let incompatible =
        lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "incompatible-origin-rejected")?;
    let incompatible_target_nonmutating = incompatible.commit_changed.is_none()
        && incompatible
            .commit_error
            .as_deref()
            .is_some_and(|error| error.contains("not compatible"))
        && incompatible.commit_nonmutating
        && !incompatible.partial_application_after_mutation;
    let no_match =
        lfo_sync_fit_pair_mutation_case_ref(&mutation_cases, "no-match-partial-refused")?;
    let partial_application_refused = no_match.state == Some(LfoSyncFitPairState::NoExactPair)
        && no_match.target_division_a.is_none()
        && no_match.target_division_b.as_deref() == Some("1/16")
        && no_match.commit_changed.is_none()
        && no_match
            .commit_error
            .as_deref()
            .is_some_and(|error| error.contains("partial application is refused"))
        && no_match.commit_nonmutating
        && !no_match.partial_application_after_mutation;
    let repeat_commit_stale_nonmutating = basic
        .second_commit_error
        .as_deref()
        .is_some_and(|error| error.contains("changed since capture"))
        && basic.second_commit_nonmutating == Some(true)
        && unrelated
            .second_commit_error
            .as_deref()
            .is_some_and(|error| error.contains("changed since capture"))
        && unrelated.second_commit_nonmutating == Some(true);
    let accessibility_explicit = capture_cases
        .iter()
        .filter_map(|case| case.preview.as_ref())
        .all(|preview| {
            preview.tempo_independent
                && preview.application_policy.contains("all-or-nothing")
                && preview
                    .accessibility_text
                    .contains("never applies only one side")
                || preview
                    .accessibility_text
                    .contains("neither side is applied")
        });
    let evidence = LfoSyncFitPairVectorEvidence {
        capture_case_count: capture_cases.len(),
        capture_cases_exact,
        exact_pairs_exact,
        shortest_common_repeat_exact,
        fractional_span_exact,
        no_match_pair_explicit,
        invalid_inputs_rejected,
        captures_nonmutating,
        mutation_case_count: mutation_cases.len(),
        mutation_cases_exact,
        atomic_commit_exact,
        nonfirst_commit_exact,
        commit_noop_exact,
        stale_rechecks_exact,
        unrelated_edit_not_stale,
        incompatible_target_nonmutating,
        partial_application_refused,
        repeat_commit_stale_nonmutating,
        accessibility_explicit,
        contract: "paired synchronized fitting composes the exact canonical division fit for two distinct LFOs over one shared positive rational beat span, reports the exact least-common-tick shortest repeat with integer cycles, is tempo independent, refuses activation when either side has no exact fit rather than applying one side, rejects active rate-pattern ownership at capture and captures sync/origin/global/fine/rate-pattern state for exact stale rechecks while allowing unrelated host edits, validates the complete paired target before assignment, writes both divisions in one draft revision while leaving fine unchanged, reports exact no-op target patches, and never mutates on refusal",
        capture_cases: std::mem::take(&mut capture_cases),
        mutation_cases: std::mem::take(&mut mutation_cases),
    };
    if !evidence.capture_cases_exact
        || !evidence.exact_pairs_exact
        || !evidence.shortest_common_repeat_exact
        || !evidence.fractional_span_exact
        || !evidence.no_match_pair_explicit
        || !evidence.invalid_inputs_rejected
        || !evidence.captures_nonmutating
        || !evidence.mutation_cases_exact
        || !evidence.atomic_commit_exact
        || !evidence.nonfirst_commit_exact
        || !evidence.commit_noop_exact
        || !evidence.stale_rechecks_exact
        || !evidence.unrelated_edit_not_stale
        || !evidence.incompatible_target_nonmutating
        || !evidence.partial_application_refused
        || !evidence.repeat_commit_stale_nonmutating
        || !evidence.accessibility_explicit
    {
        return Err(format!(
            "LFO synchronized fit pair vector mismatch: {evidence:?}"
        ));
    }
    Ok(evidence)
}

/// Focused vector evidence for the accessible coarse/fine LFO rate increment
/// strip. Targets are canonical patch wires; reversal means the opposite tap
/// exposes the original wire exactly when no unrelated edit intervenes.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LfoRateIncrementVectorEvidence {
    pub default_coarse_mode: String,
    pub default_coarse_key: String,
    pub default_coarse_decrease_target: Option<String>,
    pub default_coarse_increase_target: Option<String>,
    pub default_fine_decrease_target: Option<String>,
    pub default_fine_increase_target: Option<String>,
    pub division_increment_reverse_exact: bool,
    pub free_increment_reverse_exact: bool,
    pub fine_increment_reverse_exact: bool,
    pub division_slowest_bound_disabled: bool,
    pub division_fastest_bound_disabled: bool,
    pub free_lower_bound_disabled: bool,
    pub free_upper_bound_disabled: bool,
    pub free_partial_steps_disabled_explicit: bool,
    pub fine_lower_bound_disabled: bool,
    pub fine_upper_bound_disabled: bool,
    pub pattern_coarse_disabled_explicit: bool,
    pub bound_reasons_explicit: bool,
    pub accessibility_targets_explicit: bool,
    pub hit_targets_valid: bool,
    pub sync_order_values: Vec<String>,
    pub sync_order_ticks: Vec<i64>,
    pub sync_order_seconds_at_120: Vec<Option<f64>>,
    pub sync_ordered_across_feels_exact: bool,
    pub sync_order_endpoints_exact: bool,
    pub sync_order_unique_durations: bool,
    pub sync_audible_seconds_exact: bool,
    pub sync_tie_policy_explicit: bool,
    pub sync_tempo_loss_explicit: bool,
    pub sync_tempo_loss_order_preserved: bool,
    pub sync_invalid_tempo_rejected: bool,
    pub explicit_commit_nonmutating: bool,
    pub explicit_commit_single_edit_exact: bool,
}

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
    pub rate_increments: LfoRateIncrementVectorEvidence,
    pub sync_to_free: LfoSyncToFreeVectorEvidence,
    pub sync_ratio: LfoSyncRatioVectorEvidence,
    pub sync_phase_pair: LfoSyncPhasePairVectorEvidence,
    pub sync_fit: LfoSyncFitVectorEvidence,
    pub sync_fit_pair: LfoSyncFitPairVectorEvidence,
    pub sync_span_pair: LfoSyncSpanPairVectorEvidence,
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
    pub default_rate_display_kind: LfoRateDisplayKind,
    pub default_rate_display_text: String,
    pub default_rate_display_accessibility: String,
    pub default_period_text: String,
    pub default_period_accessibility: String,
    pub period_cases_exact: bool,
    pub period_spoken_readout_explicit: bool,
    pub period_tempo_context_explicit: bool,
    pub pattern_period_unavailable: bool,
    pub period_cases: Vec<LfoPeriodPairVectorCase>,
    pub sync_preview_case_count: usize,
    pub sync_preview_cases_exact: bool,
    pub sync_preview_signed_error_explicit: bool,
    pub sync_preview_deterministic_tie_explicit: bool,
    pub sync_preview_unavailable_tempo_explicit: bool,
    pub sync_preview_not_applicable_modes_explicit: bool,
    pub sync_preview_nonmutating: bool,
    pub sync_preview_invalid_inputs_rejected: bool,
    pub sync_preview_cases: Vec<LfoSyncPreviewVectorCase>,
    pub period_entry_case_count: usize,
    pub period_entry_cases_exact: bool,
    pub period_entry_reciprocal_range_explicit: bool,
    pub period_entry_roundtrip_precision_exact: bool,
    pub period_entry_invalid_suffix_rejected: bool,
    pub period_entry_ambiguous_comma_rejected: bool,
    pub period_entry_sync_mode_refused: bool,
    pub period_entry_pattern_refused: bool,
    pub period_entry_rejections_nonmutating: bool,
    pub period_entry_cases: Vec<LfoPeriodEntryVectorCase>,
    pub division_choice_labels_include_hz: bool,
    pub compact_waveform_cycles: f64,
    pub compact_waveform_span_ticks: f64,
    pub compact_preview_accessibility_value: String,
    pub free_preview_accessibility_value: String,
    pub slow_free_waveform_cycles: f64,
    pub slow_free_waveform_span_ticks: f64,
    pub slow_free_preview_accessibility_value: String,
    pub fixed_preview_tempo60_accessibility_value: String,
    pub fixed_preview_tempo60_fine_accessibility_value: String,
    pub fixed_preview_free_fine_accessibility_value: String,
    pub triplet_waveform_cycles: f64,
    pub triplet_waveform_span_ticks: f64,
    pub steps32_waveform_cycles: f64,
    pub steps32_waveform_span_ticks: f64,
    pub free_rate_display_text: String,
    pub fine_multiplier_display_text: String,
    pub pattern_rate_display_kind: LfoRateDisplayKind,
    pub pattern_rate_display_text: String,
    pub conversion_case_count: usize,
    pub conversion_cases_exact: bool,
    pub conversion_cases: Vec<LfoRateConversionVectorCase>,
    pub invalid_rate_tempo_rejected: bool,
    pub invalid_rate_division_rejected: bool,
    pub playing_transport_state_reported: bool,
    pub typed_min_phase_normalized: f64,
    pub typed_max_phase_normalized: f64,
    pub fine_phase_delta: f64,
    pub width_enabled_for_pulse: bool,
    pub width_disabled_for_square: bool,
    pub count_enabled_for_steps: bool,
    pub count_disabled_for_sine: bool,
    pub shape_cycle_forward_preview_text: String,
    pub shape_cycle_forward_target_value: Option<String>,
    pub shape_cycle_backward_target_value: Option<String>,
    pub shape_cycle_activation_reaches_triangle: bool,
    pub shape_cycle_backward_returns_sine: bool,
    pub shape_cycle_skips_disabled_candidate: bool,
    pub shape_cycle_no_enabled_target_nonmutating: bool,
    pub sync_cycle_skips_real_disabled_free: bool,
    pub sync_cycle_forward_preview_text: String,
    pub shape_option_accessibility_label: String,
    pub sync_free_accessibility_label: String,
    pub sync_division_accessibility_label: String,
    pub cycle_accessibility_help_explicit: bool,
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
    pub period_contract: &'static str,
    pub sync_preview_contract: &'static str,
    pub entry_contract: &'static str,
    pub cycle_contract: &'static str,
    pub increment_contract: &'static str,
    pub sync_to_free_contract: &'static str,
    pub sync_ratio_contract: &'static str,
    pub sync_phase_pair_contract: &'static str,
    pub sync_fit_contract: &'static str,
    pub sync_fit_pair_contract: &'static str,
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

fn increment_button(
    view: &LfoSectionView,
    lane: LfoRateIncrementLane,
    direction: LfoRateIncrementDirection,
) -> &super::lfo::LfoRateIncrementView {
    match (lane, direction) {
        (LfoRateIncrementLane::Coarse, LfoRateIncrementDirection::Decrease) => {
            &view.rate_increments.coarse_decrease
        }
        (LfoRateIncrementLane::Coarse, LfoRateIncrementDirection::Increase) => {
            &view.rate_increments.coarse_increase
        }
        (LfoRateIncrementLane::Fine, LfoRateIncrementDirection::Decrease) => {
            &view.rate_increments.fine_decrease
        }
        (LfoRateIncrementLane::Fine, LfoRateIncrementDirection::Increase) => {
            &view.rate_increments.fine_increase
        }
    }
}

fn increment_case_view(
    target: Target,
    edits: &[(&str, &str)],
) -> Result<(Draft, LfoSectionView), String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    for (key, text) in edits {
        commit_scalar_type(&mut draft, key, text)?;
    }
    let height = lfo_section_required_height(true);
    let view = lfo_section_view(
        &draft,
        1,
        300.,
        height,
        LfoRateContext::new(120., LfoTransportState::Stopped)?,
    )?;
    Ok((draft, view))
}

fn increment_reverse_exact(
    target: Target,
    edits: &[(&str, &str)],
    lane: LfoRateIncrementLane,
    direction: LfoRateIncrementDirection,
) -> Result<bool, String> {
    let (mut draft, first) = increment_case_view(target, edits)?;
    let first_button = increment_button(&first, lane, direction);
    let key = first_button.key.clone();
    let original_wire = first_button.current_wire.clone();
    let Some(target_wire) = first_button.target_wire.clone() else {
        return Ok(false);
    };
    let opening_revision = draft.edit_revision();
    draft.set(&key, target_wire)?;
    if draft.edit_revision() != opening_revision.wrapping_add(1) {
        return Ok(false);
    }
    let height = lfo_section_required_height(true);
    let second = lfo_section_view(
        &draft,
        1,
        300.,
        height,
        LfoRateContext::new(120., LfoTransportState::Stopped)?,
    )?;
    let opposite_direction = match direction {
        LfoRateIncrementDirection::Decrease => LfoRateIncrementDirection::Increase,
        LfoRateIncrementDirection::Increase => LfoRateIncrementDirection::Decrease,
    };
    let reverse = increment_button(&second, lane, opposite_direction);
    if reverse.target_wire.as_ref() != Some(&original_wire) {
        return Ok(false);
    }
    draft.set(&key, original_wire.clone())?;
    Ok(draft.value(&key).as_ref() == Some(&original_wire)
        && draft.edit_revision() == opening_revision.wrapping_add(2))
}

fn sync_to_free_vector_draft(
    target: Target,
    division: &str,
    fine: f64,
    pattern_active: bool,
) -> Result<Draft, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    draft.set("lfo1.sync", json!(division))?;
    if fine != 1. {
        draft.set_plain("lfo1.fine", fine)?;
    }
    if pattern_active {
        draft.pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )?;
    }
    Ok(draft)
}

fn fill_sync_to_free_capture(
    case: &mut LfoSyncToFreeVectorCase,
    conversion: &LfoSyncToFreeConversion,
) {
    case.division = Some(conversion.division.clone());
    case.captured_bpm = Some(conversion.captured_bpm);
    case.captured_fine = Some(conversion.captured_fine);
    case.target_base_hz = Some(conversion.target_base_hz);
    case.target_effective_hz = Some(conversion.target_effective_hz);
    case.target_period_seconds = Some(conversion.target_period_seconds);
    case.representation_period_error_seconds = Some(conversion.representation_period_error_seconds);
    case.normalized_rate_wire = conversion.target_rate_wire.as_f64();
}

fn sync_to_free_capture_case(
    target: Target,
    id: &'static str,
    division: &str,
    fine: f64,
    bpm: Option<f64>,
    pattern_active: bool,
) -> Result<LfoSyncToFreeVectorCase, String> {
    let draft = sync_to_free_vector_draft(target, division, fine, pattern_active)?;
    let before = draft.patch().clone();
    let captured = LfoSyncToFreeConversion::capture(&draft, 1, bpm);
    let nonmutating = draft.patch() == &before;
    let mut case = LfoSyncToFreeVectorCase::new(id);
    case.capture_and_view_nonmutating = nonmutating;
    case.sync_after = draft
        .value("lfo1.sync")
        .and_then(|value| value.as_str().map(str::to_owned));
    case.fine_after = draft.plain("lfo1.fine");
    match captured {
        Ok(conversion) => {
            case.capture_accepted = true;
            fill_sync_to_free_capture(&mut case, &conversion);
            case.outcome = "capture-accepted";
        }
        Err(error) => {
            case.capture_error = Some(error);
            case.outcome = if nonmutating {
                "capture-rejected-nonmutating"
            } else {
                "capture-rejected-mutating"
            };
        }
    }
    Ok(case)
}

#[derive(Clone, Copy)]
enum SyncToFreeInterference {
    None,
    ChangeDivision,
    ChangeFine,
    ChangeRate,
    AddRatePattern,
}

struct SyncToFreeCommitSpec {
    id: &'static str,
    division: &'static str,
    fine: f64,
    capture_bpm: f64,
    commit_bpm: Option<f64>,
    interference: SyncToFreeInterference,
}

fn sync_to_free_commit_case(
    target: Target,
    spec: SyncToFreeCommitSpec,
) -> Result<LfoSyncToFreeVectorCase, String> {
    let mut draft = sync_to_free_vector_draft(target, spec.division, spec.fine, false)?;
    let before_capture = draft.patch().clone();
    let conversion = LfoSyncToFreeConversion::capture(&draft, 1, Some(spec.capture_bpm))
        .map_err(|error| format!("{} capture unexpectedly rejected: {error}", spec.id))?;
    let capture_nonmutating = draft.patch() == &before_capture;
    match spec.interference {
        SyncToFreeInterference::None => {}
        SyncToFreeInterference::ChangeDivision => draft.set("lfo1.sync", json!("1/8"))?,
        SyncToFreeInterference::ChangeFine => draft.set_plain("lfo1.fine", 1.5)?,
        SyncToFreeInterference::ChangeRate => draft.set_plain("lfo1.rate", 3.)?,
        SyncToFreeInterference::AddRatePattern => draft.pattern(
            "lfo1.pattern",
            Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/8"}]})),
        )?,
    }
    let before_commit = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let view = conversion.view(&draft, spec.commit_bpm, LogicalRect::new(0., 0., 180., 18.));
    let view_nonmutating = draft.patch() == &before_commit;
    let committed = conversion.commit(&mut draft, spec.commit_bpm);
    let after_commit = draft.patch().clone();
    let revision_delta = draft.edit_revision().wrapping_sub(before_revision);
    let mut case = LfoSyncToFreeVectorCase::new(spec.id);
    case.capture_accepted = true;
    fill_sync_to_free_capture(&mut case, &conversion);
    case.commit_attempted = true;
    case.revision_delta = revision_delta;
    case.sync_after = draft
        .value("lfo1.sync")
        .and_then(|value| value.as_str().map(str::to_owned));
    case.rate_hz_after = draft.plain("lfo1.rate");
    case.fine_after = draft.plain("lfo1.fine");
    case.view_text = Some(view.text.clone());
    case.view_enabled = Some(view.enabled);
    case.capture_and_view_nonmutating = capture_nonmutating && view_nonmutating;
    case.accessibility_explicit = view.accessibility_help.contains("one draft revision")
        && view.accessibility_help.contains("original division")
        && view.accessibility_help.contains("tempo")
        && (!view.enabled
            || view
                .accessibility_value
                .contains("preserving an effective period"));
    match committed {
        Ok(true) => {
            case.commit_accepted = true;
            case.outcome = "committed";
        }
        Ok(false) => {
            case.outcome = "commit-noop-unexpected";
        }
        Err(error) => {
            case.commit_error = Some(error);
            case.commit_rejection_nonmutating = Some(after_commit == before_commit);
            case.sync_remains_synchronized_after_rejection =
                Some(case.sync_after.as_deref() != Some("free"));
            case.outcome = "commit-rejected-nonmutating";
        }
    }
    Ok(case)
}

fn validate_lfo_sync_to_free_vectors(
    target: Target,
) -> Result<LfoSyncToFreeVectorEvidence, String> {
    let commit = |spec| sync_to_free_commit_case(target, spec);
    let mut cases = vec![
        commit(SyncToFreeCommitSpec {
            id: "quarter-120-commit",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::None,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "triplet-fine-commit",
            division: "1/8T",
            fine: 2.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::None,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "fast-endpoint-commit",
            division: "1/64T",
            fine: 1.,
            capture_bpm: 100.,
            commit_bpm: Some(100.),
            interference: SyncToFreeInterference::None,
        })?,
        sync_to_free_capture_case(
            target,
            "range-overflow-capture-rejected",
            "1/64T",
            1.,
            Some(101.),
            false,
        )?,
        sync_to_free_capture_case(
            target,
            "missing-capture-tempo-rejected",
            "1/4",
            1.,
            None,
            false,
        )?,
        sync_to_free_capture_case(
            target,
            "invalid-capture-tempo-rejected",
            "1/4",
            1.,
            Some(19.),
            false,
        )?,
        sync_to_free_capture_case(
            target,
            "already-free-rejected",
            "free",
            1.,
            Some(120.),
            false,
        )?,
        sync_to_free_capture_case(
            target,
            "capture-rate-pattern-rejected",
            "1/4",
            1.,
            Some(120.),
            true,
        )?,
        commit(SyncToFreeCommitSpec {
            id: "changed-tempo-commit-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.00000000000001),
            interference: SyncToFreeInterference::None,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "missing-commit-tempo-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: None,
            interference: SyncToFreeInterference::None,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "stale-division-commit-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::ChangeDivision,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "stale-fine-commit-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::ChangeFine,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "stale-rate-commit-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::ChangeRate,
        })?,
        commit(SyncToFreeCommitSpec {
            id: "commit-rate-pattern-rejected",
            division: "1/4",
            fine: 1.,
            capture_bpm: 120.,
            commit_bpm: Some(120.),
            interference: SyncToFreeInterference::AddRatePattern,
        })?,
    ];
    let expected_ids = [
        "quarter-120-commit",
        "triplet-fine-commit",
        "fast-endpoint-commit",
        "range-overflow-capture-rejected",
        "missing-capture-tempo-rejected",
        "invalid-capture-tempo-rejected",
        "already-free-rejected",
        "capture-rate-pattern-rejected",
        "changed-tempo-commit-rejected",
        "missing-commit-tempo-rejected",
        "stale-division-commit-rejected",
        "stale-fine-commit-rejected",
        "stale-rate-commit-rejected",
        "commit-rate-pattern-rejected",
    ];
    let close = |actual: Option<f64>, expected: f64, tolerance: f64| {
        actual.is_some_and(|actual| (actual - expected).abs() <= tolerance)
    };
    let case = |id: &str| {
        cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("missing synchronized-to-free vector case {id}"))
    };
    let cases_exact = cases.len() == expected_ids.len()
        && cases
            .iter()
            .zip(expected_ids)
            .all(|(case, expected)| case.id == expected);
    let successful = [
        case("quarter-120-commit")?,
        case("triplet-fine-commit")?,
        case("fast-endpoint-commit")?,
    ];
    let preserved_period_precision_exact =
        successful.iter().all(|case| {
            case.commit_accepted
                && case
                    .representation_period_error_seconds
                    .is_some_and(|error| error <= 1e-8)
        }) && close(case("quarter-120-commit")?.target_base_hz, 2., 1e-12)
            && close(
                case("quarter-120-commit")?.target_period_seconds,
                0.5,
                1e-12,
            )
            && close(case("triplet-fine-commit")?.target_base_hz, 6., 1e-12)
            && close(case("triplet-fine-commit")?.target_effective_hz, 12., 1e-12)
            && close(
                case("triplet-fine-commit")?.target_period_seconds,
                1. / 12.,
                1e-12,
            );
    let fine_multiplier_preserved = close(case("triplet-fine-commit")?.fine_after, 2., 1e-12)
        && close(case("triplet-fine-commit")?.rate_hz_after, 6., 1e-8);
    let fast_endpoint_accepted = close(case("fast-endpoint-commit")?.target_base_hz, 40., 1e-9)
        && case("fast-endpoint-commit")?.commit_accepted;
    let atomic_single_revision_exact = successful.iter().try_fold(true, |valid, case| {
        let target = case.target_base_hz.unwrap_or(f64::NAN);
        Ok::<bool, String>(
            valid
                && case.revision_delta == 1
                && case.sync_after.as_deref() == Some("free")
                && close(case.rate_hz_after, target, 1e-8),
        )
    })?;
    let capture_rejection = |id: &str, text: &str| {
        case(id).map(|case| {
            !case.capture_accepted
                && !case.commit_attempted
                && case.capture_and_view_nonmutating
                && case
                    .capture_error
                    .as_deref()
                    .is_some_and(|error| error.contains(text))
        })
    };
    let range_overflow_rejected_before_write = capture_rejection(
        "range-overflow-capture-rejected",
        "leaves the canonical free-rate range",
    )?;
    let missing_capture_tempo_rejected =
        capture_rejection("missing-capture-tempo-rejected", "tempo is unavailable")?;
    let invalid_capture_tempo_rejected =
        capture_rejection("invalid-capture-tempo-rejected", "20..=999 BPM")?;
    let already_free_rejected = capture_rejection("already-free-rejected", "already free-running")?;
    let capture_rate_pattern_rejected = capture_rejection(
        "capture-rate-pattern-rejected",
        "rate pattern owns step timing",
    )?;
    let commit_rejection = |id: &str, text: &str| {
        case(id).map(|case| {
            !case.commit_accepted
                && case.commit_rejection_nonmutating == Some(true)
                && case.sync_remains_synchronized_after_rejection == Some(true)
                && case
                    .commit_error
                    .as_deref()
                    .is_some_and(|error| error.contains(text))
        })
    };
    let changed_tempo_rejected_before_write =
        commit_rejection("changed-tempo-commit-rejected", "host tempo changed")?;
    let changed_tempo_diagnostic_exact = case("changed-tempo-commit-rejected")?
        .commit_error
        .as_deref()
        .is_some_and(|error| error.contains("120 to 120.00000000000001 BPM"));
    let missing_commit_tempo_rejected_before_write =
        commit_rejection("missing-commit-tempo-rejected", "host tempo is unavailable")?;
    let stale_division_rejected_before_write =
        commit_rejection("stale-division-commit-rejected", "changed since capture")?;
    let stale_fine_rejected_before_write =
        commit_rejection("stale-fine-commit-rejected", "changed since capture")?;
    let stale_rate_rejected_before_write =
        commit_rejection("stale-rate-commit-rejected", "changed since capture")?;
    let commit_rate_pattern_rejected_before_write = commit_rejection(
        "commit-rate-pattern-rejected",
        "rate pattern now owns step timing",
    )?;
    let rejections_nonmutating = cases.iter().all(|case| {
        if case.commit_attempted {
            case.commit_accepted || case.commit_rejection_nonmutating == Some(true)
        } else {
            case.capture_accepted || case.capture_and_view_nonmutating
        }
    });
    let rejections_remain_synchronized = cases.iter().all(|case| {
        if case.commit_attempted && !case.commit_accepted {
            case.sync_remains_synchronized_after_rejection == Some(true)
        } else {
            true
        }
    });
    let capture_and_views_nonmutating = cases.iter().all(|case| case.capture_and_view_nonmutating);
    let accessibility_explicit = successful.iter().all(|case| case.accessibility_explicit)
        && case("changed-tempo-commit-rejected")?.accessibility_explicit;
    let evidence = LfoSyncToFreeVectorEvidence {
        case_count: cases.len(),
        cases_exact,
        preserved_period_precision_exact,
        fine_multiplier_preserved,
        fast_endpoint_accepted,
        range_overflow_rejected_before_write,
        missing_capture_tempo_rejected,
        invalid_capture_tempo_rejected,
        already_free_rejected,
        capture_rate_pattern_rejected,
        changed_tempo_rejected_before_write,
        changed_tempo_diagnostic_exact,
        missing_commit_tempo_rejected_before_write,
        stale_division_rejected_before_write,
        stale_fine_rejected_before_write,
        stale_rate_rejected_before_write,
        commit_rate_pattern_rejected_before_write,
        atomic_single_revision_exact,
        rejections_nonmutating,
        rejections_remain_synchronized,
        capture_and_views_nonmutating,
        accessibility_explicit,
        cases: std::mem::take(&mut cases),
    };
    if !evidence.cases_exact
        || !evidence.preserved_period_precision_exact
        || !evidence.fine_multiplier_preserved
        || !evidence.fast_endpoint_accepted
        || !evidence.range_overflow_rejected_before_write
        || !evidence.missing_capture_tempo_rejected
        || !evidence.invalid_capture_tempo_rejected
        || !evidence.already_free_rejected
        || !evidence.capture_rate_pattern_rejected
        || !evidence.changed_tempo_rejected_before_write
        || !evidence.changed_tempo_diagnostic_exact
        || !evidence.missing_commit_tempo_rejected_before_write
        || !evidence.stale_division_rejected_before_write
        || !evidence.stale_fine_rejected_before_write
        || !evidence.stale_rate_rejected_before_write
        || !evidence.commit_rate_pattern_rejected_before_write
        || !evidence.atomic_single_revision_exact
        || !evidence.rejections_nonmutating
        || !evidence.rejections_remain_synchronized
        || !evidence.capture_and_views_nonmutating
        || !evidence.accessibility_explicit
    {
        return Err(format!(
            "LFO synchronized-to-free vector mismatch: {evidence:?}"
        ));
    }
    Ok(evidence)
}

fn increment_hit_targets_valid(view: &LfoSectionView) -> bool {
    let buttons = [
        &view.rate_increments.coarse_decrease,
        &view.rate_increments.coarse_increase,
        &view.rate_increments.fine_decrease,
        &view.rate_increments.fine_increase,
    ];
    let overlaps = |a: LogicalRect, b: LogicalRect| {
        a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
    };
    buttons.iter().all(|button| {
        button.bounds.width >= 28.
            && button.bounds.height >= 28.
            && button.bounds.x >= view.rate_increments.bounds.x - 0.01
            && button.bounds.right() <= view.rate_increments.bounds.right() + 0.01
            && button.bounds.y >= view.rate_increments.bounds.y - 0.01
            && button.bounds.bottom() <= view.rate_increments.bounds.bottom() + 0.01
    }) && !buttons.iter().enumerate().any(|(index, button)| {
        buttons
            .iter()
            .skip(index + 1)
            .any(|other| overlaps(button.bounds, other.bounds))
    })
}

fn hit_geometry_valid(frame: &super::lfo::LfoSectionFrame, scalar_width: f32) -> bool {
    let all_bounds = Vec::from_iter(
        [
            frame.rate_bounds,
            frame.period_bounds,
            frame.sync_preview_bounds,
            frame.rate_increment_bounds,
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

fn lfo_rate_conversion_case(
    target: Target,
    id: &'static str,
    division: &'static str,
    bpm: f64,
) -> Result<LfoRateConversionVectorCase, String> {
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    commit_scalar_type(&mut draft, "lfo1.sync", division)?;
    let context = LfoRateContext::new(bpm, LfoTransportState::Stopped)?;
    let height = lfo_section_required_height(true);
    let view = lfo_section_view(&draft, 1, 300., height, context)?;
    let display = &view.rate_display;
    if display.kind != LfoRateDisplayKind::FixedDivision
        || display.division.as_deref() != Some(division)
        || display.transport_state != LfoTransportState::Stopped
    {
        return Err(format!("LFO rate conversion case {id} mode mismatch"));
    }
    Ok(LfoRateConversionVectorCase {
        id,
        division: division.into(),
        bpm,
        transport_state: display.transport_state,
        ticks: display.ticks.ok_or("LFO conversion case missing ticks")?,
        base_hz: display
            .base_hz
            .ok_or("LFO conversion case missing base Hz")?,
        effective_hz: display
            .effective_hz
            .ok_or("LFO conversion case missing effective Hz")?,
        text: display.text.clone(),
        choice_label: choice_option(&view.sync, division)?.label.clone(),
        accessibility_text: display.accessibility_text.clone(),
    })
}

/// Validate compact/expanded geometry, focus order, division labels,
/// free/sync conditional truth, note/transport/free origin constraints,
/// canonical modulation preview, inactive scalar states, exact endpoints,
/// independent LFOs and cancellation semantics.
pub fn validate_lfo_section_vectors(target: Target) -> Result<LfoSectionVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let mut draft = Draft::new(target, empty)?;
    let rate_context = LfoRateContext::new(120., LfoTransportState::Stopped)?;
    let compact_height = lfo_section_required_height(true);
    let expanded_height = lfo_section_required_height(false);
    let compact = lfo1_section_view(&draft, 300., compact_height, rate_context)?;
    let expanded = lfo1_section_view(&draft, 640., expanded_height, rate_context)?;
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
        compact.rate_increments.coarse_decrease.focus_order,
        compact.rate_increments.coarse_increase.focus_order,
        compact.rate_increments.fine_decrease.focus_order,
        compact.rate_increments.fine_increase.focus_order,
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
        || focus_order != (1..=16).collect::<Vec<_>>()
    {
        return Err("LFO focus vector mismatch".into());
    }
    if compact.rate_increments.coarse_mode != "division"
        || compact.rate_increments.coarse_key != "lfo1.sync"
        || compact.rate_increments.fine_key != "lfo1.fine"
        || compact
            .rate_increments
            .coarse_decrease
            .target_text
            .as_deref()
            != Some("1/2T")
        || compact
            .rate_increments
            .coarse_increase
            .target_text
            .as_deref()
            != Some("1/8D")
        || !compact.rate_increments.coarse_decrease.enabled
        || !compact.rate_increments.coarse_increase.enabled
        || !compact.rate_increments.fine_decrease.enabled
        || !compact.rate_increments.fine_increase.enabled
        || compact.rate_increments.coarse_decrease.bounds.width
            != super::lfo::LFO_SECTION_INCREMENT_BUTTON_WIDTH
        || compact.rate_increments.fine_increase.bounds.right()
            > compact.rate_increments.bounds.right() + 0.01
    {
        return Err(format!(
            "default LFO rate increment strip mismatch: {} / {:?} {:?}",
            compact.rate_increments.summary,
            compact.rate_increments.coarse_decrease.target_text,
            compact.rate_increments.coarse_increase.target_text
        ));
    }
    let division_increment_reverse_exact = increment_reverse_exact(
        target,
        &[],
        LfoRateIncrementLane::Coarse,
        LfoRateIncrementDirection::Increase,
    )?;
    let free_increment_reverse_exact = increment_reverse_exact(
        target,
        &[("lfo1.sync", "free"), ("lfo1.rate", "1 Hz")],
        LfoRateIncrementLane::Coarse,
        LfoRateIncrementDirection::Increase,
    )?;
    let fine_increment_reverse_exact = increment_reverse_exact(
        target,
        &[],
        LfoRateIncrementLane::Fine,
        LfoRateIncrementDirection::Increase,
    )?;
    let (_, division_slowest) = increment_case_view(target, &[("lfo1.sync", "1/1D")])?;
    let (_, division_fastest) = increment_case_view(target, &[("lfo1.sync", "1/64T")])?;
    let (_, free_lowest) =
        increment_case_view(target, &[("lfo1.sync", "free"), ("lfo1.rate", "0.01 Hz")])?;
    let (_, free_highest) =
        increment_case_view(target, &[("lfo1.sync", "free"), ("lfo1.rate", "40 Hz")])?;
    let (_, free_near_lowest) =
        increment_case_view(target, &[("lfo1.sync", "free"), ("lfo1.rate", "0.0101 Hz")])?;
    let (_, free_near_highest) =
        increment_case_view(target, &[("lfo1.sync", "free"), ("lfo1.rate", "39.9 Hz")])?;
    let (_, fine_lowest) = increment_case_view(target, &[("lfo1.fine", "0.5×")])?;
    let (_, fine_highest) = increment_case_view(target, &[("lfo1.fine", "2×")])?;
    let (mut pattern_draft, _) = increment_case_view(target, &[])?;
    pattern_draft.pattern(
        "lfo1.pattern",
        Some(json!({"steps":[{"length":"1/4","rate":"1/8"}]})),
    )?;
    let pattern_height = lfo_section_required_height(true);
    let pattern_view = lfo_section_view(
        &pattern_draft,
        1,
        300.,
        pattern_height,
        LfoRateContext::new(120., LfoTransportState::Stopped)?,
    )?;
    let division_slowest_bound_disabled = !division_slowest.rate_increments.coarse_decrease.enabled
        && division_slowest.rate_increments.coarse_decrease.at_bound
        && division_slowest
            .rate_increments
            .coarse_decrease
            .target_wire
            .is_none();
    let division_fastest_bound_disabled = !division_fastest.rate_increments.coarse_increase.enabled
        && division_fastest.rate_increments.coarse_increase.at_bound
        && division_fastest
            .rate_increments
            .coarse_increase
            .target_wire
            .is_none();
    let free_lower_bound_disabled = !free_lowest.rate_increments.coarse_decrease.enabled
        && free_lowest.rate_increments.coarse_decrease.at_bound
        && free_lowest
            .rate_increments
            .coarse_decrease
            .target_wire
            .is_none();
    let free_upper_bound_disabled = !free_highest.rate_increments.coarse_increase.enabled
        && free_highest.rate_increments.coarse_increase.at_bound
        && free_highest
            .rate_increments
            .coarse_increase
            .target_wire
            .is_none();
    let free_partial_steps_disabled_explicit = [
        &free_near_lowest.rate_increments.coarse_decrease,
        &free_near_highest.rate_increments.coarse_increase,
    ]
    .into_iter()
    .all(|button| {
        !button.enabled
            && !button.at_bound
            && button.target_wire.is_none()
            && button.disabled_reason.as_ref().is_some_and(|reason| {
                reason.contains("less than one reversible canonical increment")
            })
            && button.accessibility_value.contains("Disabled:")
    });
    let fine_lower_bound_disabled = !fine_lowest.rate_increments.fine_decrease.enabled
        && fine_lowest.rate_increments.fine_decrease.at_bound
        && fine_lowest
            .rate_increments
            .fine_decrease
            .target_wire
            .is_none();
    let fine_upper_bound_disabled = !fine_highest.rate_increments.fine_increase.enabled
        && fine_highest.rate_increments.fine_increase.at_bound
        && fine_highest
            .rate_increments
            .fine_increase
            .target_wire
            .is_none();
    let pattern_coarse_disabled_explicit = [
        &pattern_view.rate_increments.coarse_decrease,
        &pattern_view.rate_increments.coarse_increase,
    ]
    .into_iter()
    .all(|button| {
        !button.enabled
            && button.target_wire.is_none()
            && button
                .disabled_reason
                .as_ref()
                .is_some_and(|reason| reason.contains("rate pattern owns the step timing"))
            && button.accessibility_value.contains("Disabled:")
            && button.accessibility_value.contains("rate pattern")
    }) && pattern_view.rate_increments.fine_increase.enabled;
    let bound_reasons_explicit =
        [
            &division_slowest.rate_increments.coarse_decrease,
            &division_fastest.rate_increments.coarse_increase,
            &free_lowest.rate_increments.coarse_decrease,
            &free_highest.rate_increments.coarse_increase,
            &fine_lowest.rate_increments.fine_decrease,
            &fine_highest.rate_increments.fine_increase,
        ]
        .into_iter()
        .all(|button| {
            button.disabled_reason.as_ref().is_some_and(|reason| {
                reason.contains("bound") && reason.contains(&button.bound_text)
            }) && button.accessibility_value.contains("Disabled:")
        });
    let accessibility_targets_explicit = [
        &compact.rate_increments.coarse_decrease,
        &compact.rate_increments.coarse_increase,
        &compact.rate_increments.fine_decrease,
        &compact.rate_increments.fine_increase,
    ]
    .into_iter()
    .all(|button| {
        button.accessibility_label.contains(&button.caption)
            && button.accessibility_value.contains("Current:")
            && button.accessibility_value.contains("Tap target:")
            && button.accessibility_help.contains("Explicit bounds")
            && button
                .accessibility_help
                .contains("opposite increment restores the prior value")
    });
    let rate_increment_hit_targets_valid =
        increment_hit_targets_valid(&compact) && increment_hit_targets_valid(&expanded);

    let expected_sync_order: [(&str, i64); 21] = [
        ("1/1D", 5_760),
        ("1/1", 3_840),
        ("1/2D", 2_880),
        ("1/1T", 2_560),
        ("1/2", 1_920),
        ("1/4D", 1_440),
        ("1/2T", 1_280),
        ("1/4", 960),
        ("1/8D", 720),
        ("1/4T", 640),
        ("1/8", 480),
        ("1/16D", 360),
        ("1/8T", 320),
        ("1/16", 240),
        ("1/32D", 180),
        ("1/16T", 160),
        ("1/32", 120),
        ("1/64D", 90),
        ("1/32T", 80),
        ("1/64", 60),
        ("1/64T", 40),
    ];
    let sync_order = &compact.rate_increments.sync_divisions;
    let sync_order_values = sync_order
        .divisions
        .iter()
        .map(|division| division.value.clone())
        .collect::<Vec<_>>();
    let sync_order_ticks = sync_order
        .divisions
        .iter()
        .map(|division| division.ticks)
        .collect::<Vec<_>>();
    let sync_order_seconds_at_120 = sync_order
        .divisions
        .iter()
        .map(|division| division.seconds)
        .collect::<Vec<_>>();
    let sync_ordered_across_feels_exact = sync_order_values
        .iter()
        .map(String::as_str)
        .zip(sync_order_ticks.iter().copied())
        .eq(expected_sync_order)
        && sync_order_ticks.windows(2).all(|pair| pair[0] > pair[1]);
    let sync_order_endpoints_exact = sync_order.divisions.first().is_some_and(|division| {
        division.value == "1/1D" && division.ticks == 5_760 && division.order_index == 0
    }) && sync_order.divisions.last().is_some_and(|division| {
        division.value == "1/64T" && division.ticks == 40 && division.order_index == 20
    });
    let sync_order_unique_durations = sync_order_ticks.windows(2).all(|pair| pair[0] != pair[1]);
    let sync_order_seconds_exact = sync_order.divisions.iter().all(|division| {
        division
            .seconds
            .is_some_and(|seconds| (seconds - division.ticks as f64 / 1_920.).abs() <= 1e-12)
            && division
                .hz
                .is_some_and(|hz| (hz - 1_920. / division.ticks as f64).abs() <= 1e-9)
    }) && sync_order.divisions.iter().any(|division| {
        division.value == "1/4"
            && division.seconds == Some(0.5)
            && division.hz == Some(2.)
            && division.duration_text == "500 ms"
    });
    let sync_tie_policy_explicit = sync_order.tie_policy
        == "equal durations deterministically retain canonical descriptor order"
        && sync_order.ordering.contains("slowest-to-fastest")
        && sync_order
            .commit_policy
            .contains("explicit host activation")
        && compact
            .rate_increments
            .coarse_increase
            .accessibility_help
            .contains("ties retain canonical descriptor order")
        && compact
            .rate_increments
            .coarse_increase
            .accessibility_help
            .contains("explicitly commits only the previewed target wire");

    let mut explicit_commit_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let opening_patch = explicit_commit_draft.patch().clone();
    let opening_revision = explicit_commit_draft.edit_revision();
    let explicit_commit_view = lfo_section_view(
        &explicit_commit_draft,
        1,
        300.,
        lfo_section_required_height(true),
        LfoRateContext::new(120., LfoTransportState::Stopped)?,
    )?;
    let explicit_button = &explicit_commit_view.rate_increments.coarse_increase;
    let explicit_commit_nonmutating = explicit_commit_draft.patch() == &opening_patch
        && explicit_commit_draft.edit_revision() == opening_revision;
    let explicit_commit_single_edit_exact = if let Some(target_wire) = &explicit_button.target_wire
    {
        let key = explicit_button.key.clone();
        let target_wire = target_wire.clone();
        explicit_commit_draft.set(&key, target_wire.clone())?;
        explicit_commit_draft.value(&key).as_ref() == Some(&target_wire)
            && explicit_commit_draft.edit_revision() == opening_revision.wrapping_add(1)
    } else {
        false
    };

    let (missing_tempo_draft, mut missing_tempo_view) = increment_case_view(target, &[])?;
    lfo_section_tempo_unavailable(&mut missing_tempo_view, LfoTransportState::Unavailable)?;
    let rate_control = ScalarControl::bind(&missing_tempo_draft, "lfo1.rate")
        .ok_or("Missing LFO rate control for tempo-loss stepper vector")?;
    let fine_control = ScalarControl::bind(&missing_tempo_draft, "lfo1.fine")
        .ok_or("Missing LFO fine control for tempo-loss stepper vector")?;
    let missing_tempo_strip = lfo_rate_increment_strip_view_with_sync_tempo(
        &missing_tempo_view.sync,
        &rate_control,
        &fine_control,
        false,
        LfoRateIncrementStripContext {
            sync_bpm: None,
            section_title: "LFO 1",
            bounds: missing_tempo_view.rate_increments.bounds,
            first_focus_order: 1,
        },
    )?;
    let sync_tempo_loss_explicit = missing_tempo_strip.sync_divisions.tempo_state
        == LfoSyncDivisionTempoState::Unavailable
        && missing_tempo_strip.sync_divisions.bpm.is_none()
        && missing_tempo_strip.sync_divisions.tempo_reason.as_deref()
            == Some("host tempo unavailable")
        && missing_tempo_strip
            .sync_divisions
            .divisions
            .iter()
            .all(|division| {
                division.seconds.is_none()
                    && division.hz.is_none()
                    && division.duration_text == "tempo unavailable"
                    && division
                        .duration_accessibility_text
                        .contains("host tempo is unavailable")
            })
        && [
            &missing_tempo_view.rate_increments.coarse_decrease,
            &missing_tempo_view.rate_increments.coarse_increase,
        ]
        .into_iter()
        .all(|button| {
            !button.accessibility_value.contains("120 BPM")
                && !button.current_accessibility_text.contains("120 BPM")
        });
    let sync_tempo_loss_order_preserved = missing_tempo_strip
        .sync_divisions
        .divisions
        .iter()
        .map(|division| division.value.as_str())
        .eq(sync_order_values.iter().map(String::as_str))
        && missing_tempo_strip.coarse_increase.target_wire
            == missing_tempo_view
                .rate_increments
                .coarse_increase
                .target_wire
        && missing_tempo_strip.coarse_decrease.target_wire
            == missing_tempo_view
                .rate_increments
                .coarse_decrease
                .target_wire;
    let sync_invalid_tempo_rejected = lfo_rate_increment_strip_view_with_sync_tempo(
        &missing_tempo_view.sync,
        &rate_control,
        &fine_control,
        false,
        LfoRateIncrementStripContext {
            sync_bpm: Some(19.),
            section_title: "LFO 1",
            bounds: missing_tempo_view.rate_increments.bounds,
            first_focus_order: 1,
        },
    )
    .is_err();

    let rate_increments = LfoRateIncrementVectorEvidence {
        default_coarse_mode: compact.rate_increments.coarse_mode.clone(),
        default_coarse_key: compact.rate_increments.coarse_key.clone(),
        default_coarse_decrease_target: compact.rate_increments.coarse_decrease.target_text.clone(),
        default_coarse_increase_target: compact.rate_increments.coarse_increase.target_text.clone(),
        default_fine_decrease_target: compact.rate_increments.fine_decrease.target_text.clone(),
        default_fine_increase_target: compact.rate_increments.fine_increase.target_text.clone(),
        division_increment_reverse_exact,
        free_increment_reverse_exact,
        fine_increment_reverse_exact,
        division_slowest_bound_disabled,
        division_fastest_bound_disabled,
        free_lower_bound_disabled,
        free_upper_bound_disabled,
        free_partial_steps_disabled_explicit,
        fine_lower_bound_disabled,
        fine_upper_bound_disabled,
        pattern_coarse_disabled_explicit,
        bound_reasons_explicit,
        accessibility_targets_explicit,
        hit_targets_valid: rate_increment_hit_targets_valid,
        sync_order_values,
        sync_order_ticks,
        sync_order_seconds_at_120,
        sync_ordered_across_feels_exact,
        sync_order_endpoints_exact,
        sync_order_unique_durations,
        sync_audible_seconds_exact: sync_order_seconds_exact,
        sync_tie_policy_explicit,
        sync_tempo_loss_explicit,
        sync_tempo_loss_order_preserved,
        sync_invalid_tempo_rejected,
        explicit_commit_nonmutating,
        explicit_commit_single_edit_exact,
    };
    if !division_increment_reverse_exact
        || !free_increment_reverse_exact
        || !fine_increment_reverse_exact
        || !division_slowest_bound_disabled
        || !division_fastest_bound_disabled
        || !free_lower_bound_disabled
        || !free_upper_bound_disabled
        || !free_partial_steps_disabled_explicit
        || !fine_lower_bound_disabled
        || !fine_upper_bound_disabled
        || !pattern_coarse_disabled_explicit
        || !bound_reasons_explicit
        || !accessibility_targets_explicit
        || !rate_increment_hit_targets_valid
        || !sync_ordered_across_feels_exact
        || !sync_order_endpoints_exact
        || !sync_order_unique_durations
        || !sync_order_seconds_exact
        || !sync_tie_policy_explicit
        || !sync_tempo_loss_explicit
        || !sync_tempo_loss_order_preserved
        || !sync_invalid_tempo_rejected
        || !explicit_commit_nonmutating
        || !explicit_commit_single_edit_exact
    {
        return Err(format!(
            "LFO rate increment vectors mismatch: {rate_increments:?}"
        ));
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
    let default_rate_display_kind = compact.rate_display.kind;
    let default_rate_display_text = compact.rate_display.text.clone();
    let default_rate_display_accessibility = compact.rate_display.accessibility_text.clone();
    let default_period_text = compact.rate_display.periods.text.clone();
    let default_period_accessibility = compact.rate_display.periods.accessibility_text.clone();
    let division_choice_labels_include_hz =
        choice_option(&compact.sync, "1/8T")?.label == "1/8T · 6.00 Hz";
    if default_rate_display_kind != LfoRateDisplayKind::FixedDivision
        || default_rate_display_text != "1/4 = 2.00 Hz at 120 BPM · transport stopped"
        || !default_rate_display_accessibility.contains("period of 960 ticks")
        || !default_rate_display_accessibility.contains("does not create a second clock")
        || default_period_text != "period 960 ticks · 500 ms · exact grid"
        || !default_period_accessibility.contains("an exact musical ratio on the 960-PPQ grid")
        || !default_period_accessibility.contains("host tempo of 120 BPM")
        || !division_choice_labels_include_hz
    {
        return Err(format!(
            "default LFO rate conversion display mismatch: {default_rate_display_text} / {default_rate_display_accessibility}"
        ));
    }
    let compact_waveform_cycles = compact
        .preview
        .waveform_cycles
        .ok_or("default LFO preview missing waveform cycles")?;
    let compact_waveform_span_ticks = compact
        .preview
        .waveform_span_ticks
        .ok_or("default LFO preview missing waveform span")?;
    let compact_preview_accessibility_value = compact.preview.accessibility_value.clone();
    if compact_waveform_cycles != 8.
        || compact_waveform_span_ticks != 7680.
        || compact_preview_accessibility_value
            != "sine modulation shape; synced division 1/4, 2.00 Hz. Preview spans 8 cycles over 7680 ticks at 120 BPM."
    {
        return Err(format!(
            "default compact LFO cycle preview mismatch: cycles {compact_waveform_cycles} span {compact_waveform_span_ticks} value {compact_preview_accessibility_value}"
        ));
    }

    let default_origin_free_enabled = choice_option(&compact.origin, "free")?.enabled;
    let default_origin_note_enabled = choice_option(&compact.origin, "note")?.enabled;
    if default_origin_free_enabled || !default_origin_note_enabled {
        return Err("default LFO origin availability mismatch".into());
    }

    commit_scalar_type(&mut draft, "lfo1.sync", "free")?;
    let free_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let free_rate_enabled_after_free_sync = free_view.scalar_controls[0].enabled;
    let free_origin_enabled_after_free_sync = choice_option(&free_view.origin, "free")?.enabled;
    if !free_rate_enabled_after_free_sync || !free_origin_enabled_after_free_sync {
        return Err("free sync did not activate free rate/free origin state".into());
    }
    commit_scalar_type(&mut draft, "lfo1.rate", "2 Hz")?;
    commit_scalar_type(&mut draft, "lfo1.origin", "free")?;
    let free_rate_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let free_rate_text = free_rate_view.rate_label.clone();
    let division_disabled_while_origin_free = !choice_option(&free_rate_view.sync, "1/4")?.enabled;
    if free_rate_text != "2.00 Hz" || !division_disabled_while_origin_free {
        return Err(format!(
            "free rate/origin conditional mismatch: {free_rate_text}, division disabled {division_disabled_while_origin_free}"
        ));
    }
    let free_rate_display_text = free_rate_view.rate_display.text.clone();
    if free_rate_view.rate_display.kind != LfoRateDisplayKind::Free
        || free_rate_display_text != "free rate 2.00 Hz · tempo independent"
    {
        return Err(format!(
            "free LFO rate display mismatch: {free_rate_display_text}"
        ));
    }

    let free_preview_accessibility_value = free_rate_view.preview.accessibility_value.clone();
    if free_preview_accessibility_value
        != "sine modulation shape; free-running rate 2.00 Hz. Preview spans 8 cycles over 7680 ticks at 120 BPM."
    {
        return Err(format!(
            "free LFO spoken cycle preview mismatch: {free_preview_accessibility_value}"
        ));
    }

    commit_scalar_type(&mut draft, "lfo1.rate", "1 Hz")?;
    let slow_free_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let slow_free_waveform_cycles = slow_free_view
        .preview
        .waveform_cycles
        .ok_or("slow free LFO preview missing waveform cycles")?;
    let slow_free_waveform_span_ticks = slow_free_view
        .preview
        .waveform_span_ticks
        .ok_or("slow free LFO preview missing waveform span")?;
    let slow_free_preview_accessibility_value = slow_free_view.preview.accessibility_value.clone();
    if slow_free_waveform_cycles != 4.
        || slow_free_waveform_span_ticks != 7680.
        || slow_free_preview_accessibility_value
            != "sine modulation shape; free-running rate 1.00 Hz. Preview spans 4 cycles over 7680 ticks at 120 BPM."
    {
        return Err(format!(
            "slow free compact cycle preview mismatch: cycles {slow_free_waveform_cycles} span {slow_free_waveform_span_ticks} value {slow_free_preview_accessibility_value}"
        ));
    }

    commit_scalar_type(&mut draft, "lfo1.origin", "transport")?;
    commit_scalar_type(&mut draft, "lfo1.sync", "1/8T")?;
    let triplet_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let triplet_division_label = triplet_view.division_label.clone();
    if triplet_division_label.as_deref() != Some("1/8T") || triplet_view.scalar_controls[0].enabled
    {
        return Err("triplet division label/free-rate inactive mismatch".into());
    }
    let triplet_waveform_cycles = triplet_view
        .preview
        .waveform_cycles
        .ok_or("triplet LFO preview missing waveform cycles")?;
    let triplet_waveform_span_ticks = triplet_view
        .preview
        .waveform_span_ticks
        .ok_or("triplet LFO preview missing waveform span")?;
    if triplet_waveform_cycles != 8. || triplet_waveform_span_ticks != 2560. {
        return Err(format!(
            "triplet compact cycle preview mismatch: cycles {triplet_waveform_cycles} span {triplet_waveform_span_ticks}"
        ));
    }
    commit_scalar_type(&mut draft, "lfo1.fine", "2")?;
    let fine_rate_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let fine_multiplier_display_text = fine_rate_view.rate_display.text.clone();
    if fine_multiplier_display_text
        != "1/8T = 6.00 Hz × fine 2.00 = 12.00 Hz at 120 BPM · transport stopped"
        || fine_rate_view.rate_display.effective_hz != Some(12.)
    {
        return Err(format!(
            "fine-multiplied LFO rate display mismatch: {fine_multiplier_display_text}"
        ));
    }
    commit_scalar_reset(&mut draft, "lfo1.fine")?;

    commit_scalar_type(&mut draft, "lfo1.shape", "pulse")?;
    let pulse_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let width_enabled_for_pulse = pulse_view.scalar_controls[5].enabled;
    commit_scalar_type(&mut draft, "lfo1.shape", "square")?;
    let square_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let width_disabled_for_square = !square_view.scalar_controls[5].enabled;
    commit_scalar_type(&mut draft, "lfo1.shape", "steps")?;
    let steps_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let count_enabled_for_steps = steps_view.scalar_controls[6].enabled;
    commit_scalar_type(&mut draft, "lfo1.count", "32")?;
    let steps32_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let steps32_waveform_cycles = steps32_view
        .preview
        .waveform_cycles
        .ok_or("steps LFO preview missing waveform cycles")?;
    let steps32_waveform_span_ticks = steps32_view
        .preview
        .waveform_span_ticks
        .ok_or("steps LFO preview missing waveform span")?;
    if steps32_waveform_cycles != 5. || steps32_waveform_span_ticks != 1600. {
        return Err(format!(
            "steps compact cycle preview mismatch: cycles {steps32_waveform_cycles} span {steps32_waveform_span_ticks}"
        ));
    }
    commit_scalar_type(&mut draft, "lfo1.shape", "sine")?;
    let sine_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let count_disabled_for_sine = !sine_view.scalar_controls[6].enabled;
    if !width_enabled_for_pulse
        || !width_disabled_for_square
        || !count_enabled_for_steps
        || !count_disabled_for_sine
    {
        return Err("LFO shape-dependent inactive scalar state mismatch".into());
    }

    let shape_cycle_forward_preview_text = compact.shape_cycle.preview_text.clone();
    let shape_cycle_forward_target_value = compact.shape_cycle.target_value.clone();
    let shape_cycle_backward_target_value =
        lfo_choice_cycle_view(&compact.shape, LfoChoiceCycleDirection::Backward)?
            .target_value
            .clone();
    let sync_cycle_forward_preview_text = compact.sync_cycle.preview_text.clone();
    let shape_option_accessibility_label = choice_option(&compact.shape, "saw-up")?
        .accessibility_label
        .clone();
    let sync_free_accessibility_label = choice_option(&compact.sync, "free")?
        .accessibility_label
        .clone();
    let sync_division_accessibility_label = choice_option(&compact.sync, "1/8T")?
        .accessibility_label
        .clone();
    let cycle_accessibility_help_explicit = compact
        .shape_cycle
        .accessibility_help
        .contains("previews the next enabled value before activation")
        && compact
            .shape_cycle
            .accessibility_help
            .contains("disabled candidates are skipped and are never written");
    if shape_cycle_forward_preview_text != "→ triangle"
        || shape_cycle_forward_target_value.as_deref() != Some("triangle")
        || shape_cycle_backward_target_value.as_deref() != Some("steps")
        || sync_cycle_forward_preview_text != "→ 1/4D"
        || shape_option_accessibility_label != "saw up modulation shape"
        || sync_free_accessibility_label != "free-running rate"
        || sync_division_accessibility_label != "synced division 1/8 triplet, 6.00 Hz"
        || !cycle_accessibility_help_explicit
    {
        return Err(format!(
            "LFO compact cycle/spoken-label vector mismatch: shape preview {shape_cycle_forward_preview_text} forward {shape_cycle_forward_target_value:?} backward {shape_cycle_backward_target_value:?} sync preview {sync_cycle_forward_preview_text} labels {shape_option_accessibility_label}/{sync_free_accessibility_label}/{sync_division_accessibility_label} help {cycle_accessibility_help_explicit}"
        ));
    }

    let mut cycle_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    let cycle_start_view = lfo1_section_view(&cycle_draft, 300., compact_height, rate_context)?;
    let forward_wire = cycle_start_view
        .shape_cycle
        .target_wire
        .clone()
        .ok_or("LFO cycle vector missing forward target wire")?;
    cycle_draft.set("lfo1.shape", forward_wire)?;
    let cycled_forward_view = lfo1_section_view(&cycle_draft, 300., compact_height, rate_context)?;
    let shape_cycle_activation_reaches_triangle = cycled_forward_view.shape.value == "triangle";
    let backward = lfo_choice_cycle_view(
        &cycled_forward_view.shape,
        LfoChoiceCycleDirection::Backward,
    )?;
    let backward_wire = backward
        .target_wire
        .clone()
        .ok_or("LFO cycle vector missing backward target wire")?;
    cycle_draft.set("lfo1.shape", backward_wire)?;
    let cycled_backward_view = lfo1_section_view(&cycle_draft, 300., compact_height, rate_context)?;
    let shape_cycle_backward_returns_sine = cycled_backward_view.shape.value == "sine";

    // Canonical Forge currently enables every shape. This adapts the real
    // shape lane as a disabled-candidate conformance fixture without claiming
    // a new synthesis restriction; the following sync fixture uses a real
    // canonical rate-pattern state where Free is genuinely unavailable.
    let mut skip_lane = compact.shape.clone();
    skip_lane.choices[1].enabled = false;
    skip_lane.choices[1].disabled_reason = Some("test-disabled shape".into());
    let skipping = lfo_choice_cycle_view(&skip_lane, LfoChoiceCycleDirection::Forward)?;
    let shape_cycle_skips_disabled_candidate = skipping.target_value.as_deref() == Some("saw-up");

    let mut unavailable_lane = compact.shape.clone();
    for choice in &mut unavailable_lane.choices {
        if !choice.selected {
            choice.enabled = false;
            choice.disabled_reason = Some("test-disabled shape".into());
        }
    }
    let no_target = lfo_choice_cycle_view(&unavailable_lane, LfoChoiceCycleDirection::Forward)?;
    let before_disabled_activation = cycle_draft.patch().clone();
    if let Some(wire) = &no_target.target_wire {
        cycle_draft.set("lfo1.shape", wire.clone())?;
    }
    let shape_cycle_no_enabled_target_nonmutating = !no_target.enabled
        && no_target.target_wire.is_none()
        && no_target.disabled_reason.is_some()
        && cycle_draft.patch() == &before_disabled_activation;

    let mut disabled_sync_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    commit_scalar_type(&mut disabled_sync_draft, "lfo1.sync", "1/64T")?;
    disabled_sync_draft.pattern(
        "lfo1.pattern",
        Some(json!({"mode":"continuous","steps":[{"length":"1/4","rate":"1/4"}]})),
    )?;
    let before_disabled_cycle = disabled_sync_draft.patch().clone();
    let disabled_sync_view =
        lfo1_section_view(&disabled_sync_draft, 300., compact_height, rate_context)?;
    let sync_free_disabled_in_cycle_fixture =
        !choice_option(&disabled_sync_view.sync, "free")?.enabled;
    let skipping_real =
        lfo_choice_cycle_view(&disabled_sync_view.sync, LfoChoiceCycleDirection::Forward)?;
    let sync_cycle_skips_real_disabled_free = sync_free_disabled_in_cycle_fixture
        && skipping_real.target_value.as_deref() == Some("1/1")
        && skipping_real.target_wire.is_some()
        && disabled_sync_draft.patch() == &before_disabled_cycle;
    if !shape_cycle_activation_reaches_triangle
        || !shape_cycle_backward_returns_sine
        || !shape_cycle_skips_disabled_candidate
        || !shape_cycle_no_enabled_target_nonmutating
        || !sync_cycle_skips_real_disabled_free
    {
        return Err(format!(
            "LFO compact cycle mutation vector mismatch: forward {shape_cycle_activation_reaches_triangle} backward {shape_cycle_backward_returns_sine} skip {shape_cycle_skips_disabled_candidate} disabled-noop {shape_cycle_no_enabled_target_nonmutating} real-sync-skip {sync_cycle_skips_real_disabled_free}"
        ));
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
    let canonical_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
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
    let global_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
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
    let pattern_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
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
    let pattern_rate_display_kind = pattern_view.rate_display.kind;
    let pattern_rate_display_text = pattern_view.rate_display.text.clone();
    if pattern_rate_display_kind != LfoRateDisplayKind::RatePattern
        || pattern_rate_display_text
            != "rate pattern active · no single fixed rate · transport stopped"
    {
        return Err(format!(
            "pattern LFO rate display mismatch: {pattern_rate_display_text}"
        ));
    }

    draft.pattern("lfo1.pattern", None)?;
    commit_scalar_type(&mut draft, "lfo1.sync", "free")?;
    commit_scalar_type(&mut draft, "lfo1.rate", "2 Hz")?;
    commit_scalar_type(&mut draft, "lfo2.sync", "free")?;
    commit_scalar_type(&mut draft, "lfo2.rate", "4 Hz")?;
    let lfo1_view = lfo_section_view(&draft, 1, 300., compact_height, rate_context)?;
    let lfo2_view = lfo_section_view(&draft, 2, 300., compact_height, rate_context)?;
    let independent_rate_labels = [lfo1_view.rate_label.clone(), lfo2_view.rate_label.clone()];
    if independent_rate_labels != ["2.00 Hz".to_owned(), "4.00 Hz".to_owned()] {
        return Err(format!(
            "independent LFO rate state mismatch: {independent_rate_labels:?}"
        ));
    }

    let conversion_specs = [
        (
            "triplet-60-stopped",
            "1/8T",
            60.,
            320,
            3.,
            "1/8T = 3.00 Hz at 60 BPM · transport stopped",
            "1/8T · 3.00 Hz",
        ),
        (
            "triplet-112-stopped",
            "1/8T",
            112.,
            320,
            5.6,
            "1/8T = 5.60 Hz at 112 BPM · transport stopped",
            "1/8T · 5.60 Hz",
        ),
        (
            "triplet-180-stopped",
            "1/8T",
            180.,
            320,
            9.,
            "1/8T = 9.00 Hz at 180 BPM · transport stopped",
            "1/8T · 9.00 Hz",
        ),
        (
            "dotted-60-stopped",
            "1/8D",
            60.,
            720,
            60. * 16. / 720.,
            "1/8D = 1.33 Hz at 60 BPM · transport stopped",
            "1/8D · 1.33 Hz",
        ),
        (
            "dotted-112-stopped",
            "1/8D",
            112.,
            720,
            112. * 16. / 720.,
            "1/8D = 2.49 Hz at 112 BPM · transport stopped",
            "1/8D · 2.49 Hz",
        ),
        (
            "dotted-180-stopped",
            "1/8D",
            180.,
            720,
            4.,
            "1/8D = 4.00 Hz at 180 BPM · transport stopped",
            "1/8D · 4.00 Hz",
        ),
    ];
    let mut conversion_cases = Vec::with_capacity(conversion_specs.len());
    for (id, division, bpm, _, _, _, _) in conversion_specs {
        conversion_cases.push(lfo_rate_conversion_case(target, id, division, bpm)?);
    }
    let conversion_cases_exact = conversion_cases.iter().zip(conversion_specs).all(
        |(case, (_, division, bpm, ticks, base_hz, text, choice_label))| {
            case.division == division
                && case.bpm == bpm
                && case.transport_state == LfoTransportState::Stopped
                && case.ticks == ticks
                && (case.base_hz - base_hz).abs() <= VECTOR_EPSILON
                && (case.effective_hz - base_hz).abs() <= VECTOR_EPSILON
                && case.text == text
                && case.choice_label == choice_label
                && case.accessibility_text.contains("presentation only")
                && case.accessibility_text.contains("transport is stopped")
        },
    );
    let invalid_rate_tempo_rejected = LfoRateContext::new(f64::NAN, LfoTransportState::Stopped)
        .is_err()
        && LfoRateContext::new(19.99, LfoTransportState::Stopped).is_err()
        && LfoRateContext::new(999.01, LfoTransportState::Stopped).is_err();
    let invalid_rate_division_rejected = lfo_division_rate_conversion("1/3", 120.).is_err()
        && lfo_division_rate_conversion("free", 120.).is_err();
    let mut playing_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    commit_scalar_type(&mut playing_draft, "lfo1.sync", "1/8T")?;
    let playing_view = lfo_section_view(
        &playing_draft,
        1,
        300.,
        compact_height,
        LfoRateContext::new(60., LfoTransportState::Playing)?,
    )?;
    let playing_transport_state_reported = playing_view.rate_display.text
        == "1/8T = 3.00 Hz at 60 BPM · transport playing"
        && playing_view
            .rate_display
            .accessibility_text
            .contains("The transport is playing.");
    let fixed_preview_tempo60_accessibility_value =
        playing_view.preview.accessibility_value.clone();
    if fixed_preview_tempo60_accessibility_value
        != "sine modulation shape; synced division 1/8 triplet, 6.00 Hz. Preview spans 8 cycles over 2560 ticks at 120 BPM."
    {
        return Err(format!(
            "fixed LFO preview frequency at 60 BPM mismatch: {fixed_preview_tempo60_accessibility_value}"
        ));
    }
    commit_scalar_type(&mut playing_draft, "lfo1.fine", "2")?;
    let fixed_fine_view = lfo_section_view(
        &playing_draft,
        1,
        300.,
        compact_height,
        LfoRateContext::new(60., LfoTransportState::Playing)?,
    )?;
    let fixed_preview_tempo60_fine_accessibility_value =
        fixed_fine_view.preview.accessibility_value.clone();
    if fixed_preview_tempo60_fine_accessibility_value
        != "sine modulation shape; synced division 1/8 triplet, 6.00 Hz × fine 2.00 = 12.00 Hz. Preview spans 8 cycles over 1280 ticks at 120 BPM."
    {
        return Err(format!(
            "fine-multiplied fixed LFO preview frequency mismatch: {fixed_preview_tempo60_fine_accessibility_value}"
        ));
    }
    commit_scalar_type(&mut playing_draft, "lfo1.sync", "free")?;
    commit_scalar_type(&mut playing_draft, "lfo1.origin", "free")?;
    commit_scalar_type(&mut playing_draft, "lfo1.rate", "1 Hz")?;
    let fixed_free_view = lfo_section_view(
        &playing_draft,
        1,
        300.,
        compact_height,
        LfoRateContext::new(60., LfoTransportState::Playing)?,
    )?;
    let fixed_preview_free_fine_accessibility_value =
        fixed_free_view.preview.accessibility_value.clone();
    if fixed_preview_free_fine_accessibility_value
        != "sine modulation shape; free-running rate 1.00 Hz × fine 2.00 = 2.00 Hz. Preview spans 8 cycles over 7680 ticks at 120 BPM."
    {
        return Err(format!(
            "free fixed LFO preview frequency mismatch: {fixed_preview_free_fine_accessibility_value}"
        ));
    }
    let period_cases = vec![
        lfo_period_pair_case(target, "fixed-exact-120", &[], 120., false)?,
        lfo_period_pair_case(
            target,
            "fixed-fine-approximate-120",
            &[("lfo1.fine", "1.3")],
            120.,
            false,
        )?,
        lfo_period_pair_case(
            target,
            "free-exact-120",
            &[("lfo1.sync", "free"), ("lfo1.rate", "2 Hz")],
            120.,
            false,
        )?,
        lfo_period_pair_case(
            target,
            "free-approximate-120",
            &[("lfo1.sync", "free"), ("lfo1.rate", "2.7 Hz")],
            120.,
            false,
        )?,
        lfo_period_pair_case(
            target,
            "free-exact-60",
            &[("lfo1.sync", "free"), ("lfo1.rate", "2 Hz")],
            60.,
            false,
        )?,
        lfo_period_pair_case(target, "fixed-exact-60", &[], 60., false)?,
        lfo_period_pair_case(target, "pattern-unavailable", &[], 120., true)?,
    ];
    let expected_period_cases = [
        (
            "fixed-exact-120",
            120.,
            Some(960.),
            Some(0.5),
            LfoPeriodRatioPrecision::Exact,
            "period 960 ticks · 500 ms · exact grid",
        ),
        (
            "fixed-fine-approximate-120",
            120.,
            Some(960. / 1.3),
            Some(0.5 / 1.3),
            LfoPeriodRatioPrecision::Approximate,
            "period ≈738.46 ticks · ≈384.6 ms · approximate grid",
        ),
        (
            "free-exact-120",
            120.,
            Some(960.),
            Some(0.5),
            LfoPeriodRatioPrecision::Exact,
            "period 960 ticks · 500 ms · exact at tempo",
        ),
        (
            "free-approximate-120",
            120.,
            Some(1920. / 2.7),
            Some(1. / 2.7),
            LfoPeriodRatioPrecision::Approximate,
            "period ≈711.11 ticks · ≈370.4 ms · approximate at tempo",
        ),
        (
            "free-exact-60",
            60.,
            Some(480.),
            Some(0.5),
            LfoPeriodRatioPrecision::Exact,
            "period 480 ticks · 500 ms · exact at tempo",
        ),
        (
            "fixed-exact-60",
            60.,
            Some(960.),
            Some(1.),
            LfoPeriodRatioPrecision::Exact,
            "period 960 ticks · 1 s · exact grid",
        ),
        (
            "pattern-unavailable",
            120.,
            None,
            None,
            LfoPeriodRatioPrecision::Unavailable,
            "period unavailable · rate pattern active",
        ),
    ];
    let option_close = |actual: Option<f64>, expected: Option<f64>| match (actual, expected) {
        (Some(actual), Some(expected)) => (actual - expected).abs() <= VECTOR_EPSILON,
        (None, None) => true,
        _ => false,
    };
    let period_cases_exact = period_cases.len() == expected_period_cases.len()
        && period_cases.iter().zip(expected_period_cases).all(
            |(case, (id, bpm, ticks, seconds, precision, text))| {
                case.id == id
                    && case.bpm == bpm
                    && option_close(case.ticks, ticks)
                    && option_close(case.seconds, seconds)
                    && case.ratio_precision == precision
                    && case.text == text
            },
        );
    let period_spoken_readout_explicit = period_cases[..6].iter().all(|case| {
        case.accessibility_text.contains("Effective LFO period is")
            && case
                .accessibility_text
                .contains("canonical fine multiplier")
            && (case.accessibility_text.contains(" millisecond")
                || case.accessibility_text.contains(" second"))
    }) && period_cases[6]
        .accessibility_text
        .contains("No single LFO period is available");
    let period_tempo_context_explicit = [0, 1, 5].into_iter().all(|index| {
        period_cases[index]
            .accessibility_text
            .contains("tick period comes from the selected division")
    }) && [2, 3, 4].into_iter().all(|index| {
        let text = &period_cases[index].accessibility_text;
        text.contains("time period comes from the free rate and is tempo independent")
            && text.contains("without becoming tempo locked")
    });
    let pattern_period_unavailable = period_cases[6].ticks.is_none()
        && period_cases[6].seconds.is_none()
        && period_cases[6].ratio_precision == LfoPeriodRatioPrecision::Unavailable
        && period_cases[6]
            .accessibility_text
            .contains("unavailable rather than approximated");
    if !period_cases_exact
        || !period_spoken_readout_explicit
        || !period_tempo_context_explicit
        || !pattern_period_unavailable
    {
        return Err(format!(
            "LFO paired period vector mismatch: exact {period_cases_exact} spoken {period_spoken_readout_explicit} tempo {period_tempo_context_explicit} unavailable {pattern_period_unavailable} cases {period_cases:?}"
        ));
    }

    let sync_preview_cases = vec![
        lfo_sync_preview_case(
            target,
            "free-exact-quarter",
            &[("lfo1.sync", "free"), ("lfo1.rate", "2 Hz")],
            120.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-tie-longer",
            &[("lfo1.sync", "free"), ("lfo1.rate", "4.571428571428571 Hz")],
            120.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-positive-error",
            &[("lfo1.sync", "free"), ("lfo1.rate", "4.2 Hz")],
            120.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-negative-error",
            &[("lfo1.sync", "free"), ("lfo1.rate", "4.8 Hz")],
            120.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-fine-effective-exact",
            &[
                ("lfo1.sync", "free"),
                ("lfo1.rate", "2 Hz"),
                ("lfo1.fine", "0.5×"),
            ],
            120.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-exact-tempo60",
            &[("lfo1.sync", "free"), ("lfo1.rate", "2 Hz")],
            60.,
            false,
        )?,
        lfo_sync_preview_case(
            target,
            "free-fastest-division-boundary",
            &[
                ("lfo1.sync", "free"),
                ("lfo1.rate", "40 Hz"),
                ("lfo1.fine", "2×"),
            ],
            120.,
            false,
        )?,
        lfo_sync_preview_tempo_unavailable_case(target)?,
        lfo_sync_preview_case(target, "fixed-not-applicable", &[], 120., false)?,
        lfo_sync_preview_case(target, "pattern-not-applicable", &[], 120., true)?,
        lfo_sync_preview_minimum_wire_case(target)?,
    ];
    let sync_preview_cases_exact = sync_preview_cases.len() == 11
        && sync_preview_cases[0].id == "free-exact-quarter"
        && sync_preview_cases[0].division.as_deref() == Some("1/4")
        && sync_preview_cases[0].division_ticks == Some(960)
        && option_close(sync_preview_cases[0].error_ticks, Some(0.))
        && sync_preview_cases[0].exact_match
        && sync_preview_cases[0].text == "nearest sync 1/4 · exact"
        && sync_preview_cases[1].id == "free-tie-longer"
        && sync_preview_cases[1].division.as_deref() == Some("1/8")
        && sync_preview_cases[1].division_ticks == Some(480)
        && option_close(sync_preview_cases[1].error_ticks, Some(60.))
        && option_close(sync_preview_cases[1].error_seconds, Some(0.03125))
        && sync_preview_cases[1].error_text.as_deref() == Some("+31.25 ms")
        && sync_preview_cases[1].tie
        && !sync_preview_cases[1].exact_match
        && sync_preview_cases[1].text == "nearest sync 1/8 · +31.25 ms slower · tie→longer"
        && sync_preview_cases[2].id == "free-positive-error"
        && sync_preview_cases[2].division.as_deref() == Some("1/8")
        && option_close(sync_preview_cases[2].error_ticks, Some(22.85714285714289))
        && option_close(
            sync_preview_cases[2].error_seconds,
            Some(0.011904761904761918),
        )
        && sync_preview_cases[2].error_text.as_deref() == Some("≈+11.9 ms")
        && sync_preview_cases[2].text == "nearest sync 1/8 · ≈+11.9 ms slower"
        && sync_preview_cases[3].id == "free-negative-error"
        && sync_preview_cases[3].division.as_deref() == Some("1/16D")
        && sync_preview_cases[3].division_ticks == Some(360)
        && option_close(sync_preview_cases[3].error_ticks, Some(-40.))
        && option_close(
            sync_preview_cases[3].error_seconds,
            Some(-0.020833333333333343),
        )
        && sync_preview_cases[3].error_text.as_deref() == Some("≈-20.83 ms")
        && sync_preview_cases[3].text == "nearest sync 1/16D · ≈-20.83 ms faster"
        && sync_preview_cases[4].id == "free-fine-effective-exact"
        && sync_preview_cases[4].division.as_deref() == Some("1/2")
        && option_close(sync_preview_cases[4].effective_hz, Some(1.))
        && sync_preview_cases[4].exact_match
        && sync_preview_cases[5].id == "free-exact-tempo60"
        && sync_preview_cases[5].division.as_deref() == Some("1/8")
        && sync_preview_cases[5].bpm == Some(60.)
        && sync_preview_cases[5].exact_match
        && sync_preview_cases[6].id == "free-fastest-division-boundary"
        && sync_preview_cases[6].division.as_deref() == Some("1/64T")
        && sync_preview_cases[6].division_ticks == Some(40)
        && option_close(sync_preview_cases[6].error_ticks, Some(16.))
        && sync_preview_cases[6].error_text.as_deref() == Some("≈+8.33 ms")
        && sync_preview_cases[7].id == "tempo-unavailable"
        && sync_preview_cases[7].state == LfoSyncPreviewState::Unavailable
        && sync_preview_cases[7].division.is_none()
        && sync_preview_cases[8].id == "fixed-not-applicable"
        && sync_preview_cases[8].state == LfoSyncPreviewState::NotApplicable
        && sync_preview_cases[8].text == "sync preview n/a · division active"
        && sync_preview_cases[9].id == "pattern-not-applicable"
        && sync_preview_cases[9].state == LfoSyncPreviewState::NotApplicable
        && sync_preview_cases[9].text == "sync preview n/a · rate pattern active"
        && sync_preview_cases[10].id == "free-minimum-rate-descriptor-endpoint"
        && sync_preview_cases[10].state == LfoSyncPreviewState::Available
        && sync_preview_cases[10].division.as_deref() == Some("1/1D")
        && sync_preview_cases[10].division_ticks == Some(5_760)
        && option_close(sync_preview_cases[10].error_ticks, Some(-186_240.))
        && option_close(sync_preview_cases[10].error_seconds, Some(-97.))
        && sync_preview_cases[10].error_text.as_deref() == Some("-97 s")
        && sync_preview_cases[10].text == "nearest sync 1/1D · -97 s faster";
    let sync_preview_signed_error_explicit = [1, 2, 3, 6].into_iter().all(|index| {
        let case = &sync_preview_cases[index];
        case.error_ticks.is_some()
            && case.error_seconds.is_some()
            && case.error_text.is_some()
            && case
                .accessibility_text
                .contains("positive error means slower and negative error means faster")
            && (case
                .accessibility_text
                .contains("signed timing error is plus")
                || case
                    .accessibility_text
                    .contains("signed timing error is minus")
                || case
                    .accessibility_text
                    .contains("signed timing error is approximately plus")
                || case
                    .accessibility_text
                    .contains("signed timing error is approximately minus"))
    });
    let sync_preview_deterministic_tie_explicit = {
        let case = &sync_preview_cases[1];
        case.tie
            && case.division.as_deref() == Some("1/8")
            && case.tie_policy == "ties select the longer/slower division"
            && case.accessibility_text.contains("exactly halfway")
            && case
                .accessibility_text
                .contains("deterministic tie selects the longer/slower division")
            && case.text.contains("tie→longer")
    };
    let sync_preview_unavailable_tempo_explicit = {
        let case = &sync_preview_cases[7];
        case.state == LfoSyncPreviewState::Unavailable
            && case.bpm.is_none()
            && case.error_ticks.is_none()
            && case
                .state_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("host tempo is unavailable"))
            && case.accessibility_text.contains("unavailable")
    };
    let sync_preview_not_applicable_modes_explicit = {
        let fixed = &sync_preview_cases[8];
        let pattern = &sync_preview_cases[9];
        fixed
            .state_reason
            .as_deref()
            .is_some_and(|reason| reason.contains("already synchronized"))
            && pattern
                .state_reason
                .as_deref()
                .is_some_and(|reason| reason.contains("rate pattern owns step timing"))
            && fixed.division.is_none()
            && pattern.division.is_none()
    };
    let sync_preview_nonmutating = sync_preview_cases.iter().all(|case| {
        case.view_nonmutating
            && case
                .accessibility_text
                .contains("does not modify the patch")
            && case.tie_policy == "ties select the longer/slower division"
    });
    let sync_preview_invalid_inputs_rejected = [
        (f64::NAN, 1., Some(120.)),
        (0.009, 1., Some(120.)),
        (40.001, 1., Some(120.)),
        (2., f64::NAN, Some(120.)),
        (2., 0.499, Some(120.)),
        (2., 2.001, Some(120.)),
        (2., 1., Some(f64::NAN)),
        (2., 1., Some(19.99)),
        (2., 1., Some(999.01)),
    ]
    .into_iter()
    .all(|(rate, fine, bpm)| {
        lfo_nearest_sync_preview(
            rate,
            fine,
            bpm,
            LogicalRect::new(0., 0., 300., super::lfo::LFO_SECTION_SYNC_PREVIEW_HEIGHT),
        )
        .is_err()
    });
    if !sync_preview_invalid_inputs_rejected {
        return Err("LFO sync preview invalid input rejection mismatch".into());
    }

    if !sync_preview_cases_exact
        || !sync_preview_signed_error_explicit
        || !sync_preview_deterministic_tie_explicit
        || !sync_preview_unavailable_tempo_explicit
        || !sync_preview_not_applicable_modes_explicit
        || !sync_preview_nonmutating
    {
        return Err(format!(
            "LFO sync preview vector mismatch: exact {sync_preview_cases_exact} signed {sync_preview_signed_error_explicit} tie {sync_preview_deterministic_tie_explicit} unavailable {sync_preview_unavailable_tempo_explicit} modes {sync_preview_not_applicable_modes_explicit} nonmutating {sync_preview_nonmutating} cases {sync_preview_cases:?}"
        ));
    }

    let period_entry_specs = vec![
        ("milliseconds-mid", "500 ms", "free", false, Some(0.5)),
        ("seconds-mid", "2 s", "free", false, Some(2.)),
        (
            "milliseconds-fast-endpoint",
            "25 ms",
            "free",
            false,
            Some(0.025),
        ),
        ("seconds-slow-endpoint", "100 s", "free", false, Some(100.)),
        (
            "milliseconds-roundtrip",
            "333 ms",
            "free",
            false,
            Some(0.333),
        ),
        ("ordinary-hertz-unaffected", "2 Hz", "free", false, None),
        (
            "too-short-period-rejected",
            "24 ms",
            "free",
            false,
            Some(0.024),
        ),
        (
            "too-long-period-rejected",
            "101 s",
            "free",
            false,
            Some(101.),
        ),
        ("invalid-suffix-rejected", "500 msec", "free", false, None),
        ("zero-period-rejected", "0 ms", "free", false, None),
        ("fixed-sync-refused", "500 ms", "1/4", false, Some(0.5)),
        ("rate-pattern-refused", "500 ms", "1/4", true, Some(0.5)),
        ("ambiguous-comma-rejected", "30,000 ms", "free", false, None),
    ];
    let mut period_entry_cases = Vec::with_capacity(period_entry_specs.len());
    for (id, input, sync_mode, pattern_active, expected_period) in period_entry_specs {
        period_entry_cases.push(lfo_period_entry_case(
            target,
            id,
            input,
            sync_mode,
            pattern_active,
            expected_period,
        )?);
    }
    let period_entry_cases_exact = period_entry_cases.len() == 13
        && period_entry_cases[0].id == "milliseconds-mid"
        && period_entry_cases[0].accepted
        && period_entry_cases[0].changed
        && option_close(period_entry_cases[0].rate_hz, Some(2.))
        && period_entry_cases[0].readout.as_deref() == Some("2.00 Hz")
        && period_entry_cases[1].id == "seconds-mid"
        && period_entry_cases[1].accepted
        && option_close(period_entry_cases[1].rate_hz, Some(0.5))
        && period_entry_cases[1].readout.as_deref() == Some("0.50 Hz")
        && period_entry_cases[2].id == "milliseconds-fast-endpoint"
        && period_entry_cases[2].accepted
        && option_close(period_entry_cases[2].rate_hz, Some(40.))
        && period_entry_cases[3].id == "seconds-slow-endpoint"
        && period_entry_cases[3].accepted
        && option_close(period_entry_cases[3].rate_hz, Some(0.01))
        && period_entry_cases[4].id == "milliseconds-roundtrip"
        && period_entry_cases[4].accepted
        && period_entry_cases[5].id == "ordinary-hertz-unaffected"
        && period_entry_cases[5].accepted
        && option_close(period_entry_cases[5].rate_hz, Some(2.))
        && period_entry_cases[6..].iter().all(|case| !case.accepted);
    let period_entry_reciprocal_range_explicit = period_entry_cases[2].accepted
        && period_entry_cases[3].accepted
        && !period_entry_cases[6].accepted
        && !period_entry_cases[7].accepted
        && period_entry_cases[6]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Outside control range"))
        && period_entry_cases[7]
            .error
            .as_deref()
            .is_some_and(|error| error.contains("Outside control range"));
    let period_entry_roundtrip_precision_exact = period_entry_cases[..5].iter().all(|case| {
        case.accepted
            && case.changed
            && case
                .expected_rate_hz
                .zip(case.rate_hz)
                .is_some_and(|(expected, actual)| (actual - expected).abs() <= 1e-8)
            && case
                .roundtrip_period_error_seconds
                .is_some_and(|error| error <= 1e-5)
    });
    let period_entry_invalid_suffix_rejected = {
        let case = &period_entry_cases[8];
        !case.accepted && case.error.is_some() && case.nonmutating
    };
    let period_entry_ambiguous_comma_rejected = {
        let case = &period_entry_cases[12];
        !case.accepted
            && case
                .error
                .as_deref()
                .is_some_and(|error| error.contains("Ambiguous comma grouping"))
            && case.nonmutating
    };
    let period_entry_sync_mode_refused = {
        let case = &period_entry_cases[10];
        !case.accepted
            && case
                .error
                .as_deref()
                .is_some_and(|error| error.contains("musical synchronization owns the period"))
            && case.nonmutating
    };
    let period_entry_pattern_refused = {
        let case = &period_entry_cases[11];
        !case.accepted
            && case
                .error
                .as_deref()
                .is_some_and(|error| error.contains("rate pattern owns step timing"))
            && case.nonmutating
    };
    let period_entry_rejections_nonmutating = period_entry_cases[6..]
        .iter()
        .all(|case| !case.accepted && case.nonmutating);
    if !period_entry_cases_exact
        || !period_entry_reciprocal_range_explicit
        || !period_entry_roundtrip_precision_exact
        || !period_entry_invalid_suffix_rejected
        || !period_entry_ambiguous_comma_rejected
        || !period_entry_sync_mode_refused
        || !period_entry_pattern_refused
        || !period_entry_rejections_nonmutating
    {
        return Err(format!(
            "LFO period entry vector mismatch: exact {period_entry_cases_exact} range {period_entry_reciprocal_range_explicit} precision {period_entry_roundtrip_precision_exact} suffix {period_entry_invalid_suffix_rejected} comma {period_entry_ambiguous_comma_rejected} sync {period_entry_sync_mode_refused} pattern {period_entry_pattern_refused} nonmutating {period_entry_rejections_nonmutating} cases {period_entry_cases:?}"
        ));
    }

    if !conversion_cases_exact
        || !invalid_rate_tempo_rejected
        || !invalid_rate_division_rejected
        || !playing_transport_state_reported
    {
        return Err(format!(
            "LFO tempo/division conversion vector mismatch: exact {conversion_cases_exact} invalid tempo {invalid_rate_tempo_rejected} invalid division {invalid_rate_division_rejected} playing {playing_transport_state_reported} cases {conversion_cases:?}"
        ));
    }

    let sync_to_free = validate_lfo_sync_to_free_vectors(target)?;
    let sync_ratio = validate_lfo_sync_ratio_vectors(target)?;
    let sync_phase_pair = validate_lfo_sync_phase_pair_vectors(target)?;
    let sync_phase_pair_contract_text = sync_phase_pair.contract;
    let sync_fit = validate_lfo_sync_fit_vectors(target)?;
    let sync_fit_pair = validate_lfo_sync_fit_pair_vectors(target)?;
    let sync_span_pair = validate_lfo_sync_span_pair_vectors(target)?;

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
        rate_increments,
        sync_to_free,
        sync_ratio,
        sync_phase_pair,
        sync_fit,
        sync_fit_pair,
        sync_span_pair,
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
        default_rate_display_kind,
        default_rate_display_text,
        default_rate_display_accessibility,
        default_period_text,
        default_period_accessibility,
        period_cases_exact,
        period_spoken_readout_explicit,
        period_tempo_context_explicit,
        pattern_period_unavailable,
        period_cases,
        sync_preview_case_count: sync_preview_cases.len(),
        sync_preview_cases_exact,
        sync_preview_signed_error_explicit,
        sync_preview_deterministic_tie_explicit,
        sync_preview_unavailable_tempo_explicit,
        sync_preview_not_applicable_modes_explicit,
        sync_preview_nonmutating,
        sync_preview_invalid_inputs_rejected,
        sync_preview_cases,
        period_entry_case_count: period_entry_cases.len(),
        period_entry_cases_exact,
        period_entry_reciprocal_range_explicit,
        period_entry_roundtrip_precision_exact,
        period_entry_invalid_suffix_rejected,
        period_entry_ambiguous_comma_rejected,
        period_entry_sync_mode_refused,
        period_entry_pattern_refused,
        period_entry_rejections_nonmutating,
        period_entry_cases,
        division_choice_labels_include_hz,
        compact_waveform_cycles,
        compact_waveform_span_ticks,
        compact_preview_accessibility_value,
        free_preview_accessibility_value,
        slow_free_waveform_cycles,
        slow_free_waveform_span_ticks,
        slow_free_preview_accessibility_value,
        fixed_preview_tempo60_accessibility_value,
        fixed_preview_tempo60_fine_accessibility_value,
        fixed_preview_free_fine_accessibility_value,
        triplet_waveform_cycles,
        triplet_waveform_span_ticks,
        steps32_waveform_cycles,
        steps32_waveform_span_ticks,
        free_rate_display_text,
        fine_multiplier_display_text,
        pattern_rate_display_kind,
        pattern_rate_display_text,
        conversion_case_count: conversion_cases.len(),
        conversion_cases_exact,
        conversion_cases,
        invalid_rate_tempo_rejected,
        invalid_rate_division_rejected,
        playing_transport_state_reported,
        typed_min_phase_normalized,
        typed_max_phase_normalized,
        fine_phase_delta,
        width_enabled_for_pulse,
        width_disabled_for_square,
        count_enabled_for_steps,
        count_disabled_for_sine,
        shape_cycle_forward_preview_text,
        shape_cycle_forward_target_value,
        shape_cycle_backward_target_value,
        shape_cycle_activation_reaches_triangle,
        shape_cycle_backward_returns_sine,
        shape_cycle_skips_disabled_candidate,
        shape_cycle_no_enabled_target_nonmutating,
        sync_cycle_skips_real_disabled_free,
        sync_cycle_forward_preview_text,
        shape_option_accessibility_label,
        sync_free_accessibility_label,
        sync_division_accessibility_label,
        cycle_accessibility_help_explicit,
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
        preview_contract: "waveform and gate samples come from analysis::LfoShape using the canonical DSP modulator at the fixed 120 BPM analysis fixture; compact waveform metadata exposes exact cycle count and tick span, accessibility text speaks free-running or synced-rate state, and structural rate patterns hide the waveform rather than approximating a second clock",
        period_contract: "the paired period row exposes the same effective period in canonical 960-PPQ ticks and time units, includes canonical fine, uses host tempo for fixed divisions and for free-rate tick context, marks exact versus approximate current musical ratios without tempo-locking free rates, and leaves rate-pattern periods unavailable rather than approximated",
        sync_preview_contract: "nearest division minimizes absolute 960-PPQ tick-period error from the effective free rate after fine; exact ties select the longer/slower division; positive signed error means slower/longer and negative means faster/shorter; missing host tempo, fixed divisions and rate patterns are explicit and never write the patch",
        entry_contract: "exact entry is canonical scalar input; bare lfo rate values remain hertz, explicit ms/s suffixes on free lfo rate entries are parsed as reciprocal periods through the same canonical physical-value path, descriptor endpoints reject periods outside 25 ms through 100 s, invalid suffixes, ambiguous comma grouping and synchronized or pattern-owned timing refuse mutation, and coarse keyboard movement is 0.01 normalized and continuous fine movement is exactly 0.001 normalized",
        cycle_contract: "compact cycling is read-only until activation; the arrow previews the next enabled canonical choice, forward/backward scans skip disabled candidates, and a lane with no enabled target exposes no wire so activation is non-mutating",
        increment_contract: "tap increments edit the effective coarse rate (free Hz or musical division) or canonical fine multiplier through exact target wires; divisions are ordered by canonical tick duration, disabled candidates are skipped, bounds never wrap, and the opposite tap exposes the original wire when no unrelated edit intervenes",
        sync_to_free_contract: "synchronized-to-free conversion is a captured nonmutating preview using the division base rate at the exact host tempo while canonical fine remains unchanged; missing or invalid tempo, tempo change, stale synchronized state, active rate ownership and free-rate range overflow reject before writing, successful explicit activation writes sync=free plus the paired rate atomically in one draft revision, and every rejection remains synchronized and patch-identical",
        sync_ratio_contract: "synchronized pair ratios are exact effective-period ratios ordered first LFO to second LFO, include canonical fine through exact binary rational arithmetic, expose reduced ratios plus first shared cycles in ticks and beats, remain tempo independent when host tempo is unavailable, make free-running and rate-pattern-owned LFOs explicitly not applicable, and never mutate the patch",
        sync_phase_pair_contract: sync_phase_pair_contract_text,
        sync_fit_contract: "synchronized division fitting derives exact canonical 960-PPQ periods for a positive requested cycle count in a positive rational beat span, returns exact matches or explicit no-match with nearest shorter/faster and longer/slower adjacent divisions and exact resulting cycle counts, exposes canonical wires only for later explicit activation, and never applies either alternative or mutates the patch",
        sync_fit_pair_contract: "paired synchronized fitting composes exact canonical base division fits for two distinct LFOs over one shared rational beat span, reports the least-common-tick shortest common repeat, refuses partial activation when either side lacks an exact fit, rejects active rate-pattern ownership and rechecks captured sync/origin/global/fine/rate-pattern state before commit while allowing unrelated edits, validates the complete paired target before writing both divisions in one draft revision while leaving fine unchanged, and leaves every refusal nonmutating",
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
    pub initial_clipping: super::peak::ClippingHoldState,
    pub initial_clipping_text: &'static str,
    pub initial_value_text: String,
    pub initial_reset_enabled: bool,
    pub quiet_status: PeakIndicatorStatus,
    pub quiet_clipping: super::peak::ClippingHoldState,
    pub quiet_clipping_text: &'static str,
    pub quiet_status_text: String,
    pub quiet_value_text: String,
    pub over_then_low_status: PeakIndicatorStatus,
    pub over_then_low_clipping: super::peak::ClippingHoldState,
    pub over_then_low_clipping_text: &'static str,
    pub over_then_low_value_text: String,
    pub over_latch_survives_lower_current: bool,
    pub reset_status: PeakIndicatorStatus,
    pub reset_clipping: super::peak::ClippingHoldState,
    pub reset_status_text: String,
    pub reset_cleared_over_latch: bool,
    pub reset_does_not_hide_current_over: bool,
    pub reset_over_baseline_survives_quieter_input: bool,
    pub full_scale_status: PeakIndicatorStatus,
    pub full_scale_clipping: super::peak::ClippingHoldState,
    pub full_scale_status_text: String,
    pub invalid_negative_rejected: bool,
    pub invalid_nonfinite_rejected: bool,
    pub invalid_input_preserved_state: bool,
    pub unavailable_after_mark: bool,
    pub unavailable_clipping: super::peak::ClippingHoldState,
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
        || quiet_view.clipping != super::peak::ClippingHoldState::Idle
        || quiet_view.clipping_text != "clip idle"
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
        && over_then_low.clipping == super::peak::ClippingHoldState::Clipping
        && over_then_low.clipping_text == "clip held"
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
        && reset_view.clipping == super::peak::ClippingHoldState::Idle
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
    let reset_does_not_hide_current_over = current_over.status()
        == PeakIndicatorStatus::OverFullScale
        && current_over.clipping_hold_state() == super::peak::ClippingHoldState::Clipping;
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
        || full_scale_view.clipping != super::peak::ClippingHoldState::Idle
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
    let unavailable_after_mark = unavailable_view.status == PeakIndicatorStatus::Unavailable
        && unavailable_view.clipping == super::peak::ClippingHoldState::Unavailable;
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
        initial_compact.frame.clip_bounds,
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
        initial_expanded.frame.clip_bounds,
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
        initial_clipping: initial_compact.clipping,
        initial_clipping_text: initial_compact.clipping_text,
        initial_value_text: initial_compact.value_text.clone(),
        initial_reset_enabled: initial_compact.reset.enabled,
        quiet_status,
        quiet_clipping: quiet_view.clipping,
        quiet_clipping_text: quiet_view.clipping_text,
        quiet_status_text,
        quiet_value_text,
        over_then_low_status: over_then_low.status,
        over_then_low_clipping: over_then_low.clipping,
        over_then_low_clipping_text: over_then_low.clipping_text,
        over_then_low_value_text: over_then_low.value_text.clone(),
        over_latch_survives_lower_current,
        reset_status: reset_view.status,
        reset_clipping: reset_view.clipping,
        reset_status_text: reset_view.status_text.clone(),
        reset_cleared_over_latch,
        reset_does_not_hide_current_over,
        reset_over_baseline_survives_quieter_input,
        full_scale_status: full_scale_view.status,
        full_scale_clipping: full_scale_view.clipping,
        full_scale_status_text: full_scale_view.status_text.clone(),
        invalid_negative_rejected,
        invalid_nonfinite_rejected,
        invalid_input_preserved_state,
        unavailable_after_mark,
        unavailable_clipping: unavailable_view.clipping,
        unavailable_positions_zero,
        current_left_position,
        current_right_position,
        held_position,
        full_scale_position,
        reset_focus_order: initial_compact.reset.focus_order,
        reset_enabled_after_observe: quiet_view.reset.enabled,
        compact_hit_geometry_valid,
        expanded_hit_geometry_valid,
        measurement_contract: "linear host-measured output peak magnitudes; read-only presentation; clipping hold is a measured-presentation latch; no resonance threshold, gain change, audio callback or patch inference",
    })
}

mod matrix_evidence;
mod matrix_inspection_evidence;
mod replacement_evidence;
mod topology;

pub use matrix_evidence::{MatrixSectionVectorReport, validate_matrix_section_vectors};
pub use matrix_inspection_evidence::{
    MatrixInspectionVectorReport, validate_matrix_inspection_vectors,
};
pub use replacement_evidence::{
    ReplacementConfirmationVectorReport, validate_replacement_confirmation_vectors,
};
pub use topology::{
    StaleApplyFixtureReport, TopologyInteractionVector, TopologyRouteWitness, TopologyStageReport,
    TopologyVectorInput, TopologyVectorKind, TopologyVectorOpening, TopologyVectorReport,
    replay_topology_vector, topology_vectors, validate_stale_apply_fixture,
    validate_topology_vector,
};

/// Canonical mutation-path input evidence for one voice lane/state combination.
/// Inactive lanes must reject every input in `rejected_inputs`; active lanes
/// accept the same modalities in `permitted_inputs`. Inspection and focus
/// movement are deliberately outside this mutation-input matrix.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceLaneInputVector {
    pub case: &'static str,
    pub key: String,
    pub enabled: bool,
    pub visible_in_frame: bool,
    pub frame_bounds_exact: bool,
    pub focus_order: usize,
    pub permitted_inputs: Vec<VoiceLaneInput>,
    pub rejected_inputs: Vec<VoiceLaneInput>,
    pub rejection_reason: Option<String>,
}

/// Canonical exact-entry evidence for the voice/glide controls. Inputs are
/// applied through scalar transactions, while disabled-lane entry uses the
/// shared voice input-permission contract rather than host event plumbing.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceExactEntryVectorReport {
    pub seconds_input: &'static str,
    pub seconds_plain: f64,
    pub seconds_readout: String,
    pub milliseconds_input: &'static str,
    pub milliseconds_plain: f64,
    pub milliseconds_readout: String,
    pub localized_decimal_input: &'static str,
    pub localized_decimal_plain: f64,
    pub invalid_input: &'static str,
    pub invalid_error: String,
    pub invalid_rejected_nonmutating: bool,
    pub retry_input: &'static str,
    pub retry_committed: bool,
    pub retry_plain: f64,
    pub minimum_input: &'static str,
    pub minimum_plain: f64,
    pub maximum_input: &'static str,
    pub maximum_plain: f64,
    pub below_range_input: &'static str,
    pub below_range_rejected_nonmutating: bool,
    pub above_range_input: &'static str,
    pub above_range_rejected_nonmutating: bool,
    pub disabled_polyphony_input: &'static str,
    pub disabled_polyphony_open_rejected: bool,
    pub disabled_polyphony_commit_rejected: bool,
    pub disabled_polyphony_rejection_reason: String,
    pub disabled_polyphony_patch_unchanged: bool,
}

/// Canonical evidence for the cohesive Forge voice/polyphony/glide section.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VoiceSectionVectorReport {
    pub exact_entry: VoiceExactEntryVectorReport,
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
    pub compact_frame_lane_bounds_exact: bool,
    pub expanded_frame_lane_bounds_exact: bool,
    pub input_modalities: Vec<VoiceLaneInput>,
    pub lane_input_vectors: Vec<VoiceLaneInputVector>,
    pub inactive_input_contract: &'static str,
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

fn voice_lane_frame_bounds(view: &VoiceSectionView, key: &str) -> Option<LogicalRect> {
    view.frame
        .items
        .iter()
        .find(|item| item.key == key)
        .map(|item| item.bounds)
}

fn voice_frame_lane_bounds_exact(view: &VoiceSectionView) -> bool {
    [
        ("mode", view.mode.bounds),
        ("polyphony", view.polyphony.bounds),
        ("routing", view.routing.bounds),
        ("glide.time", view.glide_time.bounds),
        ("glide.trigger", view.glide_trigger.bounds),
        ("glide.type", view.glide_type.bounds),
    ]
    .into_iter()
    .all(|(key, bounds)| voice_lane_frame_bounds(view, key) == Some(bounds))
}

fn voice_lane_input_vector(
    case: &'static str,
    key: &str,
    enabled: bool,
    activity_text: &str,
    bounds: LogicalRect,
    focus_order: usize,
    view: &VoiceSectionView,
) -> VoiceLaneInputVector {
    let mut permitted_inputs = Vec::new();
    let mut rejected_inputs = Vec::new();
    for input in VoiceLaneInput::ALL {
        if enabled {
            permitted_inputs.push(input);
        } else {
            rejected_inputs.push(input);
        }
    }
    let visible_in_frame = bounds.width > 0.
        && bounds.height > 0.
        && bounds.x >= 0.
        && bounds.y >= 0.
        && bounds.right() <= view.frame.width + 0.01
        && bounds.bottom() <= view.frame.required_height + 0.01;
    VoiceLaneInputVector {
        case,
        key: key.into(),
        enabled,
        visible_in_frame,
        frame_bounds_exact: voice_lane_frame_bounds(view, key) == Some(bounds),
        focus_order,
        permitted_inputs,
        rejected_inputs,
        rejection_reason: (!enabled)
            .then(|| activity_text.to_owned())
            .filter(|reason| !reason.is_empty()),
    }
}

fn voice_lane_input_matrix_valid(vector: &VoiceLaneInputVector) -> bool {
    let all = VoiceLaneInput::ALL.len();
    vector.visible_in_frame
        && vector.frame_bounds_exact
        && if vector.enabled {
            vector.permitted_inputs.len() == all && vector.rejected_inputs.is_empty()
        } else {
            vector.rejected_inputs.len() == all
                && vector.permitted_inputs.is_empty()
                && vector.rejection_reason.is_some()
        }
}

fn commit_choice(draft: &mut Draft, key: &str, value: &str) -> Result<(), String> {
    draft.set(key, Value::String(value.into()))
}

fn commit_voice_glide_type(target: Target, text: &'static str) -> Result<(f64, String), String> {
    let mut draft = fresh_vector_draft(target)?;
    let mut transaction = ScalarTransaction::begin(&draft, "glide.time")
        .ok_or("missing voice exact-entry glide transaction")?;
    transaction.change(&mut draft, Gesture::Type(text.into()))?;
    transaction.commit(&mut draft)?;
    let control = ScalarControl::bind(&draft, "glide.time")
        .ok_or("missing voice exact-entry glide control")?;
    Ok((
        control
            .plain()
            .ok_or("voice exact-entry glide value is not physical seconds")?,
        control.readout(),
    ))
}

fn voice_glide_type_rejected_nonmutating(
    target: Target,
    text: &'static str,
) -> Result<bool, String> {
    let mut draft = fresh_vector_draft(target)?;
    let opening = draft.patch().clone();
    let mut transaction = ScalarTransaction::begin(&draft, "glide.time")
        .ok_or("missing voice range exact-entry transaction")?;
    let rejected = transaction
        .change(&mut draft, Gesture::Type(text.into()))
        .is_err();
    Ok(rejected && draft.patch() == &opening)
}

fn voice_polyphony_exact_entry_if_permitted(
    draft: &mut Draft,
    view: &VoiceSectionView,
    text: &str,
) -> Result<bool, String> {
    if !view
        .polyphony
        .input_permitted(VoiceLaneInput::ExactEntryOpen)
        || !view
            .polyphony
            .input_permitted(VoiceLaneInput::ExactEntryCommit)
    {
        return Ok(false);
    }
    let mut transaction = ScalarTransaction::begin(draft, "polyphony")
        .ok_or("missing voice polyphony exact-entry transaction")?;
    transaction.change(draft, Gesture::Type(text.into()))?;
    Ok(matches!(
        transaction.commit(draft)?,
        ScalarGestureEnd::Commit { changed: true }
    ))
}

fn validate_voice_exact_entry_vectors(
    target: Target,
) -> Result<VoiceExactEntryVectorReport, String> {
    let seconds_input = "0.25 s";
    let (seconds_plain, seconds_readout) = commit_voice_glide_type(target, seconds_input)?;
    let milliseconds_input = "250 ms";
    let (milliseconds_plain, milliseconds_readout) =
        commit_voice_glide_type(target, milliseconds_input)?;
    let localized_decimal_input = "0,25 s";
    let (localized_decimal_plain, _) = commit_voice_glide_type(target, localized_decimal_input)?;

    let invalid_input = "not a time";
    let retry_input = "375 ms";
    let mut retry_draft = fresh_vector_draft(target)?;
    let retry_opening = retry_draft.patch().clone();
    let mut retry_transaction = ScalarTransaction::begin(&retry_draft, "glide.time")
        .ok_or("missing voice retry exact-entry transaction")?;
    let invalid_error =
        match retry_transaction.change(&mut retry_draft, Gesture::Type(invalid_input.into())) {
            Ok(_) => return Err("voice exact-entry invalid input unexpectedly committed".into()),
            Err(error) => error,
        };
    let invalid_rejected_nonmutating = retry_draft.patch() == &retry_opening;
    retry_transaction.change(&mut retry_draft, Gesture::Type(retry_input.into()))?;
    let retry_end = retry_transaction.commit(&mut retry_draft)?;
    let retry_control = ScalarControl::bind(&retry_draft, "glide.time")
        .ok_or("missing voice retry exact-entry control")?;
    let retry_plain = retry_control
        .plain()
        .ok_or("voice retry exact-entry glide value is not physical seconds")?;
    let retry_committed = matches!(retry_end, ScalarGestureEnd::Commit { changed: true });

    let minimum_input = "0 s";
    let (minimum_plain, _) = commit_voice_glide_type(target, minimum_input)?;
    let maximum_input = "2 s";
    let (maximum_plain, _) = commit_voice_glide_type(target, maximum_input)?;
    let below_range_input = "-1 ms";
    let below_range_rejected_nonmutating =
        voice_glide_type_rejected_nonmutating(target, below_range_input)?;
    let above_range_input = "2001 ms";
    let above_range_rejected_nonmutating =
        voice_glide_type_rejected_nonmutating(target, above_range_input)?;

    let mut disabled_draft = fresh_vector_draft(target)?;
    commit_choice(&mut disabled_draft, "mode", "mono")?;
    let disabled_opening = disabled_draft.patch().clone();
    let disabled_height = voice_section_required_height(640.)?;
    let disabled_view = voice_section_view(&disabled_draft, 640., disabled_height)?;
    let disabled_polyphony_input = "16";
    let disabled_entry_committed = voice_polyphony_exact_entry_if_permitted(
        &mut disabled_draft,
        &disabled_view,
        disabled_polyphony_input,
    )?;
    let disabled_polyphony_open_rejected = !disabled_view
        .polyphony
        .input_permitted(VoiceLaneInput::ExactEntryOpen);
    let disabled_polyphony_commit_rejected = !disabled_view
        .polyphony
        .input_permitted(VoiceLaneInput::ExactEntryCommit);
    let disabled_polyphony_rejection_reason = disabled_view
        .polyphony
        .input_rejection_reason(VoiceLaneInput::ExactEntryOpen)
        .unwrap_or_default()
        .to_owned();
    let disabled_polyphony_patch_unchanged =
        !disabled_entry_committed && disabled_draft.patch() == &disabled_opening;

    let report = VoiceExactEntryVectorReport {
        seconds_input,
        seconds_plain,
        seconds_readout,
        milliseconds_input,
        milliseconds_plain,
        milliseconds_readout,
        localized_decimal_input,
        localized_decimal_plain,
        invalid_input,
        invalid_error,
        invalid_rejected_nonmutating,
        retry_input,
        retry_committed,
        retry_plain,
        minimum_input,
        minimum_plain,
        maximum_input,
        maximum_plain,
        below_range_input,
        below_range_rejected_nonmutating,
        above_range_input,
        above_range_rejected_nonmutating,
        disabled_polyphony_input,
        disabled_polyphony_open_rejected,
        disabled_polyphony_commit_rejected,
        disabled_polyphony_rejection_reason,
        disabled_polyphony_patch_unchanged,
    };
    if (report.seconds_plain - 0.25).abs() > VECTOR_EPSILON
        || (report.milliseconds_plain - 0.25).abs() > VECTOR_EPSILON
        || report.seconds_readout != report.milliseconds_readout
        || !report.seconds_readout.contains("ms")
        || (report.localized_decimal_plain - 0.25).abs() > VECTOR_EPSILON
        || report.invalid_error.is_empty()
        || !report.invalid_rejected_nonmutating
        || !report.retry_committed
        || (report.retry_plain - 0.375).abs() > VECTOR_EPSILON
        || report.minimum_plain.abs() > VECTOR_EPSILON
        || (report.maximum_plain - 2.).abs() > VECTOR_EPSILON
        || !report.below_range_rejected_nonmutating
        || !report.above_range_rejected_nonmutating
        || !report.disabled_polyphony_open_rejected
        || !report.disabled_polyphony_commit_rejected
        || report.disabled_polyphony_rejection_reason.is_empty()
        || !report.disabled_polyphony_patch_unchanged
    {
        return Err("voice exact-entry vector semantic mismatch".into());
    }
    Ok(report)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct AuditionTouchVectorReport {
    pub default_key: u8,
    pub default_velocity: u8,
    pub soft_velocity: u8,
    pub hard_velocity: u8,
    pub compare_key: u8,
    pub compare_same_pitch: bool,
    pub selected_key: u8,
    pub selected_velocity: u8,
    pub invalid_key_rejected: bool,
    pub invalid_velocity_rejected: bool,
    pub invalid_selection_nonmutating: bool,
    pub velocity_shortcuts_select_endpoints: bool,
    pub press_sequence: Vec<AuditionIntent>,
    pub release_sequence: Vec<AuditionIntent>,
    pub overlapping_hold_tokens: Vec<u64>,
    pub unknown_release_intent_count: usize,
    pub blur_sequence: Vec<AuditionIntent>,
    pub close_sequence: Vec<AuditionIntent>,
    pub cleanup_clears_holds: bool,
    pub duplicate_release_after_cleanup_empty: bool,
    pub control_count: usize,
    pub compact_required_height: f32,
    pub expanded_required_height: f32,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub focus_order_valid: bool,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub accessibility_valid: bool,
    pub patch_unchanged: bool,
    pub held_summary_empty: String,
    pub held_summary_active: String,
}

/// Validate the host-neutral audition velocity and hold/release intent model.
/// The intent stream is exact because consumers must be able to prove that
/// every token opened by press receives one corresponding note-off on normal
/// release, blur, close and repeated cleanup.
pub fn validate_audition_touch_vectors(
    target: Target,
) -> Result<AuditionTouchVectorReport, String> {
    let opening = json!({"version":1,"set":{}});
    let draft = Draft::new(target, opening.clone())?;
    let before_patch = draft.patch().clone();

    let mut touch = AuditionTouch::default();
    let default_key = touch.key();
    let default_velocity = touch.velocity();
    let compare = touch.compare();
    let (compare_key, compare_same_pitch) = match compare {
        AuditionIntent::CompareVelocities {
            key,
            soft_velocity,
            hard_velocity,
        } => (
            key,
            key == default_key
                && soft_velocity == AUDITION_SOFT_VELOCITY
                && hard_velocity == AUDITION_HARD_VELOCITY,
        ),
        _ => (u8::MAX, false),
    };

    let invalid_key = touch.select_key(200).is_err();
    let invalid_velocity = touch.select_velocity(0).is_err() && touch.select_velocity(128).is_err();
    let before_selection = (touch.key(), touch.velocity());
    let invalid_selection_nonmutating = before_selection == (default_key, default_velocity);
    touch.select_soft_velocity();
    let soft_selected = touch.velocity() == AUDITION_SOFT_VELOCITY;
    touch.select_hard_velocity();
    let hard_selected = touch.velocity() == AUDITION_HARD_VELOCITY;
    let velocity_shortcuts_select_endpoints = soft_selected && hard_selected;
    touch.select_key(64)?;
    touch.select_velocity(72)?;
    let (first, first_on) = touch.press();
    touch.select_velocity(90)?;
    let selected_key = touch.key();
    let selected_velocity = touch.velocity();
    let (second, second_on) = touch.press();
    let active_frame_height = audition_touch_required_height(300.)?;
    let active_view = audition_touch_view(&touch, 300., active_frame_height)?;
    let held_summary_active = active_view.held_summary.clone();
    let press_sequence: Vec<_> = first_on.into_iter().chain(second_on).collect();
    let overlapping_hold_tokens = vec![first.0, second.0];
    let release_sequence = touch.release(first);
    let unknown_release_intent_count = touch.release(AuditionHoldToken(u64::MAX)).len();
    let blur_sequence = touch.blur();
    let cleanup_clears_holds = touch.held_count() == 0;
    let duplicate_release_after_cleanup_empty =
        touch.release(second).is_empty() && touch.blur().is_empty();

    let (third, _) = touch.press();
    let (fourth, _) = touch.press_key(65)?;
    let close_sequence = touch.close();
    let close_clears = touch.held_count() == 0
        && touch.release(third).is_empty()
        && touch.release(fourth).is_empty();

    let compact_height = audition_touch_required_height(300.)?;
    let expanded_height = audition_touch_required_height(640.)?;
    let compact_frame = audition_touch_frame(300., compact_height)?;
    let expanded_frame = audition_touch_frame(640., expanded_height)?;
    let compact_view = audition_touch_view(&touch, 300., compact_height)?;
    let expanded_view = audition_touch_view(&touch, 640., expanded_height)?;
    let accessibility_valid = [
        &compact_view.key_control,
        &compact_view.velocity_control,
        &compact_view.soft_control,
        &compact_view.hard_control,
        &compact_view.hold_control,
        &compact_view.compare_control,
    ]
    .into_iter()
    .all(|control| {
        !control.accessibility_label.is_empty()
            && !control.accessibility_value.is_empty()
            && !control.accessibility_help.is_empty()
            && control.enabled
    }) && !compact_view.accessibility_status.is_empty()
        && expanded_view
            .compare_control
            .accessibility_help
            .contains(&audition_note_name(touch.key()));

    let report = AuditionTouchVectorReport {
        default_key,
        default_velocity,
        soft_velocity: AUDITION_SOFT_VELOCITY,
        hard_velocity: AUDITION_HARD_VELOCITY,
        compare_key,
        compare_same_pitch,
        selected_key,
        selected_velocity,
        invalid_key_rejected: invalid_key,
        invalid_velocity_rejected: invalid_velocity,
        invalid_selection_nonmutating,
        velocity_shortcuts_select_endpoints,
        press_sequence,
        release_sequence,
        overlapping_hold_tokens,
        unknown_release_intent_count,
        blur_sequence,
        close_sequence,
        cleanup_clears_holds: cleanup_clears_holds && close_clears,
        duplicate_release_after_cleanup_empty,
        control_count: compact_frame.controls.len(),
        compact_required_height: compact_height,
        expanded_required_height: expanded_height,
        compact_hit_geometry_valid: audition_touch_hit_geometry_valid(&compact_frame),
        expanded_hit_geometry_valid: audition_touch_hit_geometry_valid(&expanded_frame),
        focus_order_valid: audition_touch_focus_order_valid(&compact_frame)
            && audition_touch_focus_order_valid(&expanded_frame),
        narrow_width_rejected: audition_touch_frame(279., compact_height).is_err(),
        short_height_rejected: audition_touch_frame(300., compact_height - 1.).is_err(),
        accessibility_valid,
        patch_unchanged: draft.patch() == &before_patch && draft.patch() == &opening,
        held_summary_empty: compact_view.held_summary,
        held_summary_active,
    };

    let expected_press = vec![
        AuditionIntent::NoteOn {
            token: AuditionHoldToken(report.overlapping_hold_tokens[0]),
            key: 64,
            velocity: 72,
        },
        AuditionIntent::NoteOn {
            token: AuditionHoldToken(report.overlapping_hold_tokens[1]),
            key: 64,
            velocity: 90,
        },
    ];
    let expected_release = vec![AuditionIntent::NoteOff {
        token: AuditionHoldToken(report.overlapping_hold_tokens[0]),
    }];
    let expected_blur = vec![AuditionIntent::NoteOff {
        token: AuditionHoldToken(report.overlapping_hold_tokens[1]),
    }];
    let expected_close = vec![
        AuditionIntent::NoteOff { token: third },
        AuditionIntent::NoteOff { token: fourth },
    ];
    if report.default_key != AUDITION_DEFAULT_KEY
        || report.default_velocity != AUDITION_DEFAULT_VELOCITY
        || !report.compare_same_pitch
        || report.selected_key != 64
        || report.selected_velocity != 90
        || !report.invalid_key_rejected
        || !report.invalid_velocity_rejected
        || !report.invalid_selection_nonmutating
        || !report.velocity_shortcuts_select_endpoints
        || report.press_sequence != expected_press
        || report.release_sequence != expected_release
        || report.blur_sequence != expected_blur
        || report.close_sequence != expected_close
        || report.unknown_release_intent_count != 0
        || !report.cleanup_clears_holds
        || !report.duplicate_release_after_cleanup_empty
        || report.control_count != 6
        || !report.compact_hit_geometry_valid
        || !report.expanded_hit_geometry_valid
        || !report.focus_order_valid
        || !report.narrow_width_rejected
        || !report.short_height_rejected
        || !report.accessibility_valid
        || !report.patch_unchanged
        || report.held_summary_empty != "No held audition notes"
        || !report.held_summary_active.contains("token 1")
        || !report.held_summary_active.contains("token 2")
        || !report.held_summary_active.contains("E4")
    {
        return Err(format!(
            "audition touch vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DraftCompareVectorReport {
    pub clean_compare_rejected: bool,
    pub compare_entered: bool,
    pub repeated_compare_idempotent: bool,
    pub phase_after_begin: DraftComparePhase,
    pub scalar_change_count: usize,
    pub route_change_count: usize,
    pub first_changed_key: Option<&'static str>,
    pub loaded_readout: Option<String>,
    pub draft_readout: Option<String>,
    pub restore_focus_order: u32,
    pub status_mentions_loaded_patch: bool,
    pub accessibility_denies_mutation_and_apply: bool,
    pub preview_is_loaded_patch: bool,
    pub bounded_preview_len: usize,
    pub patch_unchanged_by_compare: bool,
    pub revision_unchanged_by_compare: bool,
    pub restore_exits_without_patch_mutation: bool,
    pub dirty_after_restore: bool,
    pub edit_during_compare_exits: bool,
    pub newer_edit_preserved: bool,
    pub revision_rebind_exits_compare: bool,
    pub compare_after_revision_rebind: bool,
    pub cross_target_rejected: bool,
    pub topology_route_change_count: usize,
    pub topology_preset_identity_changed: bool,
    pub topology_scalar_change_count: usize,
    pub topology_rate_pattern_change_count: usize,
    pub rate_pattern_status_visible: bool,
    pub equivalent_reset_not_counted: bool,
    pub compare_revision_after_round_trip: u64,
}

/// Machine-readable evidence for the filterable grouped patch difference
/// list. Rows are effective-value comparisons in canonical registry order,
/// grouped in stable control-section order, with explicit/implicit disclosure
/// on both sides.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchDiffVectorReport {
    pub case_count: usize,
    pub clean_state_exact: bool,
    pub grouping_exact: bool,
    pub section_order_independent_of_registry: bool,
    pub physical_values_exact: bool,
    pub implicit_disclosure_exact: bool,
    pub choice_and_integer_exact: bool,
    pub filter_narrows_exact: bool,
    pub filter_caption_and_case_exact: bool,
    pub filter_no_match_stays_edited: bool,
    pub overlong_query_rejected: bool,
    pub views_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub total_edits: usize,
    pub matched_after_filter: usize,
    pub row_texts: Vec<String>,
    pub group_titles: Vec<String>,
    pub clean_text: String,
    pub filtered_text: String,
    pub no_match_accessibility: String,
}

/// Validate the filterable grouped loaded-vs-edited control difference list.
/// Every view construction must leave the draft patch and edit revision
/// untouched; matrix routes and rate patterns are deliberately out of scope
/// for control rows.
pub fn validate_patch_diff_vectors(target: Target) -> Result<PatchDiffVectorReport, String> {
    use super::compare::{PatchDiffState, patch_diff_view};
    let bounds = super::control::LogicalRect::new(0., 0., 300., 18.);
    let nonmutating = |draft: &Draft, before: &serde_json::Value, revision: u64| {
        draft.patch() == before && draft.edit_revision() == revision
    };

    let clean_opening = json!({"version":1,"set":{"filter1.cutoff":0.25}});
    let clean_draft = Draft::new(target, clean_opening)?;
    let clean_before = clean_draft.patch().clone();
    let clean_revision = clean_draft.edit_revision();
    let clean = patch_diff_view(&clean_draft, "", bounds)?;
    let clean_state_exact = clean.state == PatchDiffState::Clean
        && clean.total_edits == 0
        && clean.groups.is_empty()
        && clean.text == "patch clean · no edited controls";
    let mut views_nonmutating = nonmutating(&clean_draft, &clean_before, clean_revision);

    let mut draft = Draft::new(target, json!({"version":1,"set":{"filter1.cutoff":0.25}}))?;
    draft.set_plain("filter1.cutoff", 8800.)?;
    draft.set_plain("filter2.cutoff", 440.)?;
    draft.set_plain("lfo1.rate", 2.)?;
    draft.set("lfo1.count", json!(8))?;
    draft.set("lfo1.sync", json!("1/8"))?;
    let before = draft.patch().clone();
    let revision = draft.edit_revision();
    let full = patch_diff_view(&draft, "", bounds)?;
    views_nonmutating &= nonmutating(&draft, &before, revision);

    // Registry order within each section and stable section order:
    // Filter 1, Filter 2, then LFO 1 rows (count, rate, sync in registry order).
    let group_titles: Vec<String> = full
        .groups
        .iter()
        .map(|group| group.section_title.to_owned())
        .collect();
    let row_keys: Vec<&str> = full
        .groups
        .iter()
        .flat_map(|group| group.rows.iter().map(|row| row.key))
        .collect();
    let grouping_exact = full.state == PatchDiffState::Edited
        && full.total_edits == 5
        && full.matched_edits == 5
        && group_titles == ["Filter 1", "Filter 2", "LFO 1"]
        && row_keys
            == [
                "filter1.cutoff",
                "filter2.cutoff",
                "lfo1.sync",
                "lfo1.count",
                "lfo1.rate",
            ]
        && full
            .groups
            .iter()
            .all(|group| group.row_count == group.rows.len())
        && full.group_count == 3;

    let row = |key: &str| {
        full.groups
            .iter()
            .flat_map(|group| group.rows.iter())
            .find(|row| row.key == key)
            .ok_or_else(|| format!("missing patch diff row {key}"))
    };
    let cutoff_new_physical = row("filter1.cutoff")?.new_physical.unwrap_or(0.);
    let physical_values_exact = (cutoff_new_physical - 8800.).abs() / 8800. < 1e-9
        && row("filter1.cutoff")?
            .old_physical
            .is_some_and(|old| (old - 112.46826503806983).abs() / 112.47183696173254 < 1e-9)
        && row("lfo1.count")?.old_physical == Some(2.)
        && row("lfo1.count")?.new_physical == Some(8.)
        && row("lfo1.sync")?.old_physical.is_none()
        && row("lfo1.sync")?.new_physical.is_none();
    let implicit_disclosure_exact = row("filter2.cutoff").is_ok_and(|row| {
        !row.old_explicit
            && row.new_explicit
            && row.text.contains("(default)")
            && row.accessibility_text.contains("(default)")
    }) && row("filter1.cutoff")
        .is_ok_and(|row| row.old_explicit && row.new_explicit && !row.text.contains("(default)"));
    let choice_and_integer_exact = row("lfo1.sync")
        .is_ok_and(|row| row.old_text == "1/4" && row.new_text == "1/8")
        && row("lfo1.count").is_ok_and(|row| row.old_wire == json!(2) && row.new_wire == json!(8));

    let mut ordering_draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    ordering_draft.set_plain("glide.time", 0.25)?;
    ordering_draft.set_plain("osc1.warp.amount", 0.5)?;
    let ordering = patch_diff_view(&ordering_draft, "", bounds)?;
    let ordering_exact = ordering
        .groups
        .iter()
        .map(|group| group.section_title)
        .collect::<Vec<_>>()
        == ["Voice", "Osc 1"];

    let filtered = patch_diff_view(&draft, "filter", bounds)?;
    views_nonmutating &= nonmutating(&draft, &before, revision);
    let filter_narrows_exact = filtered.matched_edits == 2
        && filtered.total_edits == 5
        && filtered.groups.len() == 2
        && filtered
            .groups
            .iter()
            .all(|group| group.section_title.starts_with("Filter"))
        && filtered.text == "2 of 5 edited controls match `filter`";
    let captioned = patch_diff_view(&draft, "LFO", bounds)?;
    let filter_caption_and_case_exact = captioned.matched_edits == 3
        && captioned.groups.len() == 1
        && captioned.groups[0].section_title == "LFO 1";
    let no_match = patch_diff_view(&draft, "zzz", bounds)?;
    let filter_no_match_stays_edited = no_match.state == PatchDiffState::Edited
        && no_match.matched_edits == 0
        && no_match.total_edits == 5
        && no_match.groups.is_empty()
        && no_match
            .accessibility_text
            .contains("No edited controls match the filter `zzz`; 5 edits exist unfiltered.");
    let overlong = "x".repeat(300);
    let overlong_query_rejected = patch_diff_view(&draft, &overlong, bounds)
        .err()
        .is_some_and(|error| error.contains("at most 256 characters"));
    let accessibility_explicit = full.accessibility_text.contains("read-only")
        && full
            .accessibility_text
            .contains("implicit descriptor defaults")
        && full
            .accessibility_text
            .contains("Matrix routes and rate patterns are not control rows")
        && full
            .groups
            .iter()
            .flat_map(|group| group.rows.iter())
            .all(|row| {
                row.accessibility_text.contains(row.section_caption)
                    && row.accessibility_text.contains("changed from")
            });
    let row_texts = full
        .groups
        .iter()
        .flat_map(|group| group.rows.iter().map(|row| row.text.clone()))
        .collect();
    Ok(PatchDiffVectorReport {
        case_count: 10,
        clean_state_exact,
        grouping_exact,
        section_order_independent_of_registry: ordering_exact,
        physical_values_exact,
        implicit_disclosure_exact,
        choice_and_integer_exact,
        filter_narrows_exact,
        filter_caption_and_case_exact,
        filter_no_match_stays_edited,
        overlong_query_rejected,
        views_nonmutating,
        accessibility_explicit,
        contract: "edited controls are effective-value differences between the loaded patch and the current draft in canonical registry order, grouped in stable control-section order with concise titles and spoken captions, carrying exact wires, canonical physical old and new values where the taper has physical units, canonical readout text and explicit/implicit disclosure on both sides; filtering is case-insensitive substring matching over keys and section captions, never hides the unfiltered edit count, leaves zero-match outcomes explicitly edited, and every inspection is read-only; matrix routes and rate patterns are topology evidence elsewhere, not control rows",
        total_edits: full.total_edits,
        matched_after_filter: filtered.matched_edits,
        row_texts,
        group_titles,
        clean_text: clean.text,
        filtered_text: filtered.text,
        no_match_accessibility: no_match.accessibility_text,
    })
}

/// Machine-readable evidence for the linked two-filter transpose span.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FilterSpanVectorReport {
    pub case_count: usize,
    pub interval_exact: bool,
    pub bounds_exact: bool,
    pub limited_by_exact: bool,
    pub identity_and_empty_exact: bool,
    pub boundary_inclusive_exact: bool,
    pub edit_detune_preserved: bool,
    pub rejection_atomic: bool,
    pub invalid_inputs_unavailable: bool,
    pub bypass_inactive_explicit: bool,
    pub views_nonmutating: bool,
    pub accessibility_explicit: bool,
    pub contract: &'static str,
    pub span_text: String,
    pub rejection_reason: String,
}

/// Validate the admissible linked filter-cutoff transpose span: exact signed
/// interval, admissible semitone bounds inside the canonical 20 Hz to 20 kHz
/// descriptor range, detune preservation under one shared ratio, and atomic
/// rejection that never returns a partial edit.
pub fn validate_filter_span_vectors(target: Target) -> Result<FilterSpanVectorReport, String> {
    use super::filter::FilterLinkedTransposeState;
    let bounds = super::control::LogicalRect::new(0., 0., 320., 18.);
    let close = |a: f64, b: f64| (a - b).abs() / b.abs().max(1.) < 1e-9;

    // Canonical detuned pair 440/1760 Hz: the exact-input octave interval is
    // +24 st bit-exactly, while the draft path honestly carries canonical
    // wire roundtrip representation error (24.000000000000007).
    let pure = filter_linked_transpose(440., 1_760., true, true, bounds);
    let mut draft = Draft::new(target, json!({"version":1,"set":{}}))?;
    draft.set_plain("filter1.cutoff", 440.)?;
    draft.set_plain("filter2.cutoff", 1760.)?;
    draft.set("filter1.mode", json!("low"))?;
    draft.set("filter2.mode", json!("low"))?;
    let before = draft.patch().clone();
    let revision = draft.edit_revision();
    let span = filter_linked_transpose_view(&draft, bounds)?;
    let draft_patch_is = |draft: &Draft, before: &serde_json::Value| *draft.patch() == *before;
    let interval_exact = pure.interval_semitones == Some(24.0)
        && span.interval_semitones.is_some_and(|st| close(st, 24.0))
        && span.state == super::filter::FilterLinkedTransposeState::Available;
    let bounds_exact = span
        .min_semitones
        .is_some_and(|lo| close(lo, -53.51317942364757))
        && span
            .max_semitones
            .is_some_and(|hi| close(hi, 42.07623199229748));
    let limited_by_exact = span.lower_limited_by.as_deref() == Some("filter 1")
        && span.upper_limited_by.as_deref() == Some("filter 2");
    let mut views_nonmutating =
        draft_patch_is(&draft, &before) && draft.edit_revision() == revision;
    let span_text = span.text.clone();
    let accessibility_explicit = span
        .accessibility_text
        .contains("rejected before either edit is returned")
        && span.accessibility_text.contains("20 Hz to 20 kHz");

    // Empty admissible span: stored cutoffs straddling opposite canonical
    // edges leave no joint transpose; identity inclusion is exact.
    let empty = filter_linked_transpose(10., 20_000., true, true, bounds);
    let identity_and_empty_exact = !empty.admissible_nonempty
        && !empty.identity_included
        && empty.min_semitones.is_none()
        && empty.text.contains("empty")
        && span.identity_included
        && span.admissible_nonempty;

    // Inclusive boundaries: exact power-of-two transposes land bit-exactly
    // on the descriptor endpoints and are admissible.
    let upper_edge =
        filter_linked_transpose_edit(5_000., 10_000., 12.).map_err(|rejection| rejection.reason)?;
    let lower_edge =
        filter_linked_transpose_edit(40., 80., -12.).map_err(|rejection| rejection.reason)?;
    let boundary_inclusive_exact = upper_edge.second_new_hz == 20_000.
        && upper_edge.first_new_hz == 10_000.
        && lower_edge.first_new_hz == 20.
        && lower_edge.second_new_hz == 40.;

    // Detune preservation: one shared ratio; this pair keeps the interval
    // bit-exactly and the general error stays at representation error.
    let edit =
        filter_linked_transpose_edit(440., 1_760., 7.).map_err(|rejection| rejection.reason)?;
    let edit_detune_preserved = close(edit.ratio, 1.4983070768766815)
        && close(edit.first_new_hz, 659.2551138257398)
        && close(edit.second_new_hz, 2637.0204553029594)
        && edit.interval_before_semitones == 24.
        && edit.interval_after_semitones == 24.
        && edit.detune_error_cents == 0.
        && filter_linked_transpose_edit(440., 1_760., 0.).is_ok_and(|identity| {
            identity.first_new_hz == 440. && identity.second_new_hz == 1_760.
        });

    // Atomic rejection: out-of-range outcomes never return either edit.
    let overflow = filter_linked_transpose_edit(5_000., 10_000., 12.5)
        .err()
        .ok_or("filter span overflow must reject")?;
    let both_out = filter_linked_transpose_edit(440., 1_760., 70.)
        .err()
        .ok_or("filter span double overflow must reject")?;
    let rejection_reason = overflow.reason.clone();
    let rejection_atomic = overflow.reason.contains("filter 2 would land")
        && overflow.reason.contains("neither edit is returned")
        && both_out.reason.contains("filter 1 would land")
        && both_out.reason.contains("filter 2 would land")
        && both_out.reason.contains("neither edit is returned")
        && filter_linked_transpose_edit(440., 1_760., f64::NAN).is_err()
        && filter_linked_transpose_edit(440., 1_760., f64::INFINITY).is_err()
        && filter_linked_transpose_edit(0., 1_760., 1.).is_err()
        && filter_linked_transpose_edit(440., -2., 1.).is_err();

    // Invalid host input is explicitly unavailable, never approximated.
    let nan_view = filter_linked_transpose(f64::NAN, 1_760., true, true, bounds);
    let negative_view = filter_linked_transpose(440., -1., true, true, bounds);
    let invalid_inputs_unavailable = nan_view.state == FilterLinkedTransposeState::Unavailable
        && nan_view.min_semitones.is_none()
        && nan_view.state_reason.as_deref() == Some("filter 1 cutoff is not finite")
        && negative_view.state == FilterLinkedTransposeState::Unavailable
        && negative_view.state_reason.as_deref() == Some("filter 2 cutoff is not positive");

    // Bypassed filters keep the stored mathematical span but are inactive.
    let mut bypassed = Draft::new(
        target,
        json!({"version":1,"set":{"filter1.cutoff":0.25,"filter2.mode":"off"}}),
    )?;
    bypassed.set_plain("filter2.cutoff", 1760.)?;
    let bypassed_before = bypassed.patch().clone();
    let bypassed_revision = bypassed.edit_revision();
    let inactive = filter_linked_transpose_view(&bypassed, bounds)?;
    let bypass_inactive_explicit = inactive.state == FilterLinkedTransposeState::Inactive
        && inactive.state_reason.as_deref() == Some("filter 2 is bypassed")
        && inactive.interval_semitones.is_some()
        && inactive.text.contains("F2 bypassed");
    views_nonmutating = views_nonmutating
        && *bypassed.patch() == bypassed_before
        && bypassed.edit_revision() == bypassed_revision;

    Ok(FilterSpanVectorReport {
        case_count: 11,
        interval_exact,
        bounds_exact,
        limited_by_exact,
        identity_and_empty_exact,
        boundary_inclusive_exact,
        edit_detune_preserved,
        rejection_atomic,
        invalid_inputs_unavailable,
        bypass_inactive_explicit,
        views_nonmutating,
        accessibility_explicit,
        contract: "linked filter transposes derive the signed pitch interval between the two canonical cutoffs and the admissible joint semitone bounds inside the canonical 20 Hz to 20 kHz descriptor range, preserve detuning through one shared exact ratio, validate edits atomically by recomputing exact resulting frequencies so an out-of-range outcome is rejected before either edit is returned, treat descriptor endpoints as inclusive, expose bypassed filters as inactive stored-value previews, make invalid inputs explicitly unavailable, and never mutate the patch",
        span_text,
        rejection_reason,
    })
}

/// Validate host-neutral draft-vs-loaded-patch compare/restore semantics.
/// Compare is inspection-only evidence: the exact draft patch and local edit
/// revision must survive entry, bounded loaded-patch preview and restore, and
/// a newer edit must end inspection without being overwritten.
pub fn validate_draft_compare_vectors(target: Target) -> Result<DraftCompareVectorReport, String> {
    let opening = json!({
        "version":1,
        "preset":"Orbit",
        "set":{"filter1.cutoff":0.25},
        "route":[{"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.4}]
    });
    let opening_bytes = serde_json::to_vec(&opening).map_err(|e| e.to_string())?;
    let mut draft = Draft::new(target, opening.clone())?;
    let mut compare = DraftCompare::new();
    let clean_compare_rejected = !compare.begin(&draft)?;

    draft.set_plain("filter1.cutoff", 8800.)?;
    let before_patch = draft.patch().clone();
    let before_revision = draft.edit_revision();
    let compare_entered = compare.begin(&draft)?;
    let revision_at_entry = compare.compare_revision();
    let repeated_compare_idempotent =
        compare.begin(&draft)? && compare.compare_revision() == revision_at_entry;
    let phase_after_begin = compare.phase();
    let view = compare.view(&draft)?;
    let first = view.changes.first();
    let (preview_is_loaded_patch, bounded_preview_len) = {
        let preview = compare.preview(&draft)?;
        let bounded = preview.to_bounded_json()?;
        let len = bounded.len();
        let valid = preview.patch() == &opening && bounded == opening_bytes;
        if len == 0 || len > super::DRAFT_PREVIEW_SERIALIZED_LIMIT {
            return Err("draft compare preview serialization bound mismatch".into());
        }
        (valid, len)
    };
    let patch_unchanged_by_compare = draft.patch() == &before_patch;
    let revision_unchanged_by_compare = draft.edit_revision() == before_revision;
    let restore_exits_without_patch_mutation = compare.restore(&draft)?
        && draft.patch() == &before_patch
        && draft.edit_revision() == before_revision
        && compare.phase() == DraftComparePhase::Draft;
    let dirty_after_restore = draft.dirty();

    assert_compare(compare.begin(&draft)?, "re-enter draft compare")?;
    draft.set_plain("filter1.resonance", 0.65)?;
    let edit_during_compare_exits =
        compare.sync(&draft)? && compare.phase() == DraftComparePhase::Draft;
    let newer_edit_preserved = draft
        .plain("filter1.resonance")
        .is_some_and(|value| (value - 0.65).abs() < 1e-3)
        && draft
            .plain("filter1.cutoff")
            .is_some_and(|value| (value - 8800.).abs() < 1.)
        && draft.edit_revision() > before_revision;

    assert_compare(compare.begin(&draft)?, "re-enter compare before reopen")?;
    let mut reopened_target = target;
    reopened_target.revision = reopened_target.revision.wrapping_add(1);
    let mut reopened = Draft::new(reopened_target, draft.patch().clone())?;
    let revision_rebind_exits_compare =
        compare.sync(&reopened)? && compare.phase() == DraftComparePhase::Draft;
    reopened.set_plain("osc1.level", 0.2)?;
    let compare_after_revision_rebind = compare.begin(&reopened)?;

    let mut other_target = reopened_target;
    other_target.slot = DeviceId::new();
    let other = Draft::new(other_target, opening.clone())?;
    let cross_target_rejected = compare.sync(&other).is_err();

    let mut topology_draft = Draft::new(target, opening.clone())?;
    topology_draft.select(&Preset {
        name: "Custom".into(),
        patch: json!({
            "version":1,
            "preset":"Other",
            "set":{"osc1.pos":0.75},
            "route":[{"slot":2,"source":"env2","dest":"osc1.level","depth":-0.2}]
        }),
        mappings: Vec::new(),
    })?;
    let mut topology_compare = DraftCompare::new();
    assert_compare(
        topology_compare.begin(&topology_draft)?,
        "enter topology compare",
    )?;
    let topology_view = topology_compare.view(&topology_draft)?;

    let mut pattern_draft = Draft::new(target, opening)?;
    pattern_draft.pattern(
        "lfo1.pattern",
        Some(json!({
            "mode":"continuous",
            "steps":[{"length":"1/2","rate":"1/4"}]
        })),
    )?;
    let mut pattern_compare = DraftCompare::new();
    assert_compare(
        pattern_compare.begin(&pattern_draft)?,
        "enter rate-pattern compare",
    )?;
    let pattern_view = pattern_compare.view(&pattern_draft)?;

    let explicit_reset = json!({
        "mode":"reset",
        "steps":[{"length":"1/2","rate":"1/4"}]
    });
    let mut reset_draft = Draft::new(
        target,
        json!({"version":1,"set":{"lfo1.pattern":explicit_reset},"route":[]}),
    )?;
    reset_draft.pattern(
        "lfo1.pattern",
        Some(json!({"steps":[{"length":"1/2","rate":"1/4"}]})),
    )?;
    let mut reset_compare = DraftCompare::new();
    assert_compare(
        reset_compare.begin(&reset_draft)?,
        "enter equivalent-reset compare",
    )?;
    let reset_view = reset_compare.view(&reset_draft)?;

    let report = DraftCompareVectorReport {
        clean_compare_rejected,
        compare_entered,
        repeated_compare_idempotent,
        phase_after_begin,
        scalar_change_count: view.scalar_change_count,
        route_change_count: view.route_change_count,
        first_changed_key: first.map(|change| change.key),
        loaded_readout: first.map(|change| change.loaded.clone()),
        draft_readout: first.map(|change| change.draft.clone()),
        restore_focus_order: view.restore_focus_order,
        status_mentions_loaded_patch: view.status_text.contains("Inspecting loaded patch"),
        accessibility_denies_mutation_and_apply: view
            .accessibility_text
            .contains("without changing")
            && view.accessibility_text.contains("applying"),
        preview_is_loaded_patch,
        bounded_preview_len,
        patch_unchanged_by_compare,
        revision_unchanged_by_compare,
        restore_exits_without_patch_mutation,
        dirty_after_restore,
        edit_during_compare_exits,
        newer_edit_preserved,
        revision_rebind_exits_compare,
        compare_after_revision_rebind,
        cross_target_rejected,
        topology_route_change_count: topology_view.route_change_count,
        topology_preset_identity_changed: topology_view.preset_identity_changed,
        topology_scalar_change_count: topology_view.scalar_change_count,
        topology_rate_pattern_change_count: pattern_view.rate_pattern_change_count,
        rate_pattern_status_visible: pattern_view.status_text.contains("rate pattern")
            && !pattern_view.status_text.contains("representation-only"),
        equivalent_reset_not_counted: reset_view.rate_pattern_change_count == 0
            && reset_view.status_text.contains("representation-only"),
        compare_revision_after_round_trip: compare.compare_revision(),
    };
    if !report.clean_compare_rejected
        || !report.compare_entered
        || !report.repeated_compare_idempotent
        || report.phase_after_begin != DraftComparePhase::LoadedPatch
        || report.scalar_change_count != 1
        || report.route_change_count != 0
        || report.first_changed_key != Some("filter1.cutoff")
        || report.loaded_readout.as_deref() == report.draft_readout.as_deref()
        || report.restore_focus_order != 1
        || !report.status_mentions_loaded_patch
        || !report.accessibility_denies_mutation_and_apply
        || !report.preview_is_loaded_patch
        || report.bounded_preview_len == 0
        || report.bounded_preview_len > super::DRAFT_PREVIEW_SERIALIZED_LIMIT
        || !report.patch_unchanged_by_compare
        || !report.revision_unchanged_by_compare
        || !report.restore_exits_without_patch_mutation
        || !report.dirty_after_restore
        || !report.edit_during_compare_exits
        || !report.newer_edit_preserved
        || !report.revision_rebind_exits_compare
        || !report.compare_after_revision_rebind
        || !report.cross_target_rejected
        || report.topology_route_change_count != 2
        || !report.topology_preset_identity_changed
        || report.topology_scalar_change_count == 0
        || report.topology_rate_pattern_change_count != 1
        || !report.rate_pattern_status_visible
        || !report.equivalent_reset_not_counted
    {
        return Err(format!(
            "draft compare vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct KeybedVectorReport {
    pub compact_required_height: f32,
    pub expanded_required_height: f32,
    pub compact_white_key_count: usize,
    pub compact_black_key_count: usize,
    pub expanded_white_key_count: usize,
    pub expanded_black_key_count: usize,
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub compact_focus_order_valid: bool,
    pub expanded_focus_order_valid: bool,
    pub black_hit_priority_key: u8,
    pub white_hit_key: u8,
    pub view_ready: bool,
    pub initial_released_accessibility_label: String,
    pub initial_released_visual_state: KeybedKeyVisualState,
    pub initial_released_marker_count: usize,
    pub initial_released_spoken_exact: bool,
    pub physical_key_accessibility_label: String,
    pub physical_spoken_state_summary: String,
    pub physical_visual_state: KeybedKeyVisualState,
    pub physical_markers: Vec<KeybedKeyMarkerFrame>,
    pub physical_marker_exact: bool,
    pub sustained_visual_state: KeybedKeyVisualState,
    pub sustained_markers: Vec<KeybedKeyMarkerFrame>,
    pub sustained_marker_exact: bool,
    pub sustained_retrigger_visual_state: KeybedKeyVisualState,
    pub sustained_retrigger_markers: Vec<KeybedKeyMarkerFrame>,
    pub sustained_retrigger_spoken_state_summary: String,
    pub sustained_retrigger_marker_exact: bool,
    pub compact_marker_geometry_valid: bool,
    pub black_released_accessibility_label: String,
    pub black_physical_accessibility_label: String,
    pub black_latched_accessibility_label: String,
    pub black_state_markers_exact: bool,
    pub narrow_state_marker_geometry_valid: bool,
    pub compact_state_visuals_exact: bool,
    pub default_octave: i8,
    pub default_velocity: u8,
    pub octave_edges_clamped: bool,
    pub velocity_edges_clamped: bool,
    pub invalid_octave_rejected: bool,
    pub invalid_velocity_rejected: bool,
    pub invalid_key_rejected: bool,
    pub overlap_tokens_distinct: bool,
    pub secondary_press_ignored: bool,
    pub secondary_release_ignored: bool,
    pub first_release_exact: bool,
    pub second_overlap_hold_retained: bool,
    pub overlap_owner_summary: String,
    pub overlap_state_summary: String,
    pub overlap_accessibility_label: String,
    pub overlap_readout_exact: bool,
    pub overlap_release_owner_summary: String,
    pub overlap_release_readout_exact: bool,
    pub pointer_slide_order_exact: bool,
    pub mixed_same_pitch_tokens_distinct: bool,
    pub mixed_key_edge_transfer_order_exact: bool,
    pub mixed_cancel_once_peer_retained: bool,
    pub mixed_overlap_state_summary: String,
    pub mixed_overlap_readout_exact: bool,
    pub physical_note_key: u8,
    pub physical_repeat_no_duplicate: bool,
    pub physical_release_exact: bool,
    pub held_state_accessible: bool,
    pub held_velocity_captured: bool,
    pub octave_shift_preserves_held_pitch: bool,
    pub high_physical_rejected: bool,
    pub cancel_exact_once: bool,
    pub pedal_release_deferred_without_noteoff: bool,
    pub sustained_state_accessible: bool,
    pub sustained_key_state_summary: String,
    pub sustained_key_accessibility_label: String,
    pub sustained_readout_exact: bool,
    pub pedal_control_accessible: bool,
    pub retrigger_sustained_new_token_retained: bool,
    pub sustained_retrigger_state_summary: String,
    pub sustained_retrigger_readout_exact: bool,
    pub pedal_up_releases_only_sustained_exactly: bool,
    pub pedal_edge_transfer_sustains_without_cutoff: bool,
    pub cancel_bypasses_pedal_exactly_once: bool,
    pub blur_releases_sustained_without_ghosts: bool,
    pub narrow_pedal_control_wraps_valid: bool,
    pub blur_before_status_text: String,
    pub blur_after_status_text: String,
    pub blur_readout_transition_exact: bool,
    pub blur_release_count: usize,
    pub blur_releases_all_exactly_once: bool,
    pub close_after_blur_empty: bool,
}

fn single_keybed_on(
    intents: &[KeybedIntent],
) -> Result<(KeybedHoldToken, KeybedOwner, u8, u8), String> {
    match intents {
        [
            KeybedIntent::NoteOn {
                token,
                owner,
                key,
                velocity,
            },
        ] => Ok((*token, *owner, *key, *velocity)),
        _ => Err("expected exactly one keybed note-on".into()),
    }
}

fn single_keybed_off(intents: &[KeybedIntent]) -> Result<KeybedHoldToken, String> {
    match intents {
        [KeybedIntent::NoteOff { token }] => Ok(*token),
        _ => Err("expected exactly one keybed note-off".into()),
    }
}

fn keybed_key_view(view: &KeybedView, key: u8) -> Result<&KeybedKeyView, String> {
    view.white_keys
        .iter()
        .chain(&view.black_keys)
        .find(|candidate| candidate.key == key)
        .ok_or_else(|| format!("keybed view is missing key {key}"))
}

fn marker_kinds(markers: &[KeybedKeyMarkerFrame]) -> Vec<KeybedKeyMarker> {
    markers.iter().map(|marker| marker.kind).collect()
}

fn marker_rectangles_overlap(
    a: super::control::LogicalRect,
    b: super::control::LogicalRect,
) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn keybed_key_marker_geometry_valid(key: &KeybedKeyView) -> bool {
    key.markers.iter().all(|marker| {
        marker.bounds.width > 0.
            && marker.bounds.height > 0.
            && marker.bounds.x >= key.bounds.x
            && marker.bounds.y >= key.bounds.y
            && marker.bounds.right() <= key.bounds.right() + 0.01
            && marker.bounds.bottom() <= key.bounds.bottom() + 0.01
    }) && !key.markers.iter().enumerate().any(|(index, marker)| {
        key.markers[index + 1..]
            .iter()
            .any(|other| marker_rectangles_overlap(marker.bounds, other.bounds))
    })
}

/// Validate compact/expanded black/white key geometry, octave/velocity state,
/// primary-only pointer ownership, overlapping multi-pointer and mixed
/// physical/pointer holds, physical key ownership and exact release-on-loss
/// semantics.
pub fn validate_keybed_vectors() -> Result<KeybedVectorReport, String> {
    let compact_required_height = keybed_required_height(420., 4)?;
    let expanded_required_height = keybed_required_height(640., 4)?;
    let compact = keybed_frame(420., compact_required_height, 4)?;
    let expanded = keybed_frame(640., expanded_required_height, 4)?;
    let black = compact
        .black_keys
        .first()
        .ok_or("compact keybed is missing black keys")?;
    let black_hit_priority_key = keybed_hit_key(&compact, black.bounds.center())
        .map(|hit| hit.key)
        .ok_or("black key center did not hit")?;
    let white = compact
        .white_keys
        .first()
        .ok_or("compact keybed is missing white keys")?;
    let white_point = LogicalPoint::new(
        white.bounds.x + white.bounds.width * 0.35,
        white.bounds.y + white.bounds.height * 0.9,
    );
    let white_hit_key = keybed_hit_key(&compact, white_point)
        .map(|hit| hit.key)
        .ok_or("white key point did not hit")?;
    let initial = Keybed::default();
    let initial_view = keybed_view(&initial, 420., compact_required_height)?;
    let initial_released_key = keybed_key_view(&initial_view, 60)?;
    let initial_released_accessibility_label = initial_released_key.accessibility_label.clone();
    let initial_released_visual_state = initial_released_key.visual_state;
    let initial_released_marker_count = initial_released_key.markers.len();
    let initial_released_spoken_exact = initial_released_visual_state
        == KeybedKeyVisualState::Released
        && initial_released_marker_count == 0
        && initial_released_key.spoken_state_summary == "released"
        && initial_released_accessibility_label == "White key C4 released"
        && initial_released_key
            .accessibility_help
            .contains("C4 is released");

    let mut edge = Keybed::default();
    edge.select_octave(-1)?;
    let low_clamped = !edge.octave_down() && edge.octave() == -1;
    edge.select_octave(9)?;
    let high_clamped = !edge.octave_up() && edge.octave() == 9;
    edge.select_velocity(1)?;
    let low_velocity_clamped = !edge.step_velocity(-1) && edge.velocity() == 1;
    edge.select_velocity(127)?;
    let high_velocity_clamped = !edge.step_velocity(1) && edge.velocity() == 127;

    let invalid_octave_rejected = edge.select_octave(10).is_err();
    let invalid_velocity_rejected =
        edge.select_velocity(0).is_err() && edge.select_velocity(128).is_err();
    let invalid_key_rejected = edge.press(KeybedOwner::Pointer(77), 200).is_err();

    let mut overlap = Keybed::default();
    let on1 = overlap.pointer_down(11, 60, KeybedPointerButton::Primary)?;
    let (token1, owner1, key1, velocity1) = single_keybed_on(&on1)?;
    let on2 = overlap.pointer_down(22, 60, KeybedPointerButton::Primary)?;
    let (token2, owner2, key2, velocity2) = single_keybed_on(&on2)?;
    let overlap_tokens_distinct = token1 != token2
        && owner1 == KeybedOwner::Pointer(11)
        && owner2 == KeybedOwner::Pointer(22)
        && key1 == 60
        && key2 == 60
        && velocity1 == 100
        && velocity2 == 100;
    let overlap_view = keybed_view(&overlap, 420., compact_required_height)?;
    let overlap_key = keybed_key_view(&overlap_view, 60)?;
    let overlap_owner_summary = overlap_key.owner_summary.clone();
    let overlap_state_summary = overlap_key.state_summary.clone();
    let overlap_accessibility_label = overlap_key.accessibility_label.clone();
    let overlap_readout_exact = overlap_owner_summary == "pointer 11, pointer 22"
        && overlap_state_summary == "held by pointer 11, pointer 22"
        && overlap_accessibility_label == "White key C4 physically held by pointer 11, pointer 22"
        && overlap_key.held_count == 2
        && overlap_key.active_held_count == 2
        && !overlap_key.sustained
        && overlap_key
            .accessibility_help
            .contains("exact primary-owner release");
    let holds_before_secondary = overlap.held_count();
    let secondary_press_ignored = overlap
        .pointer_down(33, 62, KeybedPointerButton::Secondary)?
        .is_empty()
        && overlap.held_count() == holds_before_secondary;
    let secondary_release_ignored = overlap
        .pointer_up(11, KeybedPointerButton::Secondary)
        .is_empty()
        && overlap.is_held(token1);
    let off1 = overlap.pointer_up(11, KeybedPointerButton::Primary);
    let first_release_exact = single_keybed_off(&off1)? == token1 && !overlap.is_held(token1);
    let second_overlap_hold_retained = overlap.is_held(token2) && overlap.held_count() == 1;
    let overlap_release_view = keybed_view(&overlap, 420., compact_required_height)?;
    let overlap_release_key = keybed_key_view(&overlap_release_view, 60)?;
    let overlap_release_owner_summary = overlap_release_key.owner_summary.clone();
    let overlap_release_readout_exact = overlap_release_owner_summary == "pointer 22"
        && overlap_release_key.state_summary == "held by pointer 22"
        && overlap_release_key.held_count == 1
        && overlap_release_view.status_text == "1 held · C4 velocity 100 token 2 held pointer 22";

    let slide_down = overlap.pointer_down(44, 60, KeybedPointerButton::Primary)?;
    let (slide_token, _, _, _) = single_keybed_on(&slide_down)?;
    let slide = overlap.pointer_move(44, 62)?;
    let pointer_slide_order_exact = matches!(
        slide.as_slice(),
        [
            KeybedIntent::NoteOff { token: off },
            KeybedIntent::NoteOn {
                token: on,
                owner: KeybedOwner::Pointer(44),
                key: 62,
                ..
            },
        ] if *off == slide_token && *on != slide_token
    );

    let mut mixed = Keybed::default();
    let mixed_pointer_on = mixed.pointer_down(11, 60, KeybedPointerButton::Primary)?;
    let (mixed_pointer_token, mixed_pointer_owner, _, _) = single_keybed_on(&mixed_pointer_on)?;
    let mixed_physical_on = mixed.press_physical(KeybedPhysicalKey::A)?;
    let (mixed_physical_token, mixed_physical_owner, mixed_physical_key, _) =
        single_keybed_on(&mixed_physical_on)?;
    let mixed_same_pitch_tokens_distinct = mixed_pointer_owner == KeybedOwner::Pointer(11)
        && mixed_physical_owner == KeybedOwner::Physical(KeybedPhysicalKey::A)
        && mixed_pointer_token != mixed_physical_token
        && mixed_physical_key == 60
        && mixed.held_count() == 2;
    let mixed_overlap_view = keybed_view(&mixed, 420., compact_required_height)?;
    let mixed_overlap_key = keybed_key_view(&mixed_overlap_view, 60)?;
    let mixed_overlap_state_summary = mixed_overlap_key.state_summary.clone();
    let mixed_overlap_readout_exact = mixed_overlap_key.owner_summary == "pointer 11, physical A"
        && mixed_overlap_state_summary == "held by pointer 11, physical A"
        && mixed_overlap_key.accessibility_label
            == "White key C4 physically held by pointer 11, physical A"
        && mixed_overlap_key.held_count == 2
        && mixed_overlap_key.active_held_count == 2
        && !mixed_overlap_key.sustained;
    let mixed_edge = mixed.pointer_move(11, 62)?;
    let mut mixed_pointer_edge_token = None;
    let mixed_key_edge_transfer_order_exact = match mixed_edge.as_slice() {
        [
            KeybedIntent::NoteOff { token: off },
            KeybedIntent::NoteOn {
                token: on,
                owner: KeybedOwner::Pointer(11),
                key: 62,
                ..
            },
        ] if *off == mixed_pointer_token => {
            mixed_pointer_edge_token = Some(*on);
            *on != mixed_pointer_token && mixed.is_held(mixed_physical_token)
        }
        _ => false,
    };
    let mixed_cancel = mixed.pointer_cancel(11);
    let mixed_cancel_once_peer_retained = mixed_pointer_edge_token.is_some_and(|edge_token| {
        single_keybed_off(&mixed_cancel).is_ok_and(|off| off == edge_token)
            && mixed.pointer_cancel(11).is_empty()
            && !mixed.is_held(edge_token)
            && mixed.is_held(mixed_physical_token)
            && mixed.held_count() == 1
    });

    let mut physical = Keybed::default();
    physical.select_velocity(48)?;
    let physical_on = physical.press_physical(KeybedPhysicalKey::A)?;
    let (physical_token, physical_owner, physical_note_key, physical_velocity) =
        single_keybed_on(&physical_on)?;
    let physical_repeat_no_duplicate =
        physical.press_physical(KeybedPhysicalKey::A)?.is_empty() && physical.held_count() == 1;
    let held_view = keybed_view(&physical, 420., compact_required_height)?;
    let physical_key = keybed_key_view(&held_view, physical_note_key)?;
    let physical_key_accessibility_label = physical_key.accessibility_label.clone();
    let physical_spoken_state_summary = physical_key.spoken_state_summary.clone();
    let physical_visual_state = physical_key.visual_state;
    let physical_markers = physical_key.markers.clone();
    let physical_marker_exact = physical_visual_state == KeybedKeyVisualState::Physical
        && marker_kinds(&physical_markers) == [KeybedKeyMarker::PhysicalPress]
        && physical_spoken_state_summary == "physically held by physical A"
        && physical_key_accessibility_label == "White key C4 physically held by physical A";
    let held_state_accessible = held_view
        .white_keys
        .iter()
        .chain(&held_view.black_keys)
        .any(|key| {
            key.key == physical_note_key
                && key.held
                && key.accessibility_label.contains("held by physical A")
                && key
                    .accessibility_help
                    .contains("exact primary-owner release")
        })
        && held_view.status_text.contains("physical A")
        && held_view.accessibility_status.contains("physical A");
    let octave_changed = physical.octave_up();
    let octave_shift_preserves_held_pitch = octave_changed
        && physical
            .held_for_owner(physical_owner)
            .is_some_and(|held| held.key == physical_note_key && held.velocity == 48);
    let held_velocity_captured = physical_velocity == 48 && {
        physical.select_velocity(127)?;
        physical
            .held_for_owner(physical_owner)
            .is_some_and(|held| held.velocity == 48)
    };
    let physical_off = physical.release_physical(KeybedPhysicalKey::A);
    let physical_release_exact = single_keybed_off(&physical_off)? == physical_token;
    let high_physical_rejected = {
        let mut high = Keybed::default();
        high.select_octave(9)?;
        high.press_physical(KeybedPhysicalKey::Semicolon).is_err()
    };

    let cancel_down = overlap.pointer_down(55, 65, KeybedPointerButton::Primary)?;
    let (cancel_token, _, _, _) = single_keybed_on(&cancel_down)?;
    let cancel = overlap.pointer_cancel(55);
    let cancel_exact_once = single_keybed_off(&cancel)? == cancel_token
        && overlap.pointer_cancel(55).is_empty()
        && !overlap.is_held(cancel_token);

    let narrow_required_height = keybed_required_height(280., 4)?;
    let narrow = keybed_frame(280., narrow_required_height, 4)?;
    let narrow_pedal = narrow
        .controls
        .iter()
        .find(|control| control.kind == super::keybed::KeybedControlKind::Pedal)
        .ok_or("narrow keybed is missing pedal control")?;
    let narrow_pedal_control_wraps_valid = narrow_required_height == 208.
        && narrow_pedal.bounds.y > 0.
        && keybed_hit_geometry_valid(&narrow)
        && keybed_focus_order_valid(&narrow);

    let mut black_states = Keybed::default();
    black_states.set_pedal(true);
    let black_released_view = keybed_view(&black_states, 420., compact_required_height)?;
    let black_released_key = keybed_key_view(&black_released_view, 61)?;
    let black_released_accessibility_label = black_released_key.accessibility_label.clone();
    black_states.pointer_down(31, 61, KeybedPointerButton::Primary)?;
    let black_physical_view = keybed_view(&black_states, 420., compact_required_height)?;
    let black_physical_key = keybed_key_view(&black_physical_view, 61)?;
    let black_physical_accessibility_label = black_physical_key.accessibility_label.clone();
    let narrow_black_physical_view = keybed_view(&black_states, 280., narrow_required_height)?;
    let narrow_black_physical_key = keybed_key_view(&narrow_black_physical_view, 61)?;
    black_states.pointer_up(31, KeybedPointerButton::Primary);
    let black_latched_view = keybed_view(&black_states, 420., compact_required_height)?;
    let black_latched_key = keybed_key_view(&black_latched_view, 61)?;
    let black_latched_accessibility_label = black_latched_key.accessibility_label.clone();
    let narrow_black_latched_view = keybed_view(&black_states, 280., narrow_required_height)?;
    let narrow_black_latched_key = keybed_key_view(&narrow_black_latched_view, 61)?;
    let black_state_markers_exact = black_released_accessibility_label == "Black key C#4 released"
        && black_released_key.visual_state == KeybedKeyVisualState::Released
        && black_released_key.markers.is_empty()
        && black_physical_accessibility_label == "Black key C#4 physically held by pointer 31"
        && black_physical_key.visual_state == KeybedKeyVisualState::Physical
        && marker_kinds(&black_physical_key.markers) == [KeybedKeyMarker::PhysicalPress]
        && black_physical_key.spoken_state_summary == "physically held by pointer 31"
        && black_latched_accessibility_label == "Black key C#4 latched by pointer 31"
        && black_latched_key.visual_state == KeybedKeyVisualState::Latched
        && marker_kinds(&black_latched_key.markers) == [KeybedKeyMarker::Latch]
        && black_latched_key.spoken_state_summary == "latched by pointer 31";
    let narrow_state_marker_geometry_valid =
        keybed_key_marker_geometry_valid(narrow_black_physical_key)
            && keybed_key_marker_geometry_valid(narrow_black_latched_key)
            && narrow_black_physical_key.visual_state == KeybedKeyVisualState::Physical
            && narrow_black_latched_key.visual_state == KeybedKeyVisualState::Latched;

    let mut pedal = Keybed::default();
    let pedal_open = pedal.set_pedal(true);
    let pedal_down = pedal.pointer_down(11, 60, KeybedPointerButton::Primary)?;
    let (pedal_token, _, _, _) = single_keybed_on(&pedal_down)?;
    let pedal_key_up = pedal.pointer_up(11, KeybedPointerButton::Primary);
    let pedal_release_deferred_without_noteoff = pedal_open.is_empty()
        && pedal_key_up.is_empty()
        && pedal.is_held(pedal_token)
        && pedal.active_held_count() == 0
        && pedal.sustained_count() == 1
        && pedal
            .held_for_owner(KeybedOwner::Pointer(11))
            .is_some_and(|held| held.state == KeybedHoldState::Sustained);
    let sustained_view = keybed_view(&pedal, 420., compact_required_height)?;
    let sustained_state_accessible = sustained_view.white_keys.iter().any(|key| {
        key.key == 60
            && key.sustained
            && !key
                .accessibility_label
                .contains("physically held by pointer 11")
            && key.accessibility_label.contains("latched by pointer 11")
    }) && sustained_view.status_text.contains("1 sustained")
        && sustained_view.pedal_control.active
        && sustained_view.pedal_control.value_text == "Down";
    let sustained_key = keybed_key_view(&sustained_view, 60)?;
    let sustained_key_state_summary = sustained_key.state_summary.clone();
    let sustained_key_accessibility_label = sustained_key.accessibility_label.clone();
    let sustained_readout_exact = sustained_key_state_summary == "sustained by pointer 11"
        && sustained_key_accessibility_label == "White key C4 latched by pointer 11"
        && sustained_key.held_count == 1
        && sustained_key.active_held_count == 0
        && sustained_key.sustained_count == 1
        && sustained_view.status_text
            == "1 sustained · C4 velocity 100 token 1 sustained pointer 11";
    let pedal_control_accessible = initial_view.pedal_control.focus_order == 3
        && initial_view.pedal_control.accessibility_label == "Keybed pedal"
        && initial_view.pedal_control.accessibility_value == "Up"
        && initial_view
            .pedal_control
            .accessibility_help
            .contains("sustain pedal");

    let sustained_visual_state = sustained_key.visual_state;
    let sustained_markers = sustained_key.markers.clone();
    let sustained_marker_exact = sustained_visual_state == KeybedKeyVisualState::Latched
        && marker_kinds(&sustained_markers) == [KeybedKeyMarker::Latch]
        && sustained_key.spoken_state_summary == "latched by pointer 11";

    let pedal_retrigger = pedal.pointer_down(11, 60, KeybedPointerButton::Primary)?;
    let (retrigger_token, _, _, _) = single_keybed_on(&pedal_retrigger)?;
    let retrigger_sustained_new_token_retained = retrigger_token != pedal_token
        && pedal.is_held(pedal_token)
        && pedal.is_held(retrigger_token)
        && pedal.active_held_count() == 1
        && pedal.sustained_count() == 1;
    let sustained_retrigger_view = keybed_view(&pedal, 420., compact_required_height)?;
    let sustained_retrigger_key = keybed_key_view(&sustained_retrigger_view, 60)?;
    let sustained_retrigger_state_summary = sustained_retrigger_key.state_summary.clone();
    let sustained_retrigger_readout_exact = sustained_retrigger_state_summary
        == "held by pointer 11; sustained by pointer 11"
        && sustained_retrigger_key.held_count == 2
        && sustained_retrigger_key.active_held_count == 1
        && sustained_retrigger_key.sustained_count == 1
        && sustained_retrigger_view.status_text
            == "1 held, 1 sustained · C4 velocity 100 token 1 sustained pointer 11, C4 velocity 100 token 2 held pointer 11";
    let sustained_retrigger_visual_state = sustained_retrigger_key.visual_state;
    let sustained_retrigger_markers = sustained_retrigger_key.markers.clone();
    let sustained_retrigger_spoken_state_summary =
        sustained_retrigger_key.spoken_state_summary.clone();
    let sustained_retrigger_marker_exact = sustained_retrigger_visual_state
        == KeybedKeyVisualState::PhysicalAndLatched
        && marker_kinds(&sustained_retrigger_markers)
            == [KeybedKeyMarker::PhysicalPress, KeybedKeyMarker::Latch]
        && sustained_retrigger_spoken_state_summary
            == "physically held by pointer 11; latched by pointer 11"
        && sustained_retrigger_key.accessibility_label
            == "White key C4 physically held by pointer 11; latched by pointer 11";
    let pedal_up = pedal.set_pedal(false);
    let pedal_up_releases_only_sustained_exactly = matches!(
        pedal_up.as_slice(),
        [KeybedIntent::NoteOff { token }] if *token == pedal_token
    ) && !pedal.is_held(pedal_token)
        && pedal.is_held(retrigger_token)
        && pedal.active_held_count() == 1
        && pedal.sustained_count() == 0;

    let pedal_reopen = pedal.set_pedal(true);
    let edge_transfer = pedal.pointer_move(11, 62)?;
    let (edge_token, _, _, _) = single_keybed_on(&edge_transfer)?;
    let edge_pedal_up = pedal.set_pedal(false);
    let pedal_edge_transfer_sustains_without_cutoff = pedal_reopen.is_empty()
        && edge_token != retrigger_token
        && matches!(
            edge_pedal_up.as_slice(),
            [KeybedIntent::NoteOff { token }] if *token == retrigger_token
        )
        && !pedal.is_held(retrigger_token)
        && pedal.is_held(edge_token)
        && pedal.active_held_count() == 1
        && pedal.sustained_count() == 0;

    let pedal_cancel_open = pedal.set_pedal(true);
    let pedal_cancel = pedal.pointer_cancel(11);
    let cancel_bypasses_pedal_exactly_once = pedal_cancel_open.is_empty()
        && single_keybed_off(&pedal_cancel)? == edge_token
        && pedal.pointer_cancel(11).is_empty()
        && !pedal.is_held(edge_token)
        && pedal.held_count() == 0;

    let mut pedal_loss = Keybed::default();
    pedal_loss.set_pedal(true);
    let loss_on = pedal_loss.press_physical(KeybedPhysicalKey::A)?;
    let (loss_token, _, _, _) = single_keybed_on(&loss_on)?;
    let loss_key_up = pedal_loss.release_physical(KeybedPhysicalKey::A);
    let blur_before_view = keybed_view(&pedal_loss, 420., compact_required_height)?;
    let loss_blur = pedal_loss.blur();
    let blur_after_view = keybed_view(&pedal_loss, 420., compact_required_height)?;
    let blur_before_key = keybed_key_view(&blur_before_view, 60)?;
    let blur_after_key = keybed_key_view(&blur_after_view, 60)?;
    let blur_before_status_text = blur_before_view.status_text.clone();
    let blur_after_status_text = blur_after_view.status_text.clone();
    let blur_readout_transition_exact = blur_before_key.state_summary == "sustained by physical A"
        && blur_before_status_text == "1 sustained · C4 velocity 100 token 1 sustained physical A"
        && blur_before_view.pedal_control.value_text == "Down"
        && blur_after_status_text == "Ready · C4 · velocity 100"
        && blur_after_view.held_count == 0
        && blur_after_view.active_held_count == 0
        && blur_after_view.sustained_count == 0
        && blur_after_view.held_summary == "No held keybed notes"
        && blur_after_view.pedal_control.value_text == "Up"
        && blur_after_key.state_summary.is_empty()
        && blur_after_key.accessibility_label == "White key C4 released";
    let blur_releases_sustained_without_ghosts = loss_key_up.is_empty()
        && matches!(
            loss_blur.as_slice(),
            [KeybedIntent::NoteOff { token }] if *token == loss_token
        )
        && !pedal_loss.pedal()
        && pedal_loss.held_count() == 0
        && pedal_loss.close().is_empty();

    let blur_tokens_before: Vec<KeybedHoldToken> = overlap.holds().map(|held| held.token).collect();
    let blur = overlap.blur();
    let blur_releases: Vec<KeybedHoldToken> = blur
        .iter()
        .filter_map(|intent| match intent {
            KeybedIntent::NoteOff { token } => Some(*token),
            _ => None,
        })
        .collect();
    let blur_releases_all_exactly_once = blur.len() == blur_tokens_before.len()
        && blur_releases == blur_tokens_before
        && overlap.held_count() == 0;
    let close_after_blur_empty = overlap.close().is_empty();
    let compact_marker_geometry_valid = [
        initial_released_key,
        physical_key,
        sustained_key,
        sustained_retrigger_key,
        black_physical_key,
        black_latched_key,
    ]
    .into_iter()
    .all(keybed_key_marker_geometry_valid);
    let compact_state_visuals_exact = initial_released_spoken_exact
        && physical_marker_exact
        && sustained_marker_exact
        && sustained_retrigger_marker_exact
        && black_state_markers_exact
        && narrow_state_marker_geometry_valid
        && compact_marker_geometry_valid;

    let report = KeybedVectorReport {
        compact_required_height,
        expanded_required_height,
        compact_white_key_count: compact.white_keys.len(),
        compact_black_key_count: compact.black_keys.len(),
        expanded_white_key_count: expanded.white_keys.len(),
        expanded_black_key_count: expanded.black_keys.len(),
        compact_hit_geometry_valid: keybed_hit_geometry_valid(&compact),
        expanded_hit_geometry_valid: keybed_hit_geometry_valid(&expanded),
        compact_focus_order_valid: keybed_focus_order_valid(&compact),
        expanded_focus_order_valid: keybed_focus_order_valid(&expanded),
        black_hit_priority_key,
        white_hit_key,
        view_ready: initial_view.status_text.contains("Ready")
            && initial_view.octave_control.focus_order == 1
            && initial_view.velocity_control.focus_order == 2
            && initial_view.white_keys.len() == 8
            && initial_view.black_keys.len() == 5,
        initial_released_accessibility_label,
        initial_released_visual_state,
        initial_released_marker_count,
        initial_released_spoken_exact,
        physical_key_accessibility_label,
        physical_spoken_state_summary,
        physical_visual_state,
        physical_markers,
        physical_marker_exact,
        sustained_visual_state,
        sustained_markers,
        sustained_marker_exact,
        sustained_retrigger_visual_state,
        sustained_retrigger_markers,
        sustained_retrigger_spoken_state_summary,
        sustained_retrigger_marker_exact,
        compact_marker_geometry_valid,
        black_released_accessibility_label,
        black_physical_accessibility_label,
        black_latched_accessibility_label,
        black_state_markers_exact,
        narrow_state_marker_geometry_valid,
        compact_state_visuals_exact,
        default_octave: initial.octave(),
        default_velocity: initial.velocity(),
        octave_edges_clamped: low_clamped && high_clamped,
        velocity_edges_clamped: low_velocity_clamped && high_velocity_clamped,
        invalid_octave_rejected,
        invalid_velocity_rejected,
        invalid_key_rejected,
        overlap_tokens_distinct,
        secondary_press_ignored,
        secondary_release_ignored,
        first_release_exact,
        second_overlap_hold_retained,
        overlap_owner_summary,
        overlap_state_summary,
        overlap_accessibility_label,
        overlap_readout_exact,
        overlap_release_owner_summary,
        overlap_release_readout_exact,
        pointer_slide_order_exact,
        mixed_same_pitch_tokens_distinct,
        mixed_key_edge_transfer_order_exact,
        mixed_cancel_once_peer_retained,
        mixed_overlap_state_summary,
        mixed_overlap_readout_exact,
        physical_note_key,
        physical_repeat_no_duplicate,
        physical_release_exact,
        held_state_accessible,
        held_velocity_captured,
        octave_shift_preserves_held_pitch,
        high_physical_rejected,
        cancel_exact_once,
        pedal_release_deferred_without_noteoff,
        sustained_state_accessible,
        sustained_key_state_summary,
        sustained_key_accessibility_label,
        sustained_readout_exact,
        pedal_control_accessible,
        retrigger_sustained_new_token_retained,
        sustained_retrigger_state_summary,
        sustained_retrigger_readout_exact,
        pedal_up_releases_only_sustained_exactly,
        pedal_edge_transfer_sustains_without_cutoff,
        cancel_bypasses_pedal_exactly_once,
        blur_releases_sustained_without_ghosts,
        narrow_pedal_control_wraps_valid,
        blur_before_status_text,
        blur_after_status_text,
        blur_readout_transition_exact,
        blur_release_count: blur.len(),
        blur_releases_all_exactly_once,
        close_after_blur_empty,
    };
    if compact.white_keys.len() != 8
        || compact.black_keys.len() != 5
        || expanded.white_keys.len() != 15
        || expanded.black_keys.len() != 10
        || black_hit_priority_key != black.key
        || white_hit_key != white.key
        || !report.compact_hit_geometry_valid
        || !report.expanded_hit_geometry_valid
        || !report.compact_focus_order_valid
        || !report.expanded_focus_order_valid
        || !report.view_ready
        || !report.initial_released_spoken_exact
        || !report.physical_marker_exact
        || !report.sustained_marker_exact
        || !report.sustained_retrigger_marker_exact
        || !report.compact_marker_geometry_valid
        || !report.black_state_markers_exact
        || !report.narrow_state_marker_geometry_valid
        || !report.compact_state_visuals_exact
        || report.default_octave != 4
        || report.default_velocity != 100
        || !report.octave_edges_clamped
        || !report.velocity_edges_clamped
        || !report.invalid_octave_rejected
        || !report.invalid_velocity_rejected
        || !report.invalid_key_rejected
        || !report.overlap_tokens_distinct
        || !report.secondary_press_ignored
        || !report.secondary_release_ignored
        || !report.first_release_exact
        || !report.second_overlap_hold_retained
        || !report.overlap_readout_exact
        || !report.overlap_release_readout_exact
        || !report.pointer_slide_order_exact
        || !report.mixed_same_pitch_tokens_distinct
        || !report.mixed_key_edge_transfer_order_exact
        || !report.mixed_cancel_once_peer_retained
        || !report.mixed_overlap_readout_exact
        || report.physical_note_key != 60
        || !report.physical_repeat_no_duplicate
        || !report.physical_release_exact
        || !report.held_state_accessible
        || !report.held_velocity_captured
        || !report.octave_shift_preserves_held_pitch
        || !report.high_physical_rejected
        || !report.cancel_exact_once
        || !report.pedal_release_deferred_without_noteoff
        || !report.sustained_state_accessible
        || !report.sustained_readout_exact
        || !report.pedal_control_accessible
        || !report.retrigger_sustained_new_token_retained
        || !report.sustained_retrigger_readout_exact
        || !report.pedal_up_releases_only_sustained_exactly
        || !report.pedal_edge_transfer_sustains_without_cutoff
        || !report.cancel_bypasses_pedal_exactly_once
        || !report.blur_releases_sustained_without_ghosts
        || !report.narrow_pedal_control_wraps_valid
        || !report.blur_releases_all_exactly_once
        || !report.close_after_blur_empty
    {
        return Err(format!(
            "keybed vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

fn assert_compare(value: bool, label: &str) -> Result<(), String> {
    value.then_some(()).ok_or_else(|| label.to_owned())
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

    let lane_input_vectors = vec![
        voice_lane_input_vector(
            "default-polyphony-active",
            "polyphony",
            compact.polyphony.enabled,
            &compact.polyphony.activity_text,
            compact.polyphony.bounds,
            compact.polyphony.focus_order,
            &compact,
        ),
        voice_lane_input_vector(
            "zero-glide-trigger-inactive",
            "glide.trigger",
            compact.glide_trigger.enabled,
            &compact.glide_trigger.activity_text,
            compact.glide_trigger.bounds,
            compact.glide_trigger.focus_order,
            &compact,
        ),
        voice_lane_input_vector(
            "zero-glide-type-inactive",
            "glide.type",
            compact.glide_type.enabled,
            &compact.glide_type.activity_text,
            compact.glide_type.bounds,
            compact.glide_type.focus_order,
            &compact,
        ),
        voice_lane_input_vector(
            "mono-polyphony-inactive",
            "polyphony",
            mono.polyphony.enabled,
            &mono.polyphony.activity_text,
            mono.polyphony.bounds,
            mono.polyphony.focus_order,
            &mono,
        ),
        voice_lane_input_vector(
            "legato-polyphony-inactive",
            "polyphony",
            legato.polyphony.enabled,
            &legato.polyphony.activity_text,
            legato.polyphony.bounds,
            legato.polyphony.focus_order,
            &legato,
        ),
        voice_lane_input_vector(
            "positive-zero-glide-trigger-active",
            "glide.trigger",
            modulated.glide_trigger.enabled,
            &modulated.glide_trigger.activity_text,
            modulated.glide_trigger.bounds,
            modulated.glide_trigger.focus_order,
            &modulated,
        ),
        voice_lane_input_vector(
            "positive-zero-glide-type-active",
            "glide.type",
            modulated.glide_type.enabled,
            &modulated.glide_type.activity_text,
            modulated.glide_type.bounds,
            modulated.glide_type.focus_order,
            &modulated,
        ),
        voice_lane_input_vector(
            "negative-zero-glide-trigger-inactive",
            "glide.trigger",
            negative.glide_trigger.enabled,
            &negative.glide_trigger.activity_text,
            negative.glide_trigger.bounds,
            negative.glide_trigger.focus_order,
            &negative,
        ),
        voice_lane_input_vector(
            "negative-zero-glide-type-inactive",
            "glide.type",
            negative.glide_type.enabled,
            &negative.glide_type.activity_text,
            negative.glide_type.bounds,
            negative.glide_type.focus_order,
            &negative,
        ),
    ];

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

    let exact_entry = validate_voice_exact_entry_vectors(target)?;

    let report = VoiceSectionVectorReport {
        exact_entry,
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
        compact_frame_lane_bounds_exact: voice_frame_lane_bounds_exact(&compact),
        expanded_frame_lane_bounds_exact: voice_frame_lane_bounds_exact(&expanded),
        input_modalities: VoiceLaneInput::ALL.to_vec(),
        lane_input_vectors,
        inactive_input_contract: "inactive voice lanes remain visible and inspectable in canonical focus order, but every mutation-path input modality is closed: pointer press/drag, wheel, arrow/page stepping, exact entry open/commit, reset/double-click reset, accessibility value writes and host gesture routing",
        compact,
        expanded,
    };
    if !report.compact_hit_geometry_valid
        || !report.expanded_hit_geometry_valid
        || !report.compact_frame_lane_bounds_exact
        || !report.expanded_frame_lane_bounds_exact
        || report.lane_input_vectors.len() != 9
        || !report
            .lane_input_vectors
            .iter()
            .all(voice_lane_input_matrix_valid)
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

#[derive(Clone, Debug, Serialize)]
pub struct MacroStripVectorReport {
    pub compact_hit_geometry_valid: bool,
    pub expanded_hit_geometry_valid: bool,
    pub narrow_width_rejected: bool,
    pub short_height_rejected: bool,
    pub focus_order_valid: bool,
    pub focus_keys: Vec<String>,
    pub empty_unmapped_count: usize,
    pub compact_required_height: f32,
    pub expanded_required_height: f32,
    pub macro1_normalized: f64,
    pub macro1_route_count: usize,
    pub macro1_first_destination: String,
    pub macro1_first_start_normalized: f64,
    pub macro1_first_end_normalized: f64,
    pub macro1_second_reversed: bool,
    pub macro1_second_end_normalized: f64,
    pub macro2_via_scaled_endpoint_min: f64,
    pub macro2_via_scaled_endpoint_max: f64,
    pub macro2_via_use_count: usize,
    pub macro3_unmapped: bool,
    pub macro3_unmapped_help_visible: bool,
    pub typed_macro_normalized: f64,
    pub keyboard_macro_step_normalized: f64,
    pub malformed_macro_entry_nonmutating: bool,
    pub macro_cancel_restored_opening_patch: bool,
    pub committed_macro_edit_reverted_by_draft_cancel: bool,
    pub reset_macro_normalized: f64,
    pub compact: MacroStripView,
    pub expanded: MacroStripView,
}

/// Validate macro-strip geometry, canonical focus order, route destinations,
/// normalized isolated endpoints, via-scaled ranges, explicit unmapped lanes,
/// exact entry, keyboard stepping, malformed-input rejection, cancellation,
/// reset and reversible committed edits. The strip covers patch-owned
/// `macro1..macro8` matrix sources; host/preset performance shortcuts remain
/// separate mappings.
pub fn validate_macro_strip_vectors(target: Target) -> Result<MacroStripVectorReport, String> {
    let empty = json!({"version":1,"set":{}});
    let empty_draft = Draft::new(target, empty)?;
    let compact_height = macro_strip_required_height(300.)?;
    let expanded_height = macro_strip_required_height(640.)?;
    let compact_empty = macro_strip_view(&empty_draft, 300., compact_height)?;
    let _expanded_empty = macro_strip_view(&empty_draft, 640., expanded_height)?;
    let empty_unmapped_count = compact_empty
        .items
        .iter()
        .filter(|item| item.unmapped)
        .count();

    let opening_patch = json!({
        "version":1,
        "set":{
            "macro1":0.625,
            "filter1.cutoff":0.5,
            "osc1.pos":0.25
        },
        "route":[
            {"slot":1,"source":"macro1","dest":"filter1.cutoff","depth":0.4},
            {"slot":2,"source":"macro1","dest":"osc1.pos","depth":-0.2},
            {"slot":3,"source":"macro2","via":"env1","dest":"filter1.cutoff","depth":0.5},
            {"slot":4,"source":"lfo1","via":"macro2","dest":"osc1.pos","depth":0.5}
        ]
    });
    let mut draft = Draft::new(target, opening_patch.clone())?;
    let compact = macro_strip_view(&draft, 300., compact_height)?;
    let expanded = macro_strip_view(&draft, 640., expanded_height)?;
    if compact.items.len() != MACRO_KEYS.len() || expanded.items.len() != MACRO_KEYS.len() {
        return Err("macro strip vector missing canonical lanes".into());
    }
    let focus_keys = compact
        .items
        .iter()
        .map(|item| item.key.clone())
        .collect::<Vec<_>>();
    let macro1 = compact
        .items
        .first()
        .ok_or("macro strip vector missing macro1")?;
    let first = macro1
        .routes
        .first()
        .ok_or("macro strip vector missing first macro1 route")?;
    let second = macro1
        .routes
        .get(1)
        .ok_or("macro strip vector missing second macro1 route")?;
    let macro2 = compact
        .items
        .get(1)
        .ok_or("macro strip vector missing macro2")?;
    let via_scaled = macro2
        .routes
        .first()
        .ok_or("macro strip vector missing via-scaled macro2 route")?;
    let macro3 = compact
        .items
        .get(2)
        .ok_or("macro strip vector missing macro3")?;

    let typed_macro_normalized = commit_rotary_type(&mut draft, "macro1", "0.75")?;
    let mut keyboard = rotary_control_begin(&draft, "macro1")
        .ok_or("macro strip vector missing macro1 keyboard transaction")?;
    rotary_control_step(&mut keyboard, &mut draft, 1., false)?;
    keyboard.commit(&mut draft)?;
    let keyboard_macro_step_normalized = ScalarControl::bind(&draft, "macro1")
        .map(|control| control.normalized())
        .ok_or("macro strip vector missing stepped macro1")?;

    let malformed_before = draft.patch().clone();
    let mut malformed = rotary_control_begin(&draft, "macro1")
        .ok_or("macro strip vector missing macro1 malformed transaction")?;
    let malformed_rejected =
        rotary_control_type(&mut malformed, &mut draft, "not a number").is_err();
    let malformed_macro_entry_nonmutating =
        malformed_rejected && draft.patch() == &malformed_before;
    malformed.cancel(&mut draft)?;

    let cancel_before = draft.patch().clone();
    let mut cancelling = rotary_control_begin(&draft, "macro1")
        .ok_or("macro strip vector missing macro1 cancellation transaction")?;
    rotary_control_step(&mut cancelling, &mut draft, 1., false)?;
    let cancel_end = cancelling.cancel(&mut draft)?;
    let macro_cancel_restored_opening_patch = cancel_end
        == (ScalarGestureEnd::Cancel { restored: true })
        && draft.patch() == &cancel_before;

    let mut committed = rotary_control_begin(&draft, "macro1")
        .ok_or("macro strip vector missing macro1 committed transaction")?;
    rotary_control_step(&mut committed, &mut draft, 1., false)?;
    committed.commit(&mut draft)?;
    if draft.patch() == &opening_patch {
        return Err("macro strip vector committed edit did not change the draft".into());
    }
    draft.cancel();
    let committed_macro_edit_reverted_by_draft_cancel = draft.patch() == &opening_patch;

    let reset_macro_normalized = commit_rotary_reset(&mut draft, "macro1")?;

    let report = MacroStripVectorReport {
        compact_hit_geometry_valid: macro_strip_hit_geometry_valid(&compact),
        expanded_hit_geometry_valid: macro_strip_hit_geometry_valid(&expanded),
        narrow_width_rejected: macro_strip_layout(279., compact_height).is_err(),
        short_height_rejected: macro_strip_layout(300., compact_height - 1.).is_err(),
        focus_order_valid: macro_strip_focus_order_valid(&compact)
            && macro_strip_focus_order_valid(&expanded),
        focus_keys,
        empty_unmapped_count,
        compact_required_height: compact_height,
        expanded_required_height: expanded_height,
        macro1_normalized: macro1.normalized,
        macro1_route_count: macro1.routes.len(),
        macro1_first_destination: first.destination.clone(),
        macro1_first_start_normalized: first.start_normalized,
        macro1_first_end_normalized: first.end_min_normalized,
        macro1_second_reversed: second.reversed,
        macro1_second_end_normalized: second.end_min_normalized,
        macro2_via_scaled_endpoint_min: via_scaled.end_min_normalized,
        macro2_via_scaled_endpoint_max: via_scaled.end_max_normalized,
        macro2_via_use_count: macro2.via_uses.len(),
        macro3_unmapped: macro3.unmapped,
        macro3_unmapped_help_visible: macro3.accessibility_help.contains("no audible destination"),
        typed_macro_normalized,
        keyboard_macro_step_normalized,
        malformed_macro_entry_nonmutating,
        macro_cancel_restored_opening_patch,
        committed_macro_edit_reverted_by_draft_cancel,
        reset_macro_normalized,
        compact,
        expanded,
    };
    if !report.compact_hit_geometry_valid
        || !report.expanded_hit_geometry_valid
        || !report.narrow_width_rejected
        || !report.short_height_rejected
        || !report.focus_order_valid
        || report.focus_keys
            != MACRO_KEYS
                .iter()
                .map(|key| key.to_string())
                .collect::<Vec<_>>()
        || report.empty_unmapped_count != MACRO_KEYS.len()
        || (report.macro1_normalized - 0.625).abs() > VECTOR_EPSILON
        || report.macro1_route_count != 2
        || report.macro1_first_destination != "filter1.cutoff"
        || (report.macro1_first_start_normalized - 0.5).abs() > VECTOR_EPSILON
        || (report.macro1_first_end_normalized - 0.9).abs() > VECTOR_EPSILON
        || !report.macro1_second_reversed
        || (report.macro1_second_end_normalized - 0.05).abs() > VECTOR_EPSILON
        || (report.macro2_via_scaled_endpoint_min - 0.5).abs() > VECTOR_EPSILON
        || (report.macro2_via_scaled_endpoint_max - 1.).abs() > VECTOR_EPSILON
        || report.macro2_via_use_count != 1
        || !report.macro3_unmapped
        || !report.macro3_unmapped_help_visible
        || (report.typed_macro_normalized - 0.75).abs() > VECTOR_EPSILON
        || (report.keyboard_macro_step_normalized - 0.76).abs() > VECTOR_EPSILON
        || !report.malformed_macro_entry_nonmutating
        || !report.macro_cancel_restored_opening_patch
        || !report.committed_macro_edit_reverted_by_draft_cancel
        || report.reset_macro_normalized != 0.
    {
        return Err("macro strip vector semantic mismatch".into());
    }
    Ok(report)
}

/// Duplicate-label evidence for one portable-bank display-name group.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableBankDuplicateVectorReport {
    pub name: String,
    pub labels: Vec<String>,
    pub identity_keys: Vec<String>,
    pub duplicate_ordinals: Vec<Option<usize>>,
    pub duplicate_count: usize,
    pub accessibility_labels: Vec<String>,
}

/// One serialized embedded-patch provenance classification case.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableBankProvenanceCaseReport {
    pub id: &'static str,
    pub kind: &'static str,
    pub visual_caption: String,
    pub accessibility_caption: String,
    pub exact: Option<bool>,
    pub target: Option<String>,
    pub candidates: Option<usize>,
}

/// Machine evidence for portable bank identity, duplicate display labels,
/// explicit missing versus embedded custom provenance and favourite/search
/// labels. This is shared presentation semantics only; hosts own importer,
/// browser, persistence and activation behavior.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableBankVectorReport {
    pub contract: &'static str,
    pub factory_entry_count: usize,
    pub factory_fingerprint: String,
    pub factory_fingerprint_len: usize,
    pub factory_fingerprint_repeatable: bool,
    pub custom_fingerprint: String,
    pub custom_fingerprint_len: usize,
    pub factory_rain_sound_digest: String,
    pub favorite_sound_digest: String,
    pub implicit_default_sound_digest: String,
    pub duplicate: PortableBankDuplicateVectorReport,
    pub favorite_identity_key: String,
    pub favorite_label: String,
    pub favorite_search_matches: bool,
    pub favorite_accessibility_mentions: bool,
    pub activation_view_identity_matches: bool,
    pub activation_patch_digest_matches: bool,
    pub factory_activation_mapping_count: usize,
    pub stale_activation_missing: bool,
    pub missing_favorite_keys: Vec<String>,
    pub modified_factory_kind: PortableEntryKind,
    pub custom_kind: PortableEntryKind,
    pub metadata_summary_present: bool,
    pub provenance_case_count: usize,
    pub provenance_cases: Vec<PortableBankProvenanceCaseReport>,
    pub duplicate_entry_key_rejected: bool,
    pub duplicate_bank_key_rejected: bool,
    pub duplicate_json_key_rejected: bool,
    pub invalid_patch_rejected: bool,
    pub invalid_provenance_rejected: bool,
    pub implicit_default_digest_differs: bool,
}

fn portable_vector_patch(
    factory_name: &str,
    token: Option<&str>,
    cutoff_delta: f64,
) -> Result<PortablePatch, String> {
    let factory = rizz_dsp::forge::presets::find(factory_name)
        .ok_or_else(|| format!("portable bank vector missing factory {factory_name}"))?;
    let mut patch: Value = serde_json::from_str(&factory.patch_json())
        .map_err(|error| format!("portable bank vector factory decode: {error}"))?;
    if cutoff_delta != 0. {
        let current = patch["set"]["filter1.cutoff"]
            .as_f64()
            .ok_or("portable bank vector missing cutoff")?;
        patch["set"]["filter1.cutoff"] = json!((current + cutoff_delta).clamp(0., 1.));
    }
    match token {
        Some(token) => patch["preset"] = json!(token),
        None => {
            patch
                .as_object_mut()
                .and_then(|object| object.remove("preset"));
        }
    }
    PortablePatch::from_patch(patch).map_err(|error| format!("portable bank vector patch: {error}"))
}

fn portable_entry(key: &str, name: &str, patch: PortablePatch) -> PortableBankEntryInput {
    PortableBankEntryInput {
        key: key.into(),
        name: name.into(),
        patch,
        mappings: vec![],
    }
}

fn retoken(patch: &PortablePatch, token: &str) -> Result<PortablePatch, String> {
    let mut value = patch.patch().clone();
    value["preset"] = json!(token);
    PortablePatch::from_patch(value).map_err(|error| format!("portable bank retoken: {error}"))
}

fn strip_one_default_key(patch: &PortablePatch) -> Result<PortablePatch, String> {
    let keys = patch.patch()["set"]
        .as_object()
        .map(|object| object.keys().cloned().collect::<Vec<_>>())
        .unwrap_or_default();
    for key in keys {
        let mut value = patch.patch().clone();
        if value["set"].as_object_mut().is_some_and(|object| {
            object.remove(&key);
            true
        }) && let Ok(candidate) = PortablePatch::from_patch(value)
            && portable_sound_semantically_equal(&candidate, patch)
        {
            return Ok(candidate);
        }
    }
    Err("portable bank vector could not strip an implicit default key".into())
}

fn explicit_default_integer(patch: &PortablePatch) -> Result<PortablePatch, String> {
    let mut value = patch.patch().clone();
    value["set"]["osc2.level"] = json!(0);
    PortablePatch::from_patch(value)
        .map_err(|error| format!("portable bank vector default integer patch: {error}"))
}

fn provenance_case(
    id: &'static str,
    provenance: &PortablePatchProvenance,
) -> PortableBankProvenanceCaseReport {
    let (exact, target, candidates) = match provenance {
        PortablePatchProvenance::Referenced { target, exact } => {
            let target = match target {
                PortableReferenceTarget::Factory { index, label } => {
                    format!("factory:{index}:{label}")
                }
                PortableReferenceTarget::BankEntry {
                    bank_key,
                    entry_key,
                    label,
                } => format!("bank:{bank_key}/{entry_key}:{label}"),
            };
            (Some(*exact), Some(target), None)
        }
        PortablePatchProvenance::AmbiguousReference { candidates, .. } => {
            (None, None, Some(*candidates))
        }
        _ => (None, None, None),
    };
    PortableBankProvenanceCaseReport {
        id,
        kind: provenance.kind(),
        visual_caption: provenance.visual_caption(),
        accessibility_caption: provenance.accessibility_caption(),
        exact,
        target,
        candidates,
    }
}

/// Validate portable bank identity and provenance vectors. The fixture uses
/// canonical factory expansion and validated portable patch decoding; it does
/// not parse or define any host preset-container format.
pub fn validate_portable_bank_vectors() -> Result<PortableBankVectorReport, String> {
    let factory_bank = PortableBank::factory().map_err(|error| format!("factory bank: {error}"))?;
    let factory_repeat =
        PortableBank::factory().map_err(|error| format!("factory bank repeat: {error}"))?;

    let alpha_patch = portable_vector_patch("Rain Chain", Some("Rain Chain"), 0.01)?;
    let beta_patch = portable_vector_patch("Deep Diction", None, 0.)?;
    let gamma_patch = portable_vector_patch("Deep Diction", None, 0.015)?;
    let delta_patch = portable_vector_patch("Crosswalk", Some("Ghost Lead"), 0.)?;
    let custom_bank = PortableBank::new(
        "portable/roadcase",
        "Roadcase",
        vec![
            portable_entry("alpha", "Rain Chain", alpha_patch),
            portable_entry("beta", "Rain Chain", beta_patch.clone()),
            portable_entry("gamma", "Favourite Bass", gamma_patch.clone()),
            portable_entry("delta", "Missing Origin", delta_patch),
        ],
    )
    .map_err(|error| format!("custom portable bank: {error}"))?;

    let favorite_key = portable_entry_identity_key("portable/roadcase", "gamma");
    let missing_favorite = portable_entry_identity_key("portable/roadcase", "missing");
    let set = PortableBankSet::new(
        vec![factory_bank.clone(), custom_bank.clone()],
        &[favorite_key.clone(), missing_favorite.clone()],
    )
    .map_err(|error| format!("portable bank set: {error}"))?;

    let rain_rows = set
        .entries
        .iter()
        .filter(|entry| entry.name == "Rain Chain")
        .collect::<Vec<_>>();
    let duplicate = PortableBankDuplicateVectorReport {
        name: "Rain Chain".into(),
        labels: rain_rows
            .iter()
            .map(|entry| entry.display_label.clone())
            .collect(),
        identity_keys: rain_rows
            .iter()
            .map(|entry| entry.identity_key.clone())
            .collect(),
        duplicate_ordinals: rain_rows
            .iter()
            .map(|entry| entry.duplicate_name_ordinal)
            .collect(),
        duplicate_count: rain_rows
            .first()
            .map_or(0, |entry| entry.duplicate_name_count),
        accessibility_labels: rain_rows
            .iter()
            .map(|entry| entry.accessibility_label.clone())
            .collect(),
    };
    let gamma = set
        .entries
        .iter()
        .find(|entry| entry.entry_key == "gamma")
        .ok_or("portable bank vector missing gamma")?;
    let alpha = set
        .entries
        .iter()
        .find(|entry| entry.entry_key == "alpha")
        .ok_or("portable bank vector missing alpha")?;
    let beta_row = set
        .entries
        .iter()
        .find(|entry| entry.entry_key == "beta")
        .ok_or("portable bank vector missing beta")?;
    let rain_factory = set
        .entries
        .iter()
        .find(|entry| {
            entry.name == "Rain Chain" && matches!(entry.kind, PortableEntryKind::Factory { .. })
        })
        .ok_or("portable bank vector missing factory Rain Chain")?;

    let gamma_activation = set
        .activation(&favorite_key)
        .ok_or("portable bank vector missing gamma activation")?;
    let activation_view_identity_matches = gamma_activation.view.identity_key == favorite_key;
    let activation_patch_digest_matches =
        gamma_activation.patch.sound_digest() == gamma_patch.sound_digest();
    let wobble_key = portable_entry_identity_key(&factory_bank.key, "Wobble 1/8T");
    let factory_activation_mapping_count = set
        .activation(&wobble_key)
        .ok_or("portable bank vector missing Wobble activation")?
        .mappings
        .len();
    let stale_activation_missing = set.activation(&missing_favorite).is_none();

    let embedded = set.classify_embedded_patch(&beta_patch);
    let bank_exact = set.classify_embedded_patch(&retoken(&gamma_patch, "Favourite Bass")?);
    let stripped_gamma = strip_one_default_key(&gamma_patch)?;
    let implicit_exact_patch = retoken(&stripped_gamma, "Favourite Bass")?;
    let implicit_exact = set.classify_embedded_patch(&implicit_exact_patch);
    let factory_exact_patch = portable_vector_patch("Rain Chain", Some("Rain Chain"), 0.)?;
    let factory_exact = set.classify_embedded_patch(&factory_exact_patch);
    let numeric_factory_patch = explicit_default_integer(&factory_exact_patch)?;
    let numeric_factory_exact = set.classify_embedded_patch(&numeric_factory_patch);
    let ambiguous_patch = portable_vector_patch("Rain Chain", Some("Rain Chain"), 0.04)?;
    let ambiguous = set.classify_embedded_patch(&ambiguous_patch);
    let missing_patch = portable_vector_patch("Crosswalk", Some("Ghost Lead"), 0.)?;
    let missing = set.classify_embedded_patch(&missing_patch);
    let modified_factory_patch = portable_vector_patch("Deep Diction", Some("Deep Diction"), 0.02)?;
    let modified_factory = set.classify_embedded_patch(&modified_factory_patch);
    let provenance_cases = [
        ("embedded-custom-no-token", &embedded),
        ("bank-entry-exact", &bank_exact),
        ("bank-entry-implicit-default-exact", &implicit_exact),
        ("factory-exact-duplicate-names", &factory_exact),
        ("factory-exact-numeric-spelling", &numeric_factory_exact),
        ("ambiguous-duplicate-reference", &ambiguous),
        ("missing-reference-embedded-sound", &missing),
        ("modified-factory-reference", &modified_factory),
    ]
    .into_iter()
    .map(|(id, provenance)| provenance_case(id, provenance))
    .collect::<Vec<_>>();

    let duplicate_entry_key_rejected = PortableBank::new(
        "bad",
        "Bad",
        vec![
            portable_entry("same", "One", beta_patch.clone()),
            portable_entry("same", "Two", gamma_patch.clone()),
        ],
    )
    .is_err();
    let duplicate_bank_key_rejected = PortableBankSet::new(
        vec![
            PortableBank::new("same", "One", vec![]).unwrap(),
            PortableBank::new("same", "Two", vec![]).unwrap(),
        ],
        &[],
    )
    .is_err();
    let duplicate_json_key_rejected =
        PortablePatch::decode_json(br#"{"version":1,"set":{},"s\u0065t":{},"route":[]}"#).is_err();
    let invalid_patch_rejected =
        PortablePatch::decode_json(br#"{"version":1,"set":{"unknown.control":0.5}}"#).is_err();
    let invalid_provenance = portable_vector_patch("Rain Chain", Some("Rain Chain"), 0.)
        .and_then(|patch| {
            let mut value = patch.patch().clone();
            value["preset"] = json!("bad\nname");
            PortablePatch::from_patch(value)
        })
        .is_err();

    let report = PortableBankVectorReport {
        contract: "portable patches are self-contained; hosts supply durable bank and entry keys while the shared contract fingerprints ordered bank content, never uses display names as identity, disambiguates duplicate labels deterministically, preserves missing favourites as missing, and distinguishes embedded custom, exact/modified references, ambiguous duplicate references and missing references without claiming the embedded sound is unavailable",
        factory_entry_count: factory_bank.entry_count(),
        factory_fingerprint: factory_bank.fingerprint.clone(),
        factory_fingerprint_len: factory_bank.fingerprint.len(),
        factory_fingerprint_repeatable: factory_bank.fingerprint == factory_repeat.fingerprint,
        custom_fingerprint: custom_bank.fingerprint.clone(),
        custom_fingerprint_len: custom_bank.fingerprint.len(),
        factory_rain_sound_digest: factory_exact_patch.sound_digest().to_owned(),
        favorite_sound_digest: gamma_patch.sound_digest().to_owned(),
        implicit_default_sound_digest: implicit_exact_patch.sound_digest().to_owned(),
        duplicate,
        favorite_identity_key: gamma.identity_key.clone(),
        favorite_label: gamma.favorite_label.clone(),
        favorite_search_matches: portable_entry_matches_text(gamma, "favourite bass")
            && portable_entry_matches_text(gamma, "favorite roadcase"),
        favorite_accessibility_mentions: gamma.accessibility_label.contains("favourite"),
        activation_view_identity_matches,
        activation_patch_digest_matches,
        factory_activation_mapping_count,
        stale_activation_missing,
        missing_favorite_keys: set.missing_favorite_keys.clone(),
        modified_factory_kind: alpha.kind,
        custom_kind: beta_row.kind,
        metadata_summary_present: rain_factory.metadata_summary.is_some(),
        provenance_case_count: provenance_cases.len(),
        provenance_cases,
        duplicate_entry_key_rejected,
        duplicate_bank_key_rejected,
        duplicate_json_key_rejected,
        invalid_patch_rejected,
        invalid_provenance_rejected: invalid_provenance,
        implicit_default_digest_differs: implicit_exact_patch.sound_digest()
            != gamma_patch.sound_digest(),
    };

    let case = |id: &str| {
        report
            .provenance_cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("portable bank vector missing provenance case {id}"))
    };
    let embedded = case("embedded-custom-no-token")?;
    let bank_exact = case("bank-entry-exact")?;
    let implicit_exact = case("bank-entry-implicit-default-exact")?;
    let factory_exact = case("factory-exact-duplicate-names")?;
    let numeric_factory_exact = case("factory-exact-numeric-spelling")?;
    let ambiguous = case("ambiguous-duplicate-reference")?;
    let missing = case("missing-reference-embedded-sound")?;
    let modified = case("modified-factory-reference")?;
    if report.factory_entry_count != 128
        || !report.factory_fingerprint_repeatable
        || report.factory_fingerprint_len != 48
        || report.custom_fingerprint_len != 48
        || report.factory_fingerprint.len() != 48
        || report.custom_fingerprint.len() != 48
        || report.factory_rain_sound_digest.len() != 48
        || report.favorite_sound_digest.len() != 48
        || report.implicit_default_sound_digest.len() != 48
        || report.implicit_default_sound_digest == report.favorite_sound_digest
        || report.duplicate.duplicate_count != 3
        || report.duplicate.labels
            != [
                "Rain Chain · preset 1 of 3",
                "Rain Chain · preset 2 of 3",
                "Rain Chain · preset 3 of 3",
            ]
        || report.duplicate.duplicate_ordinals != [Some(1), Some(2), Some(3)]
        || report
            .duplicate
            .identity_keys
            .iter()
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            != 3
        || !report.duplicate.accessibility_labels[0]
            .contains("preset 1 of 3 with this display name")
        || report.favorite_identity_key != "rizz://forge-preset/portable%2Froadcase/gamma"
        || report.favorite_label != "Favourite · Favourite Bass · Roadcase"
        || !report.favorite_search_matches
        || !report.favorite_accessibility_mentions
        || !report.activation_view_identity_matches
        || !report.activation_patch_digest_matches
        || report.factory_activation_mapping_count != 4
        || !report.stale_activation_missing
        || report.missing_favorite_keys
            != ["rizz://forge-preset/portable%2Froadcase/missing".to_owned()]
        || report.modified_factory_kind
            != (PortableEntryKind::ModifiedFactory {
                index: rizz_dsp::forge::presets::ALL
                    .iter()
                    .position(|preset| preset.name == "Rain Chain")
                    .unwrap_or(usize::MAX),
            })
        || report.custom_kind != PortableEntryKind::Custom
        || !report.metadata_summary_present
        || report.provenance_case_count != 8
        || embedded.kind != "embedded_custom"
        || embedded.visual_caption != "Embedded custom"
        || !embedded
            .accessibility_caption
            .contains("Embedded custom sound")
        || bank_exact.kind != "referenced"
        || bank_exact.exact != Some(true)
        || !bank_exact.target.as_deref().is_some_and(|target| {
            target.contains("portable/roadcase/gamma") && target.contains("Favourite Bass")
        })
        || implicit_exact.kind != "referenced"
        || implicit_exact.exact != Some(true)
        || !report.implicit_default_digest_differs
        || factory_exact.kind != "referenced"
        || factory_exact.exact != Some(true)
        || !factory_exact
            .target
            .as_deref()
            .is_some_and(|target| target.starts_with("factory:") && target.contains("Rain Chain"))
        || numeric_factory_exact.kind != "referenced"
        || numeric_factory_exact.exact != Some(true)
        || ambiguous.kind != "ambiguous_reference"
        || ambiguous.candidates != Some(3)
        || ambiguous.visual_caption != "Ambiguous reference · embedded sound"
        || !ambiguous
            .accessibility_caption
            .contains("embedded sound remains available")
        || missing.kind != "missing_reference"
        || missing.visual_caption != "Missing reference · embedded sound"
        || !missing
            .accessibility_caption
            .contains("embedded sound remains available")
        || modified.kind != "referenced"
        || modified.exact != Some(false)
        || !modified
            .accessibility_caption
            .contains("embedded sound differs")
        || !report.duplicate_entry_key_rejected
        || !report.duplicate_bank_key_rejected
        || !report.duplicate_json_key_rejected
        || !report.invalid_patch_rejected
        || !report.invalid_provenance_rejected
    {
        return Err(format!(
            "portable bank vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

/// One serialized macro-base description case. The strings are intentionally
/// part of the vector because consumers must not paraphrase manual versus
/// automated state differently across hosts.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroBaseVectorCaseReport {
    pub id: &'static str,
    pub value_text: String,
    pub manual: f64,
    pub automated: Option<f64>,
    pub input_value: f64,
    pub input_source: MacroBaseInputSource,
    pub drive_state: MacroBaseDriveState,
    pub active: bool,
    pub manual_text: String,
    pub automated_text: Option<String>,
    pub summary: String,
    pub state_text: String,
    pub target_summary: String,
    pub accessibility_description: String,
}

/// Machine evidence for host-supplied manual macro bases, automation cursor
/// values, bypassed mappings and stopped transport cursors.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MacroBaseVectorReport {
    pub contract: &'static str,
    pub case_count: usize,
    pub cases: Vec<MacroBaseVectorCaseReport>,
    pub invalid_manual_rejected: bool,
    pub invalid_automation_rejected: bool,
    pub invalid_endpoint_rejected: bool,
}

fn macro_base_case(
    id: &'static str,
    observation: &MacroBaseObservation,
) -> Result<MacroBaseVectorCaseReport, String> {
    let view: MacroBaseDescription = macro_base_description(observation)
        .map_err(|error| format!("macro base vector {id}: {error}"))?;
    Ok(MacroBaseVectorCaseReport {
        id,
        value_text: view.value_text,
        manual: view.manual,
        automated: view.automated,
        input_value: view.input_value,
        input_source: view.input_source,
        drive_state: view.drive_state,
        active: view.active,
        manual_text: view.manual_text,
        automated_text: view.automated_text,
        summary: view.summary,
        state_text: view.state_text,
        target_summary: view.target_summary,
        accessibility_description: view.accessibility_description,
    })
}

/// Validate canonical read-only macro descriptions without requiring hosts to
/// expose their document, transport or lane-evaluation internals to the shared
/// interface. Invalid observations are rejection vectors rather than clamped
/// values.
pub fn validate_macro_base_vectors() -> Result<MacroBaseVectorReport, String> {
    let cutoff = forge_macro_target_mapping("forge.filter1.cutoff", 200., 8000.)
        .map_err(|error| format!("macro base vector cutoff mapping: {error}"))?;
    let drive = forge_macro_target_mapping("forge.filter1.drive", 0., 18.)
        .map_err(|error| format!("macro base vector drive mapping: {error}"))?;
    let observe = |automation, bypassed, mappings: Vec<_>| MacroBaseObservation {
        manual: 0.45,
        automation,
        bypassed,
        mappings,
    };
    let cases = vec![
        macro_base_case(
            "manual-no-lane-with-units",
            &observe(
                MacroAutomationCursor::NoLane,
                false,
                vec![cutoff.clone(), drive.clone()],
            ),
        )?,
        macro_base_case(
            "automated-playing-manual-base",
            &observe(
                MacroAutomationCursor::Playing(0.625),
                false,
                vec![cutoff.clone()],
            ),
        )?,
        macro_base_case(
            "automated-stopped-cursor",
            &observe(
                MacroAutomationCursor::Stopped(0.625),
                false,
                vec![cutoff.clone()],
            ),
        )?,
        macro_base_case(
            "lane-no-value-at-cursor",
            &observe(
                MacroAutomationCursor::NoValueAtCursor,
                false,
                vec![cutoff.clone()],
            ),
        )?,
        macro_base_case(
            "bypassed-automated-mapping",
            &observe(
                MacroAutomationCursor::Playing(0.625),
                true,
                vec![cutoff.clone()],
            ),
        )?,
        macro_base_case(
            "bypassed-manual-mapping",
            &observe(MacroAutomationCursor::NoLane, true, vec![cutoff.clone()]),
        )?,
        macro_base_case(
            "inverted-target-units",
            &observe(
                MacroAutomationCursor::NoLane,
                false,
                vec![
                    forge_macro_target_mapping("forge.filter1.cutoff", 8000., 200.)
                        .map_err(|error| format!("macro base vector inverted mapping: {error}"))?,
                ],
            ),
        )?,
        macro_base_case(
            "unmapped-manual",
            &observe(MacroAutomationCursor::NoLane, false, vec![]),
        )?,
    ];
    let invalid_manual_rejected = macro_base_description(&MacroBaseObservation {
        manual: f64::NAN,
        automation: MacroAutomationCursor::NoLane,
        bypassed: false,
        mappings: vec![cutoff.clone()],
    })
    .is_err();
    let invalid_automation_rejected = macro_base_description(&MacroBaseObservation {
        manual: 0.45,
        automation: MacroAutomationCursor::Playing(1.1),
        bypassed: false,
        mappings: vec![cutoff.clone()],
    })
    .is_err();
    let invalid_endpoint_rejected =
        forge_macro_target_mapping("forge.filter1.cutoff", 200., 200.).is_err();
    let report = MacroBaseVectorReport {
        contract: "hosts supply stored manual base, automation cursor state, bypass state and physical target mappings; descriptions distinguish manual versus automated percentages, preserve target units and direction, mark stopped-cursor values as non-advancing, and never treat bypassed or unmapped macros as sound-active",
        case_count: cases.len(),
        cases,
        invalid_manual_rejected,
        invalid_automation_rejected,
        invalid_endpoint_rejected,
    };
    let case = |id: &str| {
        report
            .cases
            .iter()
            .find(|case| case.id == id)
            .ok_or_else(|| format!("macro base vector missing {id}"))
    };
    let manual = case("manual-no-lane-with-units")?;
    let playing = case("automated-playing-manual-base")?;
    let stopped = case("automated-stopped-cursor")?;
    let no_value = case("lane-no-value-at-cursor")?;
    let bypassed_auto = case("bypassed-automated-mapping")?;
    let bypassed_manual = case("bypassed-manual-mapping")?;
    let inverted = case("inverted-target-units")?;
    let unmapped = case("unmapped-manual")?;
    if report.case_count != 8
        || manual.value_text != "45.0%"
        || !manual.summary.contains("Manual 45.0%")
        || !manual.summary.contains("no automation lane")
        || !manual
            .target_summary
            .contains("Cutoff 200.00 Hz → 8.000 kHz")
        || !manual.target_summary.contains("Drive 0.00 dB → 18.00 dB")
        || !manual
            .accessibility_description
            .contains("Macro values are percentages")
        || playing.value_text != "62.5%"
        || playing.manual != 0.45
        || playing.automated != Some(0.625)
        || playing.input_value != 0.625
        || playing.input_source != MacroBaseInputSource::AutomationCursor
        || !playing
            .summary
            .contains("Automated 62.5% at the playing cursor")
        || !playing.summary.contains("manual base 45.0%")
        || stopped.value_text != "62.5%"
        || !stopped.summary.contains("held at the stopped cursor")
        || !stopped.state_text.contains("not advancing")
        || no_value.input_source != MacroBaseInputSource::ManualBase
        || !no_value
            .summary
            .contains("automation lane has no value at the cursor")
        || bypassed_auto.drive_state != MacroBaseDriveState::Bypassed
        || bypassed_auto.active
        || !bypassed_auto.summary.contains("Bypassed")
        || !bypassed_auto.summary.contains("dormant")
        || !bypassed_auto
            .state_text
            .contains("neither the manual base nor automation")
        || bypassed_manual.drive_state != MacroBaseDriveState::Bypassed
        || !inverted
            .target_summary
            .contains("Cutoff 8.000 kHz → 200.00 Hz")
        || inverted
            .target_summary
            .contains("Cutoff 200.00 Hz → 8.000 kHz")
        || unmapped.drive_state != MacroBaseDriveState::Unmapped
        || unmapped.active
        || !unmapped.state_text.contains("does not affect sound")
        || !report.invalid_manual_rejected
        || !report.invalid_automation_rejected
        || !report.invalid_endpoint_rejected
    {
        return Err(format!(
            "macro base vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

/// Serializable machine evidence for factory performance mappings. These are
/// preset-authored shortcuts over existing destinations, distinct from the
/// patch-owned macro source lanes above.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PerformanceMappingVectorReport {
    pub lane_count: usize,
    pub labels: Vec<String>,
    pub kinds: Vec<PerformanceMappingKind>,
    pub wobble_rate_position: f64,
    pub wobble_rate_start_normalized: f64,
    pub wobble_rate_end_normalized: f64,
    pub wobble_depth_start_normalized: f64,
    pub wobble_depth_end_normalized: f64,
    pub grit_start_normalized: f64,
    pub grit_end_normalized: f64,
    pub vowel_start_normalized: f64,
    pub vowel_end_normalized: f64,
    pub endpoints_increasing: bool,
    pub exact_depth_edit_changed: bool,
    pub exact_grit_entry_changed: bool,
    pub grit_position_after_typed_entry: f64,
    pub malformed_entry_nonmutating: bool,
    pub continuous_transaction_cancel_restored: bool,
    pub wobble_rate_outside_range_detected: bool,
    pub rate_position_edit_value: String,
    pub rate_pattern_cleared_by_rate_edit: bool,
    pub vowel_keyboard_step_position: f64,
    pub unsupported_mapping_disabled: bool,
    pub draft_cancel_restored_opening_patch: bool,
    pub views: Vec<PerformanceMappingView>,
}

/// Validate normalized endpoints, rate bucketing, exact text input, keyboard
/// stepping, malformed nonmutation, unsupported state and whole-draft reversal
/// for the canonical factory performance mappings.
pub fn validate_performance_mapping_vectors(
    target: Target,
) -> Result<PerformanceMappingVectorReport, String> {
    let factory = rizz_dsp::forge::presets::find("Wobble 1/8T")
        .ok_or("performance mapping vector missing Wobble 1/8T")?;
    let preset = Preset::from_factory(factory)?;
    if preset.mappings.len() != 4 {
        return Err("performance mapping vector expected four factory mappings".into());
    }
    let opening_patch: Value = serde_json::from_str(&factory.patch_json())
        .map_err(|e| format!("Decode Wobble performance opening patch: {e}"))?;
    let opening = opening_patch.clone();
    let mut draft = Draft::new(target, opening_patch)?;
    let views = preset
        .mappings
        .iter()
        .map(|mapping| performance_mapping_view(&draft, mapping))
        .collect::<Result<Vec<_>, _>>()?;
    let view = |label: &str| {
        views
            .iter()
            .find(|view| view.label == label)
            .ok_or_else(|| format!("performance mapping vector missing {label}"))
    };
    let rate = view("Wobble Rate")?;
    let depth = view("Wobble Depth")?;
    let grit = view("Grit")?;
    let vowel = view("Vowel/Table")?;
    if views.iter().any(|view| !view.supported || !view.enabled) {
        return Err(
            "performance mapping vector found an unexpectedly unsupported factory lane".into(),
        );
    }

    let depth_mapping = preset
        .mappings
        .iter()
        .find(|mapping| mapping.label == "Wobble Depth")
        .ok_or("performance mapping vector missing Wobble Depth mapping")?;
    let grit_mapping = preset
        .mappings
        .iter()
        .find(|mapping| mapping.label == "Grit")
        .ok_or("performance mapping vector missing Grit mapping")?;
    let rate_mapping = preset
        .mappings
        .iter()
        .find(|mapping| mapping.label == "Wobble Rate")
        .ok_or("performance mapping vector missing Wobble Rate mapping")?;
    let vowel_mapping = preset
        .mappings
        .iter()
        .find(|mapping| mapping.label == "Vowel/Table")
        .ok_or("performance mapping vector missing Vowel/Table mapping")?;

    let exact_depth_edit_changed = performance_mapping_set_position(&mut draft, depth_mapping, 1.)?;
    let exact_grit_entry_changed = performance_mapping_type(&mut draft, grit_mapping, "9 dB")?;
    let grit_position_after_typed_entry =
        performance_mapping_position(&draft, grit_mapping).unwrap_or(f64::NAN);

    let malformed_before = draft.patch().clone();
    let malformed_entry_nonmutating = performance_mapping_type(&mut draft, grit_mapping, "99 dB")
        .is_err()
        && draft.patch() == &malformed_before;

    let transaction_before = draft.patch().clone();
    let mut depth_transaction = performance_mapping_transaction_begin(&draft, depth_mapping)?;
    performance_mapping_transaction_set_position(
        &mut depth_transaction,
        &mut draft,
        depth_mapping,
        0.,
    )?;
    let continuous_transaction_cancel_restored = depth_transaction.cancel(&mut draft)?
        == ScalarGestureEnd::Cancel { restored: true }
        && draft.patch() == &transaction_before;

    draft.pattern(
        "lfo1.pattern",
        Some(json!({"mode":"reset","steps":[{"length":"1/4","rate":"1/8"}]})),
    )?;
    performance_mapping_set_position(&mut draft, rate_mapping, 0.875)?;
    let rate_position_edit_value = draft
        .value("lfo1.sync")
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default();
    let rate_pattern_cleared_by_rate_edit = draft.value("lfo1.pattern").is_none();

    performance_mapping_step(&mut draft, vowel_mapping, 1., false)?;
    let vowel_keyboard_step_position =
        performance_mapping_position(&draft, vowel_mapping).unwrap_or(f64::NAN);

    let unsupported = super::Mapping {
        label: "Unsupported".into(),
        key: "lfo1.sync".into(),
    };
    let unsupported_view = performance_mapping_view(&draft, &unsupported)?;
    let unsupported_mapping_disabled = !unsupported_view.supported
        && !unsupported_view.enabled
        && unsupported_view.state_text.contains("Unmapped")
        && performance_mapping_set_position(&mut draft, &unsupported, 0.5).is_err();

    draft.set("lfo1.sync", json!("1/32"))?;
    let wobble_rate_outside_range_detected =
        performance_mapping_view(&draft, rate_mapping)?.outside_range;

    draft.cancel();
    let draft_cancel_restored_opening_patch = draft.patch() == &opening;

    let endpoints_increasing = rate.end_normalized > rate.start_normalized
        && depth.end_normalized > depth.start_normalized
        && grit.end_normalized > grit.start_normalized
        && vowel.end_normalized > vowel.start_normalized;
    let report = PerformanceMappingVectorReport {
        lane_count: views.len(),
        labels: views.iter().map(|view| view.label.clone()).collect(),
        kinds: views.iter().map(|view| view.kind).collect(),
        wobble_rate_position: rate.position,
        wobble_rate_start_normalized: rate.start_normalized,
        wobble_rate_end_normalized: rate.end_normalized,
        wobble_depth_start_normalized: depth.start_normalized,
        wobble_depth_end_normalized: depth.end_normalized,
        grit_start_normalized: grit.start_normalized,
        grit_end_normalized: grit.end_normalized,
        vowel_start_normalized: vowel.start_normalized,
        vowel_end_normalized: vowel.end_normalized,
        endpoints_increasing,
        exact_depth_edit_changed,
        exact_grit_entry_changed,
        grit_position_after_typed_entry,
        malformed_entry_nonmutating,
        continuous_transaction_cancel_restored,
        wobble_rate_outside_range_detected,
        rate_position_edit_value,
        rate_pattern_cleared_by_rate_edit,
        vowel_keyboard_step_position,
        unsupported_mapping_disabled,
        draft_cancel_restored_opening_patch,
        views,
    };
    if report.lane_count != 4
        || !report.endpoints_increasing
        || (report.wobble_depth_start_normalized - 0.5).abs() > VECTOR_EPSILON
        || (report.wobble_depth_end_normalized - 0.75).abs() > VECTOR_EPSILON
        || report.grit_start_normalized != 0.
        || (report.grit_end_normalized - 0.5).abs() > VECTOR_EPSILON
        || report.vowel_start_normalized != 0.
        || report.vowel_end_normalized != 1.
        || !report.exact_depth_edit_changed
        || !report.exact_grit_entry_changed
        || (report.grit_position_after_typed_entry - 0.5).abs() > VECTOR_EPSILON
        || !report.malformed_entry_nonmutating
        || !report.continuous_transaction_cancel_restored
        || !report.wobble_rate_outside_range_detected
        || report.rate_position_edit_value != "1/16"
        || !report.rate_pattern_cleared_by_rate_edit
        || !report.unsupported_mapping_disabled
        || !report.draft_cancel_restored_opening_patch
    {
        return Err(format!(
            "performance mapping vector semantic mismatch: {}",
            serde_json::to_string(&report).unwrap_or_else(|_| "<serialize>".into())
        ));
    }
    Ok(report)
}

/// Machine-readable evidence for matrix slot occupancy.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MatrixSlotVectorReport {
    pub case_count: usize,
    pub free_slots_explicit: bool,
    pub enabled_exact: bool,
    pub depth_zero_distinct: bool,
    pub override_disabled_distinct: bool,
    pub stable_slot_order: bool,
    pub counts_exact: bool,
    pub views_nonmutating: bool,
    pub contract: &'static str,
    pub sample_text: String,
}

/// Validate per-slot matrix occupancy: free slots explicit in stable order,
/// enabled versus depth-zero versus override-disabled distinct by cause,
/// exact counts, read-only inspection.
pub fn validate_matrix_slot_vectors(target: Target) -> Result<MatrixSlotVectorReport, String> {
    use super::matrix_inspection::{MatrixSlotEnablement, matrix_slot_occupancy_view};
    let bounds = super::control::LogicalRect::new(0., 0., 320., 18.);

    let patch = || {
        json!({"version":1,"set":{"matrix.2.depth":0.5},"route":[
            {"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.7},
            {"slot":2,"source":"lfo2","dest":"osc1.pos","depth":0.6},
            {"slot":5,"source":"key","dest":"filter2.cutoff","depth":0.},
            {"slot":9,"source":"lfo3","via":"velocity","dest":"osc2.level","depth":-0.4}
        ]})
    };
    let draft = Draft::new(target, patch())?;
    let before = draft.patch().clone();
    let revision = draft.edit_revision();
    let view = matrix_slot_occupancy_view(&draft, bounds);

    // Slots are in stable order 1..=16 and never renumbered by occupancy.
    let stable_slot_order = view.slots.len() == 16
        && view
            .slots
            .iter()
            .enumerate()
            .all(|(index, slot)| slot.slot == index as u64 + 1);

    // Free slots explicit.
    let free_slots_explicit = view.slots[2].slot == 3
        && !view.slots[2].occupied
        && view.slots[2].enablement.is_none()
        && view.slots[2].accessibility_text == "Slot 3: free.";

    // Slot 1: enabled, effective = preset depth 0.7 exactly.
    let slot1 = &view.slots[0];
    let enabled_exact = slot1.occupied
        && slot1.enablement == Some(MatrixSlotEnablement::Enabled)
        && slot1.effective_depth == Some(0.7)
        && slot1.destination.as_deref() == Some("filter1.cutoff");

    // Slot 5: preset depth exactly zero with no override — depth-zero,
    // distinct from override-disabled.
    let slot5 = &view.slots[4];
    let depth_zero_distinct = slot5.enablement == Some(MatrixSlotEnablement::DepthZero)
        && slot5.effective_depth == Some(0.)
        && slot5.preset_depth == Some(0.);

    // Slot 2: preset depth 0.6 but override wire 0.5 → effective
    // 0.5 × 2 − 1 = 0.0 exactly — override-disabled, distinct by cause.
    let slot2 = &view.slots[1];
    let override_disabled_distinct = slot2.enablement
        == Some(MatrixSlotEnablement::OverrideDisabled)
        && slot2.effective_depth == Some(0.)
        && slot2.preset_depth == Some(0.6);

    // Slot 9: negative depth −0.4 enabled with via.
    let slot9 = &view.slots[8];
    let negative_enabled = slot9.enablement == Some(MatrixSlotEnablement::Enabled)
        && slot9.effective_depth == Some(-0.4)
        && slot9.via.as_deref() == Some("velocity");

    let counts_exact = view.occupied_count == 4
        && view.free_count == 12
        && view.enabled_count == 2
        && view.depth_zero_count == 1
        && view.override_disabled_count == 1;

    let views_nonmutating =
        negative_enabled && draft.patch() == &before && draft.edit_revision() == revision;

    Ok(MatrixSlotVectorReport {
        case_count: 8,
        free_slots_explicit,
        enabled_exact,
        depth_zero_distinct,
        override_disabled_distinct,
        stable_slot_order,
        counts_exact,
        views_nonmutating,
        contract: "summarize all 16 matrix slots in stable slot order with free slots explicit, distinguish enabled, depth-zero and override-disabled occupied slots by exact cause using canonical effective-depth override semantics, carry exact preset and effective depths with source, via and destination identity, never renumber slots, and never mutate the patch",
        sample_text: view.text.clone(),
    })
}

/// Machine-readable evidence for paired matrix depth presentation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DepthPairVectorReport {
    pub case_count: usize,
    pub preset_only_exact: bool,
    pub override_pair_exact: bool,
    pub effective_source_exact: bool,
    pub empty_slot_exact: bool,
    pub slots_not_renumbered: bool,
    pub views_nonmutating: bool,
    pub contract: &'static str,
    pub sample_text: String,
}

/// Validate paired preset-versus-override matrix depth presentation exact
/// per slot: both depths reported, effective source distinguished, empty
/// slots exact, stable slot identity.
pub fn validate_depth_pair_vectors(target: Target) -> Result<DepthPairVectorReport, String> {
    use super::control::LogicalRect;
    use super::matrix_inspection::matrix_depth_pair_view;
    let bounds = LogicalRect::default();
    let route = |slot: u64, depth: f64| json!({"slot":slot,"source":"velocity","dest":"filter1.cutoff","depth":depth});
    let with_route =
        |slot: u64, depth: f64| json!({"version":1,"set":{},"route":[route(slot, depth)]});

    // Preset-only: effective equals preset depth exactly, no override.
    let preset_only = Draft::new(target, with_route(1, 0.6))?;
    let before = preset_only.patch().clone();
    let revision = preset_only.edit_revision();
    let preset_view = matrix_depth_pair_view(&preset_only, 1, bounds)?;
    let preset_only_exact = preset_view.preset_depth == Some(0.6)
        && preset_view.override_depth.is_none()
        && preset_view.effective_depth == 0.6
        && !preset_view.override_active
        && preset_view.accessibility_text.contains("no override");

    // Override pair: preset 0.6, wire 0.8 → physical 0.6 effective from the
    // override, both reported. Wire 0.5 → physical exactly 0.
    let mut paired = Draft::new(target, with_route(1, 0.6))?;
    paired.set("matrix.1.depth", json!(0.8))?;
    let paired_view = matrix_depth_pair_view(&paired, 1, bounds)?;
    let override_pair_exact = paired_view.preset_depth == Some(0.6)
        && paired_view.override_depth == Some(0.8 * 2. - 1.)
        && paired_view.override_active
        && paired_view.effective_depth == 0.8 * 2. - 1.;

    // Effective source exact: zero-physical override (wire 0.5) wins over a
    // nonzero preset depth — the pair must not fall back to the preset.
    let mut zeroed = Draft::new(target, with_route(1, 0.6))?;
    zeroed.set("matrix.1.depth", json!(0.5))?;
    let zeroed_view = matrix_depth_pair_view(&zeroed, 1, bounds)?;
    let effective_source_exact = zeroed_view.effective_depth == 0.
        && zeroed_view.override_active
        && zeroed_view.override_depth == Some(0.)
        && zeroed_view.preset_depth == Some(0.6);

    // Empty slot exact.
    let empty = Draft::new(target, json!({"version":1,"set":{}}))?;
    let empty_view = matrix_depth_pair_view(&empty, 7, bounds)?;
    let empty_slot_exact = empty_view.empty
        && empty_view.preset_depth.is_none()
        && empty_view.effective_depth == 0.
        && empty_view.text.contains("empty");

    // Slot identity stable: a route in slot 3 never appears in slot 1.
    let three = Draft::new(target, with_route(3, 0.4))?;
    let slots_not_renumbered = matrix_depth_pair_view(&three, 1, bounds)?.empty
        && matrix_depth_pair_view(&three, 3, bounds)?.preset_depth == Some(0.4);

    let views_nonmutating =
        preset_only.patch() == &before && preset_only.edit_revision() == revision;

    Ok(DepthPairVectorReport {
        case_count: 6,
        preset_only_exact,
        override_pair_exact,
        effective_source_exact,
        empty_slot_exact,
        slots_not_renumbered,
        views_nonmutating,
        contract: "present paired preset-versus-override matrix depths exactly per slot: both values reported, effective source distinguished including zero-physical overrides winning over nonzero presets, empty slots exact, slot identity never renumbered, read-only inspection",
        sample_text: paired_view.text.clone(),
    })
}

/// Machine-readable evidence for velocity-sourced routing visibility.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct VelocityRoutingVectorReport {
    pub case_count: usize,
    pub empty_honest: bool,
    pub positive_exact: bool,
    pub negative_exact: bool,
    pub zero_depth_disclosed: bool,
    pub override_depth_exact: bool,
    pub coverage_exact: bool,
    pub other_sources_excluded: bool,
    pub views_nonmutating: bool,
    pub contract: &'static str,
    pub sample_text: String,
}

/// Validate velocity-sourced routing visibility: exact effective depth signs
/// per canonical destination, zero-depth disclosure rather than hiding,
/// override depth resolution, coverage accounting, exclusion of non-velocity
/// sources and read-only inspection.
pub fn validate_velocity_routing_vectors(
    target: Target,
) -> Result<VelocityRoutingVectorReport, String> {
    use super::control::LogicalRect;
    use super::matrix_inspection::velocity_routing_view;
    let bounds = LogicalRect::default();
    let with_routes = |routes: serde_json::Value, set: serde_json::Value| json!({"version":1,"set":set,"route":routes});

    // Empty patch: honest empty state, never fabricated coverage.
    let empty_draft = Draft::new(target, with_routes(json!([]), json!({})))?;
    let empty_before = empty_draft.patch().clone();
    let empty_revision = empty_draft.edit_revision();
    let empty_view = velocity_routing_view(&empty_draft, bounds)?;
    let empty_honest = empty_view.empty
        && empty_view.routes.is_empty()
        && empty_view.text.contains("no velocity-sourced routing")
        && empty_view.uncovered_destinations.len() == 7;

    // Positive depth exact sign.
    let pos = Draft::new(
        target,
        with_routes(
            json!([{"slot":1,"source":"velocity","dest":"filter1.cutoff","depth":0.5}]),
            json!({}),
        ),
    )?;
    let pos_view = velocity_routing_view(&pos, bounds)?;
    let positive_exact = pos_view.routes.len() == 1
        && pos_view.routes[0].effective_depth == 0.5
        && pos_view.routes[0].audible
        && pos_view.routes[0].text.contains("+0.500000");

    // Negative depth exact sign.
    let neg = Draft::new(
        target,
        with_routes(
            json!([{"slot":1,"source":"velocity","dest":"osc1.pos","depth":-0.75}]),
            json!({}),
        ),
    )?;
    let neg_view = velocity_routing_view(&neg, bounds)?;
    let negative_exact = neg_view.routes[0].effective_depth == -0.75
        && neg_view.routes[0].text.contains("-0.750000");

    // Zero depth disclosed, never hidden.
    let zero = Draft::new(
        target,
        with_routes(
            json!([{"slot":2,"source":"velocity","dest":"osc1.level","depth":0.0}]),
            json!({}),
        ),
    )?;
    let zero_view = velocity_routing_view(&zero, bounds)?;
    let zero_depth_disclosed = zero_view.routes.len() == 1
        && zero_view.routes[0].zero_depth
        && !zero_view.routes[0].audible
        && zero_view.routes[0].text.contains("inaudible at zero depth");

    // Override depth wire resolves the effective depth exactly:
    // wire 0.66 over -1..=1 → physical 0.32.
    let over = Draft::new(
        target,
        with_routes(
            json!([{"slot":1,"source":"velocity","dest":"filter1.cutoff","depth":-0.9}]),
            json!({"matrix.1.depth": 0.66}),
        ),
    )?;
    let over_view = velocity_routing_view(&over, bounds)?;
    let override_depth_exact = over_view.routes[0].effective_depth == 0.66 * 2. - 1.
        && over_view.routes[0].depth_overridden;

    // Coverage: three routes on distinct destinations cover exactly three.
    let multi = Draft::new(
        target,
        with_routes(
            json!([
                {"slot":1,"source":"velocity","dest":"filter1.cutoff","depth":0.5},
                {"slot":2,"source":"velocity","dest":"osc1.pos","depth":0.5},
                {"slot":3,"source":"velocity","dest":"osc1.level","depth":0.5}
            ]),
            json!({}),
        ),
    )?;
    let multi_view = velocity_routing_view(&multi, bounds)?;
    let coverage_exact = multi_view.covered_destinations.len() == 3
        && multi_view.uncovered_destinations.len() == 4
        && multi_view.text.contains("3 of 7 destinations covered");

    // Non-velocity sources are excluded.
    let mixed = Draft::new(
        target,
        with_routes(
            json!([
                {"slot":1,"source":"lfo1","dest":"filter1.cutoff","depth":0.5},
                {"slot":2,"source":"velocity","dest":"osc1.pos","depth":0.5}
            ]),
            json!({}),
        ),
    )?;
    let mixed_view = velocity_routing_view(&mixed, bounds)?;
    let other_sources_excluded =
        mixed_view.routes.len() == 1 && mixed_view.routes[0].destination == "osc1.pos";

    let views_nonmutating =
        empty_draft.patch() == &empty_before && empty_draft.edit_revision() == empty_revision;

    Ok(VelocityRoutingVectorReport {
        case_count: 8,
        empty_honest,
        positive_exact,
        negative_exact,
        zero_depth_disclosed,
        override_depth_exact,
        coverage_exact,
        other_sources_excluded,
        views_nonmutating,
        contract: "disclose every velocity-sourced matrix route in stable slot order with exact signed effective depth after override resolution, zero-depth routes visible and disclosed inaudible rather than hidden, exact canonical destination coverage, non-velocity sources excluded, and no mutation through inspection",
        sample_text: pos_view.routes[0].text.clone(),
    })
}
