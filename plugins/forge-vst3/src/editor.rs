use super::*;
use crate::{
    audition::{AUDITION_COMPARE_SLOT, AUDITION_MANUAL_SLOTS, AuditionCommand, AuditionRouter},
    controller::same_c_string,
    native_view::{NativeInputEvent, NativeWindow, PaintCommand},
    scalar::{
        ENV1_CONTINUOUS_LOCAL_COUNT, ENV1_LOCAL_KEYS, FILTER_LOCAL_KEYS,
        FilterLinkedTransposeCapture, HeadlessScalarAdapter, LFO_LOCAL_KEYS,
        OSCILLATOR_LOCAL_KEYS, VOICE_LOCAL_KEYS,
    },
};
use rizz_dsp::forge::params::V1;
use rizz_vm::forge::{
    Draft, FactoryModification, ForgeEditState, Preset as ForgePreset,
    browser::{
        FACTORY_BROWSER_SPACING, FactoryBrowserFrame, FactoryBrowserItem, PresetBrowser,
        factory_browser_frame, factory_browser_view, scoped_factory_metadata_query,
    },
    compare::{DRAFT_COMPARE_LABEL, DraftCompare, DraftComparePhase},
    control::{
        LogicalPoint, LogicalRect, ROTARY_HOST_BACKED_KEYS, RotaryControlLayout,
        RotaryControlPaint, RotaryControlText, RotaryPlayableFlowLayout, ScalarGestureVisualState,
        ScalarSnapshot, parse, rotary_control_hit, rotary_control_view, rotary_input_modifiers,
        rotary_playable_flow_layout,
    },
    embedding::{EMBEDDING_PREFERENCE, FALLBACK_SCALE_FACTOR, effective_scale_factor},
    envelope::{
        EnvelopeAdsrPreviewView, envelope_adsr_required_height, envelope_adsr_view,
        envelope_target_selection_view,
    },
    filter::{
        FILTER_RESPONSE_MINIMUM_WIDTH, FilterFrequencyPitchStepUnit, FilterFrequencyRulerView,
        FilterLinkedTransposeView, FilterPairIntervalState, FilterPairIntervalView,
        FilterResponseSectionView, FrequencyInspectionState, FrequencyInspectionView,
        filter_frequency_axis_travel, filter_linked_transpose_view, filter_pair_interval_view,
        filter_response_required_height,
    },
    keybed::{
        KEYBED_DEFAULT_OCTAVE, Keybed, KeybedFrame, KeybedHoldToken, KeybedIntent, KeybedKeyMarker,
        KeybedKeyVisualState, KeybedOwner, KeybedPhysicalKey, KeybedPointerButton, keybed_hit_key,
        keybed_required_height, keybed_view,
    },
    lfo::{
        LFO_SECTION_COMPACT_WIDTH, LFO_SECTION_MINIMUM_WIDTH, LfoChoiceCycleDirection,
        LfoChoiceView, LfoPreviewKind, LfoRateContext, LfoRateDisplayKind, LfoRateDisplayView,
        LfoRateIncrementView, LfoSectionView, LfoSyncDivisionOrderView, LfoSyncFitDivisionRelation,
        LfoSyncFitPairPreview, LfoSyncFitPairRequest, LfoSyncFitPairState, LfoSyncFitView,
        LfoSyncPreviewState, LfoSyncPhasePairState, LfoSyncPhasePairView, LfoSyncRatioState,
        LfoSyncRatioView, LfoSyncSpanPairState, LfoSyncSpanPairView,
        LfoSyncToFreeConversion, LfoSyncToFreeConversionView, LfoTransportState,
        lfo_choice_cycle_view, lfo_section_required_height, lfo_section_tempo_unavailable,
        lfo_section_view, lfo_sync_fit_view, lfo_sync_phase_pair_view, lfo_sync_ratio_view,
        lfo_sync_span_pair_view,
    },
    macro_strip::{
        MACRO_KEYS, MACRO_STRIP_MINIMUM_WIDTH, MacroStripView, macro_strip_hit_geometry_valid,
        macro_strip_required_height, macro_strip_view,
    },
    matrix::{
        MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_MAX_ROWS, MATRIX_SECTION_MINIMUM_WIDTH,
        MATRIX_SECTION_SPACING as VM_MATRIX_SECTION_SPACING, MatrixChoiceOptionView,
        MatrixSectionView, matrix_section_required_height, matrix_section_view,
    },
    matrix_inspection::{
        MatrixRemovalFocusTarget, MatrixSlotEnablement, matrix_destination_inspection_view,
        matrix_depth_pair_view, matrix_removal_focus_recovery, matrix_slot_occupancy_view,
        velocity_routing_view,
    },
    modulation::{ModulationTravel, RouteField},
    oscillator::{
        OSCILLATOR_SECTION_COMPACT_WIDTH, OSCILLATOR_SECTION_MINIMUM_WIDTH, OscillatorScalarTaper,
        OscillatorSectionView, oscillator_section_required_height,
    },
    peak::{
        ClippingHoldState, OutputPeakMeter, PEAK_INDICATOR_COMPACT_WIDTH,
        PEAK_INDICATOR_MINIMUM_WIDTH, PeakIndicatorStatus, peak_indicator_required_height,
        peak_indicator_view,
    },
    performance::PerformanceMappingView,
    replacement::{ReplacementAction, ReplacementConfirmation, ReplacementFocusTarget},
    touch::{
        AUDITION_DEFAULT_KEY, AUDITION_DEFAULT_VELOCITY, AuditionControlKind, AuditionHoldToken,
        AuditionIntent, AuditionTouch, audition_touch_required_height, audition_touch_view,
    },
    voice::{
        VOICE_SECTION_MINIMUM_WIDTH, VoiceChoiceOptionView, VoiceSectionView,
        voice_section_required_height, voice_section_view,
    },
};
use std::rc::Rc;
use std::sync::OnceLock;
use std::thread::ThreadId;
use std::time::Instant;
use vst3::Steinberg::Linux;
use vst3::Steinberg::Linux::IRunLoopTrait;

const MAX_WIDTH: i32 = 4096;
const MAX_HEIGHT: i32 = 4096;
const SCALAR_SURFACE_COUNT: usize = 7;
pub(crate) const ENV_CONTROL_OFFSET: usize = SCALAR_SURFACE_COUNT;
const ENV_CONTINUOUS_SURFACE_COUNT: usize = ENV1_CONTINUOUS_LOCAL_COUNT;
const ENV_RETRIGGER_CONTROL: usize = ENV_CONTROL_OFFSET + ENV_CONTINUOUS_SURFACE_COUNT;
const ENV_SURFACE_COUNT: usize = ENV_CONTINUOUS_SURFACE_COUNT + 1;
const FILTER_CONTROL_OFFSET: usize = ENV_CONTROL_OFFSET + ENV_SURFACE_COUNT;
const FILTER_LOCAL_SURFACE_COUNT: usize = FILTER_LOCAL_KEYS.len();
const FILTER_RESONANCE_SURFACE_COUNT: usize = 2;
const FILTER_RULER_SURFACE_COUNT: usize = 2;
const FILTER_SECTION_SPACING: f32 = 8.;
const FILTER_PAGE_MINIMUM_TWO_COLUMN_WIDTH: f32 =
    FILTER_RESPONSE_MINIMUM_WIDTH * 2. + FILTER_SECTION_SPACING * 3.;
const OSC_CONTROL_OFFSET: usize = FILTER_CONTROL_OFFSET + FILTER_LOCAL_SURFACE_COUNT;
const OSC_LOCAL_SURFACE_COUNT: usize = OSCILLATOR_LOCAL_KEYS.len();
const OSC_SCALAR_SURFACE_COUNT: usize = 12;
const OSCILLATOR_INTEGER_SURFACE_COUNT: usize = 2;
const OSCILLATOR_FOCUS_PER_SECTION: usize = 11;
const OSCILLATOR_FOCUS_SURFACE_COUNT: usize = OSCILLATOR_FOCUS_PER_SECTION * 2;
const OSC_SECTION_SPACING: f32 = 8.;
const OSC_PAGE_MINIMUM_TWO_COLUMN_WIDTH: f32 =
    OSCILLATOR_SECTION_MINIMUM_WIDTH * 2. + OSC_SECTION_SPACING * 3.;
const LFO_CONTROL_OFFSET: usize = OSC_CONTROL_OFFSET + OSC_LOCAL_SURFACE_COUNT;
const LFO_LOCAL_SURFACE_COUNT: usize = 48;
const LFO_CHOICE_LANES: usize = 5;
const LFO_CONTINUOUS_SCALAR_LANES: usize = 6;
const LFO_SCALAR_LANES: usize = 7;
const LFO_LANES_PER_SECTION: usize = 12;
const LFO_FOCUS_PER_SECTION: usize = 18;
const LFO_INCREMENT_LANES: usize = 4;
const LFO_INCREMENT_SURFACE_COUNT: usize = LFO_INCREMENT_LANES * 4;
const LFO_SYNC_FREE_LANES: usize = 2;
const LFO_SYNC_FREE_SURFACE_COUNT: usize = LFO_SYNC_FREE_LANES * 4;
pub(crate) const PEAK_RESET_CONTROL: usize = LFO_CONTROL_OFFSET + LFO_LOCAL_SURFACE_COUNT;
const MATRIX_CONTROL_OFFSET: usize = PEAK_RESET_CONTROL + 1;
const MATRIX_SLOT_COUNT: usize = MATRIX_SECTION_MAX_ROWS;
const MATRIX_CHOICE_LANES: usize = 3;
const MATRIX_SLOT_STRIDE: usize = 5;
const MATRIX_INSPECTION_SURFACE_COUNT: usize = MATRIX_SLOT_COUNT;
const MATRIX_FOCUS_SURFACE_COUNT: usize =
    MATRIX_SLOT_COUNT * MATRIX_SLOT_STRIDE + 1 + MATRIX_INSPECTION_SURFACE_COUNT;
const MATRIX_ADD_CONTROL: usize = MATRIX_CONTROL_OFFSET + MATRIX_SLOT_COUNT * MATRIX_SLOT_STRIDE;
const MATRIX_SECTION_SPACING: f32 = 8.;
const MATRIX_INSPECTION_ROW_HEIGHT: f32 = 18.;
const MATRIX_INSPECTION_ROW_PITCH: f32 = 20.;
const MATRIX_INSPECTION_GROUP_HEIGHT: f32 = 13.;
const MATRIX_INSPECTION_TITLE_HEIGHT: f32 = 14.;
const MATRIX_OCCUPANCY_ROW_HEIGHT: f32 = 13.;
const MATRIX_OCCUPANCY_ROW_PITCH: f32 = 15.;
const MATRIX_OCCUPANCY_TITLE_HEIGHT: f32 = 14.;
const MATRIX_VELOCITY_ROW_HEIGHT: f32 = 13.;
const MATRIX_VELOCITY_ROW_PITCH: f32 = 15.;
const MATRIX_VELOCITY_TITLE_HEIGHT: f32 = 14.;
const VOICE_CONTROL_OFFSET: usize = MATRIX_ADD_CONTROL + 1;
const VOICE_LOCAL_SURFACE_COUNT: usize = VOICE_LOCAL_KEYS.len();
const VOICE_CHOICE_LANES: usize = 4;
const VOICE_FOCUS_SURFACE_COUNT: usize = 6;
const VOICE_SECTION_TITLE_HEIGHT: f32 = 20.;
const VOICE_SECTION_SPACING: f32 = 8.;
const PERFORM_CONTROL_OFFSET: usize = VOICE_CONTROL_OFFSET + VOICE_LOCAL_SURFACE_COUNT;
const MACRO_SURFACE_COUNT: usize = 8;
const PERFORMANCE_SURFACE_COUNT: usize = 4;
const PERFORM_FOCUS_SURFACE_COUNT: usize = MACRO_SURFACE_COUNT + PERFORMANCE_SURFACE_COUNT;
const ENV_TARGET_CONTROL_OFFSET: usize = PERFORM_CONTROL_OFFSET + PERFORM_FOCUS_SURFACE_COUNT;
const ENV_TARGET_SURFACE_COUNT: usize = 3;
const ENV_RESET_CONTROL: usize = ENV_TARGET_CONTROL_OFFSET + ENV_TARGET_SURFACE_COUNT;
const AUDITION_CONTROL_OFFSET: usize = ENV_RESET_CONTROL + 1;
const AUDITION_SURFACE_COUNT: usize = 6;
const KEYBED_CONTROL_SURFACE_COUNT: usize = 3;
const KEYBED_CONTROL_OFFSET: usize = AUDITION_CONTROL_OFFSET + AUDITION_SURFACE_COUNT;
pub(crate) const COMPARE_ENTRY_CONTROL: usize =
    KEYBED_CONTROL_OFFSET + KEYBED_CONTROL_SURFACE_COUNT;
pub(crate) const COMPARE_RESTORE_CONTROL: usize = COMPARE_ENTRY_CONTROL + 1;
const MATRIX_INSPECTION_CONTROL_OFFSET: usize = COMPARE_RESTORE_CONTROL + 1;
const LFO_INCREMENT_CONTROL_OFFSET: usize =
    MATRIX_INSPECTION_CONTROL_OFFSET + MATRIX_INSPECTION_SURFACE_COUNT;
const LFO_SYNC_FREE_CONTROL_OFFSET: usize =
    LFO_INCREMENT_CONTROL_OFFSET + LFO_INCREMENT_SURFACE_COUNT;
const FILTER_RULER_CONTROL_OFFSET: usize =
    LFO_SYNC_FREE_CONTROL_OFFSET + LFO_SYNC_FREE_SURFACE_COUNT;
pub(crate) const COMPARE_FILTER_CONTROL: usize =
    FILTER_RULER_CONTROL_OFFSET + FILTER_RULER_SURFACE_COUNT;
pub(crate) const FILTER_LINKED_TRANSPOSE_CONTROL: usize = COMPARE_FILTER_CONTROL + 1;
const AUDITION_SECTION_SPACING: f32 = 8.;
const AUDITION_SECTION_TITLE_HEIGHT: f32 = 22.;
const AUDITION_MAX_CONTENT_WIDTH: f32 = 760.;
const KEYBED_SUBSECTION_TITLE_HEIGHT: f32 = 16.;
const KEYBED_POINTER_ID: u64 = 1;
const PERFORMANCE_ROW_HEIGHT: f32 = 58.;
const PERFORM_SECTION_SPACING: f32 = 8.;
const MOD_SECTION_SELECTOR_HEIGHT: f32 = 22.;
const MATRIX_SYNC_RATIO_HEIGHT: f32 = 18.;
const MATRIX_SYNC_PHASE_HEIGHT: f32 = 18.;
const MATRIX_SYNC_RATIO_SHIFT: f32 =
    MATRIX_SYNC_RATIO_HEIGHT + MATRIX_SYNC_PHASE_HEIGHT + VM_MATRIX_SECTION_SPACING;
const PEAK_SECTION_SPACING: f32 = 8.;
const ENV_SECTION_SPACING: f32 = 4.;
const ENV_TIME_RULER_HEIGHT: f32 = 16.;
const ENV_TIME_RULER_TICK_COLOR: u32 = 0x0088_96a0;
const MOD_TRAVEL_NEGATIVE_COLOR: u32 = 0x00a9_63e6;
const MOD_TRAVEL_POSITIVE_COLOR: u32 = 0x003f_c7a7;
const MOD_TRAVEL_BASE_COLOR: u32 = 0x00f4_f8f6;
const MOD_TRAVEL_UNCLIPPED_COLOR: u32 = 0x008f_9bb8;
const MOD_TRAVEL_CLIPPED_COLOR: u32 = 0x00f0_a737;
const MOD_TRAVEL_DIMMED_COLOR: u32 = 0x0050_5a64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorPage {
    Play,
    Filters,
    Oscillators,
    Modulation,
    Voice,
    Perform,
    Audition,
    Output,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModulationSection {
    Lfo,
    Matrix,
}

fn env_target_control_index(index: usize) -> usize {
    ENV_TARGET_CONTROL_OFFSET + index
}

fn env_target_control_parts(control: usize) -> Option<usize> {
    (ENV_TARGET_CONTROL_OFFSET..ENV_TARGET_CONTROL_OFFSET + ENV_TARGET_SURFACE_COUNT)
        .contains(&control)
        .then(|| control - ENV_TARGET_CONTROL_OFFSET)
}

fn audition_control_index(index: usize) -> usize {
    AUDITION_CONTROL_OFFSET + index
}

fn audition_control_parts(control: usize) -> Option<usize> {
    (AUDITION_CONTROL_OFFSET..AUDITION_CONTROL_OFFSET + AUDITION_SURFACE_COUNT)
        .contains(&control)
        .then(|| control - AUDITION_CONTROL_OFFSET)
}

fn keybed_control_index(index: usize) -> usize {
    KEYBED_CONTROL_OFFSET + index
}

fn keybed_control_parts(control: usize) -> Option<usize> {
    (KEYBED_CONTROL_OFFSET..KEYBED_CONTROL_OFFSET + KEYBED_CONTROL_SURFACE_COUNT)
        .contains(&control)
        .then(|| control - KEYBED_CONTROL_OFFSET)
}

fn keybed_input_character(key: char16, key_code: int16) -> Option<char> {
    if let Some(character) = char::from_u32(u32::from(key))
        && key != 0
    {
        return Some(character);
    }
    let ascii = i32::from(key_code) - VirtualKeyCodes_::VKEY_FIRST_ASCII as i32;
    if (0..=0x7f).contains(&ascii) {
        char::from_u32(ascii as u32)
    } else {
        None
    }
}

fn keybed_physical_key_from_input(key: char16, key_code: int16) -> Option<KeybedPhysicalKey> {
    match keybed_input_character(key, key_code)?.to_ascii_lowercase() {
        'a' => Some(KeybedPhysicalKey::A),
        'w' => Some(KeybedPhysicalKey::W),
        's' => Some(KeybedPhysicalKey::S),
        'e' => Some(KeybedPhysicalKey::E),
        'd' => Some(KeybedPhysicalKey::D),
        'f' => Some(KeybedPhysicalKey::F),
        't' => Some(KeybedPhysicalKey::T),
        'g' => Some(KeybedPhysicalKey::G),
        'y' => Some(KeybedPhysicalKey::Y),
        'h' => Some(KeybedPhysicalKey::H),
        'u' => Some(KeybedPhysicalKey::U),
        'j' => Some(KeybedPhysicalKey::J),
        'k' => Some(KeybedPhysicalKey::K),
        'o' => Some(KeybedPhysicalKey::O),
        'l' => Some(KeybedPhysicalKey::L),
        'p' => Some(KeybedPhysicalKey::P),
        ';' => Some(KeybedPhysicalKey::Semicolon),
        _ => None,
    }
}

fn keybed_physical_bit(key: KeybedPhysicalKey) -> u32 {
    1 << key.semitone_offset()
}

fn envelope_time_ruler_text(seconds: f32) -> String {
    let seconds = seconds.max(0.);
    if seconds < 1. {
        format!("{:.1} ms", seconds * 1000.)
    } else {
        format!("{seconds:.2} s")
    }
}

fn envelope_lane_key(selection: usize, lane: usize) -> Option<String> {
    if !(1..=3).contains(&selection) || lane >= ENV1_LOCAL_KEYS.len() {
        return None;
    }
    let suffix = ENV1_LOCAL_KEYS[lane].strip_prefix("env1.")?;
    Some(format!("env{selection}.{suffix}"))
}

fn filter_control_index(filter_index: usize, lane: usize) -> usize {
    FILTER_CONTROL_OFFSET + filter_index * 4 + lane
}

fn filter_resonance_control_index(filter_index: usize) -> usize {
    filter_control_index(filter_index, 0)
}

fn filter_choice_control_index(filter_index: usize, lane: usize) -> usize {
    filter_control_index(filter_index, 1 + lane)
}

pub(crate) fn filter_frequency_ruler_control_index(filter_index: usize) -> usize {
    FILTER_RULER_CONTROL_OFFSET + filter_index
}

fn filter_frequency_ruler_control_parts(control: usize) -> Option<usize> {
    if !(FILTER_RULER_CONTROL_OFFSET..FILTER_RULER_CONTROL_OFFSET + FILTER_RULER_SURFACE_COUNT)
        .contains(&control)
    {
        return None;
    }
    Some(control - FILTER_RULER_CONTROL_OFFSET)
}

pub(crate) fn oscillator_control_index(oscillator_index: usize, lane: usize) -> usize {
    OSC_CONTROL_OFFSET + oscillator_index * 9 + lane
}

pub(crate) fn oscillator_choice_control_index(oscillator_index: usize, lane: usize) -> usize {
    oscillator_control_index(oscillator_index, lane)
}

fn oscillator_scalar_control_index(oscillator_index: usize, scalar_lane: usize) -> usize {
    oscillator_control_index(oscillator_index, 2 + scalar_lane)
}

pub(crate) fn lfo_control_index(lfo_index: usize, lane: usize) -> usize {
    LFO_CONTROL_OFFSET + lfo_index * LFO_LANES_PER_SECTION + lane
}

pub(crate) fn lfo_choice_control_index(lfo_index: usize, lane: usize) -> usize {
    lfo_control_index(lfo_index, lane)
}

fn lfo_scalar_control_index(lfo_index: usize, scalar_lane: usize) -> usize {
    lfo_control_index(lfo_index, 5 + scalar_lane)
}

fn lfo_control_parts(control: usize) -> Option<(usize, usize)> {
    if !(LFO_CONTROL_OFFSET..LFO_CONTROL_OFFSET + LFO_LOCAL_SURFACE_COUNT).contains(&control) {
        return None;
    }
    let offset = control - LFO_CONTROL_OFFSET;
    Some((
        offset / LFO_LANES_PER_SECTION,
        offset % LFO_LANES_PER_SECTION,
    ))
}

fn lfo_increment_control_index(lfo_index: usize, lane: usize) -> usize {
    LFO_INCREMENT_CONTROL_OFFSET + lfo_index * LFO_INCREMENT_LANES + lane
}

fn lfo_increment_control_parts(control: usize) -> Option<(usize, usize)> {
    if !(LFO_INCREMENT_CONTROL_OFFSET..LFO_INCREMENT_CONTROL_OFFSET + LFO_INCREMENT_SURFACE_COUNT)
        .contains(&control)
    {
        return None;
    }
    let offset = control - LFO_INCREMENT_CONTROL_OFFSET;
    Some((offset / LFO_INCREMENT_LANES, offset % LFO_INCREMENT_LANES))
}

fn lfo_sync_free_control_index(lfo_index: usize, lane: usize) -> usize {
    LFO_SYNC_FREE_CONTROL_OFFSET + lfo_index * LFO_SYNC_FREE_LANES + lane
}

fn lfo_sync_free_control_parts(control: usize) -> Option<(usize, usize)> {
    if !(LFO_SYNC_FREE_CONTROL_OFFSET..LFO_SYNC_FREE_CONTROL_OFFSET + LFO_SYNC_FREE_SURFACE_COUNT)
        .contains(&control)
    {
        return None;
    }
    let offset = control - LFO_SYNC_FREE_CONTROL_OFFSET;
    Some((offset / LFO_SYNC_FREE_LANES, offset % LFO_SYNC_FREE_LANES))
}

const VOICE_LOCAL_ITEMS: [usize; VOICE_LOCAL_SURFACE_COUNT] = [0, 1, 2, 4, 5];

fn voice_item_control_index(item: usize) -> usize {
    if item == 3 {
        DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == "glide.time")
            .unwrap_or(6)
    } else {
        VOICE_CONTROL_OFFSET
            + VOICE_LOCAL_ITEMS
                .iter()
                .position(|local_item| *local_item == item)
                .unwrap_or(0)
    }
}

fn voice_control_parts(control: usize) -> Option<(usize, usize)> {
    if !(VOICE_CONTROL_OFFSET..VOICE_CONTROL_OFFSET + VOICE_LOCAL_SURFACE_COUNT).contains(&control)
    {
        return None;
    }
    let local_index = control - VOICE_CONTROL_OFFSET;
    Some((VOICE_LOCAL_ITEMS[local_index], local_index))
}

fn voice_focus_item(control: usize) -> Option<usize> {
    if control == voice_item_control_index(3) {
        Some(3)
    } else {
        voice_control_parts(control).map(|(item, _)| item)
    }
}

fn voice_choice_state_index(item: usize) -> Option<usize> {
    match item {
        0 => Some(0),
        2 => Some(1),
        4 => Some(2),
        5 => Some(3),
        _ => None,
    }
}

fn voice_choice_item_index(choice_index: usize) -> Option<usize> {
    match choice_index {
        0 => Some(0),
        1 => Some(2),
        2 => Some(4),
        3 => Some(5),
        _ => None,
    }
}

pub(crate) fn macro_control_index(index: usize) -> usize {
    PERFORM_CONTROL_OFFSET + index
}

pub(crate) fn performance_control_index(index: usize) -> usize {
    PERFORM_CONTROL_OFFSET + MACRO_SURFACE_COUNT + index
}

fn macro_control_parts(control: usize) -> Option<usize> {
    (PERFORM_CONTROL_OFFSET..PERFORM_CONTROL_OFFSET + MACRO_SURFACE_COUNT)
        .contains(&control)
        .then(|| control - PERFORM_CONTROL_OFFSET)
}

fn performance_control_parts(control: usize) -> Option<usize> {
    (PERFORM_CONTROL_OFFSET + MACRO_SURFACE_COUNT
        ..PERFORM_CONTROL_OFFSET + PERFORM_FOCUS_SURFACE_COUNT)
        .contains(&control)
        .then(|| control - PERFORM_CONTROL_OFFSET - MACRO_SURFACE_COUNT)
}

fn full_span_host_performance_key(view: &PerformanceMappingView) -> Option<&'static str> {
    if (view.start_normalized - 0.).abs() > 1e-12 || (view.end_normalized - 1.).abs() > 1e-12 {
        return None;
    }
    DESCRIPTORS[..7]
        .iter()
        .find(|descriptor| descriptor.key == view.key)
        .map(|descriptor| descriptor.key)
}

pub(crate) fn matrix_control_index(slot: u64, lane: usize) -> usize {
    MATRIX_CONTROL_OFFSET + (slot as usize - 1) * MATRIX_SLOT_STRIDE + lane
}

pub(crate) fn matrix_choice_control_index(slot: u64, lane: usize) -> usize {
    matrix_control_index(slot, lane)
}

fn matrix_depth_control_index(slot: u64) -> usize {
    matrix_control_index(slot, 3)
}

fn matrix_remove_control_index(slot: u64) -> usize {
    matrix_control_index(slot, 4)
}

fn matrix_control_parts(control: usize) -> Option<(u64, usize)> {
    if !(MATRIX_CONTROL_OFFSET..MATRIX_ADD_CONTROL).contains(&control) {
        return None;
    }
    let offset = control - MATRIX_CONTROL_OFFSET;
    let slot = offset / MATRIX_SLOT_STRIDE + 1;
    let lane = offset % MATRIX_SLOT_STRIDE;
    ((1..=MATRIX_SLOT_COUNT).contains(&slot)).then_some((slot as u64, lane))
}

fn matrix_choice_state_index(slot: u64, lane: usize) -> usize {
    (slot as usize - 1) * MATRIX_CHOICE_LANES + lane
}

fn matrix_inspection_control_index(slot: u64) -> usize {
    MATRIX_INSPECTION_CONTROL_OFFSET + slot as usize - 1
}

fn matrix_inspection_control_parts(control: usize) -> Option<u64> {
    if !(MATRIX_INSPECTION_CONTROL_OFFSET
        ..MATRIX_INSPECTION_CONTROL_OFFSET + MATRIX_INSPECTION_SURFACE_COUNT)
        .contains(&control)
    {
        return None;
    }
    Some((control - MATRIX_INSPECTION_CONTROL_OFFSET + 1) as u64)
}

struct CompareJumpTarget {
    page: EditorPage,
    control: usize,
    env_selection: Option<usize>,
    filter_selection: Option<usize>,
    oscillator_selection: Option<usize>,
    lfo_selection: Option<usize>,
    modulation_section: Option<ModulationSection>,
}

impl CompareJumpTarget {
    fn new(page: EditorPage, control: usize) -> Self {
        Self {
            page,
            control,
            env_selection: None,
            filter_selection: None,
            oscillator_selection: None,
            lfo_selection: None,
            modulation_section: None,
        }
    }
}

fn compare_jump_target(key: &str) -> Option<CompareJumpTarget> {
    for filter_number in 1..=2usize {
        let prefix = format!("filter{filter_number}.");
        let Some(suffix) = key.strip_prefix(&prefix) else {
            continue;
        };
        let filter_index = filter_number - 1;
        let control = if suffix == "cutoff" {
            filter_frequency_ruler_control_index(filter_index)
        } else {
            let lane = FILTER_LOCAL_KEYS[(filter_number - 1) * 4..filter_number * 4]
                .iter()
                .position(|candidate| *candidate == key)?;
            filter_control_index(filter_index, lane)
        };
        let mut target = CompareJumpTarget::new(EditorPage::Filters, control);
        target.filter_selection = Some(filter_number);
        return Some(target);
    }
    for oscillator_number in 1..=2usize {
        let prefix = format!("osc{oscillator_number}.");
        let Some(suffix) = key.strip_prefix(&prefix) else {
            continue;
        };
        let oscillator_index = oscillator_number - 1;
        let control = match suffix {
            "pos" => oscillator_index + 2,
            "level" => oscillator_index + 4,
            _ => {
                let lane = OSCILLATOR_LOCAL_KEYS
                    [(oscillator_number - 1) * 9..oscillator_number * 9]
                    .iter()
                    .position(|candidate| *candidate == key)?;
                oscillator_control_index(oscillator_index, lane)
            }
        };
        let mut target = CompareJumpTarget::new(EditorPage::Oscillators, control);
        target.oscillator_selection = Some(oscillator_number);
        return Some(target);
    }
    for envelope_number in 1..=3usize {
        let prefix = format!("env{envelope_number}.");
        if key.strip_prefix(&prefix).is_none() {
            continue;
        }
        let lane = ENV1_LOCAL_KEYS.iter().position(|candidate| {
            candidate
                .strip_prefix("env1.")
                .is_some_and(|suffix| key == format!("env{envelope_number}.{suffix}"))
        })?;
        let mut target = CompareJumpTarget::new(EditorPage::Play, ENV_CONTROL_OFFSET + lane);
        target.env_selection = Some(envelope_number);
        return Some(target);
    }
    for lfo_number in 1..=4usize {
        let prefix = format!("lfo{lfo_number}.");
        if key.strip_prefix(&prefix).is_none() {
            continue;
        }
        let lane = LFO_LOCAL_KEYS
            .iter()
            .position(|candidate| *candidate == key)?;
        let lfo_index = lfo_number - 1;
        let mut target = CompareJumpTarget::new(
            EditorPage::Modulation,
            lfo_control_index(lfo_index, lane % LFO_LANES_PER_SECTION),
        );
        target.lfo_selection = Some(lfo_number);
        target.modulation_section = Some(ModulationSection::Lfo);
        return Some(target);
    }
    if key == "glide.time" {
        return Some(CompareJumpTarget::new(
            EditorPage::Voice,
            voice_item_control_index(3),
        ));
    }
    if let Some(local_index) = VOICE_LOCAL_KEYS
        .iter()
        .position(|candidate| *candidate == key)
    {
        return Some(CompareJumpTarget::new(
            EditorPage::Voice,
            VOICE_CONTROL_OFFSET + local_index,
        ));
    }
    if let Some(index) = MACRO_KEYS.iter().position(|candidate| *candidate == key) {
        return Some(CompareJumpTarget::new(
            EditorPage::Perform,
            macro_control_index(index),
        ));
    }
    None
}

pub(crate) fn oscillator_hit_control_index(hit_index: usize) -> usize {
    let scalar_lane = match hit_index % 6 {
        0 => 0,
        continuous => continuous + 1,
    };
    oscillator_scalar_control_index(hit_index / 6, scalar_lane)
}

fn oscillator_continuous_hit_slot(control: usize) -> Option<usize> {
    if !(OSC_CONTROL_OFFSET..OSC_CONTROL_OFFSET + OSC_LOCAL_SURFACE_COUNT).contains(&control) {
        return None;
    }
    let relative = control - OSC_CONTROL_OFFSET;
    let oscillator = relative / 9;
    let hit_lane = match relative % 9 {
        2 => 0,
        4 => 1,
        5 => 2,
        6 => 3,
        7 => 4,
        8 => 5,
        _ => return None,
    };
    (oscillator < 2).then_some(oscillator * 6 + hit_lane)
}

fn arrow_key_index(key_code: int16) -> Option<usize> {
    if key_code == VirtualKeyCodes_::KEY_UP as int16 {
        Some(0)
    } else if key_code == VirtualKeyCodes_::KEY_RIGHT as int16 {
        Some(1)
    } else if key_code == VirtualKeyCodes_::KEY_DOWN as int16 {
        Some(2)
    } else if key_code == VirtualKeyCodes_::KEY_LEFT as int16 {
        Some(3)
    } else {
        None
    }
}

fn is_arrow_key(key_code: int16) -> bool {
    arrow_key_index(key_code).is_some()
}

fn keyboard_step_units(key_code: int16, modifiers: int16) -> Option<f64> {
    let host_reserved = KeyModifier_::kControlKey as int16
        | KeyModifier_::kCommandKey as int16
        | KeyModifier_::kAlternateKey as int16;
    if modifiers & host_reserved != 0 {
        return None;
    }
    if key_code == VirtualKeyCodes_::KEY_UP as int16
        || key_code == VirtualKeyCodes_::KEY_RIGHT as int16
    {
        Some(1.)
    } else if key_code == VirtualKeyCodes_::KEY_DOWN as int16
        || key_code == VirtualKeyCodes_::KEY_LEFT as int16
    {
        Some(-1.)
    } else {
        None
    }
}

fn scaled_extent(logical: f32, scale: f32, maximum: i32) -> i32 {
    (logical * scale).round().clamp(1., maximum as f32) as i32
}

fn minimum_scaled_extent(logical_minimum: f32, scale: f32, maximum: i32) -> i32 {
    let scaled = logical_minimum * scale;
    if scaled >= maximum as f32 {
        maximum
    } else {
        scaled.ceil().max(1.) as i32
    }
}

fn default_rect() -> ViewRect {
    let preferred = EMBEDDING_PREFERENCE.preferred_logical_size;
    ViewRect {
        left: 0,
        top: 0,
        right: scaled_extent(preferred.width, FALLBACK_SCALE_FACTOR, MAX_WIDTH),
        bottom: scaled_extent(preferred.height, FALLBACK_SCALE_FACTOR, MAX_HEIGHT),
    }
}

#[derive(Clone, Copy)]
struct ConsumedKey {
    key_code: int16,
    modifiers: int16,
}

fn take_consumed_key(slot: &mut Option<ConsumedKey>, key_code: int16, modifiers: int16) -> bool {
    if slot.as_ref().is_none_or(|key| key.key_code != key_code) {
        return false;
    }
    slot.take().unwrap().modifiers == modifiers
}

#[derive(Clone, Copy)]
enum PointerDrag {
    Scalar {
        start: LogicalPoint,
        control: usize,
    },
    Filter {
        start: LogicalPoint,
        filter: usize,
        width: f32,
        height: f32,
    },
    FilterFrequency {
        start: LogicalPoint,
        filter: usize,
        width: f32,
    },
    FilterLinkedTranspose {
        start: LogicalPoint,
        width: f32,
        fine: bool,
        capture: FilterLinkedTransposeCapture,
    },
    Oscillator {
        start: LogicalPoint,
        oscillator: usize,
        width: f32,
        baseline: f64,
    },
    Performance {
        start: LogicalPoint,
        mapping: usize,
        width: f32,
        baseline: f64,
        host_backed: bool,
    },
    AuditionKey {
        start: LogicalPoint,
        baseline: u8,
    },
    AuditionVelocity {
        start: LogicalPoint,
        baseline: u8,
    },
}

impl PointerDrag {
    fn visual_control(&self) -> usize {
        match self {
            Self::Scalar { control, .. } => *control,
            Self::Filter { filter, .. } => filter - 1,
            Self::FilterFrequency { filter, .. } => {
                filter_frequency_ruler_control_index(filter - 1)
            }
            Self::FilterLinkedTranspose { .. } => FILTER_LINKED_TRANSPOSE_CONTROL,
            Self::Oscillator { oscillator, .. } => oscillator + 1,
            Self::Performance { mapping, .. } => performance_control_index(*mapping),
            Self::AuditionKey { .. } => audition_control_index(0),
            Self::AuditionVelocity { .. } => audition_control_index(1),
        }
    }
}

#[derive(Clone)]
struct BrowserRowHit {
    match_index: usize,
    name: String,
    bounds: LogicalRect,
}

#[derive(Clone)]
struct BrowserReplaceGuard {
    match_index: usize,
    expected_name: String,
    structural_sequence: u64,
}

enum BrowserPress {
    None,
    Swallow,
    Row(usize, String, PresetBrowser),
    Bank(isize),
    ConfirmReplacement,
    CancelReplacement,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SyncFitPairSpanRelation {
    Smaller,
    Larger,
}

#[derive(Clone)]
struct SyncFitEntryState {
    lfo: usize,
    query: Option<LfoSyncFitView>,
    pair_query: Option<LfoSyncFitPairPreview>,
    pair_request: Option<LfoSyncFitPairRequest>,
    pair_span_query: Option<LfoSyncSpanPairView>,
    pair_span_selected: Option<SyncFitPairSpanRelation>,
    pair_tempo_bits: Option<u64>,
    selected: Option<LfoSyncFitDivisionRelation>,
}

#[derive(Clone)]
struct ExactEntryState {
    control_index: usize,
    structural_sequence: u64,
    opened: String,
    text: String,
    cursor: usize,
    error: Option<String>,
    sync_fit: Option<SyncFitEntryState>,
}

struct EditorViewState {
    attached: bool,
    consumed_arrow_keys: [Option<ConsumedKey>; 4],
    browser_key_consumed: Option<ConsumedKey>,
    exact_key_consumed: Option<ConsumedKey>,
    reset_key_consumed: Option<ConsumedKey>,
    env_button_key_consumed: Option<ConsumedKey>,
    escape_key_consumed: bool,
    parent: usize,
    #[cfg(windows)]
    native_event_liveness: Rc<()>,
    native: Option<Rc<NativeWindow>>,
    #[cfg(test)]
    paint_probe: Option<Rc<dyn Fn()>>,
    frame: Option<ComPtr<IPlugFrame>>,
    run_loop: Option<ComPtr<Linux::IRunLoop>>,
    event_handler: usize,
    timer_handler: usize,
    event_registered: bool,
    timer_registered: bool,
    focused: bool,
    focused_control: usize,
    hit_regions: [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT],
    env_hit_regions: [Option<RotaryControlLayout>; ENV_CONTINUOUS_SURFACE_COUNT],
    env_retrigger_bounds: LogicalRect,
    env_selector_bounds: [LogicalRect; ENV_TARGET_SURFACE_COUNT],
    env_reset_bounds: LogicalRect,
    env_reset_enabled: bool,
    env_selection: usize,
    filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT],
    filter_choice_bounds: [LogicalRect; 6],
    filter_preview_bounds: [LogicalRect; 2],
    filter_direct_enabled: [bool; 2],
    filter_frequency_rulers: [Option<FilterFrequencyRulerView>; 2],
    filter_frequency_ruler_bounds: [LogicalRect; 2],
    filter_frequency_errors: [Option<String>; 2],
    filter_frequency_inspections: [Option<FrequencyInspectionView>; 2],
    filter_pair_interval: Option<FilterPairIntervalView>,
    filter_pair_interval_bounds: LogicalRect,
    filter_linked_transpose: Option<FilterLinkedTransposeView>,
    filter_linked_transpose_bounds: LogicalRect,
    page: EditorPage,
    filter_selection: usize,
    oscillator_selection: usize,
    filter_page_bounds: LogicalRect,
    oscillator_page_bounds: LogicalRect,
    output_page_bounds: LogicalRect,
    output_peak_reset_bounds: LogicalRect,
    output_peak_revision: u64,
    state_diagnostic_revision: u64,
    event_drop_revision: u64,
    peak_reset_key_consumed: Option<ConsumedKey>,
    audition_page_bounds: LogicalRect,
    audition_touch: AuditionTouch,
    keybed: Keybed,
    keybed_slots: [Option<(KeybedHoldToken, u8, i32, usize)>; AUDITION_MANUAL_SLOTS],
    keybed_pointer_captured: bool,
    keybed_pointer_last_y: Option<f32>,
    keybed_pressure: Option<(u64, f32)>,
    keybed_physical_pressed: u32,
    keybed_error: Option<String>,
    audition_slots: [Option<(AuditionHoldToken, u8, i32, usize)>; AUDITION_MANUAL_SLOTS],
    audition_pointer_hold: Option<AuditionHoldToken>,
    audition_latched_hold: Option<AuditionHoldToken>,
    audition_touch_cancel_suppressed: bool,
    audition_key_consumed: Option<ConsumedKey>,
    audition_bounds: [LogicalRect; AUDITION_SURFACE_COUNT],
    keybed_control_bounds: [LogicalRect; KEYBED_CONTROL_SURFACE_COUNT],
    keybed_frame: Option<KeybedFrame>,
    audition_status_bounds: LogicalRect,
    audition_viewport_bounds: LogicalRect,
    audition_content_height: f32,
    audition_scroll: f32,
    filter_selector_bounds: [LogicalRect; 2],
    oscillator_hit_regions: [Option<RotaryControlLayout>; OSC_SCALAR_SURFACE_COUNT],
    oscillator_integer_bounds: [LogicalRect; OSCILLATOR_INTEGER_SURFACE_COUNT],
    oscillator_integer_last_click: Option<(usize, LogicalPoint, Instant)>,
    oscillator_focus_sequence: [usize; OSCILLATOR_FOCUS_SURFACE_COUNT],
    oscillator_choice_bounds: [LogicalRect; 4],
    oscillator_preview_bounds: [LogicalRect; 2],
    oscillator_selector_bounds: [LogicalRect; 2],
    lfo_selection: usize,
    lfo_hit_regions: [Option<RotaryControlLayout>; LFO_CONTINUOUS_SCALAR_LANES],
    lfo_integer_bounds: LogicalRect,
    lfo_integer_last_click: Option<(usize, LogicalPoint, Instant)>,
    lfo_choice_bounds: [LogicalRect; LFO_CHOICE_LANES],
    lfo_choice_views: [Option<LfoChoiceView>; LFO_CHOICE_LANES],
    lfo_rate_increment_views: [Option<LfoRateIncrementView>; LFO_INCREMENT_LANES],
    lfo_rate_display: Option<LfoRateDisplayView>,
    lfo_sync_divisions: Option<LfoSyncDivisionOrderView>,
    lfo_sync_free_previews: [Option<LfoSyncToFreeConversion>; 4],
    lfo_sync_free_host_replacements: [u64; 4],
    lfo_sync_free_bounds: [LogicalRect; LFO_SYNC_FREE_LANES],
    lfo_sync_free_views: [Option<LfoSyncToFreeConversionView>; LFO_SYNC_FREE_LANES],
    lfo_sync_free_capture_text: String,
    lfo_sync_free_capture_error: Option<String>,
    lfo_sync_free_capture_enabled: bool,
    lfo_increment_key_consumed: Option<ConsumedKey>,
    lfo_sync_free_key_consumed: Option<ConsumedKey>,
    lfo_scalar_enabled: [bool; LFO_SCALAR_LANES],
    lfo_focus_sequence: [usize; LFO_FOCUS_PER_SECTION],
    lfo_selector_bounds: [LogicalRect; 4],
    lfo_page_bounds: LogicalRect,
    lfo_panel_bounds: LogicalRect,
    lfo_content_height: f32,
    lfo_scroll: f32,
    modulation_section: ModulationSection,
    mod_section_selector_bounds: [LogicalRect; 2],
    matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
    matrix_choice_bounds: [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_choice_options: [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_remove_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_inspection_jump_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_add_bounds: LogicalRect,
    matrix_add_slot: u64,
    matrix_sync_ratio: Option<LfoSyncRatioView>,
    matrix_sync_ratio_bounds: LogicalRect,
    matrix_sync_phase_pair: Option<LfoSyncPhasePairView>,
    matrix_sync_phase_bounds: LogicalRect,
    matrix_panel_bounds: LogicalRect,
    matrix_viewport_bounds: LogicalRect,
    matrix_content_height: f32,
    matrix_row_pitch: f32,
    matrix_scroll: f32,
    matrix_focus_sequence: [usize; MATRIX_FOCUS_SURFACE_COUNT],
    matrix_button_key_consumed: Option<ConsumedKey>,
    voice_page_bounds: LogicalRect,
    voice_choice_bounds: [LogicalRect; VOICE_CHOICE_LANES],
    voice_choice_options: [Vec<VoiceChoiceOptionView>; VOICE_CHOICE_LANES],
    voice_integer_bounds: LogicalRect,
    voice_integer_last_click: Option<(usize, LogicalPoint, Instant)>,
    voice_lane_enabled: [bool; VOICE_FOCUS_SURFACE_COUNT],
    voice_focus_sequence: [usize; VOICE_FOCUS_SURFACE_COUNT],
    voice_item_bounds: [LogicalRect; VOICE_FOCUS_SURFACE_COUNT],
    voice_viewport_bounds: LogicalRect,
    voice_content_height: f32,
    voice_scroll: f32,
    perform_page_bounds: LogicalRect,
    macro_hit_regions: [Option<RotaryControlLayout>; MACRO_SURFACE_COUNT],
    performance_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_slider_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_exact_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_enabled: [bool; PERFORMANCE_SURFACE_COUNT],
    performance_mapping_count: usize,
    perform_viewport_bounds: LogicalRect,
    perform_content_height: f32,
    perform_scroll: f32,
    perform_focus_sequence: [usize; PERFORM_FOCUS_SURFACE_COUNT],
    pointer_drag: Option<PointerDrag>,
    pointer_grabbed: bool,
    exact_entry: Option<ExactEntryState>,
    browser: PresetBrowser,
    browser_open: bool,
    browser_scroll: f32,
    browser_cursor_scroll_pending: bool,
    browser_search_focused: bool,
    browser_bank_index: Option<usize>,
    browser_bank_return_query: Option<String>,
    browser_replace_guard: Option<BrowserReplaceGuard>,
    browser_replace_confirmation: ReplacementConfirmation,
    browser_button_bounds: LogicalRect,
    draft_compare: DraftCompare,
    compare_entry_bounds: LogicalRect,
    compare_panel_bounds: LogicalRect,
    compare_restore_bounds: LogicalRect,
    compare_content_height: f32,
    compare_scroll: f32,
    compare_filter: String,
    compare_filter_bounds: LogicalRect,
    compare_row_hits: Vec<(String, LogicalRect)>,
    browser_search_bounds: LogicalRect,
    browser_clear_bounds: LogicalRect,
    browser_bank_previous_bounds: LogicalRect,
    browser_bank_next_bounds: LogicalRect,
    browser_replace_confirm_bounds: LogicalRect,
    browser_replace_cancel_bounds: LogicalRect,
    browser_list_bounds: LogicalRect,
    browser_panel_bounds: LogicalRect,
    browser_content_height: f32,
    browser_row_hits: Vec<BrowserRowHit>,
    last_visual_revisions: [u64; SCALAR_SURFACE_COUNT],
    last_visual_values: [f64; SCALAR_SURFACE_COUNT],
    last_visual_structural_sequence: u64,
    last_visual_host_tempo_revision: u64,
    size: ViewRect,
    scale_factor: f32,
    view: usize,
}

impl EditorViewState {
    fn cancel_browser_replacement_impl(&mut self, restore_focus: bool) -> bool {
        let guard = self.browser_replace_guard.take().is_some();
        let cancellation = self.browser_replace_confirmation.cancel();
        if restore_focus
            && let Some(cancellation) = cancellation.as_ref()
            && let ReplacementFocusTarget::PresetRow { preset_name, .. } =
                &cancellation.return_focus
            && self
                .browser
                .restore_cursor_to_selection(factory_library(), preset_name)
                .is_some()
        {
            self.browser_cursor_scroll_pending = true;
        }
        guard || cancellation.is_some()
    }

    fn cancel_browser_replacement(&mut self) -> bool {
        self.cancel_browser_replacement_impl(false)
    }

    fn cancel_browser_replacement_with_focus(&mut self) -> bool {
        self.cancel_browser_replacement_impl(true)
    }
}

/// Minimal native editor shell. It owns platform attachment, lifetime,
/// resizing and the first scalar input path while the shared visual editor
/// remains Interface-owned.
pub(crate) struct EditorView {
    scalar: Arc<Mutex<HeadlessScalarAdapter>>,
    host_tempo_bits: Arc<AtomicU64>,
    host_transport_state: Arc<AtomicU64>,
    host_project_tick: Arc<AtomicI64>,
    host_project_tick_state: Arc<AtomicU64>,
    host_tempo_revision: Arc<AtomicU64>,
    event_drop_telemetry: Arc<EventDropTelemetry>,
    output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
    output_peak_revision: Arc<AtomicU64>,
    state_diagnostic: Arc<Mutex<Option<String>>>,
    state_diagnostic_revision: Arc<AtomicU64>,
    audition_router: Arc<AuditionRouter>,
    ui_thread: ThreadId,
    state: Mutex<EditorViewState>,
}

const SHIFT_MASK: u32 = 1;
const CONTROL_MASK: u32 = 4;
const ALT_MASK: u32 = 8;
const COMMAND_MASK: u32 = 64;
const HOST_RESERVED_MASK: u32 = CONTROL_MASK | ALT_MASK | COMMAND_MASK;

struct PaintedVisualScene {
    commands: Vec<PaintCommand>,
    hit_regions: [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT],
    env_hit_regions: [Option<RotaryControlLayout>; ENV_CONTINUOUS_SURFACE_COUNT],
    env_retrigger_bounds: LogicalRect,
    env_selector_bounds: [LogicalRect; ENV_TARGET_SURFACE_COUNT],
    env_reset_bounds: LogicalRect,
    env_reset_enabled: bool,
    filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT],
    filter_choice_bounds: [LogicalRect; 6],
    filter_preview_bounds: [LogicalRect; 2],
    filter_direct_enabled: [bool; 2],
    filter_frequency_rulers: [Option<FilterFrequencyRulerView>; 2],
    filter_frequency_ruler_bounds: [LogicalRect; 2],
    filter_frequency_inspections: [Option<FrequencyInspectionView>; 2],
    filter_pair_interval: Option<FilterPairIntervalView>,
    filter_pair_interval_bounds: LogicalRect,
    filter_linked_transpose: Option<FilterLinkedTransposeView>,
    filter_linked_transpose_bounds: LogicalRect,
    filter_page_bounds: LogicalRect,
    oscillator_page_bounds: LogicalRect,
    output_page_bounds: LogicalRect,
    output_peak_reset_bounds: LogicalRect,
    output_peak_revision: u64,
    state_diagnostic_revision: u64,
    event_drop_revision: u64,
    host_tempo_revision: u64,
    audition_page_bounds: LogicalRect,
    audition_bounds: [LogicalRect; AUDITION_SURFACE_COUNT],
    keybed_control_bounds: [LogicalRect; KEYBED_CONTROL_SURFACE_COUNT],
    keybed_frame: Option<KeybedFrame>,
    audition_status_bounds: LogicalRect,
    audition_viewport_bounds: LogicalRect,
    audition_content_height: f32,
    audition_scroll: f32,
    filter_selector_bounds: [LogicalRect; 2],
    oscillator_hit_regions: [Option<RotaryControlLayout>; OSC_SCALAR_SURFACE_COUNT],
    oscillator_integer_bounds: [LogicalRect; OSCILLATOR_INTEGER_SURFACE_COUNT],
    oscillator_focus_sequence: [usize; OSCILLATOR_FOCUS_SURFACE_COUNT],
    oscillator_choice_bounds: [LogicalRect; 4],
    oscillator_preview_bounds: [LogicalRect; 2],
    oscillator_selector_bounds: [LogicalRect; 2],
    lfo_hit_regions: [Option<RotaryControlLayout>; LFO_CONTINUOUS_SCALAR_LANES],
    lfo_integer_bounds: LogicalRect,
    lfo_choice_bounds: [LogicalRect; LFO_CHOICE_LANES],
    lfo_choice_views: [Option<LfoChoiceView>; LFO_CHOICE_LANES],
    lfo_rate_increment_views: [Option<LfoRateIncrementView>; LFO_INCREMENT_LANES],
    lfo_rate_display: Option<LfoRateDisplayView>,
    lfo_sync_divisions: Option<LfoSyncDivisionOrderView>,
    lfo_sync_free_bounds: [LogicalRect; LFO_SYNC_FREE_LANES],
    lfo_sync_free_views: [Option<LfoSyncToFreeConversionView>; LFO_SYNC_FREE_LANES],
    lfo_sync_free_capture_text: String,
    lfo_sync_free_capture_error: Option<String>,
    lfo_sync_free_capture_enabled: bool,
    lfo_scalar_enabled: [bool; LFO_SCALAR_LANES],
    lfo_focus_sequence: [usize; LFO_FOCUS_PER_SECTION],
    lfo_selector_bounds: [LogicalRect; 4],
    lfo_page_bounds: LogicalRect,
    lfo_panel_bounds: LogicalRect,
    lfo_content_height: f32,
    lfo_scroll: f32,
    mod_section_selector_bounds: [LogicalRect; 2],
    matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
    matrix_choice_bounds: [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_choice_options: [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_remove_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_inspection_jump_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_add_bounds: LogicalRect,
    matrix_add_slot: u64,
    matrix_sync_ratio: Option<LfoSyncRatioView>,
    matrix_sync_ratio_bounds: LogicalRect,
    matrix_sync_phase_pair: Option<LfoSyncPhasePairView>,
    matrix_sync_phase_bounds: LogicalRect,
    matrix_panel_bounds: LogicalRect,
    matrix_viewport_bounds: LogicalRect,
    matrix_content_height: f32,
    matrix_row_pitch: f32,
    matrix_focus_sequence: [usize; MATRIX_FOCUS_SURFACE_COUNT],
    voice_page_bounds: LogicalRect,
    voice_choice_bounds: [LogicalRect; VOICE_CHOICE_LANES],
    voice_choice_options: [Vec<VoiceChoiceOptionView>; VOICE_CHOICE_LANES],
    voice_integer_bounds: LogicalRect,
    voice_lane_enabled: [bool; VOICE_FOCUS_SURFACE_COUNT],
    voice_focus_sequence: [usize; VOICE_FOCUS_SURFACE_COUNT],
    voice_item_bounds: [LogicalRect; VOICE_FOCUS_SURFACE_COUNT],
    voice_viewport_bounds: LogicalRect,
    voice_content_height: f32,
    voice_scroll: f32,
    perform_page_bounds: LogicalRect,
    macro_hit_regions: [Option<RotaryControlLayout>; MACRO_SURFACE_COUNT],
    performance_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_slider_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_exact_bounds: [LogicalRect; PERFORMANCE_SURFACE_COUNT],
    performance_enabled: [bool; PERFORMANCE_SURFACE_COUNT],
    performance_mapping_count: usize,
    perform_viewport_bounds: LogicalRect,
    perform_content_height: f32,
    perform_scroll: f32,
    perform_focus_sequence: [usize; PERFORM_FOCUS_SURFACE_COUNT],
    structural_sequence: u64,
    browser_button_bounds: LogicalRect,
    compare_entry_bounds: LogicalRect,
    compare_panel_bounds: LogicalRect,
    compare_restore_bounds: LogicalRect,
    compare_content_height: f32,
    compare_scroll: f32,
    compare_filter_bounds: LogicalRect,
    compare_row_hits: Vec<(String, LogicalRect)>,
    browser_search_bounds: LogicalRect,
    browser_clear_bounds: LogicalRect,
    browser_bank_previous_bounds: LogicalRect,
    browser_bank_next_bounds: LogicalRect,
    browser_replace_confirm_bounds: LogicalRect,
    browser_replace_cancel_bounds: LogicalRect,
    browser_list_bounds: LogicalRect,
    browser_panel_bounds: LogicalRect,
    browser_content_height: f32,
    browser_scroll: f32,
    browser_cursor_scroll_pending: bool,
    browser_row_hits: Vec<BrowserRowHit>,
    revisions: [u64; SCALAR_SURFACE_COUNT],
    values: [f64; SCALAR_SURFACE_COUNT],
}

const FACTORY_CHROME_HEIGHT: f32 = 30.;
const FACTORY_BROWSER_HEIGHT: f32 = 240.;
const FACTORY_BROWSER_MARGIN: f32 = 8.;

fn factory_library() -> &'static [ForgePreset] {
    static LIBRARY: OnceLock<Vec<ForgePreset>> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        presets::ALL
            .iter()
            .filter_map(|preset| ForgePreset::from_factory(preset).ok())
            .collect()
    })
}

fn factory_bank_names() -> &'static [&'static str] {
    static BANKS: OnceLock<Vec<&'static str>> = OnceLock::new();
    BANKS.get_or_init(|| {
        let mut banks = Vec::new();
        for bank in presets::ALL.iter().map(|preset| preset.bank) {
            if !banks.contains(&bank) {
                banks.push(bank);
            }
        }
        banks
    })
}

fn factory_browser_panel(width: f32, height: f32) -> Option<(LogicalPoint, FactoryBrowserFrame)> {
    let picker_width = if width < 540. {
        240.
    } else if width >= 900. {
        360.
    } else {
        300.
    };
    let available_height = height - FACTORY_CHROME_HEIGHT - FACTORY_BROWSER_MARGIN;
    let frame =
        factory_browser_frame(picker_width, FACTORY_BROWSER_HEIGHT.min(available_height)).ok()?;
    Some((
        LogicalPoint::new(
            FACTORY_BROWSER_MARGIN,
            FACTORY_CHROME_HEIGHT + FACTORY_BROWSER_SPACING,
        ),
        frame,
    ))
}

fn logical_offset_rect(rect: LogicalRect, origin: LogicalPoint) -> LogicalRect {
    LogicalRect::new(
        origin.x + rect.x,
        origin.y + rect.y,
        rect.width,
        rect.height,
    )
}

fn translated_keybed_frame(frame: &KeybedFrame, origin: LogicalPoint) -> KeybedFrame {
    let mut translated = frame.clone();
    for control in &mut translated.controls {
        control.bounds = logical_offset_rect(control.bounds, origin);
    }
    translated.keyboard_bounds = logical_offset_rect(translated.keyboard_bounds, origin);
    for key in translated
        .white_keys
        .iter_mut()
        .chain(translated.black_keys.iter_mut())
    {
        key.bounds = logical_offset_rect(key.bounds, origin);
    }
    translated.status_bounds = logical_offset_rect(translated.status_bounds, origin);
    translated
}

fn push_logical_clip(commands: &mut Vec<PaintCommand>, rect: LogicalRect, scale: f32) {
    let (x, y) = EditorView::scale_point(LogicalPoint::new(rect.x, rect.y), scale);
    commands.push(PaintCommand::PushClip {
        x,
        y,
        width: EditorView::scale_extent(rect.width, scale),
        height: EditorView::scale_extent(rect.height, scale),
    });
}

fn push_logical_fill_rect(
    commands: &mut Vec<PaintCommand>,
    rect: LogicalRect,
    color: u32,
    scale: f32,
) {
    let (x, y) = EditorView::scale_point(LogicalPoint::new(rect.x, rect.y), scale);
    commands.push(PaintCommand::FillRect {
        x,
        y,
        width: EditorView::scale_extent(rect.width, scale),
        height: EditorView::scale_extent(rect.height, scale),
        color,
    });
}

fn push_logical_line(
    commands: &mut Vec<PaintCommand>,
    start: LogicalPoint,
    end: LogicalPoint,
    width: f32,
    color: u32,
    scale: f32,
) {
    let (x1, y1) = EditorView::scale_point(start, scale);
    let (x2, y2) = EditorView::scale_point(end, scale);
    commands.push(PaintCommand::Line {
        x1,
        y1,
        x2,
        y2,
        width: EditorView::scale_extent(width, scale),
        color,
    });
}

fn push_left_text(
    commands: &mut Vec<PaintCommand>,
    text: &str,
    origin: LogicalPoint,
    font_size: f32,
    color: u32,
    scale: f32,
) {
    let (x, y) = EditorView::scale_point(LogicalPoint::new(origin.x, origin.y + font_size), scale);
    commands.push(PaintCommand::Text {
        x,
        y,
        text: text.to_owned(),
        font_size: (font_size * scale).round().max(1.) as u32,
        color,
    });
}

fn clipped_text(text: &str, width: f32, font_size: f32) -> String {
    let capacity = ((width / (font_size * 0.56)).floor().max(1.)) as usize;
    if text.chars().count() <= capacity {
        return text.to_owned();
    }
    let mut clipped = text
        .chars()
        .take(capacity.saturating_sub(1))
        .collect::<String>();
    clipped.push('…');
    clipped
}

fn scalar_flow_geometry(
    visible_count: usize,
    logical_width: f32,
    logical_height: f32,
) -> Option<(RotaryPlayableFlowLayout, f32, f32)> {
    if visible_count != ROTARY_HOST_BACKED_KEYS.len() {
        return None;
    }
    let expanded = rotary_playable_flow_layout(logical_width, false).ok()?;
    let compact = rotary_playable_flow_layout(logical_width, true).ok()?;
    let room_for_expanded_env = logical_height - expanded.required_height - ENV_SECTION_SPACING
        >= envelope_adsr_required_height(false);
    let room_for_compact_env = logical_height - compact.required_height - ENV_SECTION_SPACING
        >= envelope_adsr_required_height(true);
    let expanded_fits = expanded.flow.rows == 1
        && expanded.required_width <= logical_width
        && expanded.required_height <= logical_height;
    let env_visible = (expanded_fits && room_for_expanded_env) || room_for_compact_env;
    let playable = if expanded_fits && room_for_expanded_env {
        expanded
    } else if room_for_compact_env {
        compact
    } else if expanded_fits {
        expanded
    } else {
        compact
    };
    let x_offset = ((logical_width - playable.required_width) * 0.5).max(0.);
    let y_offset = if env_visible {
        0.
    } else {
        ((logical_height - playable.required_height) * 0.5).max(0.)
    };
    Some((playable, x_offset, y_offset))
}

fn env1_section_geometry(
    logical_width: f32,
    surface_height: f32,
    playable: &RotaryPlayableFlowLayout,
) -> Option<(LogicalPoint, f32, f32)> {
    let y = playable.required_height + ENV_SECTION_SPACING;
    let remaining = surface_height - y;
    let available_width = logical_width - 16.;
    if available_width < 280. {
        return None;
    }
    let expanded_height = envelope_adsr_required_height(false);
    let compact_height = envelope_adsr_required_height(true);
    let (width, height) = if remaining >= expanded_height && available_width >= 640. {
        (640., expanded_height)
    } else if remaining >= compact_height {
        (available_width.min(559.), compact_height)
    } else {
        return None;
    };
    Some((
        LogicalPoint::new(((logical_width - width) * 0.5).max(8.), y),
        width,
        height,
    ))
}

#[allow(dead_code)] // Regression tests address geometry directly.
pub(crate) fn scalar_control_bounds(
    index: usize,
    visible_count: usize,
    logical_width: f32,
    logical_height: f32,
) -> LogicalRect {
    let surface_height = (logical_height - FACTORY_CHROME_HEIGHT).max(1.);
    let Some((playable, x_offset, surface_y_offset)) =
        scalar_flow_geometry(visible_count, logical_width, surface_height)
    else {
        return LogicalRect::new(0., 0., 0., 0.);
    };
    let y_offset = surface_y_offset + FACTORY_CHROME_HEIGHT;
    let local = playable.controls[index].bounds;
    LogicalRect::new(
        x_offset + local.x,
        y_offset + local.y,
        local.width,
        local.height,
    )
}

#[derive(Clone, Copy, Debug)]
struct FilterSectionGeometry {
    number: usize,
    origin: LogicalPoint,
    width: f32,
    height: f32,
}

fn filter_sections_geometry(
    logical_width: f32,
    surface_height: f32,
    selection: usize,
) -> Vec<FilterSectionGeometry> {
    let height = surface_height - FILTER_SECTION_SPACING;
    if height < filter_response_required_height(true) {
        return Vec::new();
    }
    let y = FACTORY_CHROME_HEIGHT + FILTER_SECTION_SPACING * 0.5;
    if logical_width >= FILTER_PAGE_MINIMUM_TWO_COLUMN_WIDTH {
        let width = (logical_width - FILTER_SECTION_SPACING * 3.) * 0.5;
        if width < FILTER_RESPONSE_MINIMUM_WIDTH {
            return Vec::new();
        }
        return [1, 2]
            .into_iter()
            .enumerate()
            .map(|(index, number)| FilterSectionGeometry {
                number,
                origin: LogicalPoint::new(
                    FILTER_SECTION_SPACING + index as f32 * (width + FILTER_SECTION_SPACING),
                    y,
                ),
                width,
                height,
            })
            .collect();
    }
    let width = logical_width - FILTER_SECTION_SPACING * 2.;
    if width < FILTER_RESPONSE_MINIMUM_WIDTH {
        return Vec::new();
    }
    vec![FilterSectionGeometry {
        number: selection.clamp(1, 2),
        origin: LogicalPoint::new(FILTER_SECTION_SPACING, y),
        width,
        height,
    }]
}

#[derive(Clone, Copy, Debug)]
struct OscillatorSectionGeometry {
    number: usize,
    origin: LogicalPoint,
    width: f32,
    height: f32,
}

fn oscillator_sections_geometry(
    logical_width: f32,
    surface_height: f32,
    selection: usize,
) -> Vec<OscillatorSectionGeometry> {
    let two_column = logical_width >= OSC_PAGE_MINIMUM_TWO_COLUMN_WIDTH;
    let width = if two_column {
        (logical_width - OSC_SECTION_SPACING * 3.) * 0.5
    } else {
        logical_width - OSC_SECTION_SPACING * 2.
    };
    if width < OSCILLATOR_SECTION_MINIMUM_WIDTH {
        return Vec::new();
    }
    let required_height =
        oscillator_section_required_height(width < OSCILLATOR_SECTION_COMPACT_WIDTH);
    let standard_height = surface_height - OSC_SECTION_SPACING;
    // The factory strip has four logical points of unused padding below its
    // 22-point controls. At minimum-size hosts a compact oscillator section
    // may use that padding and the bottom padding; larger hosts keep the
    // normal symmetrical spacing.
    let tight_height = surface_height + FACTORY_CHROME_HEIGHT - 26.;
    let (height, y) = if standard_height >= required_height {
        (
            standard_height,
            FACTORY_CHROME_HEIGHT + OSC_SECTION_SPACING * 0.5,
        )
    } else if tight_height >= required_height {
        (required_height, 26.)
    } else {
        return Vec::new();
    };
    if two_column {
        return [1, 2]
            .into_iter()
            .enumerate()
            .map(|(index, number)| OscillatorSectionGeometry {
                number,
                origin: LogicalPoint::new(
                    OSC_SECTION_SPACING + index as f32 * (width + OSC_SECTION_SPACING),
                    y,
                ),
                width,
                height,
            })
            .collect();
    }
    vec![OscillatorSectionGeometry {
        number: selection.clamp(1, 2),
        origin: LogicalPoint::new(OSC_SECTION_SPACING, y),
        width,
        height,
    }]
}

#[derive(Clone, Copy, Debug)]
struct LfoSectionGeometry {
    number: usize,
    origin: LogicalPoint,
    width: f32,
    height: f32,
    content_height: f32,
}

#[derive(Clone, Copy, Debug)]
struct MatrixSectionGeometry {
    origin: LogicalPoint,
    width: f32,
    height: f32,
}

#[derive(Clone, Copy, Debug)]
struct ModulationSectionsGeometry {
    lfo: Option<LfoSectionGeometry>,
    matrix: Option<MatrixSectionGeometry>,
    selector: bool,
}

fn lfo_section_geometry(
    selection: usize,
    origin: LogicalPoint,
    width: f32,
    visible_height: f32,
) -> Option<LfoSectionGeometry> {
    if width < LFO_SECTION_MINIMUM_WIDTH || visible_height < 1. {
        return None;
    }
    let required_height = lfo_section_required_height(width < LFO_SECTION_COMPACT_WIDTH);
    Some(LfoSectionGeometry {
        number: selection.clamp(1, 4),
        origin,
        width,
        height: visible_height,
        content_height: visible_height.max(required_height),
    })
}

fn modulation_sections_geometry(
    logical_width: f32,
    surface_height: f32,
    selection: usize,
    section: ModulationSection,
) -> ModulationSectionsGeometry {
    let two_column_width =
        LFO_SECTION_MINIMUM_WIDTH + MATRIX_SECTION_MINIMUM_WIDTH + MATRIX_SECTION_SPACING * 3.;
    if logical_width >= two_column_width {
        let width = (logical_width - MATRIX_SECTION_SPACING * 3.) * 0.5;
        let height = surface_height - MATRIX_SECTION_SPACING;
        if width < LFO_SECTION_MINIMUM_WIDTH || width < MATRIX_SECTION_MINIMUM_WIDTH || height < 1.
        {
            return ModulationSectionsGeometry {
                lfo: None,
                matrix: None,
                selector: false,
            };
        }
        let y = FACTORY_CHROME_HEIGHT + MATRIX_SECTION_SPACING * 0.5;
        return ModulationSectionsGeometry {
            lfo: lfo_section_geometry(
                selection,
                LogicalPoint::new(MATRIX_SECTION_SPACING, y),
                width,
                height,
            ),
            matrix: Some(MatrixSectionGeometry {
                origin: LogicalPoint::new(MATRIX_SECTION_SPACING * 2. + width, y),
                width,
                height,
            }),
            selector: false,
        };
    }

    let width = logical_width - MATRIX_SECTION_SPACING * 2.;
    let height = surface_height - MOD_SECTION_SELECTOR_HEIGHT - 12.;
    if width < MATRIX_SECTION_MINIMUM_WIDTH || height < 1. {
        return ModulationSectionsGeometry {
            lfo: None,
            matrix: None,
            selector: true,
        };
    }
    let origin = LogicalPoint::new(
        MATRIX_SECTION_SPACING,
        FACTORY_CHROME_HEIGHT + MOD_SECTION_SELECTOR_HEIGHT + 8.,
    );
    let lfo = (section == ModulationSection::Lfo)
        .then(|| lfo_section_geometry(selection, origin, width, height))
        .flatten();
    let matrix = (section == ModulationSection::Matrix).then_some(MatrixSectionGeometry {
        origin,
        width,
        height,
    });
    ModulationSectionsGeometry {
        lfo,
        matrix,
        selector: true,
    }
}

#[derive(Clone, Copy, Debug)]
struct PerformSectionGeometry {
    panel: LogicalRect,
    content_origin: LogicalPoint,
    content_width: f32,
    macro_height: f32,
    content_height: f32,
    visible_content_height: f32,
}

fn perform_section_geometry(
    logical_width: f32,
    surface_height: f32,
    performance_rows: usize,
) -> Option<PerformSectionGeometry> {
    let panel_width = logical_width - 16.;
    let content_width = panel_width - 16.;
    if content_width < MACRO_STRIP_MINIMUM_WIDTH {
        return None;
    }
    let macro_height = macro_strip_required_height(content_width).ok()?;
    let performance_height = if performance_rows == 0 {
        28.
    } else {
        performance_rows as f32 * PERFORMANCE_ROW_HEIGHT
            + performance_rows.saturating_sub(1) as f32 * 4.
            + 22.
    };
    let content_height = macro_height + PERFORM_SECTION_SPACING + performance_height + 8.;
    let panel = LogicalRect::new(
        8.,
        FACTORY_CHROME_HEIGHT + PERFORM_SECTION_SPACING,
        panel_width,
        (surface_height - PERFORM_SECTION_SPACING).max(1.),
    );
    let content_origin = LogicalPoint::new(panel.x + 8., panel.y + 28.);
    let visible_content_height = (panel.bottom() - content_origin.y - 6.).max(1.);
    Some(PerformSectionGeometry {
        panel,
        content_origin,
        content_width,
        macro_height,
        content_height,
        visible_content_height,
    })
}

#[derive(Clone, Copy, Debug)]
struct VoiceSectionGeometry {
    origin: LogicalPoint,
    width: f32,
    height: f32,
    content_origin: LogicalPoint,
    content_height: f32,
    visible_content_height: f32,
}

fn voice_integer_readout_bounds(bounds: LogicalRect) -> LogicalRect {
    let body = LogicalRect::new(
        bounds.x + 5.,
        bounds.y + 20.,
        bounds.width - 10.,
        bounds.height - 28.,
    );
    let zone_height = body.height / 3.;
    LogicalRect::new(
        body.x + 2.,
        body.y + zone_height,
        (body.width - 4.).max(1.),
        zone_height.max(1.),
    )
}

fn voice_section_geometry(logical_width: f32, surface_height: f32) -> Option<VoiceSectionGeometry> {
    let width = (logical_width - VOICE_SECTION_SPACING * 2.).min(760.);
    if width < VOICE_SECTION_MINIMUM_WIDTH {
        return None;
    }
    let content_height = voice_section_required_height(width).ok()?;
    let available_content =
        (surface_height - VOICE_SECTION_TITLE_HEIGHT - VOICE_SECTION_SPACING * 2.).max(1.);
    let visible_content_height = content_height.min(available_content);
    let height = visible_content_height + VOICE_SECTION_TITLE_HEIGHT + VOICE_SECTION_SPACING;
    let origin = LogicalPoint::new(
        ((logical_width - width) * 0.5).max(VOICE_SECTION_SPACING),
        FACTORY_CHROME_HEIGHT + VOICE_SECTION_SPACING * 0.5,
    );
    Some(VoiceSectionGeometry {
        origin,
        width,
        height,
        content_origin: LogicalPoint::new(origin.x, origin.y + VOICE_SECTION_TITLE_HEIGHT),
        content_height,
        visible_content_height,
    })
}

#[derive(Clone, Copy, Debug)]
struct AuditionSectionGeometry {
    origin: LogicalPoint,
    width: f32,
    height: f32,
    content_origin: LogicalPoint,
    content_height: f32,
    visible_content_height: f32,
}

fn audition_section_geometry(
    logical_width: f32,
    surface_height: f32,
) -> Option<AuditionSectionGeometry> {
    let width = (logical_width - AUDITION_SECTION_SPACING * 2.).min(AUDITION_MAX_CONTENT_WIDTH);
    if width < 280. {
        return None;
    }
    let touch_height = audition_touch_required_height(width).ok()?;
    let keybed_height = keybed_required_height(width, 4).ok()?;
    let content_height =
        touch_height + AUDITION_SECTION_SPACING + KEYBED_SUBSECTION_TITLE_HEIGHT + keybed_height;
    let available_content =
        (surface_height - AUDITION_SECTION_TITLE_HEIGHT - AUDITION_SECTION_SPACING * 2.).max(1.);
    let visible_content_height = content_height.min(available_content);
    let height = visible_content_height + AUDITION_SECTION_TITLE_HEIGHT + AUDITION_SECTION_SPACING;
    let origin = LogicalPoint::new(
        ((logical_width - width) * 0.5).max(AUDITION_SECTION_SPACING),
        FACTORY_CHROME_HEIGHT + AUDITION_SECTION_SPACING * 0.5,
    );
    Some(AuditionSectionGeometry {
        origin,
        width,
        height,
        content_origin: LogicalPoint::new(origin.x, origin.y + AUDITION_SECTION_TITLE_HEIGHT),
        content_height,
        visible_content_height,
    })
}

fn output_peak_geometry(
    logical_width: f32,
    surface_height: f32,
) -> Option<(LogicalPoint, f32, f32)> {
    let width = (logical_width - PEAK_SECTION_SPACING * 2.).min(720.);
    if width < PEAK_INDICATOR_MINIMUM_WIDTH {
        return None;
    }
    let height = peak_indicator_required_height(width < PEAK_INDICATOR_COMPACT_WIDTH);
    if surface_height < height + PEAK_SECTION_SPACING {
        return None;
    }
    Some((
        LogicalPoint::new(
            ((logical_width - width) * 0.5).max(PEAK_SECTION_SPACING),
            FACTORY_CHROME_HEIGHT + PEAK_SECTION_SPACING * 0.5,
        ),
        width,
        height,
    ))
}

fn peak_status_color(status: PeakIndicatorStatus) -> u32 {
    match status {
        PeakIndicatorStatus::Unavailable => 0x0072_7f89,
        PeakIndicatorStatus::WithinFullScale => 0x0075_c7aa,
        PeakIndicatorStatus::AtFullScale => 0x00d7_a24a,
        PeakIndicatorStatus::OverFullScale => 0x00e0_6155,
    }
}

fn output_peak_host_status_text(status: PeakIndicatorStatus, shared_status_text: &str) -> String {
    if status == PeakIndicatorStatus::Unavailable {
        "sample peak · true peak unavailable · measurement unavailable".into()
    } else {
        format!("sample peak · true peak unavailable · {shared_status_text}")
    }
}

fn event_drop_status_text(snapshot: EventDropSnapshot) -> String {
    format!(
        "host input {} · adapter queue {} · live queue {} · total {}",
        snapshot.host_input, snapshot.adapter_queue, snapshot.live_queue, snapshot.total
    )
}

fn clipping_hold_color(state: ClippingHoldState) -> u32 {
    match state {
        ClippingHoldState::Unavailable => 0x0072_7f89,
        ClippingHoldState::Idle => 0x0075_c7aa,
        ClippingHoldState::Clipping => 0x00e0_6155,
    }
}

#[derive(Clone, Copy)]
struct PeakSectionPaintInput {
    origin: LogicalPoint,
    width: f32,
    height: f32,
    focused: bool,
    scale: f32,
}

#[derive(Clone, Copy)]
struct EnvSectionPaintInput {
    origin: LogicalPoint,
    width: f32,
    height: f32,
    selection: usize,
    focused: bool,
    focused_control: usize,
    gesture_control: Option<usize>,
    scale: f32,
}

struct EnvSectionHitTargets<'a> {
    hit_regions: &'a mut [Option<RotaryControlLayout>; ENV_CONTINUOUS_SURFACE_COUNT],
    retrigger_bounds: &'a mut LogicalRect,
    selector_bounds: &'a mut [LogicalRect; ENV_TARGET_SURFACE_COUNT],
    reset_bounds: &'a mut LogicalRect,
    reset_enabled: &'a mut bool,
}

#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct FilterTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) selection: usize,
    pub(crate) cutoff_centers: Vec<LogicalPoint>,
    pub(crate) cutoff_readout_centers: Vec<LogicalPoint>,
    pub(crate) resonance_centers: Vec<LogicalPoint>,
    pub(crate) preview_bounds: Vec<LogicalRect>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) selector_centers: Vec<LogicalPoint>,
    pub(crate) frequency_inspections: Vec<FrequencyInspectionView>,
    pub(crate) pair_interval: Option<FilterPairIntervalView>,
    pub(crate) pair_interval_bounds: LogicalRect,
    pub(crate) linked_transpose: Option<FilterLinkedTransposeView>,
    pub(crate) linked_transpose_bounds: LogicalRect,
    pub(crate) frequency_rulers: Vec<FilterFrequencyRulerView>,
    pub(crate) frequency_ruler_bounds: Vec<LogicalRect>,
}

#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct OscillatorTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) selection: usize,
    pub(crate) position_centers: Vec<LogicalPoint>,
    pub(crate) level_centers: Vec<LogicalPoint>,
    pub(crate) local_centers: Vec<LogicalPoint>,
    pub(crate) local_readout_centers: Vec<LogicalPoint>,
    pub(crate) integer_centers: Vec<LogicalPoint>,
    pub(crate) integer_bounds: Vec<LogicalRect>,
    pub(crate) preview_bounds: Vec<LogicalRect>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) selector_centers: Vec<LogicalPoint>,
}

#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct LfoTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) selection: usize,
    pub(crate) panel_bounds: LogicalRect,
    pub(crate) content_height: f32,
    pub(crate) scroll: f32,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) increment_centers: Vec<LogicalPoint>,
    pub(crate) increment_views: Vec<LfoRateIncrementView>,
    pub(crate) sync_divisions: Option<LfoSyncDivisionOrderView>,
    pub(crate) sync_free_centers: Vec<LogicalPoint>,
    pub(crate) sync_free_bounds: [LogicalRect; LFO_SYNC_FREE_LANES],
    pub(crate) sync_free_views: [Option<LfoSyncToFreeConversionView>; LFO_SYNC_FREE_LANES],
    pub(crate) sync_free_capture_text: String,
    pub(crate) sync_free_capture_error: Option<String>,
    pub(crate) sync_free_capture_enabled: bool,
    pub(crate) sync_free_preview: Option<LfoSyncToFreeConversion>,
    pub(crate) rate_display: Option<LfoRateDisplayView>,
    pub(crate) scalar_centers: Vec<LogicalPoint>,
    pub(crate) scalar_readout_centers: Vec<LogicalPoint>,
    pub(crate) integer_center: Option<LogicalPoint>,
    pub(crate) integer_bounds: LogicalRect,
    pub(crate) selector_centers: Vec<LogicalPoint>,
}

#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) struct MatrixTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) modulation_section_lfo: bool,
    pub(crate) section_selector_centers: Vec<LogicalPoint>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) scalar_centers: Vec<LogicalPoint>,
    pub(crate) remove_centers: Vec<LogicalPoint>,
    pub(crate) inspection_jump_centers: Vec<LogicalPoint>,
    pub(crate) add_center: Option<LogicalPoint>,
    pub(crate) sync_ratio: Option<LfoSyncRatioView>,
    pub(crate) sync_ratio_bounds: LogicalRect,
    pub(crate) sync_phase_pair: Option<LfoSyncPhasePairView>,
    pub(crate) sync_phase_bounds: LogicalRect,
    pub(crate) viewport_bounds: LogicalRect,
    pub(crate) scroll: f32,
    pub(crate) content_height: f32,
}

#[cfg(test)]
pub(crate) struct PerformTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) macro_hit_centers: Vec<Option<LogicalPoint>>,
    pub(crate) macro_readout_centers: Vec<Option<LogicalPoint>>,
    pub(crate) performance_row_centers: Vec<LogicalPoint>,
    pub(crate) performance_slider_centers: Vec<LogicalPoint>,
    pub(crate) performance_exact_centers: Vec<LogicalPoint>,
    pub(crate) viewport_bounds: LogicalRect,
    pub(crate) scroll: f32,
    pub(crate) content_height: f32,
}

#[cfg(test)]
pub(crate) struct AuditionTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) control_centers: Vec<LogicalPoint>,
    pub(crate) control_bounds: Vec<LogicalRect>,
    pub(crate) keybed_control_centers: Vec<LogicalPoint>,
    pub(crate) keybed_white_key_centers: Vec<LogicalPoint>,
    pub(crate) keybed_white_key_bounds: Vec<LogicalRect>,
    pub(crate) keybed_black_key_centers: Vec<LogicalPoint>,
    pub(crate) viewport_bounds: LogicalRect,
    pub(crate) scroll: f32,
    pub(crate) content_height: f32,
}

#[cfg(test)]
pub(crate) struct VoiceTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) scalar_centers: Vec<LogicalPoint>,
    pub(crate) integer_center: Option<LogicalPoint>,
    pub(crate) integer_bounds: LogicalRect,
    pub(crate) exact_readout_bounds: LogicalRect,
    pub(crate) viewport_bounds: LogicalRect,
    pub(crate) content_height: f32,
    pub(crate) scroll: f32,
}

#[cfg(test)]
pub(crate) struct OutputPeakTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) reset_center: LogicalPoint,
    pub(crate) reset_bounds: LogicalRect,
}

#[cfg(test)]
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
type PatchDiffTestSnapshot = (bool, usize, usize, usize, Vec<String>, String, String);

impl EditorView {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        scalar: Arc<Mutex<HeadlessScalarAdapter>>,
        host_tempo_bits: Arc<AtomicU64>,
        host_transport_state: Arc<AtomicU64>,
        host_project_tick: Arc<AtomicI64>,
        host_project_tick_state: Arc<AtomicU64>,
        host_tempo_revision: Arc<AtomicU64>,
        event_drop_telemetry: Arc<EventDropTelemetry>,
        output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
        output_peak_revision: Arc<AtomicU64>,
        state_diagnostic: Arc<Mutex<Option<String>>>,
        state_diagnostic_revision: Arc<AtomicU64>,
        audition_router: Arc<AuditionRouter>,
    ) -> Self {
        Self {
            scalar,
            host_tempo_bits,
            host_transport_state,
            host_project_tick,
            host_project_tick_state,
            host_tempo_revision,
            event_drop_telemetry,
            output_peak_meter,
            output_peak_revision,
            state_diagnostic,
            state_diagnostic_revision,
            audition_router,
            ui_thread: std::thread::current().id(),
            state: Mutex::new(EditorViewState {
                attached: false,
                consumed_arrow_keys: [None; 4],
                escape_key_consumed: false,
                browser_key_consumed: None,
                exact_key_consumed: None,
                reset_key_consumed: None,
                env_button_key_consumed: None,
                parent: 0,
                #[cfg(windows)]
                native_event_liveness: Rc::new(()),
                native: None,
                #[cfg(test)]
                paint_probe: None,
                frame: None,
                run_loop: None,
                event_handler: 0,
                timer_handler: 0,
                event_registered: false,
                timer_registered: false,
                focused: false,
                focused_control: Self::osc1_index(),
                hit_regions: std::array::from_fn(|_| None),
                env_hit_regions: std::array::from_fn(|_| None),
                env_retrigger_bounds: LogicalRect::new(0., 0., 0., 0.),
                env_selector_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                env_reset_bounds: LogicalRect::new(0., 0., 0., 0.),
                env_reset_enabled: false,
                env_selection: 1,
                filter_hit_regions: std::array::from_fn(|_| None),
                filter_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                filter_preview_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                filter_direct_enabled: [false; 2],
                filter_frequency_rulers: std::array::from_fn(|_| None),
                filter_frequency_ruler_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                filter_frequency_errors: std::array::from_fn(|_| None),
                filter_frequency_inspections: std::array::from_fn(|_| None),
                filter_pair_interval: None,
                filter_pair_interval_bounds: LogicalRect::new(0., 0., 0., 0.),
                filter_linked_transpose: None,
                filter_linked_transpose_bounds: LogicalRect::new(0., 0., 0., 0.),
                page: EditorPage::Play,
                filter_selection: 1,
                oscillator_selection: 1,
                filter_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                oscillator_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_peak_reset_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_peak_revision: 0,
                state_diagnostic_revision: 0,
                event_drop_revision: 0,
                peak_reset_key_consumed: None,
                audition_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                audition_touch: AuditionTouch::default(),
                keybed: Keybed::default(),
                keybed_slots: std::array::from_fn(|_| None),
                keybed_pointer_captured: false,
                keybed_pointer_last_y: None,
                keybed_pressure: None,
                keybed_physical_pressed: 0,
                keybed_error: None,
                audition_slots: std::array::from_fn(|_| None),
                audition_pointer_hold: None,
                audition_latched_hold: None,
                audition_touch_cancel_suppressed: false,
                audition_key_consumed: None,
                audition_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                keybed_control_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                keybed_frame: None,
                audition_status_bounds: LogicalRect::new(0., 0., 0., 0.),
                audition_viewport_bounds: LogicalRect::new(0., 0., 0., 0.),
                audition_content_height: 0.,
                audition_scroll: 0.,
                filter_selector_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                oscillator_hit_regions: std::array::from_fn(|_| None),
                oscillator_integer_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                oscillator_integer_last_click: None,
                oscillator_focus_sequence: [usize::MAX; OSCILLATOR_FOCUS_SURFACE_COUNT],
                oscillator_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                oscillator_preview_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                oscillator_selector_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                lfo_selection: 1,
                lfo_hit_regions: std::array::from_fn(|_| None),
                lfo_integer_bounds: LogicalRect::new(0., 0., 0., 0.),
                lfo_integer_last_click: None,
                lfo_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                lfo_choice_views: std::array::from_fn(|_| None),
                lfo_rate_increment_views: std::array::from_fn(|_| None),
                lfo_rate_display: None,
                lfo_sync_divisions: None,
                lfo_sync_free_previews: std::array::from_fn(|_| None),
                lfo_sync_free_host_replacements: [0; 4],
                lfo_sync_free_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                lfo_sync_free_views: std::array::from_fn(|_| None),
                lfo_sync_free_capture_text: String::new(),
                lfo_sync_free_capture_error: None,
                lfo_sync_free_capture_enabled: false,
                lfo_increment_key_consumed: None,
                lfo_sync_free_key_consumed: None,
                lfo_scalar_enabled: [true; LFO_SCALAR_LANES],
                lfo_focus_sequence: [usize::MAX; LFO_FOCUS_PER_SECTION],
                lfo_selector_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                lfo_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                lfo_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                lfo_content_height: 0.,
                lfo_scroll: 0.,
                modulation_section: ModulationSection::Lfo,
                mod_section_selector_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                matrix_hit_regions: std::array::from_fn(|_| None),
                matrix_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                matrix_choice_options: std::array::from_fn(|_| Vec::new()),
                matrix_remove_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                matrix_inspection_jump_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                matrix_add_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_add_slot: 0,
                matrix_sync_ratio: None,
                matrix_sync_ratio_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_sync_phase_pair: None,
                matrix_sync_phase_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_viewport_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_content_height: 0.,
                matrix_row_pitch: 0.,
                matrix_scroll: 0.,
                matrix_focus_sequence: [usize::MAX; MATRIX_FOCUS_SURFACE_COUNT],
                matrix_button_key_consumed: None,
                voice_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                voice_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                voice_choice_options: std::array::from_fn(|_| Vec::new()),
                voice_integer_bounds: LogicalRect::new(0., 0., 0., 0.),
                voice_integer_last_click: None,
                voice_lane_enabled: [true; VOICE_FOCUS_SURFACE_COUNT],
                voice_focus_sequence: [usize::MAX; VOICE_FOCUS_SURFACE_COUNT],
                voice_item_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                voice_viewport_bounds: LogicalRect::new(0., 0., 0., 0.),
                voice_content_height: 0.,
                voice_scroll: 0.,
                perform_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                macro_hit_regions: std::array::from_fn(|_| None),
                performance_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                performance_slider_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                performance_exact_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                performance_enabled: [false; PERFORMANCE_SURFACE_COUNT],
                performance_mapping_count: 0,
                perform_viewport_bounds: LogicalRect::new(0., 0., 0., 0.),
                perform_content_height: 0.,
                perform_scroll: 0.,
                perform_focus_sequence: [usize::MAX; PERFORM_FOCUS_SURFACE_COUNT],
                pointer_drag: None,
                pointer_grabbed: false,
                exact_entry: None,
                browser: PresetBrowser::new(),
                browser_open: false,
                browser_scroll: 0.,
                browser_cursor_scroll_pending: false,
                browser_search_focused: false,
                browser_bank_index: None,
                browser_bank_return_query: None,
                browser_replace_guard: None,
                browser_replace_confirmation: ReplacementConfirmation::new(),
                browser_button_bounds: LogicalRect::new(0., 0., 0., 0.),
                draft_compare: DraftCompare::new(),
                compare_entry_bounds: LogicalRect::new(0., 0., 0., 0.),
                compare_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                compare_restore_bounds: LogicalRect::new(0., 0., 0., 0.),
                compare_content_height: 0.,
                compare_scroll: 0.,
                compare_filter: String::new(),
                compare_filter_bounds: LogicalRect::new(0., 0., 0., 0.),
                compare_row_hits: Vec::new(),
                browser_search_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_clear_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_bank_previous_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_bank_next_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_replace_confirm_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_replace_cancel_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_list_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_content_height: 0.,
                browser_row_hits: Vec::new(),
                last_visual_revisions: [0; SCALAR_SURFACE_COUNT],
                last_visual_values: [f64::NAN; SCALAR_SURFACE_COUNT],
                last_visual_structural_sequence: 0,
                last_visual_host_tempo_revision: 0,
                size: default_rect(),
                scale_factor: FALLBACK_SCALE_FACTOR,
                view: 0,
            }),
        }
    }

    fn host_tempo_context(&self) -> Option<f64> {
        let bits = self.host_tempo_bits.load(SeqCst);
        if bits == 0 {
            return None;
        }
        let bpm = f64::from_bits(bits);
        if !bpm.is_finite() {
            return None;
        }
        Some(bpm)
    }

    fn host_transport_context(&self) -> LfoTransportState {
        match self.host_transport_state.load(SeqCst) {
            2 => LfoTransportState::Playing,
            1 => LfoTransportState::Stopped,
            _ => LfoTransportState::Unavailable,
        }
    }

    fn host_project_tick_context(&self) -> Option<i64> {
        (self.host_project_tick_state.load(SeqCst) == HOST_PROJECT_TICK_VALID)
            .then(|| self.host_project_tick.load(SeqCst))
    }

    fn host_lfo_sync_phase_pair_overview(
        &self,
        draft: &Draft,
        width: f32,
    ) -> Option<LfoSyncPhasePairView> {
        if self.host_tempo_bits.load(SeqCst) == HOST_TEMPO_INVALID_SUPPLIED_BITS {
            return None;
        }
        let project_tick = self.host_project_tick_context()?;
        let bpm = self.host_tempo_context();
        let bounds = LogicalRect::new(0., 0., width, MATRIX_SYNC_PHASE_HEIGHT);
        let mut fallback = None;
        for (lfo_a, lfo_b) in [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)] {
            if let Ok(view) = lfo_sync_phase_pair_view(draft, lfo_a, lfo_b, project_tick, bpm, bounds)
            {
                if view.state == LfoSyncPhasePairState::Available {
                    return Some(view);
                }
                if fallback.is_none() {
                    fallback = Some(view);
                }
            }
        }
        fallback
    }

    fn host_lfo_sync_ratio_overview(&self, draft: &Draft, width: f32) -> Option<LfoSyncRatioView> {
        if self.host_tempo_bits.load(SeqCst) == HOST_TEMPO_INVALID_SUPPLIED_BITS {
            return None;
        }
        let bpm = self.host_tempo_context();
        let bounds = LogicalRect::new(0., 0., width, MATRIX_SYNC_RATIO_HEIGHT);
        let mut fallback = None;
        for (lfo_a, lfo_b) in [(1, 2), (1, 3), (1, 4), (2, 3), (2, 4), (3, 4)] {
            if let Ok(view) = lfo_sync_ratio_view(draft, lfo_a, lfo_b, bpm, bounds) {
                if view.state == LfoSyncRatioState::Available {
                    return Some(view);
                }
                if fallback.is_none() {
                    fallback = Some(view);
                }
            }
        }
        fallback
    }

    fn host_tempo_lfo_section_view(
        &self,
        draft: &Draft,
        number: usize,
        width: f32,
        height: f32,
    ) -> Result<LfoSectionView, String> {
        let transport_state = self.host_transport_context();
        if let Some(bpm) = self.host_tempo_context() {
            return lfo_section_view(
                draft,
                number,
                width,
                height,
                LfoRateContext::new(bpm, transport_state)?,
            );
        }
        let mut view = lfo_section_view(draft, number, width, height, LfoRateContext::default())?;
        lfo_section_tempo_unavailable(&mut view, transport_state)?;
        Ok(view)
    }

    pub(crate) fn set_view_ptr(&self, view: *mut IPlugView) {
        self.state.lock().unwrap().view = view as usize;
    }

    fn on_ui_thread(&self) -> bool {
        #[cfg(all(target_os = "macos", not(test)))]
        if !NativeWindow::runtime_available() {
            return false;
        }
        std::thread::current().id() == self.ui_thread
    }

    fn ui_thread_error(&self) -> bool {
        !self.on_ui_thread()
    }

    pub(crate) fn begin_scalar(&self, key: &str) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().begin(key)
    }

    fn scalar_control_key(&self, index: usize) -> Option<String> {
        if index < SCALAR_SURFACE_COUNT {
            Some(DESCRIPTORS[index].key.into())
        } else if (ENV_CONTROL_OFFSET..=ENV_RETRIGGER_CONTROL).contains(&index) {
            let selection = self.state.lock().unwrap().env_selection;
            envelope_lane_key(selection, index - ENV_CONTROL_OFFSET)
        } else if (FILTER_CONTROL_OFFSET..FILTER_CONTROL_OFFSET + FILTER_LOCAL_SURFACE_COUNT)
            .contains(&index)
        {
            Some(FILTER_LOCAL_KEYS[index - FILTER_CONTROL_OFFSET].into())
        } else if filter_frequency_ruler_control_parts(index).is_some() {
            None
        } else if (OSC_CONTROL_OFFSET..OSC_CONTROL_OFFSET + OSC_LOCAL_SURFACE_COUNT)
            .contains(&index)
        {
            Some(OSCILLATOR_LOCAL_KEYS[index - OSC_CONTROL_OFFSET].into())
        } else if index < LFO_CONTROL_OFFSET + LFO_LOCAL_SURFACE_COUNT {
            Some(LFO_LOCAL_KEYS[index - LFO_CONTROL_OFFSET].into())
        } else if let Some((slot, 3)) = matrix_control_parts(index) {
            Some(format!("matrix.{slot}.depth"))
        } else if let Some((_, local_index)) = voice_control_parts(index) {
            Some(VOICE_LOCAL_KEYS[local_index].into())
        } else {
            macro_control_parts(index).map(|macro_index| MACRO_KEYS[macro_index].into())
        }
    }

    fn performance_target_host_backed(&self, mapping: usize) -> bool {
        let mut scalar = self.scalar.lock().unwrap();
        scalar
            .performance_mapping_views()
            .and_then(|views| views.get(mapping).cloned())
            .and_then(|view| full_span_host_performance_key(&view))
            .is_some()
    }

    fn begin_scalar_index(&self, index: usize) -> tresult {
        if let Some(mapping) = performance_control_parts(index) {
            if self.ui_thread_error() {
                return kResultFalse;
            }
            let mut scalar = self.scalar.lock().unwrap();
            let host_key = scalar
                .performance_mapping_views()
                .and_then(|views| views.get(mapping).cloned())
                .and_then(|view| full_span_host_performance_key(&view));
            return if let Some(key) = host_key {
                scalar.begin(key)
            } else {
                scalar.begin_performance_mapping(mapping)
            };
        }
        let Some(key) = self.scalar_control_key(index) else {
            return kInvalidArgument;
        };
        if let Some((item, _)) = voice_control_parts(index) {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Voice || !state.voice_lane_enabled[item] {
                return kResultFalse;
            }
        }
        self.begin_scalar(&key)
    }

    #[cfg(test)]
    pub(crate) fn begin_osc1_pos(&self) -> tresult {
        self.begin_scalar_index(Self::osc1_index())
    }

    #[cfg(test)]
    pub(crate) fn change_scalar(&self, value: f64) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().change_position(value)
    }

    fn finish_gesture(&self, cancel: bool, close: bool) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        let mut scalar = self.scalar.lock().unwrap();
        if close {
            scalar.close_without_writeback()
        } else if cancel {
            scalar.cancel()
        } else {
            scalar.commit()
        }
    }

    #[cfg(test)]
    pub(crate) fn change_plain_scalar(&self, plain: f64) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().change_plain(plain)
    }

    #[cfg(test)]
    pub(crate) fn type_scalar(&self, text: &str) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().type_text(text)
    }

    #[cfg(test)]
    pub(crate) fn step_active_scalar(&self, units: f64, fine: bool) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().step_with_fine(units, fine)
    }

    pub(crate) fn reset_scalar(&self) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        self.scalar.lock().unwrap().reset()
    }

    #[cfg(test)]
    pub(crate) fn change_osc1_pos(&self, value: f64) -> tresult {
        self.change_scalar(value)
    }

    pub(crate) fn commit_scalar(&self) -> tresult {
        self.finish_gesture(false, false)
    }

    #[cfg(test)]
    pub(crate) fn cancel_scalar(&self) -> tresult {
        self.finish_gesture(true, false)
    }

    #[cfg(test)]
    pub(crate) fn commit_osc1_pos(&self) -> tresult {
        self.commit_scalar()
    }

    fn exact_opening_text(snapshot: &ScalarSnapshot) -> String {
        let Some(plain) = snapshot.control().plain() else {
            return snapshot.control().readout();
        };
        let mut text = format!("{plain:.6}");
        if text.contains('.') {
            while text.ends_with('0') {
                text.pop();
            }
            if text.ends_with('.') {
                text.pop();
            }
        }
        if text == "-0" { "0".into() } else { text }
    }

    fn exact_entry_active(&self) -> bool {
        self.state.lock().unwrap().exact_entry.is_some()
    }

    fn exact_entry_contains(&self, point: LogicalPoint) -> bool {
        let state = self.state.lock().unwrap();
        let Some(entry) = state.exact_entry.as_ref() else {
            return false;
        };
        let control = entry.control_index;
        drop(state);
        self.exact_bounds_for_control(control)
            .is_some_and(|bounds| bounds.contains(point))
    }

    fn exact_lfo_control_visible(control_index: usize, state: &EditorViewState) -> bool {
        if state.page != EditorPage::Modulation || state.lfo_panel_bounds.width <= 0. {
            return false;
        }
        let Some((lfo_index, lane)) = lfo_control_parts(control_index) else {
            return false;
        };
        if lfo_index + 1 != state.lfo_selection
            || !(LFO_CHOICE_LANES..LFO_CHOICE_LANES + LFO_CONTINUOUS_SCALAR_LANES).contains(&lane)
        {
            return false;
        }
        state.lfo_scalar_enabled[lane - LFO_CHOICE_LANES]
    }

    fn sync_fit_control_visible(control_index: usize, state: &EditorViewState) -> bool {
        if state.page != EditorPage::Modulation || state.lfo_panel_bounds.width <= 0. {
            return false;
        }
        let Some((lfo_index, lane)) = lfo_control_parts(control_index) else {
            return false;
        };
        lane == 1
            && lfo_index + 1 == state.lfo_selection
            && state.lfo_rate_display.as_ref().is_some_and(|display| {
                display.kind == LfoRateDisplayKind::FixedDivision
            })
    }

    fn exact_control_visible(
        control_index: usize,
        page: EditorPage,
        performance_enabled: [bool; PERFORMANCE_SURFACE_COUNT],
    ) -> bool {
        if page == EditorPage::Voice {
            control_index == voice_item_control_index(1)
                || control_index == voice_item_control_index(3)
        } else if page == EditorPage::Perform {
            macro_control_parts(control_index).is_some()
                || performance_control_parts(control_index)
                    .is_some_and(|index| performance_enabled.get(index).copied().unwrap_or(false))
        } else {
            control_index < SCALAR_SURFACE_COUNT
                || (ENV_CONTROL_OFFSET..ENV_CONTROL_OFFSET + ENV_CONTINUOUS_SURFACE_COUNT)
                    .contains(&control_index)
                || (page == EditorPage::Oscillators
                    && oscillator_continuous_hit_slot(control_index).is_some())
        }
    }

    fn exact_bounds_for_control(&self, control_index: usize) -> Option<LogicalRect> {
        let state = self.state.lock().unwrap();
        if control_index < SCALAR_SURFACE_COUNT {
            return state
                .hit_regions
                .get(control_index)
                .and_then(Option::as_ref)
                .map(|layout| layout.readout_rect);
        }
        if (ENV_CONTROL_OFFSET..ENV_CONTROL_OFFSET + ENV_CONTINUOUS_SURFACE_COUNT)
            .contains(&control_index)
            && state.page == EditorPage::Play
        {
            return state.env_hit_regions[control_index - ENV_CONTROL_OFFSET]
                .as_ref()
                .map(|layout| layout.readout_rect);
        }
        if state.page == EditorPage::Oscillators
            && let Some(slot) = oscillator_continuous_hit_slot(control_index)
        {
            return state.oscillator_hit_regions[slot]
                .as_ref()
                .map(|layout| layout.readout_rect);
        }
        if Self::sync_fit_control_visible(control_index, &state) {
            return Some(state.lfo_choice_bounds[1]);
        }
        if Self::exact_lfo_control_visible(control_index, &state)
            && let Some((_, lane)) = lfo_control_parts(control_index)
        {
            return state.lfo_hit_regions[lane - LFO_CHOICE_LANES]
                .as_ref()
                .map(|layout| layout.readout_rect);
        }
        if let Some(index) = macro_control_parts(control_index)
            && state.page == EditorPage::Perform
        {
            return state.macro_hit_regions[index]
                .as_ref()
                .map(|layout| layout.readout_rect);
        }
        if let Some(index) = performance_control_parts(control_index)
            && state.page == EditorPage::Perform
            && state.performance_exact_bounds[index].width > 0.
        {
            return Some(state.performance_exact_bounds[index]);
        }
        if voice_control_parts(control_index).is_some_and(|(item, _)| item == 1)
            && state.page == EditorPage::Voice
            && state.voice_integer_bounds.width > 0.
        {
            return Some(voice_integer_readout_bounds(state.voice_integer_bounds));
        }
        None
    }

    fn exact_activation_control_at(&self, point: LogicalPoint) -> Option<usize> {
        let state = self.state.lock().unwrap();
        if let Some(control) = state
            .hit_regions
            .iter()
            .enumerate()
            .position(|(index, layout)| {
                layout.as_ref().is_some_and(|layout| {
                    rotary_control_hit(layout, point)
                        && layout.readout_rect.contains(point)
                        && (state.page != EditorPage::Voice
                            || index != voice_item_control_index(3)
                            || state.voice_viewport_bounds.contains(point))
                })
            })
        {
            return Self::exact_control_visible(control, state.page, state.performance_enabled)
                .then_some(control);
        }
        if state.page == EditorPage::Play
            && let Some(index) = state.env_hit_regions.iter().position(|layout| {
                layout.as_ref().is_some_and(|layout| {
                    rotary_control_hit(layout, point) && layout.readout_rect.contains(point)
                })
            })
        {
            return Some(ENV_CONTROL_OFFSET + index);
        }
        if state.page == EditorPage::Oscillators
            && let Some((slot, _)) = state.oscillator_hit_regions.iter().enumerate().find(
                |(_, layout)| {
                    layout.as_ref().is_some_and(|layout| {
                        rotary_control_hit(layout, point) && layout.readout_rect.contains(point)
                    })
                },
            )
        {
            return Some(oscillator_hit_control_index(slot));
        }
        if state.page == EditorPage::Modulation && state.lfo_panel_bounds.contains(point) {
            let sync_control = lfo_choice_control_index(state.lfo_selection - 1, 1);
            if state.lfo_choice_bounds[1].width > 0.
                && state.lfo_choice_bounds[1].contains(point)
                && Self::sync_fit_control_visible(sync_control, &state)
            {
                return Some(sync_control);
            }
            if let Some((lane, _)) = state.lfo_hit_regions.iter().enumerate().find(
                |(lane, layout)| {
                    state.lfo_scalar_enabled[*lane]
                        && layout.as_ref().is_some_and(|layout| {
                            rotary_control_hit(layout, point) && layout.readout_rect.contains(point)
                        })
                },
            ) {
                let control = lfo_scalar_control_index(state.lfo_selection - 1, lane);
                return Self::exact_lfo_control_visible(control, &state).then_some(control);
            }
        }
        if state.page == EditorPage::Perform && state.perform_viewport_bounds.contains(point) {
            if let Some(index) = state.macro_hit_regions.iter().position(|layout| {
                layout.as_ref().is_some_and(|layout| {
                    rotary_control_hit(layout, point) && layout.readout_rect.contains(point)
                })
            }) {
                return Some(macro_control_index(index));
            }
            if let Some(index) = state
                .performance_exact_bounds
                .iter()
                .enumerate()
                .take(state.performance_mapping_count)
                .find(|(index, bounds)| {
                    state.performance_enabled[*index] && bounds.width > 0. && bounds.contains(point)
                })
                .map(|(index, _)| index)
            {
                return Some(performance_control_index(index));
            }
        }
        if state.page == EditorPage::Voice
            && state.voice_integer_bounds.width > 0.
            && state.voice_viewport_bounds.contains(point)
            && voice_integer_readout_bounds(state.voice_integer_bounds).contains(point)
        {
            return Some(voice_item_control_index(1));
        }
        None
    }

    fn open_exact_entry(&self, control_index: usize) -> bool {
        if control_index >= SCALAR_SURFACE_COUNT
            && self.exact_bounds_for_control(control_index).is_none()
        {
            return false;
        }
        {
            let state = self.state.lock().unwrap();
            if let Some((item, _)) = voice_control_parts(control_index)
                && (state.page != EditorPage::Voice || !state.voice_lane_enabled[item])
            {
                return false;
            }
            if state
                .exact_entry
                .as_ref()
                .is_some_and(|entry| entry.control_index == control_index)
            {
                return true;
            }
        }
        let sync_fit_control = {
            let state = self.state.lock().unwrap();
            Self::sync_fit_control_visible(control_index, &state)
        };
        if self.exact_entry_active() {
            self.cancel_exact_entry();
        }
        if sync_fit_control {
            let structural_sequence = self.scalar.lock().unwrap().structural_sequence();
            let lfo = {
                let state = self.state.lock().unwrap();
                state.lfo_selection
            };
            {
                let mut state = self.state.lock().unwrap();
                state.focused_control = control_index;
                state.exact_entry = Some(ExactEntryState {
                    control_index,
                    structural_sequence,
                    cursor: 0,
                    text: String::new(),
                    opened: String::new(),
                    error: None,
                    sync_fit: Some(SyncFitEntryState {
                        lfo,
                        query: None,
                        pair_query: None,
                        pair_request: None,
                        pair_span_query: None,
                        pair_span_selected: None,
                        pair_tempo_bits: None,
                        selected: None,
                    }),
                });
            }
            self.refresh_visual();
            self.sync_browser_keyboard_focus();
            return true;
        }
        let key = self.scalar_control_key(control_index);
        if key.is_none() && performance_control_parts(control_index).is_none() {
            return false;
        }
        let opening = {
            let mut scalar = self.scalar.lock().unwrap();
            if let Some(mapping) = performance_control_parts(control_index) {
                scalar
                    .performance_mapping_views()
                    .and_then(|views| views.get(mapping).map(|view| view.value_text.clone()))
            } else {
                scalar
                    .key_scalar_snapshot(key.as_deref().unwrap_or(""))
                    .map(|(snapshot, _)| Self::exact_opening_text(&snapshot))
            }
        };
        let Some(opening) = opening else {
            return false;
        };
        let structural_sequence = self.scalar.lock().unwrap().structural_sequence();
        if self.begin_scalar_index(control_index) != kResultOk {
            return false;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.focused_control = control_index;
            state.exact_entry = Some(ExactEntryState {
                control_index,
                structural_sequence,
                cursor: opening.len(),
                text: opening.clone(),
                opened: opening,
                error: None,
                sync_fit: None,
            });
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        true
    }

    fn cancel_exact_entry(&self) -> bool {
        let (had_entry, sync_fit_entry) = {
            let mut state = self.state.lock().unwrap();
            let entry = state.exact_entry.take();
            (entry.is_some(), entry.is_some_and(|entry| entry.sync_fit.is_some()))
        };
        if !had_entry {
            return false;
        }
        if !sync_fit_entry {
            let _ = self.finish_gesture(true, false);
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        true
    }

    fn exact_parse_error(&self, control_index: usize, text: &str) -> Option<String> {
        if let Some(mapping) = performance_control_parts(control_index)
            && !self.performance_target_host_backed(mapping)
        {
            return self
                .scalar
                .lock()
                .unwrap()
                .performance_mapping_parse_error(mapping, text);
        }
        let key = self.scalar_control_key(control_index)?;
        let descriptor = V1::get(&key)?;
        parse(descriptor, text).err()
    }

    fn parse_sync_fit_positive_integer(text: &str, label: &str) -> Result<u64, String> {
        let trimmed = text.trim();
        if trimmed.is_empty()
            || !trimmed.bytes().all(|byte| byte.is_ascii_digit())
            || trimmed.len() > 20
        {
            return Err(format!("sync fit {label} must be a positive integer"));
        }
        let value = trimmed
            .parse::<u64>()
            .map_err(|_| format!("sync fit {label} must be a positive integer"))?;
        if value == 0 {
            return Err(format!("sync fit {label} must be positive"));
        }
        Ok(value)
    }

    fn parse_sync_fit_span_text(span: &str) -> Result<(u64, u64), String> {
        if span.split('/').count() > 2 {
            return Err("sync fit beat span must be an integer or exact numerator/denominator".into());
        }
        let mut span_parts = span.split('/');
        let numerator = Self::parse_sync_fit_positive_integer(
            span_parts.next().unwrap_or_default(),
            "beat-span numerator",
        )?;
        let denominator = span_parts
            .next()
            .map(|part| Self::parse_sync_fit_positive_integer(part, "beat-span denominator"))
            .transpose()?
            .unwrap_or(1);
        if span.trim().is_empty() {
            return Err("sync fit beat span must be positive".into());
        }
        Ok((numerator, denominator))
    }

    fn parse_sync_fit_entry_text(text: &str) -> Result<(u64, u64, u64), String> {
        let trimmed = text.trim();
        let Some((cycles, span)) = trimmed.split_once(" in ") else {
            return Err("use '<cycles> in <beats>', for example '4 in 1' or '3 in 1/2'".into());
        };
        let cycles = Self::parse_sync_fit_positive_integer(cycles, "cycle count")?;
        let (numerator, denominator) = Self::parse_sync_fit_span_text(span)?;
        Ok((cycles, numerator, denominator))
    }

    fn parse_sync_fit_pair_lfo(text: &str) -> Result<usize, String> {
        let Some(number) = text
            .strip_prefix('l')
            .or_else(|| text.strip_prefix('L'))
            .and_then(|suffix| suffix.parse::<usize>().ok())
        else {
            return Err("sync pair LFO names must be l1 through l4".into());
        };
        if !(1..=4).contains(&number) {
            return Err("sync pair LFO names must be l1 through l4".into());
        }
        Ok(number)
    }

    /// Parse the host-owned paired syntax `l1 4 + l2 8 in 1`. The plus token
    /// may be omitted (`l1 4 l2 8 in 1`); explicit LFO names are required so
    /// activation cannot depend on ambiguous focus identity.
    fn parse_sync_fit_pair_entry_text(
        text: &str,
    ) -> Result<Option<LfoSyncFitPairRequest>, String> {
        let trimmed = text.trim();
        let lower = trimmed.to_ascii_lowercase();
        if !(lower.starts_with('l') || trimmed.contains('+')) {
            return Ok(None);
        }
        let tokens = trimmed.split_whitespace().collect::<Vec<_>>();
        let (lfo_a_text, cycles_a_text, lfo_b_text, cycles_b_text, in_text, span_text) =
            match tokens.as_slice() {
                [a, cycles_a, "+", b, cycles_b, in_text, span] => {
                    (*a, *cycles_a, *b, *cycles_b, *in_text, *span)
                }
                [a, cycles_a, b, cycles_b, in_text, span] => {
                    (*a, *cycles_a, *b, *cycles_b, *in_text, *span)
                }
                _ => {
                    return Err(
                        "use '<lfo> <cycles> + <lfo> <cycles> in <beats>', for example 'l1 4 + l2 8 in 1'"
                            .into(),
                    )
                }
            };
        if !in_text.eq_ignore_ascii_case("in") {
            return Err(
                "use '<lfo> <cycles> + <lfo> <cycles> in <beats>', for example 'l1 4 + l2 8 in 1'"
                    .into(),
            );
        }
        let lfo_a = Self::parse_sync_fit_pair_lfo(lfo_a_text)?;
        let lfo_b = Self::parse_sync_fit_pair_lfo(lfo_b_text)?;
        let requested_cycles_a =
            Self::parse_sync_fit_positive_integer(cycles_a_text, "first cycle count")?;
        let requested_cycles_b =
            Self::parse_sync_fit_positive_integer(cycles_b_text, "second cycle count")?;
        let (span_beats_numerator, span_beats_denominator) =
            Self::parse_sync_fit_span_text(span_text)?;
        Ok(Some(LfoSyncFitPairRequest {
            lfo_a,
            requested_cycles_a,
            lfo_b,
            requested_cycles_b,
            span_beats_numerator,
            span_beats_denominator,
        }))
    }

    fn sync_fit_status_text(
        query: &LfoSyncFitView,
        selected: Option<LfoSyncFitDivisionRelation>,
    ) -> String {
        if let Some(exact) = query.exact.as_ref() {
            return format!("exact {} · Enter commits", exact.division);
        }
        let mut text = "no exact fit".to_owned();
        if let Some(shorter) = query.shorter_faster.as_ref() {
            text.push_str(&format!(
                " · faster {} ({} cycles)",
                shorter.division, shorter.cycles_in_span_text
            ));
        }
        if let Some(longer) = query.longer_slower.as_ref() {
            text.push_str(&format!(
                " · slower {} ({} cycles)",
                longer.division, longer.cycles_in_span_text
            ));
        }
        match selected {
            Some(LfoSyncFitDivisionRelation::ShorterFaster) => {
                text.push_str(" · selected faster · Enter commits")
            }
            Some(LfoSyncFitDivisionRelation::LongerSlower) => {
                text.push_str(" · selected slower · Enter commits")
            }
            _ => text.push_str(" · Up/Down selects · no write"),
        }
        text
    }

    fn sync_fit_pair_status_text(
        preview: &LfoSyncFitPairPreview,
        span_query: Option<&LfoSyncSpanPairView>,
        span_selected: Option<SyncFitPairSpanRelation>,
    ) -> String {
        if preview.state == LfoSyncFitPairState::ExactPair {
            return format!("{} · Enter commits", preview.text);
        }
        let mut text = "no exact pair · partial application refused".to_owned();
        let mut selected_span_available = false;
        if let Some(span) = span_query {
            match span.state {
                LfoSyncSpanPairState::UnavailableSpan => {
                    text.push_str(" · ");
                    text.push_str(&span.text);
                    match span_selected {
                        Some(SyncFitPairSpanRelation::Smaller) if span.smaller_span.is_some() => {
                            selected_span_available = true;
                            text.push_str(" · selected shorter span · Enter commits");
                        }
                        Some(SyncFitPairSpanRelation::Larger) if span.larger_span.is_some() => {
                            selected_span_available = true;
                            text.push_str(" · selected longer span · Enter commits");
                        }
                        _ => text.push_str(" · Up/Down selects span"),
                    }
                }
                LfoSyncSpanPairState::NoCommonSpan => {
                    text.push_str(" · no common exact span");
                }
                LfoSyncSpanPairState::ExactSpan => {
                    text.push_str(" · exact common span");
                }
            }
        }
        for (lfo, fit) in [
            (preview.lfo_a, &preview.first),
            (preview.lfo_b, &preview.second),
        ] {
            if let Some(exact) = fit.exact.as_ref() {
                text.push_str(&format!(" · L{lfo} exact {}", exact.division));
            } else {
                text.push_str(&format!(" · L{lfo} no fit"));
                if let Some(shorter) = fit.shorter_faster.as_ref() {
                    text.push_str(&format!(
                        " faster {} ({})",
                        shorter.division, shorter.cycles_in_span_text
                    ));
                }
                if let Some(longer) = fit.longer_slower.as_ref() {
                    text.push_str(&format!(
                        " slower {} ({})",
                        longer.division, longer.cycles_in_span_text
                    ));
                }
            }
        }
        if !selected_span_available && !text.ends_with(" · no write") {
            text.push_str(" · no write");
        }
        text
    }

    fn commit_selected_sync_fit_pair_span(
        &self,
        request: LfoSyncFitPairRequest,
        span_query: &LfoSyncSpanPairView,
        selected: SyncFitPairSpanRelation,
        captured_tempo_bits: Option<u64>,
    ) -> Result<bool, String> {
        let current_tempo_bits = self.host_tempo_bits.load(SeqCst);
        if captured_tempo_bits.is_some_and(|bits| bits != current_tempo_bits) {
            return Err("sync span selection is stale because host tempo changed; reopen the entry".into());
        }
        let alternative = match selected {
            SyncFitPairSpanRelation::Smaller => span_query.smaller_span.as_ref(),
            SyncFitPairSpanRelation::Larger => span_query.larger_span.as_ref(),
        }
        .ok_or_else(|| "selected paired common span is unavailable; no write".to_owned())?;
        if alternative.assignments.len() != 1 {
            return Err("selected paired common span is ambiguous; no write".into());
        }
        let span_beats_numerator = alternative
            .span_beats_numerator
            .parse::<u64>()
            .map_err(|_| "selected paired common span exceeds the host entry range; no write".to_owned())?;
        let span_beats_denominator = alternative
            .span_beats_denominator
            .parse::<u64>()
            .map_err(|_| "selected paired common span exceeds the host entry range; no write".to_owned())?;
        let selected_request = LfoSyncFitPairRequest {
            span_beats_numerator,
            span_beats_denominator,
            ..request
        };
        let fresh = self
            .scalar
            .lock()
            .unwrap()
            .capture_lfo_sync_fit_pair(selected_request)?;
        if fresh.state != LfoSyncFitPairState::ExactPair {
            return Err("selected paired common span is no longer exact; no write".into());
        }
        self.scalar
            .lock()
            .unwrap()
            .commit_lfo_sync_fit_pair(&fresh)
    }

    fn update_exact_entry_error(control_index: usize, error: String, state: &mut EditorViewState) {
        if state
            .exact_entry
            .as_ref()
            .is_some_and(|active| active.control_index == control_index)
        {
            state.exact_entry.as_mut().unwrap().error = Some(error);
        }
    }

    fn confirm_sync_fit_entry(&self, entry: ExactEntryState) -> bool {
        let Some(fit) = entry.sync_fit.clone() else {
            return false;
        };
        let set_error = |error: String| {
            let mut state = self.state.lock().unwrap();
            Self::update_exact_entry_error(entry.control_index, error, &mut state);
        };
        if self.scalar.lock().unwrap().structural_sequence() != entry.structural_sequence {
            set_error("sync fit is stale because host state changed; reopen the entry".into());
            self.refresh_visual();
            return false;
        }

        let pair_request = match Self::parse_sync_fit_pair_entry_text(&entry.text) {
            Ok(request) => request,
            Err(error) => {
                set_error(error);
                self.refresh_visual();
                return false;
            }
        };
        if let Some(request) = pair_request {
            if let Some(preview) = fit.pair_query.clone() {
                let committed = if preview.state == LfoSyncFitPairState::ExactPair {
                    self.scalar
                        .lock()
                        .unwrap()
                        .commit_lfo_sync_fit_pair(&preview)
                } else if let (Some(original_request), Some(span_query), Some(selected)) = (
                    fit.pair_request,
                    fit.pair_span_query.as_ref(),
                    fit.pair_span_selected,
                ) {
                    self.commit_selected_sync_fit_pair_span(
                        original_request,
                        span_query,
                        selected,
                        fit.pair_tempo_bits,
                    )
                } else {
                    self.scalar
                        .lock()
                        .unwrap()
                        .commit_lfo_sync_fit_pair(&preview)
                };
                match committed {
                    Ok(_) => {
                        let mut state = self.state.lock().unwrap();
                        if state
                            .exact_entry
                            .as_ref()
                            .is_some_and(|active| active.control_index == entry.control_index)
                        {
                            state.exact_entry = None;
                        }
                    }
                    Err(error) => {
                        set_error(error);
                        self.refresh_visual();
                        return false;
                    }
                }
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
                return true;
            }
            let captured = self
                .scalar
                .lock()
                .unwrap()
                .capture_lfo_sync_fit_pair(request);
            let preview = match captured {
                Ok(preview) => preview,
                Err(error) => {
                    set_error(error);
                    self.refresh_visual();
                    return false;
                }
            };
            let span_preview = match lfo_sync_span_pair_view(
                request,
                rizz_vm::forge::control::LogicalRect::new(0., 0., 320., 36.),
            ) {
                Ok(span) => span,
                Err(error) => {
                    set_error(error);
                    self.refresh_visual();
                    return false;
                }
            };
            let status = Self::sync_fit_pair_status_text(&preview, Some(&span_preview), None);
            {
                let mut state = self.state.lock().unwrap();
                if state
                    .exact_entry
                    .as_ref()
                    .is_some_and(|active| active.control_index == entry.control_index)
                {
                    let active = state.exact_entry.as_mut().unwrap();
                    active.error = Some(status);
                    if let Some(active_fit) = active.sync_fit.as_mut() {
                        active_fit.query = None;
                        active_fit.pair_query = Some(preview);
                        active_fit.pair_request = Some(request);
                        active_fit.pair_span_query = Some(span_preview);
                        active_fit.pair_span_selected = None;
                        active_fit.pair_tempo_bits = Some(self.host_tempo_bits.load(SeqCst));
                        active_fit.selected = None;
                    }
                }
            }
            self.refresh_visual();
            return false;
        }

        let candidate = fit
            .query
            .as_ref()
            .and_then(|query| {
                fit.selected.and_then(|selected| match selected {
                    LfoSyncFitDivisionRelation::ShorterFaster => query.shorter_faster.as_ref(),
                    LfoSyncFitDivisionRelation::LongerSlower => query.longer_slower.as_ref(),
                    LfoSyncFitDivisionRelation::Exact => query.exact.as_ref(),
                })
            })
            .cloned();
        let query = if candidate.is_some() {
            fit.query.clone()
        } else {
            match Self::parse_sync_fit_entry_text(&entry.text) {
                Ok((cycles, numerator, denominator)) => {
                    let bounds = self
                        .exact_bounds_for_control(entry.control_index)
                        .unwrap_or_else(|| LogicalRect::new(0., 0., 300., 28.));
                    match lfo_sync_fit_view(cycles, numerator, denominator, bounds) {
                        Ok(query) => Some(query),
                        Err(error) => {
                            set_error(error);
                            self.refresh_visual();
                            return false;
                        }
                    }
                }
                Err(error) => {
                    set_error(error);
                    self.refresh_visual();
                    return false;
                }
            }
        };
        let Some(query) = query else {
            return false;
        };
        let candidate = candidate.or_else(|| query.exact.clone());
        if let Some(candidate) = candidate {
            if query.exact.is_none() && fit.selected.is_none() {
                let error = Self::sync_fit_status_text(&query, None);
                {
                    let mut state = self.state.lock().unwrap();
                    if state
                        .exact_entry
                        .as_ref()
                        .is_some_and(|active| active.control_index == entry.control_index)
                    {
                        let active = state.exact_entry.as_mut().unwrap();
                        active.error = Some(error);
                        if let Some(active_fit) = active.sync_fit.as_mut() {
                            active_fit.query = Some(query);
                            active_fit.selected = None;
                        }
                    }
                }
                self.refresh_visual();
                return false;
            }
            if self.scalar.lock().unwrap().structural_sequence() != entry.structural_sequence {
                set_error("sync fit is stale because host state changed; reopen the entry".into());
                self.refresh_visual();
                return false;
            }
            let key_index = (fit.lfo.saturating_sub(1)) * 12 + 1;
            let Some(key) = LFO_LOCAL_KEYS.get(key_index) else {
                return false;
            };
            let committed = self
                .scalar
                .lock()
                .unwrap()
                .set_local_choice_wire(key, &candidate.wire);
            if committed != kResultOk {
                set_error("sync fit activation was refused; reopen the entry".into());
                self.refresh_visual();
                return false;
            }
            {
                let mut state = self.state.lock().unwrap();
                if state
                    .exact_entry
                    .as_ref()
                    .is_some_and(|active| active.control_index == entry.control_index)
                {
                    state.exact_entry = None;
                }
            }
            self.refresh_visual();
            self.sync_browser_keyboard_focus();
            return true;
        }

        let error = Self::sync_fit_status_text(&query, fit.selected);
        {
            let mut state = self.state.lock().unwrap();
            if state
                .exact_entry
                .as_ref()
                .is_some_and(|active| active.control_index == entry.control_index)
            {
                let active = state.exact_entry.as_mut().unwrap();
                active.error = Some(error);
                if let Some(active_fit) = active.sync_fit.as_mut() {
                    active_fit.query = Some(query);
                }
            }
        }
        self.refresh_visual();
        false
    }

    fn confirm_exact_entry(&self) -> bool {
        let Some(entry) = ({
            let state = self.state.lock().unwrap();
            state.exact_entry.clone()
        }) else {
            return false;
        };
        if entry.sync_fit.is_some() {
            return self.confirm_sync_fit_entry(entry);
        }
        if entry.text == entry.opened {
            self.cancel_exact_entry();
            return true;
        }
        let performance_non_host = performance_control_parts(entry.control_index)
            .is_some_and(|mapping| !self.performance_target_host_backed(mapping));
        if let Some(error) = self.exact_parse_error(entry.control_index, &entry.text) {
            // Feed the malformed input through the open transaction as well:
            // the shared reducer rejects it before mutation while keeping the
            // same transaction retryable for the correction.
            let _ = {
                let mut scalar = self.scalar.lock().unwrap();
                if performance_non_host {
                    scalar.type_performance_mapping(&entry.text)
                } else {
                    scalar.type_text(&entry.text)
                }
            };
            {
                let mut state = self.state.lock().unwrap();
                if state
                    .exact_entry
                    .as_ref()
                    .is_some_and(|active| active.control_index == entry.control_index)
                {
                    state.exact_entry.as_mut().unwrap().error = Some(error);
                }
            }
            self.refresh_visual();
            return false;
        }
        let typed = {
            let mut scalar = self.scalar.lock().unwrap();
            if performance_non_host {
                scalar.type_performance_mapping(&entry.text)
            } else {
                scalar.type_text(&entry.text)
            }
        };
        if typed == kResultOk {
            let _ = self.commit_scalar();
        } else {
            let _ = self.finish_gesture(true, false);
        }
        {
            let mut state = self.state.lock().unwrap();
            if state
                .exact_entry
                .as_ref()
                .is_some_and(|active| active.control_index == entry.control_index)
            {
                state.exact_entry = None;
            }
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        typed == kResultOk
    }

    fn mutate_exact_entry(&self, mutate: impl FnOnce(&mut ExactEntryState)) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if let Some(entry) = state.exact_entry.as_mut() {
                mutate(entry);
                true
            } else {
                false
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn exact_key_input(&self, key: char16, key_code: int16, modifiers: int16) -> bool {
        let host_reserved = KeyModifier_::kControlKey as int16
            | KeyModifier_::kCommandKey as int16
            | KeyModifier_::kAlternateKey as int16;
        if modifiers & host_reserved != 0 {
            if self.exact_entry_active() {
                self.cancel_exact_entry();
            }
            return false;
        }
        if !self.exact_entry_active() {
            if (key_code == VirtualKeyCodes_::KEY_ENTER as int16
                || key_code == VirtualKeyCodes_::KEY_RETURN as int16)
                && modifiers == 0
            {
                let (
                    page,
                    focused_control,
                    browser_search_focused,
                    performance_enabled,
                    lfo_exact_visible,
                    sync_fit_visible,
                ) = {
                    let state = self.state.lock().unwrap();
                    (
                        state.page,
                        state.focused_control,
                        state.browser_search_focused,
                        state.performance_enabled,
                        Self::exact_lfo_control_visible(state.focused_control, &state),
                        Self::sync_fit_control_visible(state.focused_control, &state),
                    )
                };
                return !browser_search_focused
                    && (Self::exact_control_visible(focused_control, page, performance_enabled)
                        || lfo_exact_visible
                        || sync_fit_visible)
                    && self.open_exact_entry(focused_control);
            }
            return false;
        }
        if key_code == VirtualKeyCodes_::KEY_ESCAPE as int16 {
            self.cancel_exact_entry();
            return true;
        }
        if key_code == VirtualKeyCodes_::KEY_ENTER as int16
            || key_code == VirtualKeyCodes_::KEY_RETURN as int16
        {
            self.confirm_exact_entry();
            return true;
        }
        if key_code == VirtualKeyCodes_::KEY_BACK as int16 {
            return self.mutate_exact_entry(|entry| {
                if entry.cursor > 0 {
                    let previous = entry.text[..entry.cursor]
                        .char_indices()
                        .next_back()
                        .map(|(index, _)| index)
                        .unwrap_or(0);
                    entry.text.replace_range(previous..entry.cursor, "");
                    entry.cursor = previous;
                    entry.error = None;
                    if let Some(fit) = entry.sync_fit.as_mut() {
                        fit.query = None;
                        fit.pair_query = None;
                        fit.pair_request = None;
                        fit.pair_span_query = None;
                        fit.pair_span_selected = None;
                        fit.pair_tempo_bits = None;
                        fit.selected = None;
                    }
                }
            });
        }
        if key_code == VirtualKeyCodes_::KEY_DELETE as int16 {
            return self.mutate_exact_entry(|entry| {
                if entry.cursor < entry.text.len() {
                    let next = entry.text[entry.cursor..]
                        .char_indices()
                        .nth(1)
                        .map(|(index, _)| entry.cursor + index)
                        .unwrap_or(entry.text.len());
                    entry.text.replace_range(entry.cursor..next, "");
                    entry.error = None;
                    if let Some(fit) = entry.sync_fit.as_mut() {
                        fit.query = None;
                        fit.pair_query = None;
                        fit.pair_request = None;
                        fit.pair_span_query = None;
                        fit.pair_span_selected = None;
                        fit.pair_tempo_bits = None;
                        fit.selected = None;
                    }
                }
            });
        }
        if key_code == VirtualKeyCodes_::KEY_LEFT as int16 {
            return self.mutate_exact_entry(|entry| {
                if entry.cursor > 0 {
                    entry.cursor = entry.text[..entry.cursor]
                        .char_indices()
                        .next_back()
                        .map(|(index, _)| index)
                        .unwrap_or(0);
                }
            });
        }
        if key_code == VirtualKeyCodes_::KEY_RIGHT as int16 {
            return self.mutate_exact_entry(|entry| {
                if entry.cursor < entry.text.len() {
                    entry.cursor = entry.text[entry.cursor..]
                        .char_indices()
                        .nth(1)
                        .map(|(index, _)| entry.cursor + index)
                        .unwrap_or(entry.text.len());
                }
            });
        }
        if key_code == VirtualKeyCodes_::KEY_HOME as int16 {
            return self.mutate_exact_entry(|entry| entry.cursor = 0);
        }
        if key_code == VirtualKeyCodes_::KEY_END as int16 {
            return self.mutate_exact_entry(|entry| entry.cursor = entry.text.len());
        }
        if key_code == VirtualKeyCodes_::KEY_TAB as int16 {
            self.cancel_exact_entry();
            return false;
        }
        if key_code == VirtualKeyCodes_::KEY_UP as int16
            || key_code == VirtualKeyCodes_::KEY_DOWN as int16
        {
            let selected = if key_code == VirtualKeyCodes_::KEY_UP as int16 {
                LfoSyncFitDivisionRelation::ShorterFaster
            } else {
                LfoSyncFitDivisionRelation::LongerSlower
            };
            let changed = {
                let mut state = self.state.lock().unwrap();
                let mut changed = false;
                if let Some(entry) = state.exact_entry.as_mut()
                    && let Some(fit) = entry.sync_fit.as_mut()
                {
                    if let (Some(preview), Some(span)) =
                        (fit.pair_query.clone(), fit.pair_span_query.clone())
                    {
                        if preview.state == LfoSyncFitPairState::NoExactPair
                            && span.state == LfoSyncSpanPairState::UnavailableSpan
                        {
                            let span_selected = if key_code == VirtualKeyCodes_::KEY_UP as int16 {
                                SyncFitPairSpanRelation::Smaller
                            } else {
                                SyncFitPairSpanRelation::Larger
                            };
                            let available = match span_selected {
                                SyncFitPairSpanRelation::Smaller => span.smaller_span.is_some(),
                                SyncFitPairSpanRelation::Larger => span.larger_span.is_some(),
                            };
                            if available {
                                fit.pair_span_selected = Some(span_selected);
                                entry.error = Some(Self::sync_fit_pair_status_text(
                                    &preview,
                                    Some(&span),
                                    Some(span_selected),
                                ));
                                changed = true;
                            }
                        }
                    } else if fit.query.as_ref().is_some_and(|query| query.exact.is_none()) {
                        let query = fit.query.clone().unwrap();
                        let available = match selected {
                            LfoSyncFitDivisionRelation::ShorterFaster => {
                                query.shorter_faster.is_some()
                            }
                            LfoSyncFitDivisionRelation::LongerSlower => query.longer_slower.is_some(),
                            LfoSyncFitDivisionRelation::Exact => false,
                        };
                        if available {
                            fit.selected = Some(selected);
                            entry.error = Some(Self::sync_fit_status_text(&query, Some(selected)));
                            changed = true;
                        }
                    }
                }
                changed
            };
            if changed {
                self.refresh_visual();
            }
            return true;
        }
        let Some(character) = char::from_u32(u32::from(key)) else {
            return false;
        };
        if character.is_control() {
            return false;
        }
        self.mutate_exact_entry(|entry| {
            if entry.text.len() < 96 {
                entry.text.insert(entry.cursor, character);
                entry.cursor += character.len_utf8();
                entry.error = None;
                if let Some(fit) = entry.sync_fit.as_mut() {
                    fit.query = None;
                    fit.pair_query = None;
                    fit.pair_request = None;
                    fit.pair_span_query = None;
                    fit.pair_span_selected = None;
                    fit.pair_tempo_bits = None;
                    fit.selected = None;
                }
            }
        })
    }

    fn audition_slot_position(state: &EditorViewState, token: AuditionHoldToken) -> Option<usize> {
        state
            .audition_slots
            .iter()
            .position(|slot| slot.is_some_and(|(held, _, _, _)| held == token))
    }

    /// Open one exact-token hold after reserving its release identity. Failure
    /// leaves the shared touch model unchanged rather than exposing a silent
    /// or stuck Hold control.
    fn audition_begin_hold(&self) -> Option<AuditionHoldToken> {
        let mut state = self.state.lock().unwrap();
        let slot = self.audition_router.allocate_manual_slot()?;
        let note_id = self.audition_router.note_id(slot);
        let (token, intents) = state.audition_touch.press();
        let [
            AuditionIntent::NoteOn {
                key,
                velocity,
                token: intent_token,
            },
        ] = intents.as_slice()
        else {
            self.audition_router.release_manual_slot(slot);
            return None;
        };
        if *intent_token != token {
            self.audition_router.release_manual_slot(slot);
            return None;
        }
        let command = AuditionCommand::NoteOn {
            token: token.0,
            key: *key,
            velocity: *velocity,
            note_id,
        };
        if !self.audition_router.push_commands(&[command]) {
            let _ = state.audition_touch.release(token);
            self.audition_router.release_manual_slot(slot);
            return None;
        }
        state.audition_slots[slot] = Some((token, *key, note_id, slot));
        Some(token)
    }

    fn audition_release_command(
        &self,
        state: &EditorViewState,
        token: AuditionHoldToken,
    ) -> Option<AuditionCommand> {
        let slot = Self::audition_slot_position(state, token)?;
        let (_, key, note_id, _) = state.audition_slots[slot]?;
        Some(AuditionCommand::NoteOff {
            token: token.0,
            key,
            note_id,
        })
    }

    fn audition_finish_release_locked(
        &self,
        state: &mut EditorViewState,
        token: AuditionHoldToken,
    ) {
        let _ = state.audition_touch.release(token);
        if let Some(index) = Self::audition_slot_position(state, token)
            && let Some((_, _, _, slot)) = state.audition_slots[index].take()
        {
            self.audition_router.release_manual_slot(slot);
        }
        if state.audition_pointer_hold == Some(token) {
            state.audition_pointer_hold = None;
        }
        if state.audition_latched_hold == Some(token) {
            state.audition_latched_hold = None;
        }
    }

    /// Release one exact hold token. Unknown/duplicate releases remain a
    /// no-op, matching the canonical touch model.
    fn audition_release_token(&self, token: AuditionHoldToken) -> bool {
        let prepared = {
            let state = self.state.lock().unwrap();
            self.audition_release_command(&state, token)
        };
        let Some(command) = prepared else {
            return true;
        };
        if !self.audition_router.push_commands(&[command]) {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        self.audition_finish_release_locked(&mut state, token);
        true
    }

    /// Deterministic all-holds-off cleanup used for page navigation, focus
    /// loss, visibility loss and close. Releases are published before the
    /// editor-local tokens are dropped, so view teardown cannot strand a key
    /// merely because the widget disappeared.
    fn audition_release_all(&self) -> bool {
        let (tokens, commands) = {
            let state = self.state.lock().unwrap();
            let tokens = state
                .audition_touch
                .holds()
                .map(|held| held.token)
                .collect::<Vec<_>>();
            let commands = tokens
                .iter()
                .filter_map(|token| self.audition_release_command(&state, *token))
                .collect::<Vec<_>>();
            (tokens, commands)
        };
        if !self.audition_router.push_commands(&commands) {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        for token in tokens {
            self.audition_finish_release_locked(&mut state, token);
        }
        state.audition_pointer_hold = None;
        state.audition_latched_hold = None;
        state.audition_touch_cancel_suppressed = false;
        true
    }

    fn keybed_slot_position(state: &EditorViewState, token: KeybedHoldToken) -> Option<usize> {
        state
            .keybed_slots
            .iter()
            .position(|slot| slot.is_some_and(|(held, _, _, _)| held == token))
    }

    /// Publish one shared keybed intent batch as an exact bounded host-event
    /// batch. Manual slot allocation is rolled back if the batch cannot be
    /// accepted whole; callers restore the shared model on failure.
    fn keybed_publish_locked(
        &self,
        state: &mut EditorViewState,
        intents: &[KeybedIntent],
        extra_commands: &[AuditionCommand],
    ) -> bool {
        if intents.is_empty() && extra_commands.is_empty() {
            return true;
        }
        let mut commands = Vec::with_capacity(intents.len() + extra_commands.len());
        let mut allocated = Vec::new();
        let mut releases = Vec::new();
        for intent in intents {
            match *intent {
                KeybedIntent::NoteOn {
                    token,
                    key,
                    velocity,
                    ..
                } => {
                    let Some(slot) = self.audition_router.allocate_manual_slot() else {
                        for (_, _, _, allocated_slot) in &allocated {
                            self.audition_router.release_manual_slot(*allocated_slot);
                        }
                        return false;
                    };
                    let note_id = self.audition_router.note_id(slot);
                    commands.push(AuditionCommand::NoteOn {
                        token: token.0,
                        key,
                        velocity,
                        note_id,
                    });
                    allocated.push((token, key, note_id, slot));
                }
                KeybedIntent::NoteOff { token } => {
                    if let Some(index) = Self::keybed_slot_position(state, token)
                        && let Some((_, key, note_id, slot)) = state.keybed_slots[index]
                    {
                        commands.push(AuditionCommand::NoteOff {
                            token: token.0,
                            key,
                            note_id,
                        });
                        releases.push((index, slot));
                    }
                }
            }
        }
        commands.extend_from_slice(extra_commands);
        if !self.audition_router.push_commands(&commands) {
            for (_, _, _, slot) in &allocated {
                self.audition_router.release_manual_slot(*slot);
            }
            return false;
        }
        for (index, slot) in releases {
            if state.keybed_slots[index].take().is_some() {
                self.audition_router.release_manual_slot(slot);
            }
        }
        for (token, key, note_id, slot) in allocated {
            state.keybed_slots[slot] = Some((token, key, note_id, slot));
        }
        true
    }

    /// Apply one keybed mutation transactionally with respect to bounded host
    /// playback. A rejected note batch restores the shared model instead of
    /// leaving editor state and sounding voices diverged.
    fn keybed_transact(
        &self,
        action: impl FnOnce(&mut Keybed) -> Result<Vec<KeybedIntent>, String>,
    ) -> Option<usize> {
        self.keybed_transact_with_extra(action, |_| Vec::new())
    }

    fn keybed_transact_with_extra(
        &self,
        action: impl FnOnce(&mut Keybed) -> Result<Vec<KeybedIntent>, String>,
        extra: impl FnOnce(&mut EditorViewState) -> Vec<AuditionCommand>,
    ) -> Option<usize> {
        let mut state = self.state.lock().unwrap();
        let backup = state.keybed.clone();
        let pressure_backup = state.keybed_pressure;
        let intents = action(&mut state.keybed).ok()?;
        let extra_commands = extra(&mut state);
        let count = intents.len() + extra_commands.len();
        if !self.keybed_publish_locked(&mut state, &intents, &extra_commands) {
            state.keybed = backup;
            state.keybed_pressure = pressure_backup;
            return None;
        }
        Some(count)
    }

    fn keybed_release_all(&self) -> bool {
        let had_capture = self.state.lock().unwrap().keybed_pointer_captured;
        let mut state = self.state.lock().unwrap();
        let pressure_reset = state
            .keybed_pressure
            .map(|(token, _)| AuditionCommand::PressureReset { token })
            .into_iter()
            .collect::<Vec<_>>();
        if state.keybed.held_count() == 0 {
            if !self.keybed_publish_locked(&mut state, &[], &pressure_reset) {
                return false;
            }
            let _ = state.keybed.close();
            state.keybed_pointer_captured = false;
            state.keybed_pointer_last_y = None;
            state.keybed_pressure = None;
            state.keybed_physical_pressed = 0;
            drop(state);
            if had_capture {
                self.release_pointer_capture();
            }
            return true;
        }
        let backup = state.keybed.clone();
        let intents = state.keybed.close();
        if !self.keybed_publish_locked(&mut state, &intents, &pressure_reset) {
            state.keybed = backup;
            return false;
        }
        state.keybed_pointer_captured = false;
        state.keybed_pointer_last_y = None;
        state.keybed_pressure = None;
        state.keybed_physical_pressed = 0;
        drop(state);
        if had_capture {
            self.release_pointer_capture();
        }
        true
    }

    fn release_all_audition_playback(&self) -> bool {
        let keybed = self.keybed_release_all();
        let touch = self.audition_release_all();
        keybed && touch
    }

    fn keybed_step_octave(&self, delta: i8) -> bool {
        let mut state = self.state.lock().unwrap();
        let changed = if delta < 0 {
            state.keybed.octave_down()
        } else if delta > 0 {
            state.keybed.octave_up()
        } else {
            false
        };
        if changed {
            state.keybed_error = None;
        }
        changed
    }

    fn keybed_step_velocity(&self, delta: i16) -> bool {
        self.state.lock().unwrap().keybed.step_velocity(delta)
    }

    fn keybed_reset_control(&self, index: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        match index {
            0 => state.keybed.select_octave(KEYBED_DEFAULT_OCTAVE).is_ok(),
            1 => state
                .keybed
                .select_velocity(AUDITION_DEFAULT_VELOCITY)
                .is_ok(),
            _ => false,
        }
    }

    fn keybed_set_pedal(&self, down: bool) -> bool {
        self.keybed_transact(|keybed| Ok(keybed.set_pedal(down)))
            .is_some()
    }

    fn keybed_physical_key_down(&self, physical: KeybedPhysicalKey) -> bool {
        let bit = keybed_physical_bit(physical);
        if self.state.lock().unwrap().keybed_physical_pressed & bit != 0 {
            return true;
        }
        let physical_note_error = {
            let state = self.state.lock().unwrap();
            state.keybed.physical_note(physical).err()
        };
        if let Some(error) = physical_note_error {
            self.state.lock().unwrap().keybed_error = Some(error);
            self.refresh_visual();
            return true;
        }
        if self
            .keybed_transact(|keybed| keybed.press_physical(physical))
            .is_none()
        {
            return false;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.keybed_physical_pressed |= bit;
            state.keybed_error = None;
        }
        self.refresh_visual();
        true
    }

    fn keybed_physical_key_up(&self, physical: KeybedPhysicalKey) -> bool {
        let bit = keybed_physical_bit(physical);
        if self.state.lock().unwrap().keybed_physical_pressed & bit == 0 {
            return true;
        }
        if self
            .keybed_transact(|keybed| Ok(keybed.release_physical(physical)))
            .is_none()
        {
            return false;
        }
        self.state.lock().unwrap().keybed_physical_pressed &= !bit;
        self.refresh_visual();
        true
    }

    fn keybed_space_pedal_down(&self) -> bool {
        const SPACE_PEDAL_BIT: u32 = 1 << 31;
        if self.state.lock().unwrap().keybed_physical_pressed & SPACE_PEDAL_BIT != 0 {
            return true;
        }
        if !self.keybed_set_pedal(true) {
            return false;
        }
        self.state.lock().unwrap().keybed_physical_pressed |= SPACE_PEDAL_BIT;
        self.refresh_visual();
        true
    }

    fn keybed_space_pedal_up(&self) -> bool {
        const SPACE_PEDAL_BIT: u32 = 1 << 31;
        if self.state.lock().unwrap().keybed_physical_pressed & SPACE_PEDAL_BIT == 0 {
            return false;
        }
        if !self.keybed_set_pedal(false) {
            return false;
        }
        self.state.lock().unwrap().keybed_physical_pressed &= !SPACE_PEDAL_BIT;
        self.refresh_visual();
        true
    }

    fn keybed_character_key_down(&self, key: char16, key_code: int16, modifiers: int16) -> bool {
        let host_reserved = KeyModifier_::kControlKey as int16
            | KeyModifier_::kCommandKey as int16
            | KeyModifier_::kAlternateKey as int16;
        if modifiers & host_reserved != 0 {
            return false;
        }
        if self.state.lock().unwrap().page != EditorPage::Audition {
            return false;
        }
        if key_code == VirtualKeyCodes_::KEY_SPACE as int16 || key == char16::from(b' ') {
            return self.keybed_space_pedal_down();
        }
        let Some(character) = keybed_input_character(key, key_code) else {
            return false;
        };
        match character.to_ascii_lowercase() {
            'z' => {
                let changed = self.keybed_step_octave(-1);
                if changed {
                    self.refresh_visual();
                }
                true
            }
            'x' => {
                let changed = self.keybed_step_octave(1);
                if changed {
                    self.refresh_visual();
                }
                true
            }
            'c' => {
                let changed = self.keybed_step_velocity(-1);
                if changed {
                    self.refresh_visual();
                }
                changed
            }
            'v' => {
                let changed = self.keybed_step_velocity(1);
                if changed {
                    self.refresh_visual();
                }
                changed
            }
            _ => keybed_physical_key_from_input(key, key_code)
                .is_some_and(|physical| self.keybed_physical_key_down(physical)),
        }
    }

    fn keybed_character_key_up(&self, key: char16, key_code: int16) -> bool {
        if (key_code == VirtualKeyCodes_::KEY_SPACE as int16 || key == char16::from(b' '))
            && self.keybed_space_pedal_up()
        {
            return true;
        }
        keybed_physical_key_from_input(key, key_code)
            .is_some_and(|physical| self.keybed_physical_key_up(physical))
    }

    fn keybed_hit_key_at(&self, point: LogicalPoint) -> Option<(u8, f32)> {
        let state = self.state.lock().unwrap();
        state
            .keybed_frame
            .as_ref()
            .and_then(|frame| keybed_hit_key(frame, point))
            .map(|hit| {
                let pressure =
                    ((point.y - hit.bounds.y) / hit.bounds.height.max(f32::EPSILON)).clamp(0., 1.);
                (hit.key, pressure)
            })
    }

    fn keybed_pointer_press(&self, point: LogicalPoint, reverse: bool) -> bool {
        let hit = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Audition
                || (state.audition_viewport_bounds.width > 0.
                    && !state.audition_viewport_bounds.contains(point))
            {
                return false;
            }
            state
                .keybed_control_bounds
                .iter()
                .position(|bounds| bounds.width > 0. && bounds.contains(point))
        };
        if let Some(index) = hit {
            let changed = match index {
                0 => self.keybed_step_octave(if reverse { -1 } else { 1 }),
                1 => self.keybed_step_velocity(if reverse { -1 } else { 1 }),
                2 => {
                    let down = !self.state.lock().unwrap().keybed.pedal();
                    self.keybed_set_pedal(down)
                }
                _ => false,
            };
            self.state.lock().unwrap().focused_control = keybed_control_index(index);
            if changed || index == 2 {
                self.refresh_visual();
            }
            return true;
        }
        let Some((key, _)) = self.keybed_hit_key_at(point) else {
            return false;
        };
        if self.state.lock().unwrap().keybed_pointer_captured {
            return true;
        }
        let native = self.state.lock().unwrap().native.clone();
        if native.as_ref().is_some_and(|native| !native.grab_pointer()) {
            return true;
        }
        let accepted = self.keybed_transact(|keybed| {
            keybed.pointer_down(KEYBED_POINTER_ID, key, KeybedPointerButton::Primary)
        });
        if accepted.is_none() {
            if let Some(native) = native {
                native.ungrab_pointer();
            }
            return true;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.keybed_pointer_captured = true;
            state.keybed_pointer_last_y = Some(point.y);
            state.pointer_grabbed = true;
        }
        self.refresh_visual();
        true
    }

    fn keybed_pointer_move(&self, point: LogicalPoint) -> bool {
        if !self.state.lock().unwrap().keybed_pointer_captured {
            return false;
        }
        let vertical_moved = {
            let mut state = self.state.lock().unwrap();
            let previous = state.keybed_pointer_last_y.replace(point.y);
            previous.is_some_and(|previous| previous.to_bits() != point.y.to_bits())
        };
        let Some((key, pressure)) = self.keybed_hit_key_at(point) else {
            return true;
        };
        let accepted = self.keybed_transact_with_extra(
            |keybed| keybed.pointer_move(KEYBED_POINTER_ID, key),
            move |state| {
                let Some(active_token) = state
                    .keybed
                    .active_held_for_owner(KeybedOwner::Pointer(KEYBED_POINTER_ID))
                    .map(|held| held.token.0)
                else {
                    return Vec::new();
                };
                let next = if vertical_moved {
                    Some((active_token, pressure))
                } else {
                    state.keybed_pressure.and_then(|(token, value)| {
                        (token != active_token).then_some((active_token, value))
                    })
                };
                if let Some((token, value)) = next {
                    state.keybed_pressure = Some((token, value));
                    vec![AuditionCommand::Pressure { token, value }]
                } else {
                    Vec::new()
                }
            },
        );
        if accepted.is_some_and(|count| count > 0) {
            self.refresh_visual();
        }
        true
    }

    fn keybed_release_pointer(&self) -> bool {
        if !self.state.lock().unwrap().keybed_pointer_captured {
            return false;
        }
        let accepted = self.keybed_transact_with_extra(
            |keybed| Ok(keybed.release_owner(KeybedOwner::Pointer(KEYBED_POINTER_ID))),
            |state| match state.keybed_pressure.take() {
                Some((token, _)) => vec![AuditionCommand::PressureReset { token }],
                None => Vec::new(),
            },
        );
        if accepted.is_none() {
            return false;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.keybed_pointer_captured = false;
            state.keybed_pointer_last_y = None;
        }
        self.release_pointer_capture();
        self.refresh_visual();
        true
    }

    fn keybed_cancel_pointer(&self) -> bool {
        if !self.state.lock().unwrap().keybed_pointer_captured {
            return false;
        }
        let _ = self.keybed_transact_with_extra(
            |keybed| Ok(keybed.pointer_cancel(KEYBED_POINTER_ID)),
            |state| match state.keybed_pressure.take() {
                Some((token, _)) => vec![AuditionCommand::PressureReset { token }],
                None => Vec::new(),
            },
        );
        {
            let mut state = self.state.lock().unwrap();
            state.keybed_pointer_captured = false;
            state.keybed_pointer_last_y = None;
        }
        self.release_pointer_capture();
        self.refresh_visual();
        true
    }

    fn audition_compare(&self) -> bool {
        let intent = self.state.lock().unwrap().audition_touch.compare();
        let AuditionIntent::CompareVelocities {
            key,
            soft_velocity,
            hard_velocity,
        } = intent
        else {
            return false;
        };
        self.audition_router
            .push_commands(&[AuditionCommand::Compare {
                key,
                soft_velocity,
                hard_velocity,
                note_id: self.audition_router.note_id(AUDITION_COMPARE_SLOT),
            }])
    }

    fn audition_select_velocity(&self, soft: bool) {
        let mut state = self.state.lock().unwrap();
        if soft {
            state.audition_touch.select_soft_velocity();
        } else {
            state.audition_touch.select_hard_velocity();
        }
    }

    fn audition_change_key(&self, delta: i32) -> bool {
        let mut state = self.state.lock().unwrap();
        let key = (i32::from(state.audition_touch.key()) + delta).clamp(0, 127) as u8;
        state.audition_touch.select_key(key).is_ok()
    }

    fn audition_change_velocity(&self, delta: i32) -> bool {
        let mut state = self.state.lock().unwrap();
        let velocity = (i32::from(state.audition_touch.velocity()) + delta).clamp(1, 127) as u8;
        state.audition_touch.select_velocity(velocity).is_ok()
    }

    fn audition_reset_selection(&self, control: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        match audition_control_parts(control) {
            Some(0) => state
                .audition_touch
                .select_key(AUDITION_DEFAULT_KEY)
                .is_ok(),
            Some(1) => state
                .audition_touch
                .select_velocity(AUDITION_DEFAULT_VELOCITY)
                .is_ok(),
            _ => false,
        }
    }

    fn audition_key_input(&self, key_code: int16, modifiers: int16) -> bool {
        let host_reserved = KeyModifier_::kControlKey as int16
            | KeyModifier_::kCommandKey as int16
            | KeyModifier_::kAlternateKey as int16;
        if modifiers & host_reserved != 0 {
            return false;
        }
        let (page, control, repeat) = {
            let state = self.state.lock().unwrap();
            (
                state.page,
                state.focused_control,
                state
                    .audition_key_consumed
                    .is_some_and(|key| key.key_code == key_code && key.modifiers == modifiers),
            )
        };
        if page != EditorPage::Audition {
            return false;
        }
        if let Some(index) = keybed_control_parts(control) {
            if repeat {
                return true;
            }
            match key_code {
                code if code == VirtualKeyCodes_::KEY_LEFT as int16
                    || code == VirtualKeyCodes_::KEY_DOWN as int16 =>
                {
                    let changed = match index {
                        0 => self.keybed_step_octave(-1),
                        1 => self.keybed_step_velocity(-1),
                        _ => false,
                    };
                    if changed {
                        self.refresh_visual();
                    }
                    return changed;
                }
                code if code == VirtualKeyCodes_::KEY_RIGHT as int16
                    || code == VirtualKeyCodes_::KEY_UP as int16 =>
                {
                    let changed = match index {
                        0 => self.keybed_step_octave(1),
                        1 => self.keybed_step_velocity(1),
                        _ => false,
                    };
                    if changed {
                        self.refresh_visual();
                    }
                    return changed;
                }
                code if code == VirtualKeyCodes_::KEY_HOME as int16
                    || code == VirtualKeyCodes_::KEY_DELETE as int16 =>
                {
                    let changed = modifiers == 0 && self.keybed_reset_control(index);
                    if changed {
                        self.refresh_visual();
                    }
                    return changed;
                }
                code if code == VirtualKeyCodes_::KEY_ENTER as int16
                    || code == VirtualKeyCodes_::KEY_RETURN as int16
                    || code == VirtualKeyCodes_::KEY_SPACE as int16 =>
                {
                    if modifiers != 0 || index != 2 {
                        return false;
                    }
                    let down = !self.state.lock().unwrap().keybed.pedal();
                    let activated = self.keybed_set_pedal(down);
                    if activated {
                        self.refresh_visual();
                    }
                    return activated;
                }
                _ => return false,
            }
        }
        let Some(index) = audition_control_parts(control) else {
            return false;
        };
        if repeat {
            return true;
        }
        match key_code {
            code if code == VirtualKeyCodes_::KEY_LEFT as int16
                || code == VirtualKeyCodes_::KEY_DOWN as int16 =>
            {
                let changed = match index {
                    0 => self.audition_change_key(-1),
                    1 => self.audition_change_velocity(-1),
                    _ => false,
                };
                if changed {
                    self.refresh_visual();
                }
                changed
            }
            code if code == VirtualKeyCodes_::KEY_RIGHT as int16
                || code == VirtualKeyCodes_::KEY_UP as int16 =>
            {
                let changed = match index {
                    0 => self.audition_change_key(1),
                    1 => self.audition_change_velocity(1),
                    _ => false,
                };
                if changed {
                    self.refresh_visual();
                }
                changed
            }
            code if code == VirtualKeyCodes_::KEY_HOME as int16
                || code == VirtualKeyCodes_::KEY_DELETE as int16 =>
            {
                let changed = modifiers == 0 && self.audition_reset_selection(control);
                if changed {
                    self.refresh_visual();
                }
                changed
            }
            code if code == VirtualKeyCodes_::KEY_ENTER as int16
                || code == VirtualKeyCodes_::KEY_RETURN as int16
                || code == VirtualKeyCodes_::KEY_SPACE as int16 =>
            {
                if modifiers != 0 {
                    return false;
                }
                let activated = match index {
                    2 | 3 => {
                        self.audition_select_velocity(index == 2);
                        true
                    }
                    4 => {
                        let latched = self.state.lock().unwrap().audition_latched_hold;
                        if let Some(token) = latched {
                            self.audition_release_token(token)
                        } else if let Some(token) = self.audition_begin_hold() {
                            self.state.lock().unwrap().audition_latched_hold = Some(token);
                            true
                        } else {
                            false
                        }
                    }
                    5 => self.audition_compare(),
                    _ => false,
                };
                if activated {
                    self.refresh_visual();
                }
                activated
            }
            _ => false,
        }
    }

    fn filter_frequency_key_input(&self, key_code: int16, modifiers: int16) -> bool {
        let is_arrow = key_code == VirtualKeyCodes_::KEY_LEFT as int16
            || key_code == VirtualKeyCodes_::KEY_RIGHT as int16
            || key_code == VirtualKeyCodes_::KEY_UP as int16
            || key_code == VirtualKeyCodes_::KEY_DOWN as int16;
        if !is_arrow {
            return false;
        }
        let Some(units) = keyboard_step_units(key_code, modifiers) else {
            return false;
        };
        let (filter, ruler) = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Filters {
                return false;
            }
            let Some(filter_index) = filter_frequency_ruler_control_parts(state.focused_control)
            else {
                return false;
            };
            let Some(ruler) = state.filter_frequency_rulers[filter_index].clone() else {
                return false;
            };
            (filter_index + 1, ruler)
        };
        if !ruler.editable {
            return false;
        }
        let octave_mode = modifiers & KeyModifier_::kShiftKey as int16 != 0;
        let vertical = key_code == VirtualKeyCodes_::KEY_UP as int16
            || key_code == VirtualKeyCodes_::KEY_DOWN as int16;
        if octave_mode || vertical {
            let unit = if octave_mode {
                FilterFrequencyPitchStepUnit::Octave
            } else {
                FilterFrequencyPitchStepUnit::Semitone
            };
            let result = self.scalar.lock().unwrap().step_filter_frequency_pitch_once(
                filter,
                unit,
                units as i32,
            );
            let mut state = self.state.lock().unwrap();
            state.filter_frequency_errors[filter - 1] = result.err();
            return true;
        }
        let amount = units * ruler.cent_step;
        let result = self
            .scalar
            .lock()
            .unwrap()
            .move_filter_frequency_cents_once(filter, amount);
        if result == kResultOk {
            self.state.lock().unwrap().filter_frequency_errors[filter - 1] = None;
            true
        } else {
            false
        }
    }

    fn reset_focused_scalar(&self) -> tresult {
        let control = self.state.lock().unwrap().focused_control;
        if self.begin_scalar_index(control) != kResultOk {
            return kResultFalse;
        }
        let performed = self.reset_scalar();
        let committed = self.commit_scalar();
        if performed == kResultOk {
            committed
        } else {
            performed
        }
    }

    fn step_playable_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Play {
            return false;
        }
        let mut visible = (0..ROTARY_HOST_BACKED_KEYS.len()).collect::<Vec<_>>();
        let env_visible = state.env_retrigger_bounds.width > 0.
            || state.env_hit_regions.iter().any(Option::is_some);
        if env_visible {
            visible.extend((0..ENV_CONTINUOUS_SURFACE_COUNT).map(|lane| ENV_CONTROL_OFFSET + lane));
            visible.push(ENV_RETRIGGER_CONTROL);
            if state.env_reset_enabled {
                visible.push(ENV_RESET_CONTROL);
            }
            visible.extend(
                state
                    .env_selector_bounds
                    .iter()
                    .enumerate()
                    .filter(|(_, bounds)| bounds.width > 0.)
                    .map(|(index, _)| env_target_control_index(index)),
            );
        }
        if visible.is_empty() {
            return false;
        }
        let current = state.focused_control;
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        true
    }

    fn step_filter_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Filters {
            return false;
        }
        let mut visible = Vec::new();
        for filter_index in 0..2 {
            let section_visible = state.filter_preview_bounds[filter_index].width > 0.
                || state.filter_frequency_ruler_bounds[filter_index].width > 0.
                || state.filter_hit_regions[filter_index].is_some()
                || state.filter_choice_bounds[filter_index * 3..filter_index * 3 + 3]
                    .iter()
                    .any(|bounds| bounds.width > 0.);
            if !section_visible {
                continue;
            }
            visible.push(filter_index);
            if state.filter_hit_regions[filter_index].is_some() {
                visible.push(filter_resonance_control_index(filter_index));
            }
            for lane in 0..3 {
                if state.filter_choice_bounds[filter_index * 3 + lane].width > 0. {
                    visible.push(filter_choice_control_index(filter_index, lane));
                }
            }
            if state.filter_frequency_ruler_bounds[filter_index].width > 0. {
                visible.push(filter_frequency_ruler_control_index(filter_index));
            }
        }
        if visible.is_empty() {
            return false;
        }
        // Narrow filter presentations are peer pages. Crossing either end of
        // the visible focus cycle reveals the counterpart at its cutoff.
        let single_column = state
            .filter_selector_bounds
            .iter()
            .any(|bounds| bounds.width > 0.);
        let current = state.focused_control;
        if single_column
            && let Some(position) = visible.iter().position(|control| *control == current)
        {
            let forward_boundary = !reverse && position + 1 == visible.len();
            let reverse_boundary = reverse && position == 0;
            if forward_boundary || reverse_boundary {
                let current_filter = state.filter_selection.saturating_sub(1).min(1);
                let target = 1 - current_filter;
                state.filter_selection = target + 1;
                state.focused_control = target;
                return true;
            }
        }
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        true
    }

    fn scroll_audition_focus_locked(state: &mut EditorViewState) -> bool {
        if state.page != EditorPage::Audition || state.audition_viewport_bounds.height <= 0. {
            return false;
        }
        let bounds = if let Some(index) = audition_control_parts(state.focused_control) {
            state.audition_bounds[index]
        } else if let Some(index) = keybed_control_parts(state.focused_control) {
            state.keybed_control_bounds[index]
        } else {
            return false;
        };
        if bounds.width <= 0. {
            return false;
        }
        let viewport = state.audition_viewport_bounds;
        let maximum = (state.audition_content_height - viewport.height).max(0.);
        let opening = state.audition_scroll;
        if bounds.y < viewport.y {
            state.audition_scroll =
                (state.audition_scroll - (viewport.y - bounds.y)).clamp(0., maximum);
        } else if bounds.bottom() > viewport.bottom() {
            state.audition_scroll =
                (state.audition_scroll + (bounds.bottom() - viewport.bottom())).clamp(0., maximum);
        }
        state.audition_scroll.to_bits() != opening.to_bits()
    }

    fn step_audition_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Audition {
            return false;
        }
        let visible = state
            .audition_bounds
            .iter()
            .enumerate()
            .filter(|(_, bounds)| bounds.width > 0.)
            .map(|(index, _)| audition_control_index(index))
            .chain(
                state
                    .keybed_control_bounds
                    .iter()
                    .enumerate()
                    .filter(|(_, bounds)| bounds.width > 0.)
                    .map(|(index, _)| keybed_control_index(index)),
            )
            .collect::<Vec<_>>();
        if visible.is_empty() {
            return false;
        }
        let current = state.focused_control;
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        let _ = Self::scroll_audition_focus_locked(&mut state);
        true
    }

    fn step_oscillator_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Oscillators {
            return false;
        }
        let visible = state
            .oscillator_focus_sequence
            .iter()
            .copied()
            .enumerate()
            .filter(|(_, control)| *control != usize::MAX)
            .collect::<Vec<_>>();
        if visible.is_empty() {
            return false;
        }
        let current = state.focused_control;
        let single_column = state
            .oscillator_selector_bounds
            .iter()
            .any(|bounds| bounds.width > 0.);
        if single_column
            && let Some(position) = visible.iter().position(|(_, control)| *control == current)
        {
            let forward_boundary = !reverse && position + 1 == visible.len();
            let reverse_boundary = reverse && position == 0;
            if forward_boundary || reverse_boundary {
                let target = 1 - state.oscillator_selection.saturating_sub(1).min(1);
                state.oscillator_selection = target + 1;
                state.focused_control = oscillator_choice_control_index(target, 0);
                return true;
            }
        }
        let next =
            if let Some(position) = visible.iter().position(|(_, control)| *control == current) {
                if reverse {
                    visible[position.checked_sub(1).unwrap_or(visible.len() - 1)].1
                } else {
                    visible[(position + 1) % visible.len()].1
                }
            } else if reverse {
                visible[visible.len() - 1].1
            } else {
                visible[0].1
            };
        state.focused_control = next;
        true
    }

    fn scroll_lfo_focus_locked(state: &mut EditorViewState) -> bool {
        if state.page != EditorPage::Modulation || state.lfo_panel_bounds.width <= 0. {
            return false;
        }
        let control = state.focused_control;
        let lfo_index = state.lfo_selection - 1;
        let bounds = if let Some((control_lfo, lane)) = lfo_control_parts(control) {
            if control_lfo != lfo_index {
                return false;
            }
            if lane < LFO_CHOICE_LANES {
                state.lfo_choice_bounds[lane]
            } else {
                let scalar_lane = lane - LFO_CHOICE_LANES;
                if scalar_lane < LFO_CONTINUOUS_SCALAR_LANES {
                    state.lfo_hit_regions[scalar_lane]
                        .as_ref()
                        .map(|layout| layout.bounds)
                        .unwrap_or_default()
                } else if scalar_lane == LFO_CONTINUOUS_SCALAR_LANES {
                    state.lfo_integer_bounds
                } else {
                    LogicalRect::default()
                }
            }
        } else if let Some((control_lfo, lane)) = lfo_increment_control_parts(control) {
            if control_lfo != lfo_index {
                return false;
            }
            state.lfo_rate_increment_views[lane]
                .as_ref()
                .map(|button| button.bounds)
                .unwrap_or_default()
        } else if let Some((control_lfo, lane)) = lfo_sync_free_control_parts(control) {
            if control_lfo != lfo_index {
                return false;
            }
            state.lfo_sync_free_bounds[lane]
        } else {
            return false;
        };
        if bounds.width <= 0. {
            return false;
        }
        let viewport = state.lfo_panel_bounds;
        let maximum = (state.lfo_content_height - viewport.height).max(0.);
        let opening = state.lfo_scroll;
        if bounds.y < viewport.y {
            state.lfo_scroll = (state.lfo_scroll - (viewport.y - bounds.y)).clamp(0., maximum);
        } else if bounds.bottom() > viewport.bottom() {
            state.lfo_scroll =
                (state.lfo_scroll + (bounds.bottom() - viewport.bottom())).clamp(0., maximum);
        }
        state.lfo_scroll.to_bits() != opening.to_bits()
    }

    fn step_lfo_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Modulation {
            return false;
        }
        let lfo_visible = state
            .lfo_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        let matrix_visible = state
            .matrix_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        let current = state.focused_control;
        let current_is_matrix = matrix_visible.contains(&current);
        let visible = if current_is_matrix {
            matrix_visible
        } else if lfo_visible.contains(&current)
            || state.modulation_section == ModulationSection::Lfo
        {
            lfo_visible
        } else {
            matrix_visible
        };
        if visible.is_empty() {
            return false;
        }
        let modulation_narrow = state
            .mod_section_selector_bounds
            .iter()
            .any(|bounds| bounds.width > 0.);
        // The adapter presents one LFO section at a time. While the narrow matrix
        // subsection is active its selector bounds are hidden, so narrow geometry
        // itself is also evidence that the LFO instances are collapsed peers.
        let lfo_collapsed = modulation_narrow
            || state
                .lfo_selector_bounds
                .iter()
                .any(|bounds| bounds.width > 0.);
        if let Some(position) = visible.iter().position(|control| *control == current) {
            let forward_boundary = !reverse && position + 1 == visible.len();
            let reverse_boundary = reverse && position == 0;
            if forward_boundary || reverse_boundary {
                if current_is_matrix {
                    if modulation_narrow {
                        if lfo_collapsed {
                            state.lfo_selection = if reverse { 4 } else { 1 };
                        }
                        state.modulation_section = ModulationSection::Lfo;
                        state.lfo_scroll = 0.;
                        state.focused_control =
                            lfo_choice_control_index(state.lfo_selection - 1, 0);
                        return true;
                    }
                } else {
                    let current_lfo = state.lfo_selection.saturating_sub(1).min(3);
                    let adjacent = if reverse {
                        current_lfo.checked_sub(1)
                    } else {
                        (current_lfo + 1 < 4).then_some(current_lfo + 1)
                    };
                    if lfo_collapsed && let Some(target) = adjacent {
                        state.lfo_selection = target + 1;
                        state.lfo_scroll = 0.;
                        state.focused_control = lfo_choice_control_index(target, 0);
                        return true;
                    }
                    if modulation_narrow {
                        let first_matrix_control = {
                            let mut scalar = self.scalar.lock().unwrap();
                            scalar
                                .matrix_route_membership()
                                .and_then(|(slots, _)| {
                                    slots
                                        .iter()
                                        .min()
                                        .map(|slot| matrix_choice_control_index(*slot, 0))
                                })
                                .unwrap_or(MATRIX_ADD_CONTROL)
                        };
                        state.modulation_section = ModulationSection::Matrix;
                        state.matrix_scroll = 0.;
                        state.focused_control = first_matrix_control;
                        return true;
                    }
                    if lfo_collapsed {
                        let target = if reverse { 3 } else { 0 };
                        state.lfo_selection = target + 1;
                        state.lfo_scroll = 0.;
                        state.focused_control = lfo_choice_control_index(target, 0);
                        return true;
                    }
                }
            }
        }
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        let _ = Self::scroll_lfo_focus_locked(&mut state);
        Self::scroll_matrix_focus_locked(&mut state);
        true
    }

    fn scroll_voice_focus_locked(state: &mut EditorViewState) -> bool {
        if state.page != EditorPage::Voice || state.voice_viewport_bounds.height <= 0. {
            return false;
        }
        let Some(item) = voice_focus_item(state.focused_control) else {
            return false;
        };
        let bounds = state.voice_item_bounds[item];
        if bounds.width <= 0. {
            return false;
        }
        let viewport = state.voice_viewport_bounds;
        let maximum = (state.voice_content_height - viewport.height).max(0.);
        let opening = state.voice_scroll;
        if bounds.y < viewport.y {
            state.voice_scroll = (state.voice_scroll - (viewport.y - bounds.y)).clamp(0., maximum);
        } else if bounds.bottom() > viewport.bottom() {
            state.voice_scroll =
                (state.voice_scroll + (bounds.bottom() - viewport.bottom())).clamp(0., maximum);
        }
        state.voice_scroll.to_bits() != opening.to_bits()
    }

    fn step_voice_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Voice {
            return false;
        }
        let visible = state
            .voice_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        if visible.is_empty() {
            return false;
        }
        let current = state.focused_control;
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        let _ = Self::scroll_voice_focus_locked(&mut state);
        true
    }

    fn scroll_perform_focus_locked(state: &mut EditorViewState) -> bool {
        if state.page != EditorPage::Perform || state.perform_viewport_bounds.height <= 0. {
            return false;
        }
        let bounds = if let Some(index) = macro_control_parts(state.focused_control) {
            state.macro_hit_regions[index]
                .as_ref()
                .map(|layout| layout.bounds)
        } else if let Some(index) = performance_control_parts(state.focused_control) {
            (index < state.performance_mapping_count).then(|| state.performance_bounds[index])
        } else {
            None
        };
        let Some(bounds) = bounds.filter(|bounds| bounds.width > 0.) else {
            return false;
        };
        let viewport = state.perform_viewport_bounds;
        let maximum = (state.perform_content_height - viewport.height).max(0.);
        let opening = state.perform_scroll;
        if bounds.y < viewport.y {
            state.perform_scroll =
                (state.perform_scroll - (viewport.y - bounds.y)).clamp(0., maximum);
        } else if bounds.bottom() > viewport.bottom() {
            state.perform_scroll =
                (state.perform_scroll + (bounds.bottom() - viewport.bottom())).clamp(0., maximum);
        }
        state.perform_scroll.to_bits() != opening.to_bits()
    }

    fn step_perform_focus(&self, reverse: bool) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Perform {
            return false;
        }
        let visible = state
            .perform_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        if visible.is_empty() {
            return false;
        }
        let current = state.focused_control;
        let next = if let Some(position) = visible.iter().position(|control| *control == current) {
            if reverse {
                visible[position.checked_sub(1).unwrap_or(visible.len() - 1)]
            } else {
                visible[(position + 1) % visible.len()]
            }
        } else if reverse {
            visible[visible.len() - 1]
        } else {
            visible[0]
        };
        state.focused_control = next;
        let _ = Self::scroll_perform_focus_locked(&mut state);
        true
    }

    fn scroll_matrix_focus_locked(state: &mut EditorViewState) -> bool {
        let next = state.focused_control;
        let opening = state.matrix_scroll;
        let maximum_scroll =
            (state.matrix_content_height - state.matrix_panel_bounds.height).max(0.);
        if next == MATRIX_ADD_CONTROL {
            let bounds = state.matrix_add_bounds;
            if bounds.width > 0. {
                let viewport = state.matrix_viewport_bounds;
                if bounds.y < viewport.y {
                    state.matrix_scroll =
                        (state.matrix_scroll - (viewport.y - bounds.y)).clamp(0., maximum_scroll);
                } else if bounds.bottom() > viewport.bottom() {
                    state.matrix_scroll = (state.matrix_scroll
                        + (bounds.bottom() - viewport.bottom()))
                    .clamp(0., maximum_scroll);
                }
            }
        } else if let Some(slot) = matrix_inspection_control_parts(next) {
            let bounds = state.matrix_inspection_jump_bounds[slot as usize - 1];
            if bounds.width > 0. {
                let viewport = state.matrix_viewport_bounds;
                if bounds.y < viewport.y {
                    state.matrix_scroll =
                        (state.matrix_scroll - (viewport.y - bounds.y)).clamp(0., maximum_scroll);
                } else if bounds.bottom() > viewport.bottom() {
                    state.matrix_scroll = (state.matrix_scroll
                        + (bounds.bottom() - viewport.bottom()))
                    .clamp(0., maximum_scroll);
                }
            }
        } else if let Some((slot, _)) = matrix_control_parts(next)
            && state.matrix_row_pitch > 0.
            && let Some(position) = state.matrix_focus_sequence.iter().position(|control| {
                matrix_control_parts(*control).is_some_and(|(control_slot, _)| control_slot == slot)
            })
        {
            let row_index = position / MATRIX_SLOT_STRIDE;
            let pitch = state.matrix_row_pitch;
            let row_height = (pitch - VM_MATRIX_SECTION_SPACING).max(1.);
            let row_top = row_index as f32 * pitch;
            let row_bottom = row_top + row_height;
            let visible_bottom = state.matrix_scroll + state.matrix_viewport_bounds.height;
            if row_top < state.matrix_scroll {
                state.matrix_scroll = row_top.clamp(0., maximum_scroll);
            } else if row_bottom > visible_bottom {
                state.matrix_scroll =
                    (row_bottom - state.matrix_viewport_bounds.height).clamp(0., maximum_scroll);
            }
        }
        state.matrix_scroll.to_bits() != opening.to_bits()
    }

    fn step_lfo_choice(&self, control: usize, units: f64) -> tresult {
        let Some((lfo_index, lane)) = lfo_control_parts(control) else {
            return kInvalidArgument;
        };
        if lane >= LFO_CHOICE_LANES || units == 0. || !units.is_finite() {
            return kInvalidArgument;
        }
        let (key, wire) = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation || state.lfo_selection != lfo_index + 1 {
                return kResultFalse;
            }
            let Some(lane_view) = state.lfo_choice_views[lane].as_ref() else {
                return kResultFalse;
            };
            let wire = if lane <= 1 {
                let direction = if units.is_sign_negative() {
                    LfoChoiceCycleDirection::Backward
                } else {
                    LfoChoiceCycleDirection::Forward
                };
                let Ok(cycle) = lfo_choice_cycle_view(lane_view, direction) else {
                    return kResultFalse;
                };
                if !cycle.enabled {
                    return kResultFalse;
                }
                let Some(wire) = cycle.target_wire else {
                    return kResultFalse;
                };
                wire
            } else {
                let options = &lane_view.choices;
                if options.is_empty() {
                    return kResultFalse;
                }
                let Some(current) = options.iter().position(|choice| choice.selected) else {
                    return kResultFalse;
                };
                let direction = if units.is_sign_negative() {
                    -1isize
                } else {
                    1isize
                };
                let len = options.len() as isize;
                let mut target = None;
                for step in 1..len {
                    let position = (current as isize + direction * step).rem_euclid(len);
                    let choice = &options[position as usize];
                    if choice.enabled {
                        target = Some(choice.wire.clone());
                        break;
                    }
                }
                let Some(wire) = target else {
                    return kResultFalse;
                };
                wire
            };
            (LFO_LOCAL_KEYS[control - LFO_CONTROL_OFFSET], wire)
        };
        self.scalar
            .lock()
            .unwrap()
            .set_local_choice_wire(key, &wire)
    }

    fn activate_lfo_increment(&self, control: usize) -> tresult {
        let Some((lfo_index, lane)) = lfo_increment_control_parts(control) else {
            return kInvalidArgument;
        };
        let (key, wire) = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation || state.lfo_selection != lfo_index + 1 {
                return kResultFalse;
            }
            let Some(button) = state.lfo_rate_increment_views[lane].as_ref() else {
                return kResultFalse;
            };
            if !button.enabled {
                return kResultFalse;
            }
            let Some(wire) = button.target_wire.clone() else {
                return kResultFalse;
            };
            (button.key.clone(), wire)
        };
        self.scalar
            .lock()
            .unwrap()
            .set_local_choice_wire(&key, &wire)
    }

    fn activate_lfo_sync_free(&self, control: usize) -> tresult {
        let Some((lfo_index, lane)) = lfo_sync_free_control_parts(control) else {
            return kInvalidArgument;
        };
        let bpm = self.host_tempo_context();
        if lane == 1 {
            let cancelled = {
                let mut state = self.state.lock().unwrap();
                if state.page != EditorPage::Modulation || state.lfo_selection != lfo_index + 1 {
                    false
                } else {
                    state.lfo_sync_free_previews[lfo_index].take().is_some()
                }
            };
            return if cancelled { kResultOk } else { kResultFalse };
        }
        let captured = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation || state.lfo_selection != lfo_index + 1 {
                return kResultFalse;
            }
            state.lfo_sync_free_previews[lfo_index]
                .clone()
                .map(|conversion| (conversion, state.lfo_sync_free_host_replacements[lfo_index]))
        };
        if let Some((conversion, captured_host_replacement)) = captured {
            let enabled = {
                let state = self.state.lock().unwrap();
                state.lfo_sync_free_views[0]
                    .as_ref()
                    .is_some_and(|view| view.enabled)
            };
            if !enabled {
                return kResultFalse;
            }
            let mut scalar = self.scalar.lock().unwrap();
            if scalar.host_replacement_sequence() != captured_host_replacement {
                drop(scalar);
                self.state.lock().unwrap().lfo_sync_free_previews[lfo_index] = None;
                return kResultFalse;
            }
            let result = scalar.commit_lfo_sync_to_free(
                &conversion,
                bpm,
                captured_host_replacement,
            );
            if result == kResultOk {
                self.state.lock().unwrap().lfo_sync_free_previews[lfo_index] = None;
            }
            result
        } else {
            let (capture, captured_host_replacement) = {
                let mut scalar = self.scalar.lock().unwrap();
                // Read the replacement generation before mirroring the draft. A
                // concurrent restore can only make this token too old, never
                // authenticate a pre-restore capture as fresh.
                let host_replacement = scalar.host_replacement_sequence();
                (
                    scalar.capture_lfo_sync_to_free(lfo_index + 1, bpm),
                    host_replacement,
                )
            };
            match capture {
                Ok(conversion) => {
                    let mut state = self.state.lock().unwrap();
                    state.lfo_sync_free_previews[lfo_index] = Some(conversion);
                    state.lfo_sync_free_host_replacements[lfo_index] = captured_host_replacement;
                    kResultOk
                }
                Err(_) => kResultFalse,
            }
        }
    }

    fn step_voice_choice(&self, control: usize, units: f64) -> tresult {
        let Some((item, local_index)) = voice_control_parts(control) else {
            return kInvalidArgument;
        };
        if voice_choice_state_index(item).is_none() || units == 0. || !units.is_finite() {
            return kInvalidArgument;
        }
        let (key, wire) = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Voice || !state.voice_lane_enabled[item] {
                return kResultFalse;
            }
            let state_index = voice_choice_state_index(item).unwrap();
            if state.voice_choice_bounds[state_index].width <= 0. {
                return kResultFalse;
            }
            let options = &state.voice_choice_options[state_index];
            if options.is_empty() {
                return kResultFalse;
            }
            let Some(current) = options.iter().position(|choice| choice.selected) else {
                return kResultFalse;
            };
            let direction = if units.is_sign_negative() {
                -1isize
            } else {
                1isize
            };
            let len = options.len() as isize;
            let mut target = None;
            for step in 1..len {
                let position = (current as isize + direction * step).rem_euclid(len);
                let choice = &options[position as usize];
                if choice.enabled {
                    target = Some(choice.wire.clone());
                    break;
                }
            }
            let Some(wire) = target else {
                return kResultFalse;
            };
            (VOICE_LOCAL_KEYS[local_index], wire)
        };
        self.scalar
            .lock()
            .unwrap()
            .set_local_choice_wire(key, &wire)
    }

    fn step_matrix_choice(&self, control: usize, units: f64) -> tresult {
        let Some((slot, lane)) = matrix_control_parts(control) else {
            return kInvalidArgument;
        };
        if lane >= MATRIX_CHOICE_LANES || units == 0. || !units.is_finite() {
            return kInvalidArgument;
        }
        let field = match lane {
            0 => RouteField::Source,
            1 => RouteField::Via,
            _ => RouteField::Destination,
        };
        let wire = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation {
                return kResultFalse;
            }
            let state_index = matrix_choice_state_index(slot, lane);
            if state.matrix_choice_bounds[state_index].width <= 0. {
                return kResultFalse;
            }
            let options = &state.matrix_choice_options[state_index];
            if options.is_empty() {
                return kResultFalse;
            }
            let Some(current) = options.iter().position(|choice| choice.selected) else {
                return kResultFalse;
            };
            let direction = if units.is_sign_negative() {
                -1isize
            } else {
                1isize
            };
            let len = options.len() as isize;
            let mut target = None;
            for step in 1..len {
                let position = (current as isize + direction * step).rem_euclid(len);
                let choice = &options[position as usize];
                if choice.enabled {
                    target = Some(choice.wire.clone());
                    break;
                }
            }
            let Some(wire) = target else {
                return kResultFalse;
            };
            wire
        };
        self.scalar
            .lock()
            .unwrap()
            .set_matrix_route_field(slot, field, &wire)
    }

    fn step_focused_scalar(&self, units: f64, fine: bool) -> tresult {
        let control = self.state.lock().unwrap().focused_control;
        if lfo_control_parts(control).is_some_and(|(_, lane)| lane < LFO_CHOICE_LANES) {
            return self.step_lfo_choice(control, units);
        }
        if matrix_control_parts(control).is_some_and(|(_, lane)| lane < MATRIX_CHOICE_LANES) {
            return self.step_matrix_choice(control, units);
        }
        if voice_control_parts(control)
            .is_some_and(|(item, _)| voice_choice_state_index(item).is_some())
        {
            return self.step_voice_choice(control, units);
        }
        if performance_control_parts(control)
            .is_some_and(|mapping| !self.performance_target_host_backed(mapping))
        {
            if self.begin_scalar_index(control) != kResultOk {
                return kResultFalse;
            }
            let performed = if self.ui_thread_error() {
                kResultFalse
            } else {
                self.scalar
                    .lock()
                    .unwrap()
                    .step_performance_mapping(units, fine)
            };
            let committed = self.commit_scalar();
            return if performed == kResultOk {
                committed
            } else {
                performed
            };
        }
        if self.begin_scalar_index(control) != kResultOk {
            return kResultFalse;
        }
        let performed = if self.ui_thread_error() {
            kResultFalse
        } else {
            self.scalar.lock().unwrap().step_with_fine(units, fine)
        };
        let committed = self.commit_scalar();
        if performed == kResultOk {
            committed
        } else {
            performed
        }
    }

    #[cfg(test)]
    pub(crate) fn cancel_osc1_pos(&self) -> tresult {
        self.cancel_scalar()
    }

    fn close_gesture_without_writeback(&self) {
        let _ = self.finish_gesture(false, true);
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn visual_test_state(&self) -> (bool, u64, f64) {
        let state = self.state.lock().unwrap();
        let osc1 = Self::osc1_index();
        (
            state.hit_regions[osc1].is_some(),
            state.last_visual_revisions[osc1],
            state.last_visual_values[osc1],
        )
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn set_paint_probe(&self, probe: Rc<dyn Fn()>) {
        self.state.lock().unwrap().paint_probe = Some(probe);
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn last_paint_commands(&self) -> Vec<PaintCommand> {
        self.state
            .lock()
            .unwrap()
            .native
            .as_ref()
            .map_or_else(Vec::new, |native| native.last_paint_commands())
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn visual_state_for_control(&self, index: usize) -> (bool, u64, f64) {
        let state = self.state.lock().unwrap();
        (
            state.hit_regions[index].is_some(),
            state.last_visual_revisions[index],
            state.last_visual_values[index],
        )
    }

    #[cfg(test)]
    pub(crate) fn native_handle(&self) -> usize {
        self.state
            .lock()
            .unwrap()
            .native
            .as_ref()
            .map_or(0, |native| native.handle())
    }

    pub(crate) fn set_runloop_handler_ptrs(
        &self,
        event_handler: *mut Linux::IEventHandler,
        timer_handler: *mut Linux::ITimerHandler,
    ) {
        let mut state = self.state.lock().unwrap();
        state.event_handler = event_handler as usize;
        state.timer_handler = timer_handler as usize;
    }

    fn osc1_index() -> usize {
        DESCRIPTORS[..7]
            .iter()
            .position(|descriptor| descriptor.key == "osc1.pos")
            .unwrap_or(2)
    }

    fn scale_point(point: LogicalPoint, scale: f32) -> (i32, i32) {
        (
            (point.x * scale).round() as i32,
            (point.y * scale).round() as i32,
        )
    }

    fn scale_extent(value: f32, scale: f32) -> u32 {
        (value * scale).round().max(1.) as u32
    }

    fn push_arc_commands(
        commands: &mut Vec<PaintCommand>,
        arc: &rizz_vm::forge::control::ArcGeometry,
        color: u32,
        scale: f32,
    ) {
        let width = Self::scale_extent(arc.line_width, scale);
        for points in arc.points.windows(2) {
            let (x1, y1) = Self::scale_point(points[0], scale);
            let (x2, y2) = Self::scale_point(points[1], scale);
            commands.push(PaintCommand::Line {
                x1,
                y1,
                x2,
                y2,
                width,
                color,
            });
        }
    }

    fn modulation_travel_arc(
        track: &rizz_vm::forge::control::ArcGeometry,
        from: f64,
        to: f64,
    ) -> rizz_vm::forge::control::ArcGeometry {
        let sweep = track.end_angle - track.start_angle;
        let start = track.start_angle + sweep * from.clamp(0., 1.) as f32;
        let end = track.start_angle + sweep * to.clamp(0., 1.) as f32;
        let radius = track.radius + 2.2;
        let segments = ((end - start).abs() / 0.08).ceil().max(2.) as usize;
        let points = (0..=segments)
            .map(|index| {
                let angle = start + (end - start) * index as f32 / segments as f32;
                LogicalPoint::new(
                    track.center.x + angle.cos() * radius,
                    track.center.y + angle.sin() * radius,
                )
            })
            .collect();
        rizz_vm::forge::control::ArcGeometry {
            center: track.center,
            radius,
            start_angle: start,
            end_angle: end,
            line_width: 1.4,
            points,
        }
    }

    fn push_modulation_travel_tick(
        commands: &mut Vec<PaintCommand>,
        track: &rizz_vm::forge::control::ArcGeometry,
        normalized: f64,
        color: u32,
        scale: f32,
    ) {
        let sweep = track.end_angle - track.start_angle;
        let angle = track.start_angle + sweep * normalized.clamp(0., 1.) as f32;
        let radius = track.radius + 2.2;
        let inner = LogicalPoint::new(
            track.center.x + angle.cos() * (radius - 2.1),
            track.center.y + angle.sin() * (radius - 2.1),
        );
        let outer = LogicalPoint::new(
            track.center.x + angle.cos() * (radius + 1.7),
            track.center.y + angle.sin() * (radius + 1.7),
        );
        let (x1, y1) = Self::scale_point(inner, scale);
        let (x2, y2) = Self::scale_point(outer, scale);
        commands.push(PaintCommand::Line {
            x1,
            y1,
            x2,
            y2,
            width: 1,
            color,
        });
    }

    fn push_modulation_travel_overlay(
        commands: &mut Vec<PaintCommand>,
        travel: Option<ModulationTravel>,
        paint: &RotaryControlPaint,
        dimmed: bool,
        scale: f32,
    ) {
        let Some(travel) = travel else {
            return;
        };
        let track = &paint.track_arc;
        let negative = if dimmed {
            MOD_TRAVEL_DIMMED_COLOR
        } else {
            MOD_TRAVEL_NEGATIVE_COLOR
        };
        let positive = if dimmed {
            MOD_TRAVEL_DIMMED_COLOR
        } else {
            MOD_TRAVEL_POSITIVE_COLOR
        };
        if travel.base - travel.low > 0.000_5 {
            let arc = Self::modulation_travel_arc(track, travel.low, travel.base);
            Self::push_arc_commands(commands, &arc, negative, scale);
        }
        if travel.high - travel.base > 0.000_5 {
            let arc = Self::modulation_travel_arc(track, travel.base, travel.high);
            Self::push_arc_commands(commands, &arc, positive, scale);
        }
        Self::push_modulation_travel_tick(
            commands,
            track,
            travel.low,
            if !dimmed && travel.low <= 0.000_5 {
                MOD_TRAVEL_CLIPPED_COLOR
            } else if dimmed {
                MOD_TRAVEL_DIMMED_COLOR
            } else {
                MOD_TRAVEL_UNCLIPPED_COLOR
            },
            scale,
        );
        Self::push_modulation_travel_tick(
            commands,
            track,
            travel.high,
            if !dimmed && travel.high >= 0.999_5 {
                MOD_TRAVEL_CLIPPED_COLOR
            } else if dimmed {
                MOD_TRAVEL_DIMMED_COLOR
            } else {
                MOD_TRAVEL_UNCLIPPED_COLOR
            },
            scale,
        );
        Self::push_modulation_travel_tick(
            commands,
            track,
            travel.base,
            if dimmed {
                MOD_TRAVEL_DIMMED_COLOR
            } else {
                MOD_TRAVEL_BASE_COLOR
            },
            scale,
        );
    }

    fn push_circle(
        commands: &mut Vec<PaintCommand>,
        circle: rizz_vm::forge::control::CircleGeometry,
        color: u32,
        scale: f32,
    ) {
        let diameter = Self::scale_extent(circle.radius * 2., scale);
        commands.push(PaintCommand::FillArc {
            x: ((circle.center.x - circle.radius) * scale).round() as i32,
            y: ((circle.center.y - circle.radius) * scale).round() as i32,
            width: diameter,
            height: diameter,
            start: 0,
            extent: 360 * 64,
            color,
        });
    }

    fn push_rect_outline(
        commands: &mut Vec<PaintCommand>,
        rect: LogicalRect,
        color: u32,
        scale: f32,
    ) {
        let (x1, y1) = Self::scale_point(LogicalPoint::new(rect.x, rect.y), scale);
        let (x2, y2) = Self::scale_point(LogicalPoint::new(rect.right(), rect.bottom()), scale);
        for (xa, ya, xb, yb) in [
            (x1, y1, x2, y1),
            (x2, y1, x2, y2),
            (x2, y2, x1, y2),
            (x1, y2, x1, y1),
        ] {
            commands.push(PaintCommand::Line {
                x1: xa,
                y1: ya,
                x2: xb,
                y2: yb,
                width: 1,
                color,
            });
        }
    }

    fn push_centered_text(
        commands: &mut Vec<PaintCommand>,
        text: &str,
        center: LogicalPoint,
        font_size: f32,
        color: u32,
        scale: f32,
    ) {
        // Core X11 fonts do not expose the exact width through the minimal GC
        // backend. The shared view supplies center anchors; this host-owned
        // approximation only positions those anchors for rasterization.
        let estimated_width = text.len() as f32 * font_size * 0.55;
        let point = LogicalPoint::new(
            center.x - estimated_width * 0.5,
            center.y + font_size * 0.35,
        );
        let (x, y) = Self::scale_point(point, scale);
        commands.push(PaintCommand::Text {
            x,
            y,
            text: text.to_owned(),
            font_size: (font_size * scale).round().max(1.) as u32,
            color,
        });
    }

    fn push_top_centered_text(
        commands: &mut Vec<PaintCommand>,
        text: &str,
        top_center: LogicalPoint,
        font_size: f32,
        color: u32,
        scale: f32,
    ) {
        // The shared rotary contract anchors captions by their top edge. Both
        // native backends consume the command position as a text baseline, so
        // move by the approximate ascent rather than vertically centering the
        // caption on that edge.
        let estimated_width = text.len() as f32 * font_size * 0.55;
        let point = LogicalPoint::new(
            top_center.x - estimated_width * 0.5,
            top_center.y + font_size * 0.85,
        );
        let (x, y) = Self::scale_point(point, scale);
        commands.push(PaintCommand::Text {
            x,
            y,
            text: text.to_owned(),
            font_size: (font_size * scale).round().max(1.) as u32,
            color,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_audition_section_commands(
        commands: &mut Vec<PaintCommand>,
        touch: &AuditionTouch,
        keybed: &Keybed,
        keybed_error: Option<&str>,
        geometry: AuditionSectionGeometry,
        focused: bool,
        focused_control: usize,
        scale: f32,
        audition_bounds: &mut [LogicalRect; AUDITION_SURFACE_COUNT],
        keybed_control_bounds: &mut [LogicalRect; KEYBED_CONTROL_SURFACE_COUNT],
        keybed_frame_out: &mut Option<KeybedFrame>,
        status_bounds: &mut LogicalRect,
        scroll: f32,
    ) -> Option<(LogicalRect, f32)> {
        let view = audition_touch_view(touch, geometry.width, geometry.content_height).ok()?;
        let panel = LogicalRect::new(
            geometry.origin.x - 4.,
            geometry.origin.y - 3.,
            geometry.width + 8.,
            geometry.height + 6.,
        );
        push_logical_fill_rect(commands, panel, 0x0017_2027, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);
        push_left_text(
            commands,
            &view.title,
            LogicalPoint::new(geometry.origin.x + 4., geometry.origin.y + 3.),
            8.5,
            0x0072_7f89,
            scale,
        );
        let content_origin = geometry.content_origin;
        let viewport = LogicalRect::new(
            content_origin.x,
            content_origin.y,
            geometry.width,
            geometry.visible_content_height,
        );
        let scroll = scroll.clamp(0., (geometry.content_height - viewport.height).max(0.));
        push_logical_clip(commands, viewport, scale);
        let controls = [
            view.key_control.clone(),
            view.velocity_control.clone(),
            view.soft_control.clone(),
            view.hard_control.clone(),
            view.hold_control.clone(),
            view.compare_control.clone(),
        ];
        for (index, control) in controls.iter().enumerate() {
            let bounds = LogicalRect::new(
                content_origin.x + control.bounds.x,
                content_origin.y + control.bounds.y - scroll,
                control.bounds.width,
                control.bounds.height,
            );
            audition_bounds[index] = bounds;
            let active = control.selected
                || (control.kind == AuditionControlKind::Hold && view.held_count > 0);
            push_logical_fill_rect(
                commands,
                bounds,
                if active { 0x0027_4a42 } else { 0x0027_313a },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == audition_control_index(index) {
                    0x0075_c7aa
                } else if active {
                    0x00b7_95ff
                } else {
                    0x0039_434e
                },
                scale,
            );
            let label = clipped_text(&control.label, bounds.width - 8., 7.5);
            let value = clipped_text(&control.value_text, bounds.width - 8., 8.5);
            Self::push_centered_text(
                commands,
                &label,
                LogicalPoint::new(bounds.center().x, bounds.y + bounds.height * 0.34),
                7.5,
                if active { 0x00e5_f0ea } else { 0x0072_7f89 },
                scale,
            );
            Self::push_centered_text(
                commands,
                &value,
                LogicalPoint::new(bounds.center().x, bounds.y + bounds.height * 0.72),
                8.5,
                0x00e5_f0ea,
                scale,
            );
        }
        let touch_height = audition_touch_required_height(geometry.width).ok()?;
        let keybed_height = keybed_required_height(geometry.width, keybed.octave()).ok()?;
        let keybed_title_y = content_origin.y + touch_height + AUDITION_SECTION_SPACING - scroll;
        let keybed_visual = keybed_view(keybed, geometry.width, keybed_height).ok()?;
        push_left_text(
            commands,
            &keybed_visual.title,
            LogicalPoint::new(content_origin.x + 4., keybed_title_y),
            8.,
            0x0072_7f89,
            scale,
        );
        let keybed_origin = LogicalPoint::new(
            content_origin.x,
            keybed_title_y + KEYBED_SUBSECTION_TITLE_HEIGHT,
        );
        let keybed_frame = translated_keybed_frame(&keybed_visual.frame, keybed_origin);
        *keybed_frame_out = Some(keybed_frame.clone());
        let keybed_controls = [
            keybed_visual.octave_control.clone(),
            keybed_visual.velocity_control.clone(),
            keybed_visual.pedal_control.clone(),
        ];
        for (index, control) in keybed_controls.iter().enumerate() {
            let bounds = logical_offset_rect(control.bounds, keybed_origin);
            keybed_control_bounds[index] = bounds;
            let active = control.active;
            push_logical_fill_rect(
                commands,
                bounds,
                if active { 0x0027_4a42 } else { 0x0027_313a },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == keybed_control_index(index) {
                    0x0075_c7aa
                } else if active {
                    0x00b7_95ff
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &clipped_text(&control.label, bounds.width - 6., 7.),
                LogicalPoint::new(bounds.center().x, bounds.y + bounds.height * 0.34),
                7.,
                if active { 0x00e5_f0ea } else { 0x0072_7f89 },
                scale,
            );
            Self::push_centered_text(
                commands,
                &clipped_text(&control.value_text, bounds.width - 6., 8.),
                LogicalPoint::new(bounds.center().x, bounds.y + bounds.height * 0.72),
                8.,
                0x00e5_f0ea,
                scale,
            );
        }
        for key in keybed_visual
            .white_keys
            .iter()
            .chain(&keybed_visual.black_keys)
        {
            let bounds = logical_offset_rect(key.bounds, keybed_origin);
            let color = match (key.black, key.visual_state) {
                (false, KeybedKeyVisualState::Released) => 0x00d8_dde2,
                (false, KeybedKeyVisualState::Physical) => 0x0075_c7aa,
                (false, KeybedKeyVisualState::Latched) => 0x0058_4774,
                (false, KeybedKeyVisualState::PhysicalAndLatched) => 0x004f_7786,
                (true, KeybedKeyVisualState::Released) => 0x0010_1418,
                (true, KeybedKeyVisualState::Physical) => 0x0027_8f78,
                (true, KeybedKeyVisualState::Latched) => 0x00b7_95ff,
                (true, KeybedKeyVisualState::PhysicalAndLatched) => 0x0067_5fa0,
            };
            push_logical_fill_rect(commands, bounds, color, scale);
            Self::push_rect_outline(
                commands,
                bounds,
                if key.black {
                    if key.held || key.sustained {
                        0x00e5_f0ea
                    } else {
                        0x0039_434e
                    }
                } else {
                    0x0010_1418
                },
                scale,
            );
            for marker in &key.markers {
                let marker_bounds = logical_offset_rect(marker.bounds, keybed_origin);
                match marker.kind {
                    KeybedKeyMarker::PhysicalPress => {
                        let left = LogicalPoint::new(marker_bounds.x, marker_bounds.y);
                        let middle =
                            LogicalPoint::new(marker_bounds.center().x, marker_bounds.bottom());
                        let right = LogicalPoint::new(marker_bounds.right(), marker_bounds.y);
                        push_logical_line(commands, left, middle, 1.4, 0x00f2_f6f4, scale);
                        push_logical_line(commands, middle, right, 1.4, 0x00f2_f6f4, scale);
                    }
                    KeybedKeyMarker::Latch => {
                        push_logical_fill_rect(commands, marker_bounds, 0x00f2_f6f4, scale);
                    }
                }
            }
            if !key.black
                && key.note_name.starts_with('C')
                && !key.note_name.contains('#')
                && bounds.width >= 14.
            {
                Self::push_centered_text(
                    commands,
                    &key.note_name,
                    LogicalPoint::new(bounds.center().x, bounds.bottom() - 5.),
                    5.5,
                    if key.held || key.sustained {
                        0x00f2_f6f4
                    } else {
                        0x0039_434e
                    },
                    scale,
                );
            }
        }
        let keybed_status = logical_offset_rect(keybed_visual.frame.status_bounds, keybed_origin);
        let keybed_status_text = keybed_error.unwrap_or(keybed_visual.status_text.as_str());
        push_left_text(
            commands,
            &clipped_text(keybed_status_text, keybed_status.width - 8., 7.5),
            LogicalPoint::new(keybed_status.x + 4., keybed_status.y + 2.),
            7.5,
            if keybed_error.is_some() {
                0x00e0_6155
            } else if keybed_visual.held_count > 0 {
                0x00b7_95ff
            } else {
                0x0072_7f89
            },
            scale,
        );
        let status = LogicalRect::new(
            content_origin.x + view.frame.status_bounds.x,
            content_origin.y + view.frame.status_bounds.y - scroll,
            view.frame.status_bounds.width,
            view.frame.status_bounds.height,
        );
        *status_bounds = status;
        push_left_text(
            commands,
            &clipped_text(&view.status_text, status.width - 8., 8.5),
            LogicalPoint::new(status.x + 4., status.y + 3.),
            8.5,
            if view.held_count > 0 {
                0x00b7_95ff
            } else {
                0x0072_7f89
            },
            scale,
        );
        commands.push(PaintCommand::PopClip);
        Some((viewport, scroll))
    }

    fn push_rotary_control_commands(
        commands: &mut Vec<PaintCommand>,
        paint: &RotaryControlPaint,
        text: &RotaryControlText,
        gesture: ScalarGestureVisualState,
        scale: f32,
    ) {
        Self::push_rotary_control_commands_dimmed(commands, paint, text, gesture, false, scale);
    }

    fn push_rotary_control_commands_dimmed(
        commands: &mut Vec<PaintCommand>,
        paint: &RotaryControlPaint,
        text: &RotaryControlText,
        gesture: ScalarGestureVisualState,
        dimmed: bool,
        scale: f32,
    ) {
        Self::push_arc_commands(commands, &paint.track_arc, 0x0039_434e, scale);
        if let Some(value_arc) = paint.value_arc.as_ref() {
            Self::push_arc_commands(
                commands,
                value_arc,
                if dimmed { 0x0049_535c } else { 0x0075_c7aa },
                scale,
            );
        }
        Self::push_circle(commands, paint.shadow, 0x0007_090b, scale);
        let body_color = if gesture == ScalarGestureVisualState::Active {
            0x0031_3d47
        } else if dimmed {
            0x001d_242b
        } else {
            0x0027_313a
        };
        Self::push_circle(commands, paint.body, body_color, scale);
        let (x1, y1) = Self::scale_point(paint.indicator.start, scale);
        let (x2, y2) = Self::scale_point(paint.indicator.end, scale);
        commands.push(PaintCommand::Line {
            x1,
            y1,
            x2,
            y2,
            width: Self::scale_extent(paint.indicator.width, scale),
            color: if dimmed { 0x0072_7f89 } else { 0x00e5_f0ea },
        });
        if let Some(focus_rect) = paint.focus_rect {
            Self::push_rect_outline(commands, focus_rect, 0x0075_c7aa, scale);
        }
        // Dense compact captions may use the horizontal clearance between
        // rotary bodies, but never more than the canonical 76-point bend-control
        // pitch. Native backends receive the logical font size separately.
        let text_width = (paint.body.radius * 5.4).clamp(40., 76.);
        let caption = clipped_text(&text.caption, text_width, text.caption_font_size);
        let value = clipped_text(&text.value, text_width, text.value_font_size);
        Self::push_top_centered_text(
            commands,
            &caption,
            text.caption_position,
            text.caption_font_size,
            if dimmed { 0x005d_6973 } else { 0x009a_a8b2 },
            scale,
        );
        Self::push_centered_text(
            commands,
            &value,
            text.value_position,
            text.value_font_size,
            if dimmed { 0x0072_7f89 } else { 0x00f2_f6f4 },
            scale,
        );
    }

    fn push_exact_entry_commands(
        commands: &mut Vec<PaintCommand>,
        rect: LogicalRect,
        entry: &ExactEntryState,
        scale: f32,
    ) {
        push_logical_fill_rect(commands, rect, 0x000b_1015, scale);
        Self::push_rect_outline(
            commands,
            rect,
            if entry.error.is_some() {
                0x00e0_6155
            } else {
                0x0075_c7aa
            },
            scale,
        );
        let has_error = entry.error.is_some();
        let font_size = if has_error { 7. } else { 8.5 };
        let inset = 4.;
        let text_top = if has_error {
            rect.y + 0.5
        } else {
            rect.y + 3.5
        };
        let placeholder = entry.sync_fit.is_some() && entry.text.is_empty();
        let entry_text = if placeholder {
            "cycles in beats"
        } else {
            entry.text.as_str()
        };
        let text = clipped_text(entry_text, rect.width - inset * 2., font_size);
        push_left_text(
            commands,
            &text,
            LogicalPoint::new(rect.x + inset, text_top),
            font_size,
            if placeholder { 0x0072_7f89 } else { 0x00f2_f6f4 },
            scale,
        );
        let prefix_width = entry.text[..entry.cursor.min(entry.text.len())]
            .chars()
            .count() as f32
            * font_size
            * 0.56;
        let caret_x = (rect.x + inset + prefix_width).min(rect.right() - 2.);
        let caret_bottom = if has_error {
            text_top + font_size + 1.
        } else {
            rect.bottom() - 3.
        };
        let (x1, y1) = Self::scale_point(LogicalPoint::new(caret_x, text_top), scale);
        let (_, y2) = Self::scale_point(LogicalPoint::new(caret_x, caret_bottom), scale);
        commands.push(PaintCommand::Line {
            x1,
            y1,
            x2: x1,
            y2,
            width: 1,
            color: 0x00f2_f6f4,
        });
        if let Some(error) = entry.error.as_ref() {
            let error_font = 5.8;
            push_left_text(
                commands,
                &clipped_text(error, rect.width - 2., error_font),
                LogicalPoint::new(rect.x + 1., rect.bottom() - error_font - 1.),
                error_font,
                0x00e0_6155,
                scale,
            );
        }
    }

    fn push_peak_indicator_commands(
        commands: &mut Vec<PaintCommand>,
        meter: &OutputPeakMeter,
        input: PeakSectionPaintInput,
        output_reset_bounds: &mut LogicalRect,
    ) -> Option<()> {
        let PeakSectionPaintInput {
            origin,
            width,
            height,
            focused,
            scale,
        } = input;
        let view = peak_indicator_view(meter, width, height).ok()?;
        let panel = LogicalRect::new(origin.x, origin.y, width, view.frame.required_height);
        push_logical_fill_rect(commands, panel, 0x0017_2027, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);
        let title = logical_offset_rect(view.frame.title_bounds, origin);
        push_left_text(
            commands,
            "OUTPUT / SAMPLE PEAK",
            LogicalPoint::new(title.x + 10., title.y + 4.),
            8.5,
            0x0089_d7c4,
            scale,
        );
        let clip = logical_offset_rect(view.frame.clip_bounds, origin);
        let clipping_color = clipping_hold_color(view.clipping);
        push_logical_fill_rect(commands, clip, 0x0010_1418, scale);
        Self::push_rect_outline(commands, clip, clipping_color, scale);
        Self::push_centered_text(
            commands,
            &clipped_text(view.clipping_text, clip.width - 8., 7.5),
            clip.center(),
            7.5,
            clipping_color,
            scale,
        );
        let status = logical_offset_rect(view.frame.status_bounds, origin);
        let host_status_text = output_peak_host_status_text(view.status, &view.status_text);
        push_left_text(
            commands,
            &clipped_text(&host_status_text, status.width - 20., 8.5),
            LogicalPoint::new(status.x + 10., status.y + 4.),
            8.5,
            peak_status_color(view.status),
            scale,
        );

        let meter_outer = logical_offset_rect(view.frame.meter_bounds, origin);
        let meter_rect = LogicalRect::new(
            meter_outer.x + 10.,
            meter_outer.y,
            (meter_outer.width - 20.).max(1.),
            meter_outer.height,
        );
        push_logical_fill_rect(commands, meter_rect, 0x0010_1418, scale);
        Self::push_rect_outline(commands, meter_rect, 0x0039_434e, scale);
        let full_x = meter_rect.x + meter_rect.width * view.full_scale_position;
        push_logical_line(
            commands,
            LogicalPoint::new(full_x, meter_rect.y + 2.),
            LogicalPoint::new(full_x, meter_rect.bottom() - 2.),
            1.,
            0x00d7_a24a,
            scale,
        );
        if view.status != PeakIndicatorStatus::Unavailable {
            let lane_gap = if view.frame.compact { 5. } else { 4. };
            let lane_height = ((meter_rect.height - lane_gap - 8.) * 0.5).max(3.);
            let lanes = [
                (meter_rect.y + 4., view.current_left_position, 0x0089_d7c4),
                (
                    meter_rect.y + 4. + lane_height + lane_gap,
                    view.current_right_position,
                    0x00b8_88e8,
                ),
            ];
            for (top, position, color) in lanes {
                let lane =
                    LogicalRect::new(meter_rect.x + 3., top, meter_rect.width - 6., lane_height);
                push_logical_fill_rect(commands, lane, 0x0020_2931, scale);
                let fill_width = lane.width * position.clamp(0., 1.);
                if fill_width > 0. {
                    push_logical_fill_rect(
                        commands,
                        LogicalRect::new(lane.x, lane.y, fill_width, lane.height),
                        if view.status == PeakIndicatorStatus::OverFullScale {
                            0x00e0_6155
                        } else {
                            color
                        },
                        scale,
                    );
                }
            }
            let held_color = peak_status_color(view.status);
            for position in [view.held_left_position, view.held_right_position] {
                let x = meter_rect.x + meter_rect.width * position.clamp(0., 1.);
                push_logical_line(
                    commands,
                    LogicalPoint::new(x, meter_rect.y + 1.),
                    LogicalPoint::new(x, meter_rect.bottom() - 1.),
                    1.5,
                    held_color,
                    scale,
                );
            }
        }

        let value = logical_offset_rect(view.frame.value_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.value_text, value.width - 12., 8.),
            LogicalPoint::new(value.x + 6., value.y + 4.),
            8.,
            0x00c4_d0d6,
            scale,
        );
        let reset = logical_offset_rect(view.reset.bounds, origin);
        *output_reset_bounds = reset;
        push_logical_fill_rect(
            commands,
            reset,
            if view.reset.enabled {
                0x0027_313a
            } else {
                0x001b_2229
            },
            scale,
        );
        Self::push_rect_outline(
            commands,
            reset,
            if focused {
                0x00e5_f0ea
            } else if view.reset.enabled {
                0x0039_434e
            } else {
                0x0028_3037
            },
            scale,
        );
        Self::push_centered_text(
            commands,
            view.reset.label,
            reset.center(),
            8.5,
            if view.reset.enabled {
                0x00e5_f0ea
            } else {
                0x0072_7f89
            },
            scale,
        );
        Some(())
    }

    fn push_env_time_ruler(
        commands: &mut Vec<PaintCommand>,
        preview_bounds: LogicalRect,
        preview: &EnvelopeAdsrPreviewView,
        scale: f32,
    ) {
        let strip = LogicalRect::new(
            preview_bounds.x,
            preview_bounds.bottom() - ENV_TIME_RULER_HEIGHT,
            preview_bounds.width,
            ENV_TIME_RULER_HEIGHT,
        );
        push_logical_fill_rect(commands, strip, 0x000f_151a, scale);
        let axis_y = strip.y + 4.;
        push_logical_line(
            commands,
            LogicalPoint::new(strip.x, axis_y),
            LogicalPoint::new(strip.right(), axis_y),
            1.,
            0x0039_434e,
            scale,
        );
        for quarter in 1..4 {
            let x = strip.x + strip.width * quarter as f32 / 4.;
            push_logical_line(
                commands,
                LogicalPoint::new(x, axis_y - 1.),
                LogicalPoint::new(x, axis_y + 2.5),
                1.,
                0x0039_434e,
                scale,
            );
        }

        let total = preview.total_seconds.max(f32::EPSILON);
        let mut ticks = Vec::with_capacity(5);
        ticks.push((0., 0.));
        for handle in preview.handles {
            let x = handle.x.clamp(0., 1.);
            ticks.push((x, x * total));
        }
        ticks.push((1., total));
        for (normalized, _) in &ticks {
            let x = strip.x + strip.width * normalized;
            push_logical_line(
                commands,
                LogicalPoint::new(x, axis_y - 2.),
                LogicalPoint::new(x, strip.bottom() - 5.),
                1.,
                ENV_TIME_RULER_TICK_COLOR,
                scale,
            );
        }

        // Interior shared handle landmarks are more useful than the trivial
        // zero label, so zero is only emitted when it does not collide. Labels
        // remain inside the strip at both endpoints and positions scale with
        // the host-resized preview rather than being re-derived in pixels.
        let mut label_marks = Vec::with_capacity(5);
        for handle in preview.handles {
            let x = handle.x.clamp(0., 1.);
            label_marks.push((x, x * total));
        }
        label_marks.push((1., total));
        label_marks.push((0., 0.));
        let font_size = 6.2;
        let minimum_gap = if strip.width < 420. { 30. } else { 38. };
        let mut drawn_centers: Vec<f32> = Vec::with_capacity(label_marks.len());
        for (normalized, seconds) in label_marks {
            let text = envelope_time_ruler_text(seconds);
            let estimated_width = text.len() as f32 * font_size * 0.55 + 4.;
            let x = strip.x + strip.width * normalized;
            let min_center = strip.x + estimated_width * 0.5;
            let max_center = strip.right() - estimated_width * 0.5;
            let center_x = if min_center <= max_center {
                x.clamp(min_center, max_center)
            } else {
                strip.x + strip.width * 0.5
            };
            if drawn_centers
                .iter()
                .any(|drawn| (center_x - *drawn).abs() < minimum_gap)
            {
                continue;
            }
            drawn_centers.push(center_x);
            Self::push_centered_text(
                commands,
                &text,
                LogicalPoint::new(center_x, strip.y + 10.2),
                font_size,
                0x009e_a8ad,
                scale,
            );
        }
    }

    fn push_env_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &rizz_vm::forge::Draft,
        input: EnvSectionPaintInput,
        hits: EnvSectionHitTargets<'_>,
    ) -> Option<()> {
        let EnvSectionPaintInput {
            origin,
            width,
            height,
            selection,
            focused,
            focused_control,
            gesture_control,
            scale,
        } = input;
        let EnvSectionHitTargets {
            hit_regions,
            retrigger_bounds,
            selector_bounds,
            reset_bounds,
            reset_enabled,
        } = hits;
        let view = envelope_adsr_view(draft, selection, width, height).ok()?;
        let target_selection = envelope_target_selection_view(draft, selection).ok()?;
        let panel = LogicalRect::new(origin.x, origin.y, width, height);
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);

        let title_bounds = logical_offset_rect(view.frame.title_bounds, origin);
        push_left_text(
            commands,
            &view.title,
            LogicalPoint::new(title_bounds.x + 8., title_bounds.y + 3.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        let button_width = 34.;
        let button_height = 15.;
        let button_spacing = 3.;
        let selector_right = title_bounds.right() - 6.;
        for target in &target_selection.targets {
            let index = target.number - 1;
            let x = selector_right
                - (3 - index) as f32 * button_width
                - (2 - index) as f32 * button_spacing;
            let bounds = LogicalRect::new(x, title_bounds.y + 1.5, button_width, button_height);
            selector_bounds[index] = bounds;
            push_logical_fill_rect(
                commands,
                bounds,
                if target.selected {
                    0x0027_4a42
                } else {
                    0x0027_313a
                },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == env_target_control_index(index) {
                    0x00e5_f0ea
                } else if target.selected {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &format!("E{}·{}", target.number, target.assigned_target_count),
                bounds.center(),
                7.,
                if target.changed_control_count > 0 {
                    0x00e5_f0ea
                } else {
                    0x009e_a8ad
                },
                scale,
            );
        }
        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(
                &format!("{} · {}", view.status_text, view.routes_text),
                width - 16.,
                8.5,
            ),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );

        let preview = logical_offset_rect(view.preview.bounds, origin);
        push_logical_fill_rect(commands, preview, 0x000c_1115, scale);
        let sustain_x = preview.x + preview.width * view.preview.sustain_start_x;
        let sustain_width =
            preview.width * (view.preview.sustain_end_x - view.preview.sustain_start_x);
        push_logical_fill_rect(
            commands,
            LogicalRect::new(
                sustain_x,
                preview.y + 1.,
                sustain_width,
                preview.height - 2.,
            ),
            0x0015_2b25,
            scale,
        );
        let gate_logical_x = preview.x + preview.width * view.preview.gate_off_x;
        let (gate_x, gate_y1) =
            Self::scale_point(LogicalPoint::new(gate_logical_x, preview.y), scale);
        let (_, gate_y2) =
            Self::scale_point(LogicalPoint::new(gate_logical_x, preview.bottom()), scale);
        commands.push(PaintCommand::Line {
            x1: gate_x,
            y1: gate_y1,
            x2: gate_x,
            y2: gate_y2,
            width: 1,
            color: 0x0072_7f89,
        });
        let preview_plot_height = (preview.bottom()
            - ENV_TIME_RULER_HEIGHT
            - preview.y
            - 6.)
            .max(1.);
        let sample_count = view.preview.samples.len();
        if sample_count > 1 {
            let plot_width = (preview.width - 8.).max(1.);
            let plot_height = preview_plot_height;
            let point_at = |index: usize| {
                let sample = view.preview.samples[index].clamp(0., 1.);
                LogicalPoint::new(
                    preview.x + 4. + plot_width * index as f32 / (sample_count - 1) as f32,
                    preview.y + 4. + (1. - sample) * plot_height,
                )
            };
            for index in 0..sample_count - 1 {
                let (x1, y1) = Self::scale_point(point_at(index), scale);
                let (x2, y2) = Self::scale_point(point_at(index + 1), scale);
                commands.push(PaintCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 1,
                    color: 0x0075_c7aa,
                });
            }
        }
        for handle in view.preview.handles {
            let plot_height = preview_plot_height;
            let center = LogicalPoint::new(
                preview.x + preview.width * handle.x,
                preview.y + 4. + (1. - handle.level) * plot_height,
            );
            Self::push_circle(
                commands,
                rizz_vm::forge::control::CircleGeometry { center, radius: 3. },
                0x00e5_f0ea,
                scale,
            );
        }
        Self::push_env_time_ruler(commands, preview, &view.preview, scale);
        if preview.width >= 220. {
            let rows_width = (preview.width * 0.43).min(260.);
            let rows_x = preview.right() - rows_width - 5.;
            for (row_index, row) in view.assigned_routes.iter().take(4).enumerate() {
                push_left_text(
                    commands,
                    &clipped_text(&row.summary, rows_width, 7.),
                    LogicalPoint::new(rows_x, preview.y + 4. + row_index as f32 * 10.5),
                    7.,
                    match row.role {
                        rizz_vm::forge::envelope::EnvelopeRouteRole::Source => 0x0075_c7aa,
                        rizz_vm::forge::envelope::EnvelopeRouteRole::Via => 0x00c9_a227,
                    },
                    scale,
                );
            }
        }

        for (index, control) in view
            .adsr_controls
            .iter()
            .chain(view.curve_controls.iter())
            .enumerate()
        {
            let snapshot = ScalarSnapshot::bind(draft, &control.key)?;
            let bounds = logical_offset_rect(control.bounds, origin);
            let control_index = ENV_CONTROL_OFFSET + index;
            let gesture = if gesture_control == Some(control_index) {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control_index,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&control.key),
                &rotary.paint,
                false,
                scale,
            );
            hit_regions[index] = Some(rotary.layout);
        }

        let choice_bounds = logical_offset_rect(view.retrigger.bounds, origin);
        *retrigger_bounds = choice_bounds;
        push_logical_fill_rect(commands, choice_bounds, 0x0027_313a, scale);
        Self::push_rect_outline(
            commands,
            choice_bounds,
            if focused && focused_control == ENV_RETRIGGER_CONTROL {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        push_left_text(
            commands,
            &clipped_text(
                &format!("Retrigger · {}", view.retrigger.value),
                choice_bounds.width - 12.,
                8.5,
            ),
            LogicalPoint::new(choice_bounds.x + 6., choice_bounds.y + 4.),
            8.5,
            0x00e5_f0ea,
            scale,
        );

        let reset = logical_offset_rect(view.reset.bounds, origin);
        *reset_bounds = reset;
        *reset_enabled = view.reset.enabled;
        push_logical_fill_rect(
            commands,
            reset,
            if view.reset.enabled {
                0x0027_313a
            } else {
                0x001b_2229
            },
            scale,
        );
        Self::push_rect_outline(
            commands,
            reset,
            if focused && focused_control == ENV_RESET_CONTROL {
                0x00e5_f0ea
            } else if view.reset.enabled {
                0x0039_434e
            } else {
                0x0028_3037
            },
            scale,
        );
        let reset_text = if view.reset.enabled {
            format!("Reset · {}", view.reset.changed_control_count)
        } else {
            view.reset.label.clone()
        };
        Self::push_centered_text(
            commands,
            &reset_text,
            reset.center(),
            8.,
            if view.reset.enabled {
                0x00e5_f0ea
            } else {
                0x0072_7f89
            },
            scale,
        );
        Some(())
    }

    fn push_filter_choice_commands(
        commands: &mut Vec<PaintCommand>,
        bounds: LogicalRect,
        caption: &str,
        value: &str,
        focused: bool,
        scale: f32,
    ) {
        push_logical_fill_rect(commands, bounds, 0x0027_313a, scale);
        Self::push_rect_outline(
            commands,
            bounds,
            if focused { 0x0075_c7aa } else { 0x0039_434e },
            scale,
        );
        push_left_text(
            commands,
            &clipped_text(&format!("{caption} · {value}"), bounds.width - 12., 8.5),
            LogicalPoint::new(bounds.x + 6., bounds.y + 4.),
            8.5,
            0x00e5_f0ea,
            scale,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn push_filter_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: FilterSectionGeometry,
        view: &FilterResponseSectionView,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        scale: f32,
        show_selector: bool,
        host_hit_regions: &mut [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT],
        resonance_hit_regions: &mut [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT],
        choice_bounds: &mut [LogicalRect; 6],
        preview_bounds: &mut [LogicalRect; 2],
        direct_enabled: &mut [bool; 2],
        frequency_rulers: &mut [Option<FilterFrequencyRulerView>; 2],
        frequency_ruler_bounds: &mut [LogicalRect; 2],
        frequency_errors: &[Option<String>; 2],
        frequency_inspections: &mut [Option<FrequencyInspectionView>; 2],
        pair_interval_state: &mut Option<FilterPairIntervalView>,
        pair_interval_bounds_state: &mut LogicalRect,
        linked_transpose_state: &mut Option<FilterLinkedTransposeView>,
        linked_transpose_bounds_state: &mut LogicalRect,
        selector_bounds: &mut [LogicalRect; 2],
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);

        let title_bounds = logical_offset_rect(view.frame.title_bounds, origin);
        push_left_text(
            commands,
            &view.title,
            LogicalPoint::new(title_bounds.x + 8., title_bounds.y + 3.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        if show_selector {
            let button_width = 38.;
            let button_height = 16.;
            let y = title_bounds.y + 1.;
            let x2 = title_bounds.right() - 8. - button_width;
            let x1 = x2 - 4. - button_width;
            for (index, x) in [x1, x2].into_iter().enumerate() {
                let bounds = LogicalRect::new(x, y, button_width, button_height);
                selector_bounds[index] = bounds;
                let active = index + 1 == view.number;
                push_logical_fill_rect(
                    commands,
                    bounds,
                    if active { 0x0027_4a42 } else { 0x0027_313a },
                    scale,
                );
                Self::push_rect_outline(
                    commands,
                    bounds,
                    if active { 0x0075_c7aa } else { 0x0039_434e },
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    if index == 0 { "F1" } else { "F2" },
                    bounds.center(),
                    7.5,
                    0x00e5_f0ea,
                    scale,
                );
            }
        }

        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        let pair_interval = filter_pair_interval_view(draft, status_bounds).ok()?;
        let linked_transpose = filter_linked_transpose_view(draft, status_bounds).ok()?;
        let show_pair_interval = show_selector || view.number == 1;
        if show_pair_interval && pair_interval_state.is_none() {
            *pair_interval_state = Some(pair_interval.clone());
            *pair_interval_bounds_state = status_bounds;
        }
        if show_pair_interval && linked_transpose_state.is_none() {
            *linked_transpose_state = Some(linked_transpose.clone());
            *linked_transpose_bounds_state = status_bounds;
        }
        let base_status_text = if show_pair_interval {
            format!(
                "{} · {} · {}",
                pair_interval.text, linked_transpose.text, view.status_text
            )
        } else {
            view.status_text.clone()
        };
        let frequency_error = frequency_errors[view.number - 1].as_ref();
        let status_text = frequency_error.map_or_else(
            || base_status_text.clone(),
            |error| format!("{error} · {base_status_text}"),
        );
        push_left_text(
            commands,
            &clipped_text(&status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            if frequency_error.is_some() {
                0x00e0_6155
            } else if show_pair_interval {
                match pair_interval.state {
                    FilterPairIntervalState::Available => 0x0072_7f89,
                    FilterPairIntervalState::Inactive => 0x005d_6973,
                    FilterPairIntervalState::Unavailable => 0x00b7_95ff,
                }
            } else {
                0x0072_7f89
            },
            scale,
        );

        let filter_index = view.number - 1;
        let inspection = view.frequency_ruler.inspection.clone();
        frequency_inspections[filter_index] = Some(inspection.clone());
        let choices = [
            (
                view.mode.bounds,
                view.mode.caption.as_str(),
                view.mode.value.as_str(),
                0usize,
            ),
            (
                view.cascade.bounds,
                view.cascade.caption.as_str(),
                view.cascade.value_text.as_str(),
                1usize,
            ),
            (
                view.negative.bounds,
                view.negative.caption.as_str(),
                view.negative.value_text.as_str(),
                2usize,
            ),
        ];
        for (bounds, caption, value, lane) in choices {
            let bounds = logical_offset_rect(bounds, origin);
            let control = filter_choice_control_index(filter_index, lane);
            choice_bounds[filter_index * 3 + lane] = bounds;
            Self::push_filter_choice_commands(
                commands,
                bounds,
                caption,
                value,
                focused && focused_control == control,
                scale,
            );
        }

        let preview = logical_offset_rect(view.preview.bounds, origin);
        preview_bounds[filter_index] = preview;
        direct_enabled[filter_index] = view.preview.direct_manipulation_enabled;
        push_logical_fill_rect(commands, preview, 0x000c_1115, scale);
        let zero_y = preview.y + preview.height * 0.5;
        let (zx1, zy1) = Self::scale_point(LogicalPoint::new(preview.x, zero_y), scale);
        let (zx2, zy2) = Self::scale_point(LogicalPoint::new(preview.right(), zero_y), scale);
        commands.push(PaintCommand::Line {
            x1: zx1,
            y1: zy1,
            x2: zx2,
            y2: zy2,
            width: 1,
            color: 0x0027_313a,
        });
        let sample_count = view.preview.samples.len();
        if sample_count > 1 {
            let plot_width = (preview.width - 8.).max(1.);
            let plot_height = (preview.height - 8.).max(1.);
            let point_at = |index: usize| {
                let sample = view.preview.samples[index].clamp(-1., 1.);
                LogicalPoint::new(
                    preview.x + 4. + plot_width * index as f32 / (sample_count - 1) as f32,
                    preview.y + 4. + (0.5 - sample * 0.5) * plot_height,
                )
            };
            for index in 0..sample_count - 1 {
                let (x1, y1) = Self::scale_point(point_at(index), scale);
                let (x2, y2) = Self::scale_point(point_at(index + 1), scale);
                commands.push(PaintCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 1,
                    color: 0x0075_c7aa,
                });
            }
        }
        if let Some(peak_x) = view.preview.peak_x {
            let peak_sample = view
                .preview
                .samples
                .get((peak_x * sample_count.saturating_sub(1) as f32).round() as usize)
                .copied()
                .unwrap_or_default()
                .clamp(-1., 1.);
            let center = LogicalPoint::new(
                preview.x + preview.width * peak_x,
                preview.y + preview.height * 0.5 - peak_sample * preview.height * 0.46,
            );
            Self::push_circle(
                commands,
                rizz_vm::forge::control::CircleGeometry { center, radius: 3. },
                if view.preview.positive_peak_clamped {
                    0x00b7_95ff
                } else {
                    0x0072_7f89
                },
                scale,
            );
        }
        if view.preview.direct_manipulation_enabled {
            let center = LogicalPoint::new(
                preview.x + preview.width * view.preview.cutoff_x,
                preview.bottom()
                    - 5.
                    - view.preview.resonance.clamp(0., 1.) * (preview.height - 10.),
            );
            Self::push_circle(
                commands,
                rizz_vm::forge::control::CircleGeometry {
                    center,
                    radius: 4.5,
                },
                0x00e5_f0ea,
                scale,
            );
        }

        let axis_bounds = logical_offset_rect(view.frame.axis_bounds, origin);
        frequency_rulers[filter_index] = Some(view.frequency_ruler.clone());
        frequency_ruler_bounds[filter_index] = axis_bounds;
        let ruler_focused =
            focused && focused_control == filter_frequency_ruler_control_index(filter_index);
        let ruler_active =
            gesture_control == Some(filter_frequency_ruler_control_index(filter_index));
        if ruler_focused || ruler_active {
            Self::push_rect_outline(
                commands,
                LogicalRect::new(
                    axis_bounds.x + 2.,
                    axis_bounds.y + 1.,
                    (axis_bounds.width - 4.).max(1.),
                    (axis_bounds.height - 2.).max(1.),
                ),
                if ruler_active {
                    0x0099_b8ad
                } else {
                    0x0075_c7aa
                },
                scale,
            );
        }
        let axis_heading = view
            .frequency_ruler
            .disabled_reason
            .as_deref()
            .unwrap_or(&view.axis_text);
        push_left_text(
            commands,
            &clipped_text(axis_heading, (geometry.width - 82.).max(1.), 7.5),
            LogicalPoint::new(axis_bounds.x + 8., axis_bounds.y + 4.),
            7.5,
            if view.frequency_ruler.editable {
                0x0072_7f89
            } else {
                0x005d_6973
            },
            scale,
        );
        push_left_text(
            commands,
            &view.frequency_ruler.cutoff_text,
            LogicalPoint::new(
                (axis_bounds.right() - 72.).max(axis_bounds.x + 8.),
                axis_bounds.y + 4.,
            ),
            7.5,
            if view.frequency_ruler.editable {
                0x00e5_f0ea
            } else {
                0x005d_6973
            },
            scale,
        );
        let axis_y = axis_bounds.y + 16.;
        let (rx1, ry1) = Self::scale_point(LogicalPoint::new(axis_bounds.x, axis_y), scale);
        let (rx2, ry2) = Self::scale_point(LogicalPoint::new(axis_bounds.right(), axis_y), scale);
        commands.push(PaintCommand::Line {
            x1: rx1,
            y1: ry1,
            x2: rx2,
            y2: ry2,
            width: 1,
            color: 0x0039_434e,
        });
        for landmark in &view.frequency_ruler.landmarks {
            let x = axis_bounds.x + landmark.x.clamp(0., 1.) * axis_bounds.width;
            let top = axis_y - if landmark.major { 5. } else { 3. };
            let bottom = axis_y + if landmark.major { 5. } else { 3. };
            let (tx1, ty1) = Self::scale_point(LogicalPoint::new(x, top), scale);
            let (tx2, ty2) = Self::scale_point(LogicalPoint::new(x, bottom), scale);
            commands.push(PaintCommand::Line {
                x1: tx1,
                y1: ty1,
                x2: tx2,
                y2: ty2,
                width: 1,
                color: if landmark.major {
                    0x0072_7f89
                } else {
                    0x0039_434e
                },
            });
            if landmark.show_label && axis_bounds.width >= 240. {
                let font_size = 5.8;
                let estimated_width = landmark.label.len() as f32 * font_size * 0.55;
                let label_x = if landmark.x <= 0.001 {
                    axis_bounds.x
                } else if landmark.x >= 0.999 {
                    axis_bounds.right() - estimated_width
                } else if landmark.label == "10 kHz" {
                    x - estimated_width - 4.
                } else {
                    x - estimated_width * 0.5
                };
                push_left_text(
                    commands,
                    &landmark.label,
                    LogicalPoint::new(label_x.max(axis_bounds.x), axis_y + 7.),
                    font_size,
                    0x005d_6973,
                    scale,
                );
            }
        }
        let cutoff_x =
            axis_bounds.x + view.frequency_ruler.cutoff_x.clamp(0., 1.) * axis_bounds.width;
        let (cx1, cy1) = Self::scale_point(LogicalPoint::new(cutoff_x, axis_y - 7.), scale);
        let (cx2, cy2) = Self::scale_point(LogicalPoint::new(cutoff_x, axis_y + 12.), scale);
        commands.push(PaintCommand::Line {
            x1: cx1,
            y1: cy1,
            x2: cx2,
            y2: cy2,
            width: 2,
            color: if view.frequency_ruler.editable {
                0x0099_b8ad
            } else {
                0x005d_6973
            },
        });
        push_left_text(
            commands,
            &clipped_text(&inspection.text, geometry.width - 16., 7.2),
            LogicalPoint::new(axis_bounds.x + 8., axis_bounds.y + 30.),
            7.2,
            match inspection.state {
                FrequencyInspectionState::Available => 0x0099_b8ad,
                FrequencyInspectionState::Disabled => 0x005d_6973,
                FrequencyInspectionState::Unavailable => 0x00b7_95ff,
            },
            scale,
        );
        let feedback_bounds = logical_offset_rect(view.frame.feedback_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.gain_text, geometry.width - 16., 7.5),
            LogicalPoint::new(feedback_bounds.x + 8., feedback_bounds.y + 4.),
            7.5,
            if view.preview.positive_peak_clamped {
                0x00b7_95ff
            } else {
                0x0072_7f89
            },
            scale,
        );

        for scalar_index in 0..2 {
            let scalar = if scalar_index == 0 {
                &view.cutoff
            } else {
                &view.resonance
            };
            let snapshot = ScalarSnapshot::bind(draft, &scalar.key)?;
            let bounds = logical_offset_rect(scalar.bounds, origin);
            let control = if scalar_index == 0 {
                filter_index
            } else {
                filter_resonance_control_index(filter_index)
            };
            let gesture = if gesture_control == Some(control) {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&scalar.key),
                &rotary.paint,
                false,
                scale,
            );
            if scalar_index == 0 {
                host_hit_regions[filter_index] = Some(rotary.layout);
            } else {
                resonance_hit_regions[filter_index] = Some(rotary.layout);
            }
        }
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_oscillator_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: OscillatorSectionGeometry,
        view: &OscillatorSectionView,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        scale: f32,
        show_selector: bool,
        host_hit_regions: &mut [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT],
        oscillator_hit_regions: &mut [Option<RotaryControlLayout>; OSC_SCALAR_SURFACE_COUNT],
        integer_bounds: &mut [LogicalRect; OSCILLATOR_INTEGER_SURFACE_COUNT],
        focus_sequence: &mut [usize; OSCILLATOR_FOCUS_SURFACE_COUNT],
        choice_bounds: &mut [LogicalRect; 4],
        preview_bounds: &mut [LogicalRect; 2],
        selector_bounds: &mut [LogicalRect; 2],
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);

        let title_bounds = logical_offset_rect(view.frame.title_bounds, origin);
        push_left_text(
            commands,
            &view.title,
            LogicalPoint::new(title_bounds.x + 8., title_bounds.y + 3.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        if show_selector {
            let button_width = 38.;
            let button_height = 16.;
            let y = title_bounds.y + 1.;
            let x2 = title_bounds.right() - 8. - button_width;
            let x1 = x2 - 4. - button_width;
            for (index, x) in [x1, x2].into_iter().enumerate() {
                let bounds = LogicalRect::new(x, y, button_width, button_height);
                selector_bounds[index] = bounds;
                let active = index + 1 == view.number;
                push_logical_fill_rect(
                    commands,
                    bounds,
                    if active { 0x0027_4a42 } else { 0x0027_313a },
                    scale,
                );
                Self::push_rect_outline(
                    commands,
                    bounds,
                    if active { 0x0075_c7aa } else { 0x0039_434e },
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    if index == 0 { "O1" } else { "O2" },
                    bounds.center(),
                    7.5,
                    0x00e5_f0ea,
                    scale,
                );
            }
        }

        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );

        let oscillator_index = view.number - 1;
        let focus_base = oscillator_index * OSCILLATOR_FOCUS_PER_SECTION;
        let mut mark_focus = |focus_order: usize, control: usize| {
            if (1..=OSCILLATOR_FOCUS_PER_SECTION).contains(&focus_order) {
                focus_sequence[focus_base + focus_order - 1] = control;
            }
        };
        let choices = [
            (
                view.table.bounds,
                view.table.caption.as_str(),
                view.table.value.as_str(),
                0usize,
                view.table.focus_order,
            ),
            (
                view.warp_mode.bounds,
                view.warp_mode.caption.as_str(),
                view.warp_mode.value.as_str(),
                1usize,
                view.warp_mode.focus_order,
            ),
        ];
        for (bounds, caption, value, lane, focus_order) in choices {
            let bounds = logical_offset_rect(bounds, origin);
            let control = oscillator_choice_control_index(oscillator_index, lane);
            mark_focus(focus_order, control);
            choice_bounds[oscillator_index * 2 + lane] = bounds;
            Self::push_filter_choice_commands(
                commands,
                bounds,
                caption,
                value,
                focused && focused_control == control,
                scale,
            );
        }

        let preview = logical_offset_rect(view.preview.bounds, origin);
        preview_bounds[oscillator_index] = preview;
        push_logical_fill_rect(commands, preview, 0x000c_1115, scale);
        let zero_y = preview.y + preview.height * 0.5;
        let (zx1, zy1) = Self::scale_point(LogicalPoint::new(preview.x, zero_y), scale);
        let (zx2, zy2) = Self::scale_point(LogicalPoint::new(preview.right(), zero_y), scale);
        commands.push(PaintCommand::Line {
            x1: zx1,
            y1: zy1,
            x2: zx2,
            y2: zy2,
            width: 1,
            color: 0x0027_313a,
        });
        let sample_count = view.preview.samples.len();
        if sample_count > 1 {
            let plot_width = (preview.width - 8.).max(1.);
            let plot_height = (preview.height - 8.).max(1.);
            let stride = (sample_count / 256).max(1);
            let point_at = |index: usize| {
                let sample = view.preview.samples[index].clamp(-1., 1.);
                LogicalPoint::new(
                    preview.x + 4. + plot_width * index as f32 / (sample_count - 1) as f32,
                    preview.y + 4. + (0.5 - sample * 0.5) * plot_height,
                )
            };
            let mut index = 0;
            while index < sample_count - 1 {
                let next = (index + stride).min(sample_count - 1);
                let (x1, y1) = Self::scale_point(point_at(index), scale);
                let (x2, y2) = Self::scale_point(point_at(next), scale);
                commands.push(PaintCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 1,
                    color: 0x0075_c7aa,
                });
                index = next;
            }
        }
        let marker_x = preview.x + preview.width * view.preview.position.clamp(0., 1.);
        let (mx, my1) = Self::scale_point(LogicalPoint::new(marker_x, preview.y + 3.), scale);
        let (_, my2) = Self::scale_point(LogicalPoint::new(marker_x, preview.bottom() - 3.), scale);
        commands.push(PaintCommand::Line {
            x1: mx,
            y1: my1,
            x2: mx,
            y2: my2,
            width: 1,
            color: 0x00e5_f0ea,
        });

        for (index, scalar) in view.primary_controls.iter().enumerate() {
            let snapshot = ScalarSnapshot::bind(draft, &scalar.key)?;
            let bounds = logical_offset_rect(scalar.bounds, origin);
            let (control, host_slot, oscillator_slot) = match index {
                0 => (oscillator_index + 2, Some(oscillator_index + 2), None),
                1 => (oscillator_index + 4, Some(oscillator_index + 4), None),
                _ => (
                    oscillator_scalar_control_index(oscillator_index, 0),
                    None,
                    Some(oscillator_index * 6),
                ),
            };
            mark_focus(scalar.focus_order, control);
            let gesture = if gesture_control == Some(control) {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&scalar.key),
                &rotary.paint,
                false,
                scale,
            );
            if let Some(slot) = host_slot {
                host_hit_regions[slot] = Some(rotary.layout.clone());
            }
            if let Some(slot) = oscillator_slot {
                oscillator_hit_regions[slot] = Some(rotary.layout);
            }
        }
        for (index, scalar) in view.tuning_controls.iter().enumerate() {
            let bounds = logical_offset_rect(scalar.bounds, origin);
            let scalar_lane = index + 1;
            let control = oscillator_scalar_control_index(oscillator_index, scalar_lane);
            mark_focus(scalar.focus_order, control);
            let active = gesture_control == Some(control);
            if scalar.taper == OscillatorScalarTaper::Integer {
                integer_bounds[oscillator_index] = bounds;
                Self::push_centered_text(
                    commands,
                    &scalar.caption,
                    LogicalPoint::new(bounds.x + bounds.width * 0.5, bounds.y + 9.),
                    8.5,
                    0x009a_a8b2,
                    scale,
                );
                let body = LogicalRect::new(
                    bounds.x + 5.,
                    bounds.y + 20.,
                    bounds.width - 10.,
                    bounds.height - 28.,
                );
                push_logical_fill_rect(
                    commands,
                    body,
                    if active { 0x0031_3d47 } else { 0x0027_313a },
                    scale,
                );
                Self::push_rect_outline(
                    commands,
                    body,
                    if focused && focused_control == control {
                        0x0075_c7aa
                    } else {
                        0x0039_434e
                    },
                    scale,
                );
                let zone_height = body.height / 3.;
                for line in 1..3 {
                    let y = body.y + zone_height * line as f32;
                    let (x1, y1) = Self::scale_point(LogicalPoint::new(body.x, y), scale);
                    let (x2, y2) = Self::scale_point(LogicalPoint::new(body.right(), y), scale);
                    commands.push(PaintCommand::Line {
                        x1,
                        y1,
                        x2,
                        y2,
                        width: 1,
                        color: 0x0039_434e,
                    });
                }
                Self::push_centered_text(
                    commands,
                    "+",
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 0.5),
                    8.,
                    0x0072_7f89,
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    &scalar.value_text,
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 1.5),
                    9.,
                    0x00f2_f6f4,
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    "−",
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 2.5),
                    8.,
                    0x0072_7f89,
                    scale,
                );
                continue;
            }
            let snapshot = ScalarSnapshot::bind(draft, &scalar.key)?;
            let hit_slot = oscillator_index * 6 + scalar_lane - 1;
            let gesture = if active {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&scalar.key),
                &rotary.paint,
                false,
                scale,
            );
            oscillator_hit_regions[hit_slot] = Some(rotary.layout);
        }

        let stack = logical_offset_rect(view.stack.bounds, origin);
        push_logical_fill_rect(commands, stack, 0x000c_1115, scale);
        Self::push_rect_outline(commands, stack, 0x0039_434e, scale);
        push_left_text(
            commands,
            &view.stack.lane_count_text,
            LogicalPoint::new(stack.x + 7., stack.y + 4.),
            8.,
            0x00e5_f0ea,
            scale,
        );
        push_left_text(
            commands,
            &clipped_text(&view.stack.axis_text, (stack.width - 72.).max(1.), 7.),
            LogicalPoint::new(stack.x + 64., stack.y + 5.),
            7.,
            0x0072_7f89,
            scale,
        );
        let plot = logical_offset_rect(view.stack.plot_bounds, origin);
        Self::push_rect_outline(commands, plot, 0x0027_313a, scale);
        let center_x = plot.x + plot.width * 0.5;
        let center_y = plot.y + plot.height * 0.5;
        push_logical_line(
            commands,
            LogicalPoint::new(plot.x, center_y),
            LogicalPoint::new(plot.right(), center_y),
            1.,
            0x0027_313a,
            scale,
        );
        push_logical_line(
            commands,
            LogicalPoint::new(center_x, plot.y),
            LogicalPoint::new(center_x, plot.bottom()),
            1.,
            0x0027_313a,
            scale,
        );
        for lane in &view.stack.lanes {
            Self::push_circle(
                commands,
                rizz_vm::forge::control::CircleGeometry {
                    center: LogicalPoint::new(origin.x + lane.center.x, origin.y + lane.center.y),
                    radius: lane.radius,
                },
                if lane.centre {
                    0x0075_c7aa
                } else {
                    0x00b7_95ff
                },
                scale,
            );
        }
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_lfo_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: LfoSectionGeometry,
        view: &LfoSectionView,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        exact_entry: Option<&ExactEntryState>,
        scale: f32,
        lfo_scroll: f32,
        hit_regions: &mut [Option<RotaryControlLayout>; LFO_CONTINUOUS_SCALAR_LANES],
        integer_bounds: &mut LogicalRect,
        choice_bounds: &mut [LogicalRect; LFO_CHOICE_LANES],
        choice_views: &mut [Option<LfoChoiceView>; LFO_CHOICE_LANES],
        increment_views: &mut [Option<LfoRateIncrementView>; LFO_INCREMENT_LANES],
        sync_free_preview: Option<&LfoSyncToFreeConversion>,
        sync_free_bpm: Option<f64>,
        sync_free_bounds_out: &mut [LogicalRect; LFO_SYNC_FREE_LANES],
        sync_free_views_out: &mut [Option<LfoSyncToFreeConversionView>; LFO_SYNC_FREE_LANES],
        sync_free_capture_text_out: &mut String,
        sync_free_capture_error_out: &mut Option<String>,
        sync_free_capture_enabled_out: &mut bool,
        scalar_enabled: &mut [bool; LFO_SCALAR_LANES],
        focus_sequence: &mut [usize; LFO_FOCUS_PER_SECTION],
        selector_bounds: &mut [LogicalRect; 4],
        panel_bounds: &mut LogicalRect,
        content_height_out: &mut f32,
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        *panel_bounds = panel;
        *content_height_out = view.frame.height;
        let scroll = lfo_scroll.clamp(0., (view.frame.height - geometry.height).max(0.));
        let scrolled_origin = LogicalPoint::new(origin.x, origin.y - scroll);
        let scrolled = |rect: LogicalRect| logical_offset_rect(rect, scrolled_origin);
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);
        push_logical_clip(commands, panel, scale);

        let title_bounds = scrolled(view.frame.title_bounds);
        push_left_text(
            commands,
            &clipped_text(&view.title, geometry.width - 170., 10.),
            LogicalPoint::new(title_bounds.x + 8., title_bounds.y + 3.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        let button_width = 30.;
        let button_height = 16.;
        for (index, selector_bounds_slot) in selector_bounds.iter_mut().enumerate() {
            let x = title_bounds.right() - 8. - (4 - index) as f32 * (button_width + 3.);
            let bounds = LogicalRect::new(x + 3., title_bounds.y + 1., button_width, button_height);
            *selector_bounds_slot = bounds;
            let active = index + 1 == view.number;
            push_logical_fill_rect(
                commands,
                bounds,
                if active { 0x0027_4a42 } else { 0x0027_313a },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if active { 0x0075_c7aa } else { 0x0039_434e },
                scale,
            );
            Self::push_centered_text(
                commands,
                &format!("L{}", index + 1),
                bounds.center(),
                7.5,
                0x00e5_f0ea,
                scale,
            );
        }

        let mut status_text = view.status_text.clone();
        if !view.inactive_summary.is_empty() {
            status_text.push_str(" · ");
            status_text.push_str(&view.inactive_summary.join(" · "));
        }
        let disabled_hint = [
            &view.shape,
            &view.sync,
            &view.origin,
            &view.global,
            &view.bipolar,
        ]
        .into_iter()
        .flat_map(|lane| {
            lane.choices.iter().filter_map(|choice| {
                choice.disabled_reason.as_ref().map(|reason| {
                    format!("{} {} unavailable: {reason}", lane.caption, choice.label)
                })
            })
        })
        .next();
        if let Some(hint) = disabled_hint {
            status_text.push_str(" · ");
            status_text.push_str(&hint);
        }
        let status_bounds = scrolled(view.frame.status_bounds);
        push_left_text(
            commands,
            &clipped_text(&status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );
        let rate_bounds = scrolled(view.rate_display.bounds);
        push_logical_fill_rect(commands, rate_bounds, 0x000c_1115, scale);
        Self::push_rect_outline(commands, rate_bounds, 0x0027_313a, scale);
        push_left_text(
            commands,
            &clipped_text(&view.rate_display.text, rate_bounds.width - 12., 8.),
            LogicalPoint::new(rate_bounds.x + 6., rate_bounds.y + 5.),
            8.,
            0x0099_b8ad,
            scale,
        );
        let period_bounds = scrolled(view.rate_display.periods.bounds);
        push_logical_fill_rect(commands, period_bounds, 0x000c_1115, scale);
        Self::push_rect_outline(commands, period_bounds, 0x0027_313a, scale);
        push_left_text(
            commands,
            &clipped_text(
                &view.rate_display.periods.text,
                period_bounds.width - 12.,
                8.,
            ),
            LogicalPoint::new(period_bounds.x + 6., period_bounds.y + 5.),
            8.,
            0x007f_9a91,
            scale,
        );
        let sync_preview_bounds = scrolled(view.rate_display.sync_preview.bounds);
        push_logical_fill_rect(commands, sync_preview_bounds, 0x000c_1115, scale);
        Self::push_rect_outline(commands, sync_preview_bounds, 0x0027_313a, scale);
        let sync_preview_color = match view.rate_display.sync_preview.state {
            LfoSyncPreviewState::Available => 0x0075_c7aa,
            LfoSyncPreviewState::Unavailable => 0x00a0_7868,
            LfoSyncPreviewState::NotApplicable => 0x0072_7f89,
        };
        let conversion_group_width = 128.;
        let sync_preview_text_width =
            (sync_preview_bounds.width - conversion_group_width - 16.).max(20.);
        push_left_text(
            commands,
            &clipped_text(
                &view.rate_display.sync_preview.text,
                sync_preview_text_width,
                8.,
            ),
            LogicalPoint::new(sync_preview_bounds.x + 6., sync_preview_bounds.y + 5.),
            8.,
            sync_preview_color,
            scale,
        );

        let lfo_index = view.number - 1;
        let mut mark_focus = |focus_order: usize, control: usize, enabled: bool| {
            if enabled && (1..=LFO_FOCUS_PER_SECTION).contains(&focus_order) {
                focus_sequence[focus_order - 1] = control;
            }
        };
        let captured = sync_free_preview.filter(|conversion| conversion.lfo == view.number);
        let cancel_width = if captured.is_some() { 24. } else { 0. };
        let commit_width = 96.;
        let commit_bounds = LogicalRect::new(
            sync_preview_bounds.right() - 4. - cancel_width - commit_width,
            sync_preview_bounds.y + 1.,
            commit_width,
            (sync_preview_bounds.height - 2.).max(1.),
        );
        let cancel_bounds = if captured.is_some() {
            LogicalRect::new(
                commit_bounds.right(),
                commit_bounds.y,
                cancel_width,
                commit_bounds.height,
            )
        } else {
            LogicalRect::new(0., 0., 0., 0.)
        };
        let (conversion_text, conversion_error, conversion_enabled, conversion_view) =
            if let Some(conversion) = captured {
                let conversion_view = conversion.view(draft, sync_free_bpm, commit_bounds);
                (
                    conversion_view.text.clone(),
                    conversion_view.error.clone(),
                    conversion_view.enabled,
                    Some(conversion_view),
                )
            } else {
                match LfoSyncToFreeConversion::capture(draft, view.number, sync_free_bpm) {
                    Ok(preview) => (
                        format!("→ free {:.2} Hz", preview.target_base_hz),
                        None,
                        true,
                        None,
                    ),
                    Err(error) => ("free n/a".into(), Some(error), false, None),
                }
            };
        sync_free_bounds_out[0] = commit_bounds;
        sync_free_bounds_out[1] = cancel_bounds;
        sync_free_views_out[0] = conversion_view;
        sync_free_views_out[1] = None;
        *sync_free_capture_text_out = conversion_text.clone();
        *sync_free_capture_error_out = conversion_error;
        *sync_free_capture_enabled_out = conversion_enabled;
        let conversion_control = lfo_sync_free_control_index(lfo_index, 0);
        mark_focus(17, conversion_control, conversion_enabled);
        push_logical_fill_rect(
            commands,
            commit_bounds,
            if focused && focused_control == conversion_control {
                0x0031_3d47
            } else if conversion_enabled {
                0x0027_313a
            } else {
                0x001d_242b
            },
            scale,
        );
        Self::push_rect_outline(
            commands,
            commit_bounds,
            if focused && focused_control == conversion_control && conversion_enabled {
                0x0075_c7aa
            } else if conversion_enabled {
                0x0039_434e
            } else {
                0x002c_333b
            },
            scale,
        );
        Self::push_centered_text(
            commands,
            &clipped_text(&conversion_text, commit_bounds.width - 6., 6.8),
            commit_bounds.center(),
            6.8,
            if conversion_enabled {
                0x00e5_f0ea
            } else {
                0x005d_6973
            },
            scale,
        );
        if captured.is_some() {
            let cancel_control = lfo_sync_free_control_index(lfo_index, 1);
            mark_focus(18, cancel_control, true);
            push_logical_fill_rect(
                commands,
                cancel_bounds,
                if focused && focused_control == cancel_control {
                    0x0031_3d47
                } else {
                    0x0027_313a
                },
                scale,
            );
            Self::push_rect_outline(
                commands,
                cancel_bounds,
                if focused && focused_control == cancel_control {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                "×",
                cancel_bounds.center(),
                8.,
                0x00e5_f0ea,
                scale,
            );
        }

        let choices = [
            &view.shape,
            &view.sync,
            &view.origin,
            &view.global,
            &view.bipolar,
        ];
        for (lane, choice) in choices.into_iter().enumerate() {
            let bounds = scrolled(choice.bounds);
            let control = lfo_choice_control_index(lfo_index, lane);
            mark_focus(choice.focus_order, control, true);
            choice_bounds[lane] = bounds;
            choice_views[lane] = Some(choice.clone());
            let value = match lane {
                0 => format!(
                    "{} {}",
                    view.shape_cycle.current_label, view.shape_cycle.preview_text
                ),
                1 => format!(
                    "{} {}",
                    view.sync_cycle.current_label, view.sync_cycle.preview_text
                ),
                _ => choice.value.clone(),
            };
            Self::push_filter_choice_commands(
                commands,
                bounds,
                &choice.caption,
                &value,
                focused && focused_control == control,
                scale,
            );
            if lane == 1
                && exact_entry.is_some_and(|entry| entry.control_index == control)
                && let Some(entry) = exact_entry
            {
                Self::push_exact_entry_commands(commands, bounds, entry, scale);
            }
        }

        let preview = scrolled(view.preview.bounds);
        push_logical_fill_rect(commands, preview, 0x000c_1115, scale);
        let gate_height = if view.preview.gate_samples.is_some() {
            20.
        } else {
            0.
        };
        let spoken_height = 23.;
        let graph = LogicalRect::new(
            preview.x,
            preview.y,
            preview.width,
            (preview.height - gate_height - spoken_height).max(1.),
        );
        match view.preview.kind {
            LfoPreviewKind::Waveform => {
                let zero_y = graph.y + graph.height * 0.5;
                push_logical_line(
                    commands,
                    LogicalPoint::new(graph.x, zero_y),
                    LogicalPoint::new(graph.right(), zero_y),
                    1.,
                    0x0027_313a,
                    scale,
                );
                let sample_count = view.preview.samples.len();
                if sample_count > 1 {
                    let plot_width = (graph.width - 8.).max(1.);
                    let plot_height = (graph.height - 8.).max(1.);
                    let stride = (sample_count / 256).max(1);
                    let point_at = |index: usize| {
                        let sample = view.preview.samples[index];
                        let sample = if sample.is_finite() {
                            sample.clamp(-1., 1.)
                        } else {
                            0.
                        };
                        LogicalPoint::new(
                            graph.x + 4. + plot_width * index as f32 / (sample_count - 1) as f32,
                            graph.y + graph.height * 0.5 - sample * plot_height * 0.5,
                        )
                    };
                    let mut index = 0;
                    while index < sample_count - 1 {
                        let next = (index + stride).min(sample_count - 1);
                        push_logical_line(
                            commands,
                            point_at(index),
                            point_at(next),
                            1.,
                            0x0075_c7aa,
                            scale,
                        );
                        index = next;
                    }
                }
            }
            LfoPreviewKind::RatePattern => {
                if let Some(pattern) = &view.preview.pattern {
                    let total = pattern.total_ticks.max(1) as f32;
                    let mut x = graph.x;
                    for (index, step) in pattern.steps.iter().enumerate() {
                        let width = graph.width * step.length_ticks as f32 / total;
                        let end = if index + 1 == pattern.steps.len() {
                            graph.right()
                        } else {
                            (x + width).min(graph.right())
                        };
                        let rect = LogicalRect::new(
                            x,
                            graph.y + 4.,
                            (end - x).max(1.),
                            (graph.height - 8.).max(1.),
                        );
                        push_logical_fill_rect(
                            commands,
                            rect,
                            if index % 2 == 0 {
                                0x0015_2b25
                            } else {
                                0x0021_1c31
                            },
                            scale,
                        );
                        Self::push_rect_outline(
                            commands,
                            rect,
                            if index % 2 == 0 {
                                0x0075_c7aa
                            } else {
                                0x00b7_95ff
                            },
                            scale,
                        );
                        if rect.width >= 30. {
                            Self::push_centered_text(
                                commands,
                                &step.rate,
                                rect.center(),
                                8.,
                                0x00e5_f0ea,
                                scale,
                            );
                        }
                        x = end;
                    }
                    push_left_text(
                        commands,
                        &clipped_text(
                            &format!(
                                "{} phase · {} steps · {:.2} bars",
                                pattern.mode_label,
                                pattern.steps.len(),
                                pattern.total_ticks as f32 / 3840.,
                            ),
                            graph.width - 12.,
                            7.5,
                        ),
                        LogicalPoint::new(graph.x + 6., graph.bottom() - 12.),
                        7.5,
                        0x0072_7f89,
                        scale,
                    );
                }
            }
            LfoPreviewKind::Unavailable => {
                Self::push_centered_text(
                    commands,
                    "Modulation preview unavailable",
                    graph.center(),
                    8.5,
                    0x0072_7f89,
                    scale,
                );
            }
        }
        if let Some(gate_samples) = &view.preview.gate_samples {
            let gate = LogicalRect::new(
                preview.x,
                preview.bottom() - gate_height,
                preview.width,
                gate_height,
            );
            push_logical_fill_rect(commands, gate, 0x000a_0e12, scale);
            let sample_count = gate_samples.len();
            if sample_count > 1 {
                let plot_width = (gate.width - 6.).max(1.);
                let plot_height = (gate.height - 5.).max(1.);
                let point_at = |index: usize| {
                    let sample = gate_samples[index];
                    let sample = if sample.is_finite() {
                        sample.clamp(0., 1.)
                    } else {
                        0.
                    };
                    LogicalPoint::new(
                        gate.x + 3. + plot_width * index as f32 / (sample_count - 1) as f32,
                        gate.bottom() - 2. - sample * plot_height,
                    )
                };
                for index in 0..sample_count - 1 {
                    push_logical_line(
                        commands,
                        point_at(index),
                        point_at(index + 1),
                        1.,
                        0x00b7_95ff,
                        scale,
                    );
                }
            }
        }

        let (spoken_first, spoken_remainder) = view
            .preview
            .accessibility_value
            .split_once(". ")
            .map(|(first, remainder)| (format!("{first}."), Some(remainder.to_owned())))
            .unwrap_or_else(|| (view.preview.accessibility_value.clone(), None));
        let spoken_y = preview.bottom() - gate_height - spoken_height;
        push_left_text(
            commands,
            &format!("LFO {}: {spoken_first}", view.number),
            LogicalPoint::new(preview.x + 5., spoken_y + 4.),
            5.8,
            0x0099_b8ad,
            scale,
        );
        if let Some(remainder) = spoken_remainder {
            push_left_text(
                commands,
                &remainder,
                LogicalPoint::new(preview.x + 5., spoken_y + 14.),
                5.8,
                0x0072_7f89,
                scale,
            );
        }

        let increment_buttons = [
            &view.rate_increments.coarse_decrease,
            &view.rate_increments.coarse_increase,
            &view.rate_increments.fine_decrease,
            &view.rate_increments.fine_increase,
        ];
        let mut increment_detail = view.rate_increments.summary.clone();
        if let Some(reason) = increment_buttons
            .iter()
            .find_map(|button| button.disabled_reason.as_ref())
        {
            increment_detail = format!("{increment_detail} · {reason}");
        }
        let mut increment_detail_x = scrolled(view.rate_increments.bounds).x + 8.;
        for (lane, button) in increment_buttons.into_iter().enumerate() {
            let bounds = scrolled(button.bounds);
            let control = lfo_increment_control_index(lfo_index, lane);
            mark_focus(button.focus_order, control, true);
            let mut stored_button = button.clone();
            stored_button.bounds = bounds;
            increment_views[lane] = Some(stored_button);
            increment_detail_x = increment_detail_x.max(bounds.right() + 8.);
            push_logical_fill_rect(
                commands,
                bounds,
                if focused && focused_control == control {
                    0x0031_3d47
                } else if button.enabled {
                    0x0027_313a
                } else {
                    0x001d_242b
                },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == control {
                    0x0075_c7aa
                } else if button.enabled {
                    0x0039_434e
                } else {
                    0x002c_333b
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &button.label,
                LogicalPoint::new(bounds.center().x, bounds.y + 9.),
                7.2,
                if button.enabled {
                    0x00e5_f0ea
                } else {
                    0x005d_6973
                },
                scale,
            );
            let target =
                button
                    .target_text
                    .as_deref()
                    .unwrap_or(if button.enabled { "" } else { "off" });
            Self::push_centered_text(
                commands,
                &clipped_text(target, bounds.width - 8., 6.2),
                LogicalPoint::new(bounds.center().x, bounds.y + 20.),
                6.2,
                if button.enabled {
                    0x0099_b8ad
                } else {
                    0x005d_6973
                },
                scale,
            );
        }
        let strip = scrolled(view.rate_increments.bounds);
        if increment_detail_x < strip.right() - 8. {
            push_left_text(
                commands,
                &clipped_text(
                    &increment_detail,
                    strip.right() - increment_detail_x - 8.,
                    6.5,
                ),
                LogicalPoint::new(increment_detail_x, strip.y + 10.),
                6.5,
                0x0072_7f89,
                scale,
            );
        }

        for (scalar_lane, scalar) in view.scalar_controls.iter().enumerate() {
            let bounds = scrolled(scalar.bounds);
            let control = lfo_scalar_control_index(lfo_index, scalar_lane);
            scalar_enabled[scalar_lane] = scalar.enabled;
            mark_focus(scalar.focus_order, control, scalar.enabled);
            let active = gesture_control == Some(control);
            if matches!(scalar.taper, rizz_vm::forge::lfo::LfoScalarTaper::Integer) {
                *integer_bounds = bounds;
                Self::push_centered_text(
                    commands,
                    &scalar.caption,
                    LogicalPoint::new(bounds.x + bounds.width * 0.5, bounds.y + 9.),
                    8.5,
                    if scalar.enabled {
                        0x009a_a8b2
                    } else {
                        0x005d_6973
                    },
                    scale,
                );
                let body = LogicalRect::new(
                    bounds.x + 5.,
                    bounds.y + 20.,
                    bounds.width - 10.,
                    bounds.height - 28.,
                );
                push_logical_fill_rect(
                    commands,
                    body,
                    if active {
                        0x0031_3d47
                    } else if scalar.enabled {
                        0x0027_313a
                    } else {
                        0x001d_242b
                    },
                    scale,
                );
                Self::push_rect_outline(
                    commands,
                    body,
                    if focused && focused_control == control && scalar.enabled {
                        0x0075_c7aa
                    } else {
                        0x0039_434e
                    },
                    scale,
                );
                let zone_height = body.height / 3.;
                for line in 1..3 {
                    let y = body.y + zone_height * line as f32;
                    push_logical_line(
                        commands,
                        LogicalPoint::new(body.x, y),
                        LogicalPoint::new(body.right(), y),
                        1.,
                        0x0039_434e,
                        scale,
                    );
                }
                let dim_color = if scalar.enabled {
                    0x0072_7f89
                } else {
                    0x0049_535c
                };
                Self::push_centered_text(
                    commands,
                    "+",
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 0.5),
                    8.,
                    dim_color,
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    &scalar.value_text,
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 1.5),
                    9.,
                    if scalar.enabled {
                        0x00f2_f6f4
                    } else {
                        0x0072_7f89
                    },
                    scale,
                );
                Self::push_centered_text(
                    commands,
                    "−",
                    LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 2.5),
                    8.,
                    dim_color,
                    scale,
                );
                continue;
            }
            if scalar_lane >= LFO_CONTINUOUS_SCALAR_LANES {
                continue;
            }
            let Some(snapshot) = ScalarSnapshot::bind(draft, &scalar.key) else {
                commands.push(PaintCommand::PopClip);
                return None;
            };
            let gesture = if active {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let Ok(rotary) = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control && scalar.enabled,
                gesture,
            ) else {
                commands.push(PaintCommand::PopClip);
                return None;
            };
            Self::push_rotary_control_commands_dimmed(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                !scalar.enabled,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&scalar.key),
                &rotary.paint,
                !scalar.enabled,
                scale,
            );
            if exact_entry.is_some_and(|entry| entry.control_index == control)
                && let Some(entry) = exact_entry
            {
                Self::push_exact_entry_commands(commands, rotary.layout.readout_rect, entry, scale);
            }
            hit_regions[scalar_lane] = Some(rotary.layout);
        }
        commands.push(PaintCommand::PopClip);
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_matrix_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: MatrixSectionGeometry,
        view: &MatrixSectionView,
        sync_ratio: Option<&LfoSyncRatioView>,
        sync_phase_pair: Option<&LfoSyncPhasePairView>,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        scale: f32,
        matrix_scroll: f32,
        hit_regions: &mut [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
        choice_bounds: &mut [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
        choice_options: &mut [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
        remove_bounds: &mut [LogicalRect; MATRIX_SLOT_COUNT],
        inspection_jump_bounds: &mut [LogicalRect; MATRIX_SLOT_COUNT],
        add_bounds: &mut LogicalRect,
        add_slot: &mut u64,
        sync_ratio_out: &mut Option<LfoSyncRatioView>,
        sync_ratio_bounds_out: &mut LogicalRect,
        sync_phase_pair_out: &mut Option<LfoSyncPhasePairView>,
        sync_phase_bounds_out: &mut LogicalRect,
        panel_bounds: &mut LogicalRect,
        viewport_bounds: &mut LogicalRect,
        content_height_out: &mut f32,
        row_height_out: &mut f32,
        focus_sequence: &mut [usize; MATRIX_FOCUS_SURFACE_COUNT],
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        *panel_bounds = panel;
        let ratio_shift = if sync_ratio.is_some() {
            MATRIX_SYNC_RATIO_SHIFT
        } else {
            0.
        };
        let base_content_top = view
            .rows
            .first()
            .map(|row| row.bounds.y)
            .unwrap_or(view.frame.status_bounds.bottom() + VM_MATRIX_SECTION_SPACING);
        let content_top = base_content_top + ratio_shift;
        let viewport = LogicalRect::new(
            origin.x,
            origin.y + content_top,
            geometry.width,
            (geometry.height - content_top).max(0.),
        );
        *viewport_bounds = viewport;
        let inspection = matrix_destination_inspection_view(draft).ok()?;
        let occupancy = matrix_slot_occupancy_view(
            draft,
            LogicalRect::new(0., 0., geometry.width, geometry.height),
        );
        let velocity_routing = velocity_routing_view(
            draft,
            LogicalRect::new(0., 0., geometry.width, geometry.height),
        )
        .ok()?;
        let occupancy_height = VM_MATRIX_SECTION_SPACING
            + MATRIX_OCCUPANCY_TITLE_HEIGHT
            + occupancy.slots.len() as f32 * MATRIX_OCCUPANCY_ROW_PITCH
            + VM_MATRIX_SECTION_SPACING;
        let inspection_entry_count = inspection
            .groups
            .iter()
            .map(|group| group.entries.len())
            .sum::<usize>();
        let inspection_height = if inspection.total_route_count == 0 {
            0.
        } else {
            VM_MATRIX_SECTION_SPACING
                + MATRIX_INSPECTION_TITLE_HEIGHT
                + inspection.groups.len() as f32 * MATRIX_INSPECTION_GROUP_HEIGHT
                + inspection_entry_count as f32 * MATRIX_INSPECTION_ROW_PITCH
        };
        *sync_ratio_out = sync_ratio.cloned();
        *sync_ratio_bounds_out = sync_ratio.map_or(LogicalRect::new(0., 0., 0., 0.), |_| {
            LogicalRect::new(
                origin.x,
                origin.y + base_content_top,
                geometry.width,
                MATRIX_SYNC_RATIO_HEIGHT,
            )
        });
        *sync_phase_pair_out = sync_phase_pair.cloned();
        *sync_phase_bounds_out = sync_ratio.map_or(LogicalRect::new(0., 0., 0., 0.), |_| {
            LogicalRect::new(
                origin.x,
                origin.y + base_content_top + MATRIX_SYNC_RATIO_HEIGHT,
                geometry.width,
                MATRIX_SYNC_PHASE_HEIGHT,
            )
        });
        let velocity_height = VM_MATRIX_SECTION_SPACING
            + MATRIX_VELOCITY_TITLE_HEIGHT
            + velocity_routing.routes.len() as f32 * MATRIX_VELOCITY_ROW_PITCH
            + VM_MATRIX_SECTION_SPACING;
        let matrix_content_height = view.frame.height
            + ratio_shift
            + occupancy_height
            + inspection_height
            + velocity_height;
        let visible_content_height = viewport.height.max(1.);
        let content_height = (matrix_content_height - content_top).max(0.);
        *content_height_out = matrix_content_height;
        *row_height_out = if view.rows.len() > 1 {
            view.rows[1].bounds.y - view.rows[0].bounds.y
        } else {
            view.rows
                .first()
                .map(|row| row.bounds.height + VM_MATRIX_SECTION_SPACING)
                .unwrap_or(0.)
        };
        let scroll = matrix_scroll.clamp(0., (content_height - visible_content_height).max(0.));
        let scrolled = |rect: LogicalRect| {
            LogicalRect::new(
                origin.x + rect.x,
                origin.y + rect.y + ratio_shift - scroll,
                rect.width,
                rect.height,
            )
        };
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        push_logical_clip(commands, viewport, scale);

        let mark_focus =
            |focus_order: usize,
             control: usize,
             focus_sequence: &mut [usize; MATRIX_FOCUS_SURFACE_COUNT]| {
                if (1..=MATRIX_FOCUS_SURFACE_COUNT).contains(&focus_order) {
                    focus_sequence[focus_order - 1] = control;
                }
            };
        for (row_index, row) in view.rows.iter().enumerate() {
            let row_bounds = scrolled(row.bounds);
            let slot_index = (row.slot as usize).saturating_sub(1);
            if slot_index >= MATRIX_SLOT_COUNT {
                continue;
            }
            push_logical_fill_rect(commands, row_bounds, 0x0017_2027, scale);
            Self::push_rect_outline(commands, row_bounds, 0x0030_3943, scale);
            let slot_bounds = view
                .frame
                .rows
                .get(row_index)
                .map(|frame| scrolled(frame.slot_bounds))
                .unwrap_or(row_bounds);
            Self::push_centered_text(
                commands,
                &format!("{:02}", row.slot),
                slot_bounds.center(),
                8.,
                0x0072_7f89,
                scale,
            );
            let choices = [
                (&row.source, 0usize),
                (&row.via, 1usize),
                (&row.destination, 2usize),
            ];
            for (choice, lane) in choices {
                let control = matrix_choice_control_index(row.slot, lane);
                mark_focus(choice.focus_order, control, focus_sequence);
                let bounds = scrolled(choice.bounds);
                let state_index = matrix_choice_state_index(row.slot, lane);
                choice_bounds[state_index] = bounds;
                choice_options[state_index] = choice.choices.clone();
                Self::push_filter_choice_commands(
                    commands,
                    bounds,
                    &choice.caption,
                    &choice.value,
                    focused && focused_control == control,
                    scale,
                );
            }

            let depth_control = matrix_depth_control_index(row.slot);
            mark_focus(row.depth.focus_order, depth_control, focus_sequence);
            let depth_bounds = scrolled(row.depth.bounds);
            let snapshot = ScalarSnapshot::bind(draft, &row.depth.key)?;
            let active = gesture_control == Some(depth_control);
            let rotary = rotary_control_view(
                depth_bounds,
                &snapshot,
                focused && focused_control == depth_control,
                if active {
                    ScalarGestureVisualState::Active
                } else {
                    ScalarGestureVisualState::Idle
                },
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                if active {
                    ScalarGestureVisualState::Active
                } else {
                    ScalarGestureVisualState::Idle
                },
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&row.depth.key),
                &rotary.paint,
                false,
                scale,
            );
            hit_regions[slot_index] = Some(rotary.layout);

            let detail_bounds = scrolled(row.depth_detail_bounds);
            if detail_bounds.width > 0. && detail_bounds.height > 0. {
                let font_size = 6.5;
                let line_step = 9.5;
                let text_width = (detail_bounds.width - 4.).max(1.);
                let top = detail_bounds.y + (detail_bounds.height - line_step * 2.).max(0.) * 0.5;
                push_left_text(
                    commands,
                    &clipped_text(&row.depth.effective_line_text, text_width, font_size),
                    LogicalPoint::new(detail_bounds.x + 2., top),
                    font_size,
                    0x00e5_f0ea,
                    scale,
                );
                push_left_text(
                    commands,
                    &clipped_text(&row.depth.preset_line_text, text_width, font_size),
                    LogicalPoint::new(detail_bounds.x + 2., top + line_step),
                    font_size,
                    0x0072_7f89,
                    scale,
                );
            }

            let remove_control = matrix_remove_control_index(row.slot);
            mark_focus(row.remove.focus_order, remove_control, focus_sequence);
            let remove = scrolled(row.remove.bounds);
            remove_bounds[slot_index] = remove;
            push_logical_fill_rect(commands, remove, 0x0027_313a, scale);
            Self::push_rect_outline(
                commands,
                remove,
                if focused && focused_control == remove_control {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &row.remove.label,
                remove.center(),
                8.,
                0x00e5_f0ea,
                scale,
            );
        }
        if let Some(add) = &view.add_route {
            let bounds = scrolled(add.bounds);
            *add_bounds = bounds;
            *add_slot = add.slot;
            mark_focus(add.focus_order, MATRIX_ADD_CONTROL, focus_sequence);
            push_logical_fill_rect(commands, bounds, 0x0027_313a, scale);
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == MATRIX_ADD_CONTROL {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &add.label,
                bounds.center(),
                8.,
                0x00e5_f0ea,
                scale,
            );
        }

        if inspection.total_route_count > 0 {
            let mut y = view.frame.height + VM_MATRIX_SECTION_SPACING;
            push_left_text(
                commands,
                &clipped_text(
                    &format!("Inspect by destination · {}", inspection.status_text),
                    geometry.width - 8.,
                    7.5,
                ),
                LogicalPoint::new(4., y),
                7.5,
                0x0072_7f89,
                scale,
            );
            y += MATRIX_INSPECTION_TITLE_HEIGHT;
            for group in &inspection.groups {
                let group_text = format!(
                    "{} · {} {}",
                    group.destination,
                    group.route_count,
                    if group.route_count == 1 {
                        "route"
                    } else {
                        "routes"
                    }
                );
                push_left_text(
                    commands,
                    &clipped_text(&group_text, geometry.width - 8., 7.),
                    LogicalPoint::new(4., y),
                    7.,
                    0x0075_c7aa,
                    scale,
                );
                y += MATRIX_INSPECTION_GROUP_HEIGHT;
                for entry in &group.entries {
                    let row = LogicalRect::new(0., y, geometry.width, MATRIX_INSPECTION_ROW_HEIGHT);
                    let row_bounds = scrolled(row);
                    push_logical_fill_rect(commands, row_bounds, 0x0015_1c23, scale);
                    Self::push_rect_outline(commands, row_bounds, 0x0028_323b, scale);
                    let jump_width = 86.;
                    let jump = LogicalRect::new(
                        geometry.width - jump_width - 4.,
                        y + 1.,
                        jump_width,
                        MATRIX_INSPECTION_ROW_HEIGHT - 2.,
                    );
                    let jump_bounds = scrolled(jump);
                    let slot_index = (entry.slot as usize).saturating_sub(1);
                    if slot_index < MATRIX_SLOT_COUNT {
                        inspection_jump_bounds[slot_index] = jump_bounds;
                    }
                    let jump_control = matrix_inspection_control_index(entry.slot);
                    mark_focus(entry.jump_focus_order, jump_control, focus_sequence);
                    push_logical_fill_rect(commands, jump_bounds, 0x0027_313a, scale);
                    Self::push_rect_outline(
                        commands,
                        jump_bounds,
                        if focused && focused_control == jump_control {
                            0x0075_c7aa
                        } else {
                            0x0039_434e
                        },
                        scale,
                    );
                    Self::push_centered_text(
                        commands,
                        &entry.jump_label,
                        jump_bounds.center(),
                        7.,
                        0x00e5_f0ea,
                        scale,
                    );
                    push_left_text(
                        commands,
                        &clipped_text(&entry.display_text, geometry.width - jump_width - 14., 7.),
                        LogicalPoint::new(4., y + 4.),
                        7.,
                        0x00e5_f0ea,
                        scale,
                    );
                    y += MATRIX_INSPECTION_ROW_PITCH;
                }
            }
        }

        let mut occupancy_y = view.frame.height + inspection_height + VM_MATRIX_SECTION_SPACING;
        let occupancy_title = scrolled(LogicalRect::new(
            0.,
            occupancy_y,
            geometry.width,
            MATRIX_OCCUPANCY_TITLE_HEIGHT,
        ));
        push_left_text(
            commands,
            &clipped_text(
                &format!("Slot occupancy · {}", occupancy.text),
                geometry.width - 8.,
                7.5,
            ),
            LogicalPoint::new(occupancy_title.x + 4., occupancy_title.y + 2.),
            7.5,
            0x0072_7f89,
            scale,
        );
        occupancy_y += MATRIX_OCCUPANCY_TITLE_HEIGHT;
        for slot in &occupancy.slots {
            let row = scrolled(LogicalRect::new(
                0.,
                occupancy_y,
                geometry.width,
                MATRIX_OCCUPANCY_ROW_HEIGHT,
            ));
            push_logical_fill_rect(commands, row, 0x0014_1a20, scale);
            let (state_text, color) = match slot.enablement {
                Some(MatrixSlotEnablement::Enabled) => ("enabled", 0x0075_c7aa),
                Some(MatrixSlotEnablement::DepthZero) => ("depth-zero", 0x00d8_9f58),
                Some(MatrixSlotEnablement::OverrideDisabled) => {
                    ("override-disabled", 0x00d8_9f58)
                }
                None => ("free", 0x0055_616b),
            };
            let text = if slot.occupied {
                let source = slot.source.as_deref().unwrap_or_default();
                let destination = slot.destination.as_deref().unwrap_or_default();
                let via = slot
                    .via
                    .as_deref()
                    .map(|via| format!(" via {via}"))
                    .unwrap_or_default();
                let depth_pair = matrix_depth_pair_view(
                    draft,
                    slot.slot as usize,
                    LogicalRect::default(),
                )
                .ok()?;
                let pair_prefix = format!("matrix slot {} · ", slot.slot);
                let pair_text = depth_pair
                    .text
                    .strip_prefix(&pair_prefix)
                    .unwrap_or(&depth_pair.text);
                format!(
                    "{:02} {source}→{destination}{via} · {state_text} · {pair_text}",
                    slot.slot
                )
            } else {
                format!("{:02} free", slot.slot)
            };
            push_left_text(
                commands,
                &clipped_text(&text, geometry.width - 8., 6.8),
                LogicalPoint::new(row.x + 4., row.y + 2.),
                6.8,
                color,
                scale,
            );
            occupancy_y += MATRIX_OCCUPANCY_ROW_PITCH;
        }

        let mut velocity_y = occupancy_y + VM_MATRIX_SECTION_SPACING;
        let velocity_title = scrolled(LogicalRect::new(
            0.,
            velocity_y,
            geometry.width,
            MATRIX_VELOCITY_TITLE_HEIGHT,
        ));
        push_left_text(
            commands,
            &clipped_text(&velocity_routing.text, geometry.width - 8., 7.5),
            LogicalPoint::new(velocity_title.x + 4., velocity_title.y + 2.),
            7.5,
            0x0072_7f89,
            scale,
        );
        velocity_y += MATRIX_VELOCITY_TITLE_HEIGHT;
        for entry in &velocity_routing.routes {
            let row = scrolled(LogicalRect::new(
                0.,
                velocity_y,
                geometry.width,
                MATRIX_VELOCITY_ROW_HEIGHT,
            ));
            push_logical_fill_rect(commands, row, 0x0013_191f, scale);
            push_left_text(
                commands,
                &clipped_text(&entry.text, geometry.width - 8., 6.8),
                LogicalPoint::new(row.x + 4., row.y + 2.),
                6.8,
                if entry.zero_depth {
                    0x00d8_9f58
                } else {
                    0x0075_c7aa
                },
                scale,
            );
            velocity_y += MATRIX_VELOCITY_ROW_PITCH;
        }

        commands.push(PaintCommand::PopClip);
        if let Some(sync_ratio) = sync_ratio {
            let color = match sync_ratio.state {
                LfoSyncRatioState::Available => 0x0072_7f89,
                LfoSyncRatioState::NotApplicable => 0x0055_616b,
                LfoSyncRatioState::Unavailable => 0x00d8_9f58,
            };
            push_left_text(
                commands,
                &clipped_text(&sync_ratio.text, geometry.width - 16., 8.),
                LogicalPoint::new(sync_ratio_bounds_out.x + 8., sync_ratio_bounds_out.y + 4.),
                8.,
                color,
                scale,
            );
            let (phase_text, phase_color) = if let Some(phase_pair) = sync_phase_pair {
                let color = match phase_pair.state {
                    LfoSyncPhasePairState::Available => 0x0072_7f89,
                    LfoSyncPhasePairState::NotApplicable => 0x0055_616b,
                    LfoSyncPhasePairState::Unavailable => 0x00d8_9f58,
                };
                (phase_pair.text.as_str(), color)
            } else {
                ("LFO phase n/a · exact transport tick", 0x0055_616b)
            };
            push_left_text(
                commands,
                &clipped_text(phase_text, geometry.width - 16., 8.),
                LogicalPoint::new(sync_phase_bounds_out.x + 8., sync_phase_bounds_out.y + 4.),
                8.,
                phase_color,
                scale,
            );
        }
        let title_bounds = logical_offset_rect(view.frame.title_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.title, geometry.width - 16., 10.),
            LogicalPoint::new(title_bounds.x + 8., title_bounds.y + 3.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_perform_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: PerformSectionGeometry,
        macro_view: &MacroStripView,
        performance_views: &[PerformanceMappingView],
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        exact_entry: Option<&ExactEntryState>,
        scale: f32,
        macro_hit_regions: &mut [Option<RotaryControlLayout>; MACRO_SURFACE_COUNT],
        performance_bounds: &mut [LogicalRect; PERFORMANCE_SURFACE_COUNT],
        performance_slider_bounds: &mut [LogicalRect; PERFORMANCE_SURFACE_COUNT],
        performance_exact_bounds: &mut [LogicalRect; PERFORMANCE_SURFACE_COUNT],
        focus_sequence: &mut [usize; PERFORM_FOCUS_SURFACE_COUNT],
        scroll: f32,
    ) -> Option<(LogicalRect, f32)> {
        if !macro_strip_hit_geometry_valid(macro_view) {
            return None;
        }
        push_logical_fill_rect(commands, geometry.panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, geometry.panel, 0x0039_434e, scale);
        push_left_text(
            commands,
            "PERFORM / MACROS + FACTORY SHORTCUTS",
            LogicalPoint::new(geometry.panel.x + 8., geometry.panel.y + 5.),
            9.5,
            0x00f2_f6f4,
            scale,
        );
        push_left_text(
            commands,
            "Macros are patch sources; shortcut lanes are factory performance mappings",
            LogicalPoint::new(
                geometry.panel.x + geometry.panel.width * 0.48,
                geometry.panel.y + 7.,
            ),
            7.,
            0x0072_7f89,
            scale,
        );
        let viewport = LogicalRect::new(
            geometry.content_origin.x - 2.,
            geometry.content_origin.y - 2.,
            geometry.content_width + 4.,
            geometry.visible_content_height + 4.,
        );
        let scroll = scroll.clamp(0., (geometry.content_height - viewport.height).max(0.));
        let content_x = geometry.content_origin.x;
        let content_y = geometry.content_origin.y - scroll;
        push_logical_clip(commands, viewport, scale);
        push_left_text(
            commands,
            "PATCH MACRO SOURCES",
            LogicalPoint::new(content_x, content_y - 17.),
            7.5,
            0x0089_d7c4,
            scale,
        );
        for item in &macro_view.items {
            let control = macro_control_index(item.index);
            if item.index < PERFORM_FOCUS_SURFACE_COUNT {
                focus_sequence[item.index] = control;
            }
            let bounds = LogicalRect::new(
                content_x + item.bounds.x,
                content_y + item.bounds.y,
                item.bounds.width,
                item.bounds.height,
            );
            let Some(snapshot) = ScalarSnapshot::bind(draft, &item.key) else {
                commands.push(PaintCommand::PopClip);
                return None;
            };
            let active = gesture_control == Some(control);
            let gesture = if active {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                scale,
            );
            Self::push_modulation_travel_overlay(
                commands,
                draft.modulation_travel(&item.key),
                &rotary.paint,
                false,
                scale,
            );
            let readout_rect = rotary.layout.readout_rect;
            macro_hit_regions[item.index] = Some(rotary.layout);
            if exact_entry.is_some_and(|entry| entry.control_index == control)
                && let Some(entry) = exact_entry
            {
                Self::push_exact_entry_commands(commands, readout_rect, entry, scale);
            }
            let detail = LogicalRect::new(
                content_x + item.detail_bounds.x,
                content_y + item.detail_bounds.y,
                item.detail_bounds.width,
                item.detail_bounds.height,
            );
            let detail_text = if item.unmapped {
                item.state_text.clone()
            } else {
                let mut text = item.state_text.clone();
                if let Some(first) = item.summary_lines.first() {
                    text.push_str(" · ");
                    text.push_str(first);
                }
                text
            };
            push_left_text(
                commands,
                &clipped_text(&detail_text, detail.width - 4., 6.5),
                LogicalPoint::new(detail.x + 2., detail.y + 2.),
                6.5,
                if item.unmapped {
                    0x00d7_a24a
                } else {
                    0x0072_7f89
                },
                scale,
            );
            if item.summary_lines.len() > 1 {
                push_left_text(
                    commands,
                    &clipped_text(&item.summary_lines[1], detail.width - 4., 6.2),
                    LogicalPoint::new(detail.x + 2., detail.y + 18.),
                    6.2,
                    0x005d_6973,
                    scale,
                );
            }
        }

        let performance_y = content_y + geometry.macro_height + PERFORM_SECTION_SPACING;
        push_left_text(
            commands,
            "FACTORY PERFORMANCE SHORTCUTS",
            LogicalPoint::new(content_x, performance_y - 1.),
            7.5,
            0x0089_d7c4,
            scale,
        );
        if performance_views.is_empty() {
            push_left_text(
                commands,
                "No factory performance shortcuts for this patch",
                LogicalPoint::new(content_x, performance_y + 18.),
                8.,
                0x0072_7f89,
                scale,
            );
        }
        for (index, mapping) in performance_views
            .iter()
            .enumerate()
            .take(PERFORMANCE_SURFACE_COUNT)
        {
            let control = performance_control_index(index);
            focus_sequence[MACRO_SURFACE_COUNT + index] =
                if mapping.enabled { control } else { usize::MAX };
            let row_y = performance_y + 16. + index as f32 * (PERFORMANCE_ROW_HEIGHT + 4.);
            let row = LogicalRect::new(
                content_x,
                row_y,
                geometry.content_width,
                PERFORMANCE_ROW_HEIGHT,
            );
            performance_bounds[index] = row;
            let enabled = mapping.enabled;
            push_logical_fill_rect(
                commands,
                row,
                if enabled { 0x0017_2027 } else { 0x0014_191e },
                scale,
            );
            Self::push_rect_outline(
                commands,
                row,
                if focused && focused_control == control {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            push_left_text(
                commands,
                &clipped_text(&mapping.label, 108., 8.5),
                LogicalPoint::new(row.x + 8., row.y + 6.),
                8.5,
                if enabled { 0x00e5_f0ea } else { 0x005d_6973 },
                scale,
            );
            push_left_text(
                commands,
                &clipped_text(&mapping.key, 108., 6.5),
                LogicalPoint::new(row.x + 8., row.y + 27.),
                6.5,
                0x0072_7f89,
                scale,
            );
            let slider =
                LogicalRect::new(row.x + 122., row.y + 17., (row.width - 242.).max(40.), 18.);
            performance_slider_bounds[index] = slider;
            push_logical_fill_rect(commands, slider, 0x0010_1418, scale);
            Self::push_rect_outline(commands, slider, 0x0039_434e, scale);
            if enabled {
                let fill_width = slider.width * mapping.position.clamp(0., 1.) as f32;
                if fill_width > 0.5 {
                    push_logical_fill_rect(
                        commands,
                        LogicalRect::new(
                            slider.x + 1.,
                            slider.y + 1.,
                            fill_width.max(1.) - 1.,
                            slider.height - 2.,
                        ),
                        if gesture_control == Some(control) {
                            0x0075_c7aa
                        } else {
                            0x003f_8f7d
                        },
                        scale,
                    );
                }
                let handle_x = slider.x + slider.width * mapping.position.clamp(0., 1.) as f32;
                push_logical_line(
                    commands,
                    LogicalPoint::new(handle_x, slider.y + 2.),
                    LogicalPoint::new(handle_x, slider.bottom() - 2.),
                    2.,
                    0x00f2_f6f4,
                    scale,
                );
            }
            let exact = LogicalRect::new(row.right() - 106., row.y + 10., 96., 28.);
            performance_exact_bounds[index] = exact;
            push_logical_fill_rect(commands, exact, 0x000b_1015, scale);
            Self::push_rect_outline(
                commands,
                exact,
                if focused && focused_control == control {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                commands,
                &clipped_text(&mapping.value_text, exact.width - 8., 8.5),
                exact.center(),
                8.5,
                if enabled { 0x00f2_f6f4 } else { 0x005d_6973 },
                scale,
            );
            push_left_text(
                commands,
                &clipped_text(&mapping.state_text, row.width - 16., 6.5),
                LogicalPoint::new(row.x + 8., row.bottom() - 14.),
                6.5,
                if mapping.outside_range || !mapping.supported {
                    0x00d7_a24a
                } else {
                    0x0072_7f89
                },
                scale,
            );
            if exact_entry.is_some_and(|entry| entry.control_index == control)
                && let Some(entry) = exact_entry
            {
                Self::push_exact_entry_commands(commands, exact, entry, scale);
            }
        }
        commands.push(PaintCommand::PopClip);
        Some((viewport, scroll))
    }

    #[allow(clippy::too_many_arguments)]
    fn push_voice_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: VoiceSectionGeometry,
        view: &VoiceSectionView,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        exact_entry: Option<&ExactEntryState>,
        scale: f32,
        hit_regions: &mut [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT],
        integer_bounds: &mut LogicalRect,
        choice_bounds: &mut [LogicalRect; VOICE_CHOICE_LANES],
        choice_options: &mut [Vec<VoiceChoiceOptionView>; VOICE_CHOICE_LANES],
        lane_enabled: &mut [bool; VOICE_FOCUS_SURFACE_COUNT],
        focus_sequence: &mut [usize; VOICE_FOCUS_SURFACE_COUNT],
        item_bounds: &mut [LogicalRect; VOICE_FOCUS_SURFACE_COUNT],
        scroll: f32,
    ) -> Option<(LogicalRect, f32)> {
        let panel = LogicalRect::new(
            geometry.origin.x,
            geometry.origin.y,
            geometry.width,
            geometry.height,
        );
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);
        push_left_text(
            commands,
            &clipped_text(&view.title, geometry.width * 0.42, 10.),
            LogicalPoint::new(panel.x + 8., panel.y + 4.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        push_left_text(
            commands,
            &clipped_text(
                "Voice edits replace the generation; sounding voices are cut, not transferred",
                geometry.width * 0.54,
                7.5,
            ),
            LogicalPoint::new(panel.x + geometry.width * 0.44, panel.y + 6.),
            7.5,
            0x0072_7f89,
            scale,
        );

        let origin = geometry.content_origin;
        let viewport = LogicalRect::new(
            origin.x,
            origin.y,
            geometry.width,
            geometry.visible_content_height,
        );
        let scroll = scroll.clamp(0., (geometry.content_height - viewport.height).max(0.));
        let scrolled = |rect: LogicalRect| {
            LogicalRect::new(
                origin.x + rect.x,
                origin.y + rect.y - scroll,
                rect.width,
                rect.height,
            )
        };
        push_logical_clip(commands, viewport, scale);
        let mut mark_focus = |focus_order: usize, control: usize| {
            if (1..=VOICE_FOCUS_SURFACE_COUNT).contains(&focus_order) {
                focus_sequence[focus_order - 1] = control;
            }
        };
        for (item, choice) in [
            (0usize, &view.mode),
            (2usize, &view.routing),
            (4usize, &view.glide_trigger),
            (5usize, &view.glide_type),
        ] {
            let control = voice_item_control_index(item);
            lane_enabled[item] = choice.enabled;
            mark_focus(choice.focus_order, control);
            let bounds = scrolled(choice.bounds);
            item_bounds[item] = bounds;
            let Some(state_index) = voice_choice_state_index(item) else {
                commands.push(PaintCommand::PopClip);
                return None;
            };
            choice_bounds[state_index] = bounds;
            choice_options[state_index] = choice.choices.clone();
            push_logical_fill_rect(
                commands,
                bounds,
                if choice.enabled {
                    0x0027_313a
                } else {
                    0x001d_242b
                },
                scale,
            );
            Self::push_rect_outline(
                commands,
                bounds,
                if focused && focused_control == control {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            push_left_text(
                commands,
                &clipped_text(
                    &format!("{} · {}", choice.caption, choice.value),
                    bounds.width - 12.,
                    8.5,
                ),
                LogicalPoint::new(bounds.x + 6., bounds.y + 4.),
                8.5,
                if choice.enabled {
                    0x00e5_f0ea
                } else {
                    0x0072_7f89
                },
                scale,
            );
            if !choice.enabled {
                push_left_text(
                    commands,
                    &clipped_text(
                        if choice.activity_text.is_empty() {
                            "inactive"
                        } else {
                            &choice.activity_text
                        },
                        bounds.width - 12.,
                        7.,
                    ),
                    LogicalPoint::new(bounds.x + 6., bounds.y + 27.),
                    7.,
                    0x005d_6973,
                    scale,
                );
            }
        }

        let polyphony = &view.polyphony;
        let polyphony_control = voice_item_control_index(1);
        lane_enabled[1] = polyphony.enabled;
        mark_focus(polyphony.focus_order, polyphony_control);
        let bounds = scrolled(polyphony.bounds);
        item_bounds[1] = bounds;
        *integer_bounds = bounds;
        Self::push_centered_text(
            commands,
            &polyphony.caption,
            LogicalPoint::new(bounds.x + bounds.width * 0.5, bounds.y + 9.),
            8.5,
            if polyphony.enabled {
                0x009a_a8b2
            } else {
                0x005d_6973
            },
            scale,
        );
        let body = LogicalRect::new(
            bounds.x + 5.,
            bounds.y + 20.,
            bounds.width - 10.,
            bounds.height - 28.,
        );
        let active = gesture_control == Some(polyphony_control);
        push_logical_fill_rect(
            commands,
            body,
            if active {
                0x0031_3d47
            } else if polyphony.enabled {
                0x0027_313a
            } else {
                0x001d_242b
            },
            scale,
        );
        Self::push_rect_outline(
            commands,
            body,
            if focused && focused_control == polyphony_control {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        let zone_height = body.height / 3.;
        for line in 1..3 {
            let y = body.y + zone_height * line as f32;
            push_logical_line(
                commands,
                LogicalPoint::new(body.x, y),
                LogicalPoint::new(body.right(), y),
                1.,
                0x0039_434e,
                scale,
            );
        }
        let dim_color = if polyphony.enabled {
            0x0072_7f89
        } else {
            0x0049_535c
        };
        Self::push_centered_text(
            commands,
            "+",
            LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 0.5),
            8.,
            dim_color,
            scale,
        );
        Self::push_centered_text(
            commands,
            &polyphony.value_text,
            LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 1.5),
            9.,
            if polyphony.enabled {
                0x00f2_f6f4
            } else {
                0x0072_7f89
            },
            scale,
        );
        Self::push_centered_text(
            commands,
            "−",
            LogicalPoint::new(body.x + body.width * 0.5, body.y + zone_height * 2.5),
            8.,
            dim_color,
            scale,
        );
        if exact_entry.is_some_and(|entry| entry.control_index == polyphony_control)
            && let Some(entry) = exact_entry
        {
            Self::push_exact_entry_commands(
                commands,
                voice_integer_readout_bounds(bounds),
                entry,
                scale,
            );
        }

        let glide = &view.glide_time;
        let glide_control = voice_item_control_index(3);
        lane_enabled[3] = glide.enabled;
        mark_focus(glide.focus_order, glide_control);
        let glide_bounds = scrolled(glide.bounds);
        item_bounds[3] = glide_bounds;
        let Some(snapshot) = ScalarSnapshot::bind(draft, &glide.key) else {
            commands.push(PaintCommand::PopClip);
            return None;
        };
        let active = gesture_control == Some(glide_control);
        let Ok(rotary) = rotary_control_view(
            glide_bounds,
            &snapshot,
            focused && focused_control == glide_control,
            if active {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            },
        ) else {
            commands.push(PaintCommand::PopClip);
            return None;
        };
        let gesture = if active {
            ScalarGestureVisualState::Active
        } else {
            ScalarGestureVisualState::Idle
        };
        Self::push_rotary_control_commands(commands, &rotary.paint, &rotary.text, gesture, scale);
        Self::push_modulation_travel_overlay(
            commands,
            draft.modulation_travel(&glide.key),
            &rotary.paint,
            false,
            scale,
        );
        let glide_readout = rotary.layout.readout_rect;
        hit_regions[glide_control] = Some(rotary.layout);
        if exact_entry.is_some_and(|entry| entry.control_index == glide_control)
            && let Some(entry) = exact_entry
        {
            Self::push_exact_entry_commands(commands, glide_readout, entry, scale);
        }

        let mut status_text = view.status_text.clone();
        if !view.inactive_summary.is_empty() {
            status_text.push_str(" · ");
            status_text.push_str(&view.inactive_summary.join(" · "));
        }
        let status_bounds = scrolled(view.frame.status_bounds);
        push_left_text(
            commands,
            &clipped_text(&status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );
        commands.push(PaintCommand::PopClip);
        Some((viewport, scroll))
    }

    fn visual_scene(
        &self,
        width: u32,
        height: u32,
        scale: f32,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
    ) -> Option<PaintedVisualScene> {
        let logical_width = width as f32 / scale;
        let logical_height = height as f32 / scale;
        let surface_height = (logical_height - FACTORY_CHROME_HEIGHT).max(1.);
        let (
            page,
            env_selection,
            filter_selection,
            oscillator_selection,
            lfo_selection,
            modulation_section,
            matrix_scroll,
            lfo_scroll,
            stored_voice_scroll,
            stored_perform_scroll,
            stored_audition_scroll,
            mut draft_compare,
            compare_scroll,
            compare_filter,
            lfo_sync_free_preview,
        ) = {
            let state = self.state.lock().unwrap();
            (
                state.page,
                state.env_selection,
                state.filter_selection,
                state.oscillator_selection,
                state.lfo_selection,
                state.modulation_section,
                state.matrix_scroll,
                state.lfo_scroll,
                state.voice_scroll,
                state.perform_scroll,
                state.audition_scroll,
                state.draft_compare.clone(),
                state.compare_scroll,
                state.compare_filter.clone(),
                state.lfo_sync_free_previews[state.lfo_selection - 1].clone(),
            )
        };
        let filter_geometries = if page == EditorPage::Filters {
            filter_sections_geometry(logical_width, surface_height, filter_selection)
        } else {
            Vec::new()
        };
        let oscillator_geometries = if page == EditorPage::Oscillators {
            oscillator_sections_geometry(logical_width, surface_height, oscillator_selection)
        } else {
            Vec::new()
        };
        let modulation_geometry = if page == EditorPage::Modulation {
            modulation_sections_geometry(
                logical_width,
                surface_height,
                lfo_selection,
                modulation_section,
            )
        } else {
            ModulationSectionsGeometry {
                lfo: None,
                matrix: None,
                selector: false,
            }
        };
        let lfo_geometry = modulation_geometry.lfo;
        let matrix_geometry = modulation_geometry.matrix;
        let voice_geometry = if page == EditorPage::Voice {
            voice_section_geometry(logical_width, surface_height)
        } else {
            None
        };
        let output_peak_geometry = if page == EditorPage::Output {
            output_peak_geometry(logical_width, surface_height)
        } else {
            None
        };
        let audition_geometry = if page == EditorPage::Audition {
            audition_section_geometry(logical_width, surface_height)
        } else {
            None
        };
        let (audition_touch, keybed, keybed_error) = {
            let state = self.state.lock().unwrap();
            (
                state.audition_touch.clone(),
                state.keybed.clone(),
                state.keybed_error.clone(),
            )
        };
        // Read the revision before copying the meter. A concurrent update then
        // leaves the scene intentionally stale and the next timer repaints it;
        // the opposite order could acknowledge a newer revision with older pixels.
        let output_peak_revision = self.output_peak_revision.load(SeqCst);
        let state_diagnostic_revision = self.state_diagnostic_revision.load(SeqCst);
        let event_drop_revision = self.event_drop_telemetry.revision();
        let host_tempo_revision = self.host_tempo_revision.load(SeqCst);
        let event_drops = self.event_drop_telemetry.snapshot();
        let output_peak_meter = *self.output_peak_meter.lock().unwrap();
        let state_diagnostic = self.state_diagnostic.lock().unwrap().clone();
        let (
            snapshots,
            session,
            structural_sequence,
            filter_views,
            oscillator_views,
            lfo_view,
            matrix_view,
            voice_view,
            perform_geometry,
            macro_view,
            performance_views,
            compare_view,
            patch_diff,
        ) = {
            let mut scalar = self.scalar.lock().unwrap();
            let snapshots = (0..SCALAR_SURFACE_COUNT)
                .map(|index| scalar.scalar_snapshot(index))
                .collect::<Option<Vec<_>>>();
            let session = scalar.mirrored_session_draft();
            let structural_sequence = scalar.structural_sequence();
            let filter_views: Option<Vec<(FilterSectionGeometry, FilterResponseSectionView)>> =
                (|| {
                    let (draft, _) = session.as_ref()?;
                    let mut views = Vec::new();
                    for geometry in &filter_geometries {
                        let view = scalar
                            .cached_filter_response_view(
                                draft,
                                geometry.number,
                                geometry.width,
                                geometry.height,
                            )
                            .ok()?;
                        views.push((*geometry, view));
                    }
                    Some(views)
                })();
            let oscillator_views: Option<Vec<(OscillatorSectionGeometry, OscillatorSectionView)>> =
                (|| {
                    let (draft, _) = session.as_ref()?;
                    let mut views = Vec::new();
                    for geometry in &oscillator_geometries {
                        let view = scalar
                            .cached_oscillator_section_view(
                                draft,
                                geometry.number,
                                geometry.width,
                                geometry.height,
                            )
                            .ok()?;
                        views.push((*geometry, view));
                    }
                    Some(views)
                })();
            let lfo_view = (|| {
                let (draft, _) = session.as_ref()?;
                let geometry = lfo_geometry?;
                self.host_tempo_lfo_section_view(
                    draft,
                    geometry.number,
                    geometry.width,
                    geometry.content_height,
                )
                .ok()
            })();
            let matrix_view = (|| {
                let (draft, _) = session.as_ref()?;
                let geometry = matrix_geometry?;
                let compact = geometry.width < MATRIX_SECTION_COMPACT_WIDTH;
                let required_height = matrix_section_required_height(
                    compact,
                    draft.routes().len(),
                    draft.first_free_route_slot().is_some(),
                );
                matrix_section_view(draft, geometry.width, required_height).ok()
            })();
            let voice_view = (|| {
                let (draft, _) = session.as_ref()?;
                let geometry = voice_geometry?;
                voice_section_view(draft, geometry.width, geometry.content_height).ok()
            })();
            let performance_views = if page == EditorPage::Perform {
                scalar.performance_mapping_views().unwrap_or_default()
            } else {
                Vec::new()
            };
            let perform_geometry = if page == EditorPage::Perform {
                perform_section_geometry(logical_width, surface_height, performance_views.len())
            } else {
                None
            };
            let macro_view = (|| {
                let (draft, _) = session.as_ref()?;
                let geometry = perform_geometry?;
                macro_strip_view(draft, geometry.content_width, geometry.macro_height).ok()
            })();
            let compare_view = scalar.compare_view(&mut draft_compare);
            let patch_diff = if compare_view
                .as_ref()
                .is_some_and(|view| view.phase == DraftComparePhase::LoadedPatch)
            {
                scalar.patch_diff_view(
                    &compare_filter,
                    LogicalRect::new(
                        16.,
                        FACTORY_CHROME_HEIGHT + 50.,
                        (logical_width - 32.).max(1.),
                        (logical_height - FACTORY_CHROME_HEIGHT - 54.).max(1.),
                    ),
                )
            } else {
                None
            };
            (
                snapshots,
                session,
                structural_sequence,
                filter_views,
                oscillator_views,
                lfo_view,
                matrix_view,
                voice_view,
                perform_geometry,
                macro_view,
                performance_views,
                compare_view,
                patch_diff,
            )
        };
        let snapshots = snapshots?;
        let (session_draft, local_changes) = session?;
        {
            let mut state = self.state.lock().unwrap();
            state.draft_compare = draft_compare.clone();
            if compare_view
                .as_ref()
                .is_none_or(|view| view.phase != DraftComparePhase::LoadedPatch)
                && state.focused_control == COMPARE_FILTER_CONTROL
            {
                state.focused_control = COMPARE_ENTRY_CONTROL;
            }
        }
        let compare_view = compare_view.clone();
        let filter_views = filter_views?;
        let oscillator_views = oscillator_views?;
        if page == EditorPage::Voice && voice_view.is_none() {
            return None;
        }
        if page == EditorPage::Perform && (perform_geometry.is_none() || macro_view.is_none()) {
            return None;
        }
        let (
            browser,
            browser_open,
            browser_scroll,
            browser_cursor_scroll_pending,
            browser_search_focused,
            browser_replace_assessment,
            exact_entry,
            filter_frequency_errors,
        ) = {
            let state = self.state.lock().unwrap();
            (
                state.browser.clone(),
                state.browser_open,
                state.browser_scroll,
                state.browser_cursor_scroll_pending,
                state.browser_search_focused,
                state.browser_replace_confirmation.pending_view().cloned(),
                state.exact_entry.clone(),
                state.filter_frequency_errors.clone(),
            )
        };
        let playable_geometry = if page == EditorPage::Play {
            scalar_flow_geometry(SCALAR_SURFACE_COUNT, logical_width, surface_height)
        } else {
            None
        };
        if page == EditorPage::Play && playable_geometry.is_none() {
            return None;
        }
        let y_offset = playable_geometry
            .as_ref()
            .map(|(_, _, surface_y_offset)| surface_y_offset + FACTORY_CHROME_HEIGHT)
            .unwrap_or(FACTORY_CHROME_HEIGHT);
        let mut commands = vec![PaintCommand::FillRect {
            x: 0,
            y: 0,
            width,
            height,
            color: 0x0010_1418,
        }];
        let mut hit_regions: [Option<RotaryControlLayout>; SCALAR_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut env_hit_regions: [Option<RotaryControlLayout>; ENV_CONTINUOUS_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut env_retrigger_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut env_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut env_reset_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut env_reset_enabled = false;
        let mut filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut filter_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut filter_preview_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut filter_direct_enabled = [false; 2];
        let mut filter_frequency_rulers: [Option<FilterFrequencyRulerView>; 2] =
            std::array::from_fn(|_| None);
        let mut filter_frequency_ruler_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut filter_frequency_inspections: [Option<FrequencyInspectionView>; 2] =
            std::array::from_fn(|_| None);
        let mut filter_pair_interval = None;
        let mut filter_pair_interval_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut filter_linked_transpose = None;
        let mut filter_linked_transpose_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut filter_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut oscillator_hit_regions: [Option<RotaryControlLayout>; OSC_SCALAR_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut oscillator_integer_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut oscillator_focus_sequence = [usize::MAX; OSCILLATOR_FOCUS_SURFACE_COUNT];
        let mut oscillator_choice_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut oscillator_preview_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut oscillator_selector_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut lfo_hit_regions: [Option<RotaryControlLayout>; LFO_CONTINUOUS_SCALAR_LANES] =
            std::array::from_fn(|_| None);
        let mut lfo_integer_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut lfo_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut lfo_choice_views: [Option<LfoChoiceView>; LFO_CHOICE_LANES] =
            std::array::from_fn(|_| None);
        let mut lfo_rate_increment_views: [Option<LfoRateIncrementView>; LFO_INCREMENT_LANES] =
            std::array::from_fn(|_| None);
        let mut lfo_rate_display = None;
        let mut lfo_sync_divisions = None;
        let mut lfo_sync_free_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut lfo_sync_free_views: [Option<LfoSyncToFreeConversionView>; LFO_SYNC_FREE_LANES] =
            std::array::from_fn(|_| None);
        let mut lfo_sync_free_capture_text = String::new();
        let mut lfo_sync_free_capture_error = None;
        let mut lfo_sync_free_capture_enabled = false;
        let mut lfo_scalar_enabled = [false; LFO_SCALAR_LANES];
        let mut lfo_focus_sequence = [usize::MAX; LFO_FOCUS_PER_SECTION];
        let mut lfo_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut lfo_panel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut lfo_content_height = 0.;
        let mut matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT] =
            std::array::from_fn(|_| None);
        let mut matrix_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_choice_options: [Vec<MatrixChoiceOptionView>;
            MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES] = std::array::from_fn(|_| Vec::new());
        let mut matrix_remove_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_inspection_jump_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_add_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_add_slot = 0;
        let mut matrix_sync_ratio = None;
        let mut matrix_sync_ratio_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_sync_phase_pair = None;
        let mut matrix_sync_phase_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_panel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_content_height = 0.;
        let mut matrix_row_pitch = 0.;
        let mut matrix_focus_sequence = [usize::MAX; MATRIX_FOCUS_SURFACE_COUNT];
        let mut voice_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut voice_choice_options: [Vec<VoiceChoiceOptionView>; VOICE_CHOICE_LANES] =
            std::array::from_fn(|_| Vec::new());
        let mut voice_integer_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut voice_lane_enabled = [true; VOICE_FOCUS_SURFACE_COUNT];
        let mut voice_focus_sequence = [usize::MAX; VOICE_FOCUS_SURFACE_COUNT];
        let mut voice_item_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut voice_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut voice_content_height = 0.;
        let mut voice_scroll = 0.;
        let mut mod_section_selector_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut macro_hit_regions: [Option<RotaryControlLayout>; MACRO_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut performance_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut performance_slider_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut performance_exact_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let performance_enabled: [bool; PERFORMANCE_SURFACE_COUNT] = std::array::from_fn(|index| {
            performance_views
                .get(index)
                .is_some_and(|view| view.enabled)
        });
        let mut perform_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut perform_scroll = 0.;
        let mut perform_focus_sequence = [usize::MAX; PERFORM_FOCUS_SURFACE_COUNT];
        let mut output_peak_reset_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut audition_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut audition_scroll = 0.;
        let mut audition_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut keybed_control_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut keybed_frame = None;
        let mut audition_status_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut revisions = [0; SCALAR_SURFACE_COUNT];
        let mut values = [0.; SCALAR_SURFACE_COUNT];
        let mut compare_entry_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut compare_panel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut compare_restore_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut compare_content_height = 0.;
        let mut compare_filter_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut compare_row_hits = Vec::new();
        let scene_compare_scroll: f32;

        push_logical_fill_rect(
            &mut commands,
            LogicalRect::new(0., 0., logical_width, FACTORY_CHROME_HEIGHT),
            0x0017_2027,
            scale,
        );
        let compare_entry_enabled = compare_view
            .as_ref()
            .is_some_and(|view| view.compare_enabled);
        let compact_compare_chrome = compare_entry_enabled && logical_width < 760.;
        let compact_header = logical_width < 560.;
        let name_width = if compact_compare_chrome {
            40.
        } else if compact_header {
            54.
        } else {
            150.
        };
        let name = clipped_text(session_draft.name(), name_width, 10.);
        push_left_text(
            &mut commands,
            &name,
            LogicalPoint::new(10., 8.),
            10.,
            0x00f2_f6f4,
            scale,
        );
        let factory_modification = session_draft.factory_modification();
        let factory_color = if factory_modification == FactoryModification::Modified {
            0x00b7_95ff
        } else {
            0x0072_7f89
        };
        let edit_state = if local_changes {
            ForgeEditState::LocalChanges
        } else {
            ForgeEditState::SavedPatch
        };
        let compact_navigation = compact_header || compact_compare_chrome;
        let browser_width = if compact_compare_chrome {
            32.
        } else if compact_navigation {
            36.
        } else {
            70.
        };
        let output_width = if compact_compare_chrome {
            24.
        } else if compact_navigation {
            26.
        } else {
            60.
        };
        let audition_width = if compact_compare_chrome {
            24.
        } else if compact_navigation {
            26.
        } else {
            68.
        };
        let filter_width = if compact_compare_chrome {
            24.
        } else if compact_navigation {
            26.
        } else {
            68.
        };
        let page_width = if compact_compare_chrome {
            22.
        } else if compact_navigation {
            26.
        } else {
            44.
        };
        let header_gap = if compact_compare_chrome {
            1.
        } else if compact_header {
            6.
        } else {
            8.
        };
        let browser_button_bounds = LogicalRect::new(
            (logical_width - browser_width - header_gap).max(8.),
            4.,
            browser_width,
            22.,
        );
        let output_page_bounds = LogicalRect::new(
            (browser_button_bounds.x - output_width - header_gap).max(8.),
            4.,
            output_width,
            22.,
        );
        let audition_page_bounds = LogicalRect::new(
            (output_page_bounds.x - audition_width - header_gap).max(8.),
            4.,
            audition_width,
            22.,
        );
        let filter_page_bounds = LogicalRect::new(
            (audition_page_bounds.x - filter_width - header_gap).max(8.),
            4.,
            filter_width,
            22.,
        );
        let voice_page_bounds = LogicalRect::new(
            (filter_page_bounds.x - page_width - header_gap).max(8.),
            4.,
            page_width,
            22.,
        );
        let perform_page_bounds = LogicalRect::new(
            (voice_page_bounds.x - page_width - header_gap).max(8.),
            4.,
            page_width,
            22.,
        );
        let lfo_page_bounds = LogicalRect::new(
            (perform_page_bounds.x - page_width - header_gap).max(8.),
            4.,
            page_width,
            22.,
        );
        let oscillator_page_bounds = LogicalRect::new(
            (lfo_page_bounds.x - page_width - header_gap).max(8.),
            4.,
            page_width,
            22.,
        );
        let compare_width = 104.;
        let compare_x = oscillator_page_bounds.x - compare_width - header_gap;
        let header_status_right = if compare_entry_enabled {
            compare_x - 4.
        } else {
            oscillator_page_bounds.x
        };
        let factory_width = factory_modification.visual_caption().len() as f32 * 6.;
        let factory_x = if compact_header {
            10. + name_width + 10.
        } else {
            174.
        };
        let factory_fits = factory_x + factory_width + 8. <= header_status_right;
        let diagnostic_visible = state_diagnostic.is_some();
        if let Some(diagnostic) = state_diagnostic.as_deref() {
            let diagnostic_width = header_status_right - factory_x - 8.;
            if diagnostic_width > 0. {
                push_left_text(
                    &mut commands,
                    &clipped_text(diagnostic, diagnostic_width, 9.),
                    LogicalPoint::new(factory_x, 8.),
                    9.,
                    0x00e0_6155,
                    scale,
                );
            }
        }
        if !diagnostic_visible && factory_fits {
            push_left_text(
                &mut commands,
                factory_modification.visual_caption(),
                LogicalPoint::new(factory_x, 8.),
                9.,
                factory_color,
                scale,
            );
        }
        let edit_status_x = factory_x + factory_width + 12.;
        let edit_status_width = edit_state.visual_caption().len() as f32 * 6.;
        if !diagnostic_visible
            && factory_fits
            && edit_status_x + edit_status_width + 8. <= header_status_right
        {
            push_left_text(
                &mut commands,
                edit_state.visual_caption(),
                LogicalPoint::new(edit_status_x, 8.),
                9.,
                0x0072_7f89,
                scale,
            );
        }
        push_logical_fill_rect(
            &mut commands,
            filter_page_bounds,
            if page == EditorPage::Filters {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            filter_page_bounds,
            if page == EditorPage::Filters {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            if compact_navigation { "Flt" } else { "Filters" },
            filter_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            oscillator_page_bounds,
            if page == EditorPage::Oscillators {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            oscillator_page_bounds,
            if page == EditorPage::Oscillators {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            "Osc",
            oscillator_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            lfo_page_bounds,
            if page == EditorPage::Modulation {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            lfo_page_bounds,
            if page == EditorPage::Modulation {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            "Mod",
            lfo_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            voice_page_bounds,
            if page == EditorPage::Voice {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            voice_page_bounds,
            if page == EditorPage::Voice {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            if compact_navigation { "Vce" } else { "Voice" },
            voice_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            perform_page_bounds,
            if page == EditorPage::Perform {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            perform_page_bounds,
            if page == EditorPage::Perform {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            if compact_navigation { "Prf" } else { "Perform" },
            perform_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            audition_page_bounds,
            if page == EditorPage::Audition {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            audition_page_bounds,
            if page == EditorPage::Audition {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            if compact_navigation {
                "Aud"
            } else {
                "Audition"
            },
            audition_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(
            &mut commands,
            output_page_bounds,
            if page == EditorPage::Output {
                0x0027_4a42
            } else {
                0x0027_313a
            },
            scale,
        );
        Self::push_rect_outline(
            &mut commands,
            output_page_bounds,
            if page == EditorPage::Output {
                0x0075_c7aa
            } else {
                0x0039_434e
            },
            scale,
        );
        Self::push_centered_text(
            &mut commands,
            if compact_navigation { "Out" } else { "Output" },
            output_page_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );
        push_logical_fill_rect(&mut commands, browser_button_bounds, 0x0027_313a, scale);
        Self::push_rect_outline(&mut commands, browser_button_bounds, 0x0039_434e, scale);
        Self::push_centered_text(
            &mut commands,
            if browser_open {
                "Close"
            } else if compact_navigation {
                "Patch"
            } else {
                "Presets"
            },
            browser_button_bounds.center(),
            8.5,
            0x00e5_f0ea,
            scale,
        );

        let mut browser_search_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_clear_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_bank_previous_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_bank_next_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_replace_confirm_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_replace_cancel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_list_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_panel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut browser_content_height = 0.;
        let mut scene_browser_scroll = browser_scroll;
        let mut scene_browser_cursor_scroll_pending = browser_cursor_scroll_pending;
        let mut browser_row_hits = Vec::new();
        let mut browser_commands = Vec::new();
        if browser_open
            && let Some((origin, frame)) = factory_browser_panel(logical_width, logical_height)
        {
            let panel = LogicalRect::new(origin.x, origin.y, frame.width, frame.height);
            browser_panel_bounds = panel;
            push_logical_fill_rect(&mut browser_commands, panel, 0x001b_222a, scale);
            Self::push_rect_outline(&mut browser_commands, panel, 0x0039_434e, scale);
            let view = factory_browser_view(&browser, factory_library(), &session_draft, frame);
            browser_search_bounds = logical_offset_rect(frame.search_bounds, origin);
            browser_clear_bounds = logical_offset_rect(frame.clear_bounds, origin);
            browser_list_bounds = logical_offset_rect(frame.list_bounds, origin);
            browser_content_height = view.list_content_height;
            let maximum_scroll = (view.list_content_height - browser_list_bounds.height).max(0.);
            scene_browser_scroll = scene_browser_scroll.clamp(0., maximum_scroll);
            if browser_cursor_scroll_pending {
                if let Some(row) = view.rows.iter().find(|row| row.cursor) {
                    let row_top = row.bounds.y;
                    let row_bottom = row.bounds.bottom();
                    let visible_bottom = scene_browser_scroll + browser_list_bounds.height;
                    if row_top < scene_browser_scroll {
                        scene_browser_scroll = row_top;
                    } else if row_bottom > visible_bottom {
                        scene_browser_scroll = row_bottom - browser_list_bounds.height;
                    }
                    scene_browser_scroll = scene_browser_scroll.clamp(0., maximum_scroll);
                }
                scene_browser_cursor_scroll_pending = false;
            }
            push_logical_fill_rect(
                &mut browser_commands,
                browser_search_bounds,
                0x0010_1418,
                scale,
            );
            Self::push_rect_outline(
                &mut browser_commands,
                browser_search_bounds,
                if browser_search_focused {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            let query_text = if view.query.is_empty() {
                "Find preset"
            } else {
                view.query.as_str()
            };
            push_left_text(
                &mut browser_commands,
                &clipped_text(query_text, frame.search_bounds.width - 18., 10.),
                LogicalPoint::new(browser_search_bounds.x + 8., browser_search_bounds.y + 7.),
                10.,
                if view.query.is_empty() {
                    0x0072_7f89
                } else {
                    0x00f2_f6f4
                },
                scale,
            );
            if browser_search_focused {
                let cursor_x =
                    browser_search_bounds.x + 8. + view.query.chars().count() as f32 * 10. * 0.56;
                let (x1, y1) = Self::scale_point(
                    LogicalPoint::new(cursor_x, browser_search_bounds.y + 5.),
                    scale,
                );
                let (x2, y2) = Self::scale_point(
                    LogicalPoint::new(cursor_x, browser_search_bounds.bottom() - 5.),
                    scale,
                );
                browser_commands.push(PaintCommand::Line {
                    x1,
                    y1,
                    x2,
                    y2,
                    width: 1,
                    color: 0x0075_c7aa,
                });
            }
            push_logical_fill_rect(
                &mut browser_commands,
                browser_clear_bounds,
                if view.clear.enabled {
                    0x0027_313a
                } else {
                    0x0017_2027
                },
                scale,
            );
            Self::push_rect_outline(
                &mut browser_commands,
                browser_clear_bounds,
                0x0039_434e,
                scale,
            );
            Self::push_centered_text(
                &mut browser_commands,
                &view.clear.label,
                browser_clear_bounds.center(),
                8.5,
                if view.clear.enabled {
                    0x00e5_f0ea
                } else {
                    0x0072_7f89
                },
                scale,
            );
            push_logical_fill_rect(
                &mut browser_commands,
                browser_list_bounds,
                0x0012_171d,
                scale,
            );
            push_logical_clip(&mut browser_commands, browser_list_bounds, scale);
            for item in &view.items {
                let (item_bounds, group, row) = match item {
                    FactoryBrowserItem::Group(group) => (group.bounds, Some(group), None),
                    FactoryBrowserItem::Row(row) => (row.bounds, None, Some(row)),
                };
                let content_origin = LogicalPoint::new(
                    origin.x + frame.list_bounds.x,
                    origin.y + frame.list_bounds.y,
                );
                let translated = logical_offset_rect(item_bounds, content_origin);
                let translated = LogicalRect::new(
                    translated.x,
                    translated.y - scene_browser_scroll,
                    translated.width,
                    translated.height,
                );
                if translated.bottom() < browser_list_bounds.y
                    || translated.y > browser_list_bounds.bottom()
                {
                    continue;
                }
                if let Some(group) = group {
                    push_left_text(
                        &mut browser_commands,
                        &group.title,
                        LogicalPoint::new(translated.x + 8., translated.y + 5.),
                        8.,
                        0x0072_7f89,
                        scale,
                    );
                }
                if let Some(row) = row {
                    if row.selected {
                        push_logical_fill_rect(
                            &mut browser_commands,
                            translated,
                            0x0027_313a,
                            scale,
                        );
                    } else if row.cursor {
                        push_logical_fill_rect(
                            &mut browser_commands,
                            translated,
                            0x0020_2931,
                            scale,
                        );
                    }
                    let row_text = row.metadata_summary.as_ref().map_or_else(
                        || row.name.clone(),
                        |summary| format!("{}  {}", row.name, summary),
                    );
                    push_left_text(
                        &mut browser_commands,
                        &clipped_text(&row_text, translated.width - 16., 9.5),
                        LogicalPoint::new(translated.x + 8., translated.y + 6.),
                        9.5,
                        if row.selected {
                            0x00e5_f0ea
                        } else {
                            0x00c4_d0d6
                        },
                        scale,
                    );
                    let hit_top = translated.y.max(browser_list_bounds.y);
                    let hit_bottom = translated.bottom().min(browser_list_bounds.bottom());
                    if hit_bottom > hit_top {
                        browser_row_hits.push(BrowserRowHit {
                            match_index: row.match_index,
                            name: row.name.clone(),
                            bounds: LogicalRect::new(
                                translated.x,
                                hit_top,
                                translated.width,
                                hit_bottom - hit_top,
                            ),
                        });
                    }
                }
            }
            if view.rows.is_empty() {
                Self::push_centered_text(
                    &mut browser_commands,
                    &clipped_text(&view.empty_text, browser_list_bounds.width - 16., 9.5),
                    browser_list_bounds.center(),
                    9.5,
                    0x0072_7f89,
                    scale,
                );
            }
            browser_commands.push(PaintCommand::PopClip);
            let status_bounds = logical_offset_rect(frame.status_bounds, origin);
            push_logical_fill_rect(&mut browser_commands, status_bounds, 0x0017_2027, scale);
            let button_height = (status_bounds.height - 4.).max(0.);
            if let Some(assessment) = browser_replace_assessment {
                let confirm_width = 92_f32.min(frame.width * 0.38);
                let cancel_width = 86_f32.min(frame.width * 0.35);
                let text_width = (frame.width - confirm_width - cancel_width - 22.).max(0.);
                push_left_text(
                    &mut browser_commands,
                    &clipped_text(&assessment.title, text_width, 8.5),
                    LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 5.),
                    8.5,
                    0x00ff_c977,
                    scale,
                );
                browser_replace_cancel_bounds = LogicalRect::new(
                    status_bounds.right() - confirm_width - cancel_width - 4.,
                    status_bounds.y + 2.,
                    cancel_width,
                    button_height,
                );
                browser_replace_confirm_bounds = LogicalRect::new(
                    status_bounds.right() - confirm_width,
                    status_bounds.y + 2.,
                    confirm_width,
                    button_height,
                );
                for (bounds, label) in [
                    (
                        browser_replace_cancel_bounds,
                        assessment.cancel_label.as_str(),
                    ),
                    (
                        browser_replace_confirm_bounds,
                        assessment.confirm_label.as_str(),
                    ),
                ] {
                    push_logical_fill_rect(&mut browser_commands, bounds, 0x0027_313a, scale);
                    Self::push_rect_outline(&mut browser_commands, bounds, 0x0039_434e, scale);
                    Self::push_centered_text(
                        &mut browser_commands,
                        &clipped_text(label, bounds.width - 6., 7.),
                        bounds.center(),
                        7.,
                        0x00e5_f0ea,
                        scale,
                    );
                }
            } else {
                push_left_text(
                    &mut browser_commands,
                    &clipped_text(&view.status_text, frame.width - 68., 8.5),
                    LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 5.),
                    8.5,
                    0x0072_7f89,
                    scale,
                );
                browser_bank_previous_bounds = LogicalRect::new(
                    status_bounds.right() - 48.,
                    status_bounds.y + 2.,
                    22.,
                    button_height,
                );
                browser_bank_next_bounds = LogicalRect::new(
                    status_bounds.right() - 24.,
                    status_bounds.y + 2.,
                    22.,
                    button_height,
                );
                for (bounds, label) in [
                    (browser_bank_previous_bounds, "<"),
                    (browser_bank_next_bounds, ">"),
                ] {
                    push_logical_fill_rect(&mut browser_commands, bounds, 0x0027_313a, scale);
                    Self::push_rect_outline(&mut browser_commands, bounds, 0x0039_434e, scale);
                    Self::push_centered_text(
                        &mut browser_commands,
                        label,
                        bounds.center(),
                        8.5,
                        0x00e5_f0ea,
                        scale,
                    );
                }
            }
        }

        if let Some((playable, x_offset, _)) = playable_geometry.as_ref() {
            for (index, ((snapshot, revision), key)) in snapshots
                .iter()
                .zip(ROTARY_HOST_BACKED_KEYS.iter().copied())
                .enumerate()
            {
                if DESCRIPTORS[index].key != key {
                    return None;
                }
                let local_bounds = playable.controls[index].bounds;
                let bounds = LogicalRect::new(
                    x_offset + local_bounds.x,
                    y_offset + local_bounds.y,
                    local_bounds.width,
                    local_bounds.height,
                );
                let gesture = if gesture_control == Some(index) {
                    ScalarGestureVisualState::Active
                } else {
                    ScalarGestureVisualState::Idle
                };
                let view = rotary_control_view(
                    bounds,
                    snapshot,
                    focused && focused_control == index,
                    gesture,
                )
                .ok()?;
                Self::push_rotary_control_commands(
                    &mut commands,
                    &view.paint,
                    &view.text,
                    gesture,
                    scale,
                );
                Self::push_modulation_travel_overlay(
                    &mut commands,
                    session_draft.modulation_travel(key),
                    &view.paint,
                    false,
                    scale,
                );
                if exact_entry
                    .as_ref()
                    .is_some_and(|entry| entry.control_index == index)
                {
                    Self::push_exact_entry_commands(
                        &mut commands,
                        view.layout.readout_rect,
                        exact_entry.as_ref().unwrap(),
                        scale,
                    );
                }
                let section = &playable.controls[index];
                Self::push_centered_text(
                    &mut commands,
                    section.section_caption,
                    LogicalPoint::new(
                        x_offset + section.section_position.x,
                        y_offset + section.section_position.y,
                    ),
                    7.5,
                    0x0072_7f89,
                    scale,
                );
                hit_regions[index] = Some(view.layout);
                revisions[index] = *revision;
                values[index] = snapshot.control().normalized();
            }
            if let Some((surface_origin, env_width, env_height)) =
                env1_section_geometry(logical_width, surface_height, playable)
            {
                let env_origin =
                    LogicalPoint::new(surface_origin.x, surface_origin.y + FACTORY_CHROME_HEIGHT);
                let _ = Self::push_env_section_commands(
                    &mut commands,
                    &session_draft,
                    EnvSectionPaintInput {
                        origin: env_origin,
                        width: env_width,
                        height: env_height,
                        selection: env_selection,
                        focused,
                        focused_control,
                        gesture_control,
                        scale,
                    },
                    EnvSectionHitTargets {
                        hit_regions: &mut env_hit_regions,
                        retrigger_bounds: &mut env_retrigger_bounds,
                        selector_bounds: &mut env_selector_bounds,
                        reset_bounds: &mut env_reset_bounds,
                        reset_enabled: &mut env_reset_enabled,
                    },
                );
                if let Some(entry) = exact_entry.as_ref()
                    && (ENV_CONTROL_OFFSET..ENV_CONTROL_OFFSET + ENV_CONTINUOUS_SURFACE_COUNT)
                        .contains(&entry.control_index)
                    && let Some(layout) =
                        env_hit_regions[entry.control_index - ENV_CONTROL_OFFSET].as_ref()
                {
                    Self::push_exact_entry_commands(
                        &mut commands,
                        layout.readout_rect,
                        entry,
                        scale,
                    );
                }
            }
        } else if page == EditorPage::Filters {
            let show_selector = filter_views.len() == 1;
            for (geometry, view) in &filter_views {
                let _ = Self::push_filter_section_commands(
                    &mut commands,
                    &session_draft,
                    *geometry,
                    view,
                    focused,
                    focused_control,
                    gesture_control,
                    scale,
                    show_selector,
                    &mut hit_regions,
                    &mut filter_hit_regions,
                    &mut filter_choice_bounds,
                    &mut filter_preview_bounds,
                    &mut filter_direct_enabled,
                    &mut filter_frequency_rulers,
                    &mut filter_frequency_ruler_bounds,
                    &filter_frequency_errors,
                    &mut filter_frequency_inspections,
                    &mut filter_pair_interval,
                    &mut filter_pair_interval_bounds,
                    &mut filter_linked_transpose,
                    &mut filter_linked_transpose_bounds,
                    &mut filter_selector_bounds,
                );
            }
        } else if page == EditorPage::Oscillators {
            let show_selector = oscillator_views.len() == 1;
            for (geometry, view) in &oscillator_views {
                let _ = Self::push_oscillator_section_commands(
                    &mut commands,
                    &session_draft,
                    *geometry,
                    view,
                    focused,
                    focused_control,
                    gesture_control,
                    scale,
                    show_selector,
                    &mut hit_regions,
                    &mut oscillator_hit_regions,
                    &mut oscillator_integer_bounds,
                    &mut oscillator_focus_sequence,
                    &mut oscillator_choice_bounds,
                    &mut oscillator_preview_bounds,
                    &mut oscillator_selector_bounds,
                );
            }
        } else if page == EditorPage::Modulation {
            if modulation_geometry.selector {
                let labels = ["LFO", "Matrix"];
                let widths = [48., 58.];
                let mut x = MATRIX_SECTION_SPACING;
                for (index, (label, width)) in labels.into_iter().zip(widths).enumerate() {
                    let bounds = LogicalRect::new(
                        x,
                        FACTORY_CHROME_HEIGHT + 3.,
                        width,
                        MOD_SECTION_SELECTOR_HEIGHT - 4.,
                    );
                    mod_section_selector_bounds[index] = bounds;
                    let active = (index == 0) == (modulation_section == ModulationSection::Lfo);
                    push_logical_fill_rect(
                        &mut commands,
                        bounds,
                        if active { 0x0027_4a42 } else { 0x0027_313a },
                        scale,
                    );
                    Self::push_rect_outline(
                        &mut commands,
                        bounds,
                        if active { 0x0075_c7aa } else { 0x0039_434e },
                        scale,
                    );
                    Self::push_centered_text(
                        &mut commands,
                        label,
                        bounds.center(),
                        7.5,
                        0x00e5_f0ea,
                        scale,
                    );
                    x += width + 4.;
                }
            }
            if let (Some(geometry), Some(lfo_view)) = (lfo_geometry, lfo_view) {
                let _ = Self::push_lfo_section_commands(
                    &mut commands,
                    &session_draft,
                    geometry,
                    &lfo_view,
                    focused,
                    focused_control,
                    gesture_control,
                    exact_entry.as_ref(),
                    scale,
                    lfo_scroll,
                    &mut lfo_hit_regions,
                    &mut lfo_integer_bounds,
                    &mut lfo_choice_bounds,
                    &mut lfo_choice_views,
                    &mut lfo_rate_increment_views,
                    lfo_sync_free_preview.as_ref(),
                    self.host_tempo_context(),
                    &mut lfo_sync_free_bounds,
                    &mut lfo_sync_free_views,
                    &mut lfo_sync_free_capture_text,
                    &mut lfo_sync_free_capture_error,
                    &mut lfo_sync_free_capture_enabled,
                    &mut lfo_scalar_enabled,
                    &mut lfo_focus_sequence,
                    &mut lfo_selector_bounds,
                    &mut lfo_panel_bounds,
                    &mut lfo_content_height,
                );
                lfo_rate_display = Some(lfo_view.rate_display.clone());
                lfo_sync_divisions = Some(lfo_view.rate_increments.sync_divisions.clone());
            }
            if let (Some(geometry), Some(matrix_view)) = (matrix_geometry, matrix_view) {
                let ratio_view = self.host_lfo_sync_ratio_overview(&session_draft, geometry.width);
                let phase_pair_view =
                    self.host_lfo_sync_phase_pair_overview(&session_draft, geometry.width);
                let _ = Self::push_matrix_section_commands(
                    &mut commands,
                    &session_draft,
                    geometry,
                    &matrix_view,
                    ratio_view.as_ref(),
                    phase_pair_view.as_ref(),
                    focused,
                    focused_control,
                    gesture_control,
                    scale,
                    matrix_scroll,
                    &mut matrix_hit_regions,
                    &mut matrix_choice_bounds,
                    &mut matrix_choice_options,
                    &mut matrix_remove_bounds,
                    &mut matrix_inspection_jump_bounds,
                    &mut matrix_add_bounds,
                    &mut matrix_add_slot,
                    &mut matrix_sync_ratio,
                    &mut matrix_sync_ratio_bounds,
                    &mut matrix_sync_phase_pair,
                    &mut matrix_sync_phase_bounds,
                    &mut matrix_panel_bounds,
                    &mut matrix_viewport_bounds,
                    &mut matrix_content_height,
                    &mut matrix_row_pitch,
                    &mut matrix_focus_sequence,
                );
            }
        } else if page == EditorPage::Voice
            && let (Some(geometry), Some(voice_view)) = (voice_geometry, voice_view)
        {
            if let Some((viewport, applied_scroll)) = Self::push_voice_section_commands(
                &mut commands,
                &session_draft,
                geometry,
                &voice_view,
                focused,
                focused_control,
                gesture_control,
                exact_entry.as_ref(),
                scale,
                &mut hit_regions,
                &mut voice_integer_bounds,
                &mut voice_choice_bounds,
                &mut voice_choice_options,
                &mut voice_lane_enabled,
                &mut voice_focus_sequence,
                &mut voice_item_bounds,
                stored_voice_scroll,
            ) {
                voice_viewport_bounds = viewport;
                voice_content_height = geometry.content_height;
                voice_scroll = applied_scroll;
            }
        } else if page == EditorPage::Perform
            && let (Some(geometry), Some(macro_view)) = (perform_geometry, macro_view)
        {
            if let Some((viewport, applied_scroll)) = Self::push_perform_section_commands(
                &mut commands,
                &session_draft,
                geometry,
                &macro_view,
                &performance_views,
                focused,
                focused_control,
                gesture_control,
                exact_entry.as_ref(),
                scale,
                &mut macro_hit_regions,
                &mut performance_bounds,
                &mut performance_slider_bounds,
                &mut performance_exact_bounds,
                &mut perform_focus_sequence,
                stored_perform_scroll,
            ) {
                perform_viewport_bounds = viewport;
                perform_scroll = applied_scroll;
            }
        } else if page == EditorPage::Audition
            && let Some(geometry) = audition_geometry
        {
            if let Some((viewport, applied_scroll)) = Self::push_audition_section_commands(
                &mut commands,
                &audition_touch,
                &keybed,
                keybed_error.as_deref(),
                geometry,
                focused,
                focused_control,
                scale,
                &mut audition_bounds,
                &mut keybed_control_bounds,
                &mut keybed_frame,
                &mut audition_status_bounds,
                stored_audition_scroll,
            ) {
                audition_viewport_bounds = viewport;
                audition_scroll = applied_scroll;
            }
        } else if page == EditorPage::Output
            && let Some((origin, peak_width, peak_height)) = output_peak_geometry
        {
            let _ = Self::push_peak_indicator_commands(
                &mut commands,
                &output_peak_meter,
                PeakSectionPaintInput {
                    origin,
                    width: peak_width,
                    height: peak_height,
                    focused: focused && focused_control == PEAK_RESET_CONTROL,
                    scale,
                },
                &mut output_peak_reset_bounds,
            );
            let drop_panel_height = 54.;
            let drop_y = origin.y + peak_height + PEAK_SECTION_SPACING;
            if drop_y + drop_panel_height <= FACTORY_CHROME_HEIGHT + surface_height {
                let panel = LogicalRect::new(origin.x, drop_y, peak_width, drop_panel_height);
                push_logical_fill_rect(&mut commands, panel, 0x0017_2027, scale);
                Self::push_rect_outline(&mut commands, panel, 0x0039_434e, scale);
                push_left_text(
                    &mut commands,
                    "EVENT DROP COUNTERS",
                    LogicalPoint::new(panel.x + 10., panel.y + 5.),
                    8.5,
                    0x0089_d7c4,
                    scale,
                );
                push_left_text(
                    &mut commands,
                    &clipped_text(&event_drop_status_text(event_drops), panel.width - 20., 8.5),
                    LogicalPoint::new(panel.x + 10., panel.y + 22.),
                    8.5,
                    if event_drops.total == 0 {
                        0x0072_7f89
                    } else {
                        0x00d7_a24a
                    },
                    scale,
                );
                push_left_text(
                    &mut commands,
                    "cumulative instance diagnostics · bounded queue capacities unchanged",
                    LogicalPoint::new(panel.x + 10., panel.y + 38.),
                    7.5,
                    0x0072_7f89,
                    scale,
                );
            }
        }
        if compare_entry_enabled && compare_x >= 4. {
            compare_entry_bounds = LogicalRect::new(compare_x, 4., compare_width, 22.);
            push_logical_fill_rect(&mut commands, compare_entry_bounds, 0x0027_313a, scale);
            Self::push_rect_outline(
                &mut commands,
                compare_entry_bounds,
                if focused && focused_control == COMPARE_ENTRY_CONTROL {
                    0x0075_c7aa
                } else {
                    0x0039_434e
                },
                scale,
            );
            Self::push_centered_text(
                &mut commands,
                &clipped_text(DRAFT_COMPARE_LABEL, compare_width - 8., 8.5),
                compare_entry_bounds.center(),
                8.5,
                0x008f_e0d0,
                scale,
            );
        }
        if let Some(view) = compare_view.as_ref()
            && view.phase == DraftComparePhase::LoadedPatch
        {
            if let Some(diff) = patch_diff.as_ref() {
                let group_row_count: usize = diff
                    .groups
                    .iter()
                    .map(|group| 1 + group.rows.len())
                    .sum();
                let diff_rows = group_row_count.max(1) as f32 * 16.;
                let topology_rows = if view.route_change_count > 0
                    || view.rate_pattern_change_count > 0
                    || view.preset_identity_changed
                {
                    17.
                } else {
                    0.
                };
                compare_content_height = 48. + 15. + diff_rows + topology_rows + 8.;
                let panel_height = compare_content_height.min((logical_height - 42.).max(48.));
                compare_panel_bounds = LogicalRect::new(
                    8.,
                    FACTORY_CHROME_HEIGHT + 4.,
                    (logical_width - 16.).max(0.),
                    panel_height,
                );
                push_logical_fill_rect(&mut commands, compare_panel_bounds, 0x001b_222a, scale);
                Self::push_rect_outline(&mut commands, compare_panel_bounds, 0x0039_434e, scale);
                push_left_text(
                    &mut commands,
                    "COMPARE / LOADED PATCH",
                    LogicalPoint::new(compare_panel_bounds.x + 8., compare_panel_bounds.y + 6.),
                    8.5,
                    0x0072_7f89,
                    scale,
                );
                compare_restore_bounds = LogicalRect::new(
                    compare_panel_bounds.x + 8.,
                    compare_panel_bounds.y + 22.,
                    92.,
                    20.,
                );
                push_logical_fill_rect(&mut commands, compare_restore_bounds, 0x0027_313a, scale);
                Self::push_rect_outline(
                    &mut commands,
                    compare_restore_bounds,
                    if focused && focused_control == COMPARE_RESTORE_CONTROL {
                        0x0075_c7aa
                    } else {
                        0x0039_434e
                    },
                    scale,
                );
                Self::push_centered_text(
                    &mut commands,
                    &view.restore_label,
                    compare_restore_bounds.center(),
                    8.5,
                    0x00e5_f0ea,
                    scale,
                );
                let filter_width = (compare_panel_bounds.width * 0.24).clamp(92., 150.);
                compare_filter_bounds = LogicalRect::new(
                    compare_restore_bounds.right() + 6.,
                    compare_restore_bounds.y,
                    filter_width,
                    compare_restore_bounds.height,
                );
                push_logical_fill_rect(&mut commands, compare_filter_bounds, 0x0012_171d, scale);
                Self::push_rect_outline(
                    &mut commands,
                    compare_filter_bounds,
                    if focused && focused_control == COMPARE_FILTER_CONTROL {
                        0x0075_c7aa
                    } else {
                        0x0039_434e
                    },
                    scale,
                );
                let filter_label = if compare_filter.is_empty() {
                    "filter sections".to_owned()
                } else {
                    compare_filter.clone()
                };
                push_left_text(
                    &mut commands,
                    &clipped_text(&filter_label, compare_filter_bounds.width - 10., 8.),
                    LogicalPoint::new(compare_filter_bounds.x + 5., compare_filter_bounds.y + 5.),
                    8.,
                    if compare_filter.is_empty() {
                        0x0072_7f89
                    } else {
                        0x00e5_f0ea
                    },
                    scale,
                );
                let status_x = compare_filter_bounds.right() + 8.;
                push_left_text(
                    &mut commands,
                    &clipped_text(
                        &diff.text,
                        (compare_panel_bounds.right() - status_x - 8.).max(0.),
                        8.5,
                    ),
                    LogicalPoint::new(status_x, compare_restore_bounds.y + 5.),
                    8.5,
                    0x0072_7f89,
                    scale,
                );
                let detail_viewport = LogicalRect::new(
                    compare_panel_bounds.x + 8.,
                    compare_panel_bounds.y + 46.,
                    compare_panel_bounds.width - 16.,
                    (compare_panel_bounds.height - 50.).max(0.),
                );
                let maximum_scroll = (compare_content_height - compare_panel_bounds.height).max(0.);
                scene_compare_scroll = compare_scroll.clamp(0., maximum_scroll);
                push_logical_clip(&mut commands, detail_viewport, scale);
                let mut row_y = detail_viewport.y + 2. - scene_compare_scroll;
                push_left_text(
                    &mut commands,
                    &clipped_text(&diff.accessibility_text, detail_viewport.width, 7.5),
                    LogicalPoint::new(detail_viewport.x, row_y),
                    7.5,
                    0x0072_7f89,
                    scale,
                );
                row_y += 15.;
                if diff.groups.is_empty() {
                    push_left_text(
                        &mut commands,
                        if diff.total_edits == 0 {
                            "No edited controls differ from the loaded patch"
                        } else {
                            "No section or control matches the filter"
                        },
                        LogicalPoint::new(detail_viewport.x, row_y),
                        8.5,
                        0x0072_7f89,
                        scale,
                    );
                    row_y += 16.;
                } else {
                    for group in &diff.groups {
                        push_left_text(
                            &mut commands,
                            &clipped_text(
                                &format!("{} · {}", group.section_title, group.row_count),
                                detail_viewport.width,
                                8.,
                            ),
                            LogicalPoint::new(detail_viewport.x, row_y),
                            8.,
                            0x00b7_95ff,
                            scale,
                        );
                        row_y += 16.;
                        for row in &group.rows {
                            let row_bounds = LogicalRect::new(
                                detail_viewport.x,
                                row_y - 2.,
                                detail_viewport.width,
                                16.,
                            );
                            let jumpable = compare_jump_target(row.key).is_some();
                            let hit_top = row_bounds.y.max(detail_viewport.y);
                            let hit_bottom = row_bounds.bottom().min(detail_viewport.bottom());
                            if jumpable && hit_bottom > hit_top {
                                compare_row_hits.push((
                                    row.key.to_owned(),
                                    LogicalRect::new(
                                        row_bounds.x,
                                        hit_top,
                                        row_bounds.width,
                                        hit_bottom - hit_top,
                                    ),
                                ));
                            }
                            push_logical_fill_rect(&mut commands, row_bounds, 0x0015_1c23, scale);
                            Self::push_rect_outline(&mut commands, row_bounds, 0x0027_313a, scale);
                            push_left_text(
                                &mut commands,
                                &clipped_text(&row.text, (row_bounds.width - 48.).max(1.), 8.),
                                LogicalPoint::new(row_bounds.x + 5., row_bounds.y + 3.),
                                8.,
                                0x00e5_f0ea,
                                scale,
                            );
                            if jumpable {
                                push_left_text(
                                    &mut commands,
                                    "jump",
                                    LogicalPoint::new(row_bounds.right() - 34., row_bounds.y + 4.),
                                    7.5,
                                    0x008f_e0d0,
                                    scale,
                                );
                            }
                            row_y += 16.;
                        }
                    }
                }
                let mut topology = Vec::new();
                if view.route_change_count > 0 {
                    topology.push(format!("{} route changes", view.route_change_count));
                }
                if view.rate_pattern_change_count > 0 {
                    topology.push(format!(
                        "{} rate pattern changes",
                        view.rate_pattern_change_count
                    ));
                }
                if view.preset_identity_changed {
                    topology.push("preset identity changed".into());
                }
                if !topology.is_empty() {
                    push_left_text(
                        &mut commands,
                        &clipped_text(&topology.join(" · "), detail_viewport.width, 8.5),
                        LogicalPoint::new(detail_viewport.x, row_y + 2.),
                        8.5,
                        0x00b7_95ff,
                        scale,
                    );
                }
                commands.push(PaintCommand::PopClip);
            } else {
                scene_compare_scroll = 0.;
            }
        } else {
            scene_compare_scroll = 0.;
        }
        commands.extend(browser_commands);
        Some(PaintedVisualScene {
            commands,
            hit_regions,
            env_hit_regions,
            env_retrigger_bounds,
            env_selector_bounds,
            env_reset_bounds,
            env_reset_enabled,
            filter_hit_regions,
            filter_choice_bounds,
            filter_preview_bounds,
            filter_direct_enabled,
            filter_frequency_rulers,
            filter_frequency_ruler_bounds,
            filter_frequency_inspections,
            filter_pair_interval,
            filter_pair_interval_bounds,
            filter_linked_transpose,
            filter_linked_transpose_bounds,
            filter_page_bounds,
            oscillator_page_bounds,
            output_page_bounds,
            output_peak_reset_bounds,
            output_peak_revision,
            state_diagnostic_revision,
            event_drop_revision,
            host_tempo_revision,
            audition_page_bounds,
            audition_bounds,
            keybed_control_bounds,
            keybed_frame,
            audition_status_bounds,
            audition_viewport_bounds,
            audition_content_height: audition_geometry
                .map(|geometry| geometry.content_height)
                .unwrap_or(0.),
            audition_scroll,
            filter_selector_bounds,
            oscillator_hit_regions,
            oscillator_integer_bounds,
            oscillator_focus_sequence,
            oscillator_choice_bounds,
            oscillator_preview_bounds,
            oscillator_selector_bounds,
            lfo_hit_regions,
            lfo_integer_bounds,
            lfo_choice_bounds,
            lfo_choice_views,
            lfo_rate_increment_views,
            lfo_rate_display,
            lfo_sync_divisions,
            lfo_sync_free_bounds,
            lfo_sync_free_views,
            lfo_sync_free_capture_text,
            lfo_sync_free_capture_error,
            lfo_sync_free_capture_enabled,
            lfo_scalar_enabled,
            lfo_focus_sequence,
            lfo_selector_bounds,
            lfo_page_bounds,
            lfo_panel_bounds,
            lfo_content_height,
            lfo_scroll,
            mod_section_selector_bounds,
            matrix_hit_regions,
            matrix_choice_bounds,
            matrix_choice_options,
            matrix_remove_bounds,
            matrix_inspection_jump_bounds,
            matrix_add_bounds,
            matrix_add_slot,
            matrix_sync_ratio,
            matrix_sync_ratio_bounds,
            matrix_sync_phase_pair,
            matrix_sync_phase_bounds,
            matrix_panel_bounds,
            matrix_viewport_bounds,
            matrix_content_height,
            matrix_row_pitch,
            matrix_focus_sequence,
            voice_page_bounds,
            voice_choice_bounds,
            voice_choice_options,
            voice_integer_bounds,
            voice_lane_enabled,
            voice_focus_sequence,
            voice_item_bounds,
            voice_viewport_bounds,
            voice_content_height,
            voice_scroll,
            perform_page_bounds,
            macro_hit_regions,
            performance_bounds,
            performance_slider_bounds,
            performance_exact_bounds,
            performance_enabled,
            performance_mapping_count: performance_views.len(),
            perform_viewport_bounds,
            perform_content_height: perform_geometry
                .map(|geometry| geometry.content_height)
                .unwrap_or(0.),
            perform_scroll,
            perform_focus_sequence,
            structural_sequence,
            browser_button_bounds,
            browser_search_bounds,
            browser_clear_bounds,
            browser_bank_previous_bounds,
            browser_bank_next_bounds,
            browser_replace_confirm_bounds,
            browser_replace_cancel_bounds,
            browser_list_bounds,
            browser_panel_bounds,
            browser_content_height,
            browser_scroll: scene_browser_scroll,
            browser_cursor_scroll_pending: scene_browser_cursor_scroll_pending,
            browser_row_hits,
            compare_entry_bounds,
            compare_panel_bounds,
            compare_restore_bounds,
            compare_content_height,
            compare_scroll: scene_compare_scroll,
            compare_filter_bounds,
            compare_row_hits,
            revisions,
            values,
        })
    }

    fn close_structurally_stale_exact_entry(&self) {
        let structural_sequence = self.scalar.lock().unwrap().structural_sequence();
        let stale = {
            let mut state = self.state.lock().unwrap();
            if state
                .browser_replace_guard
                .as_ref()
                .is_some_and(|guard| guard.structural_sequence != structural_sequence)
            {
                let _ = state.cancel_browser_replacement();
            }
            if state
                .exact_entry
                .as_ref()
                .is_some_and(|entry| entry.structural_sequence != structural_sequence)
            {
                state.exact_entry.take().is_some()
            } else {
                false
            }
        };
        if stale {
            // The replacement owns the patch and host values. Cancellation only
            // closes the already-open gesture; it must not write the stale typed
            // draft back over the newer structural edit.
            let _ = self.finish_gesture(true, false);
            self.sync_browser_keyboard_focus();
        }
    }

    fn discard_stale_browser_replacement(&self) {
        let draft = self.scalar.lock().unwrap().replacement_session_draft();
        let Some(draft) = draft else {
            return;
        };
        let mut state = self.state.lock().unwrap();
        if state
            .browser_replace_confirmation
            .cancel_if_subject_changed(&draft)
            .is_some()
        {
            state.browser_replace_guard = None;
            state.browser_search_focused = true;
        }
    }

    fn discard_replaced_lfo_sync_free_previews(&self) {
        let host_replacement = self.scalar.lock().unwrap().host_replacement_sequence();
        let mut state = self.state.lock().unwrap();
        for index in 0..state.lfo_sync_free_previews.len() {
            if state.lfo_sync_free_previews[index].is_some()
                && state.lfo_sync_free_host_replacements[index] != host_replacement
            {
                state.lfo_sync_free_previews[index] = None;
            }
        }
    }

    fn refresh_visual(&self) {
        if self.ui_thread_error() {
            return;
        }
        self.close_structurally_stale_exact_entry();
        self.discard_stale_browser_replacement();
        self.discard_replaced_lfo_sync_free_previews();
        let (native, width, height, scale, focused, focused_control, gesture_control) = {
            let state = self.state.lock().unwrap();
            let Some(native) = state.native.clone() else {
                return;
            };
            (
                native,
                u32::try_from(state.size.right.saturating_sub(state.size.left)).unwrap_or(0),
                u32::try_from(state.size.bottom.saturating_sub(state.size.top)).unwrap_or(0),
                state.scale_factor,
                state.focused,
                state.focused_control,
                state.pointer_drag.as_ref().map(PointerDrag::visual_control),
            )
        };
        if width == 0 || height == 0 || !scale.is_finite() || scale <= 0. {
            return;
        }
        let Some(scene) = self.visual_scene(
            width,
            height,
            scale,
            focused,
            focused_control,
            gesture_control,
        ) else {
            return;
        };
        #[cfg(test)]
        let paint_probe = self.state.lock().unwrap().paint_probe.clone();
        #[cfg(test)]
        if let Some(probe) = paint_probe {
            probe();
        }
        native.paint(&scene.commands);
        let mut state = self.state.lock().unwrap();
        state.hit_regions = scene.hit_regions;
        state.env_hit_regions = scene.env_hit_regions;
        state.env_retrigger_bounds = scene.env_retrigger_bounds;
        state.env_selector_bounds = scene.env_selector_bounds;
        state.env_reset_bounds = scene.env_reset_bounds;
        state.env_reset_enabled = scene.env_reset_enabled;
        state.filter_hit_regions = scene.filter_hit_regions;
        state.filter_choice_bounds = scene.filter_choice_bounds;
        state.filter_preview_bounds = scene.filter_preview_bounds;
        state.filter_direct_enabled = scene.filter_direct_enabled;
        state.filter_frequency_rulers = scene.filter_frequency_rulers;
        state.filter_frequency_ruler_bounds = scene.filter_frequency_ruler_bounds;
        state.filter_frequency_inspections = scene.filter_frequency_inspections;
        state.filter_pair_interval = scene.filter_pair_interval;
        state.filter_pair_interval_bounds = scene.filter_pair_interval_bounds;
        state.filter_linked_transpose = scene.filter_linked_transpose;
        state.filter_linked_transpose_bounds = scene.filter_linked_transpose_bounds;
        state.filter_page_bounds = scene.filter_page_bounds;
        state.oscillator_page_bounds = scene.oscillator_page_bounds;
        state.output_page_bounds = scene.output_page_bounds;
        state.output_peak_reset_bounds = scene.output_peak_reset_bounds;
        state.output_peak_revision = scene.output_peak_revision;
        state.state_diagnostic_revision = scene.state_diagnostic_revision;
        state.event_drop_revision = scene.event_drop_revision;
        state.audition_page_bounds = scene.audition_page_bounds;
        state.audition_bounds = scene.audition_bounds;
        state.keybed_control_bounds = scene.keybed_control_bounds;
        state.keybed_frame = scene.keybed_frame;
        state.audition_status_bounds = scene.audition_status_bounds;
        state.audition_viewport_bounds = scene.audition_viewport_bounds;
        state.audition_content_height = scene.audition_content_height;
        state.audition_scroll = scene.audition_scroll;
        state.filter_selector_bounds = scene.filter_selector_bounds;
        state.oscillator_hit_regions = scene.oscillator_hit_regions;
        state.oscillator_integer_bounds = scene.oscillator_integer_bounds;
        state.oscillator_focus_sequence = scene.oscillator_focus_sequence;
        state.oscillator_choice_bounds = scene.oscillator_choice_bounds;
        state.oscillator_preview_bounds = scene.oscillator_preview_bounds;
        state.oscillator_selector_bounds = scene.oscillator_selector_bounds;
        state.lfo_hit_regions = scene.lfo_hit_regions;
        state.lfo_integer_bounds = scene.lfo_integer_bounds;
        state.lfo_choice_bounds = scene.lfo_choice_bounds;
        state.lfo_choice_views = scene.lfo_choice_views;
        state.lfo_rate_increment_views = scene.lfo_rate_increment_views;
        state.lfo_rate_display = scene.lfo_rate_display;
        state.lfo_sync_divisions = scene.lfo_sync_divisions;
        state.lfo_sync_free_bounds = scene.lfo_sync_free_bounds;
        state.lfo_sync_free_views = scene.lfo_sync_free_views;
        state.lfo_sync_free_capture_text = scene.lfo_sync_free_capture_text;
        state.lfo_sync_free_capture_error = scene.lfo_sync_free_capture_error;
        state.lfo_sync_free_capture_enabled = scene.lfo_sync_free_capture_enabled;
        state.lfo_scalar_enabled = scene.lfo_scalar_enabled;
        state.lfo_focus_sequence = scene.lfo_focus_sequence;
        state.lfo_selector_bounds = scene.lfo_selector_bounds;
        state.lfo_page_bounds = scene.lfo_page_bounds;
        state.lfo_panel_bounds = scene.lfo_panel_bounds;
        state.lfo_content_height = scene.lfo_content_height;
        state.lfo_scroll = scene.lfo_scroll.clamp(
            0.,
            (scene.lfo_content_height - scene.lfo_panel_bounds.height).max(0.),
        );
        state.mod_section_selector_bounds = scene.mod_section_selector_bounds;
        state.matrix_hit_regions = scene.matrix_hit_regions;
        state.matrix_choice_bounds = scene.matrix_choice_bounds;
        state.matrix_choice_options = scene.matrix_choice_options;
        state.matrix_remove_bounds = scene.matrix_remove_bounds;
        state.matrix_inspection_jump_bounds = scene.matrix_inspection_jump_bounds;
        state.matrix_add_bounds = scene.matrix_add_bounds;
        state.matrix_add_slot = scene.matrix_add_slot;
        state.matrix_sync_ratio = scene.matrix_sync_ratio;
        state.matrix_sync_ratio_bounds = scene.matrix_sync_ratio_bounds;
        state.matrix_sync_phase_pair = scene.matrix_sync_phase_pair;
        state.matrix_sync_phase_bounds = scene.matrix_sync_phase_bounds;
        state.matrix_panel_bounds = scene.matrix_panel_bounds;
        state.matrix_viewport_bounds = scene.matrix_viewport_bounds;
        state.matrix_content_height = scene.matrix_content_height;
        state.matrix_row_pitch = scene.matrix_row_pitch;
        state.matrix_focus_sequence = scene.matrix_focus_sequence;
        state.voice_page_bounds = scene.voice_page_bounds;
        state.voice_choice_bounds = scene.voice_choice_bounds;
        state.voice_choice_options = scene.voice_choice_options;
        state.voice_integer_bounds = scene.voice_integer_bounds;
        state.voice_lane_enabled = scene.voice_lane_enabled;
        state.voice_focus_sequence = scene.voice_focus_sequence;
        state.voice_item_bounds = scene.voice_item_bounds;
        state.voice_viewport_bounds = scene.voice_viewport_bounds;
        state.voice_content_height = scene.voice_content_height;
        state.voice_scroll = scene.voice_scroll;
        state.perform_page_bounds = scene.perform_page_bounds;
        state.macro_hit_regions = scene.macro_hit_regions;
        state.performance_bounds = scene.performance_bounds;
        state.performance_slider_bounds = scene.performance_slider_bounds;
        state.performance_exact_bounds = scene.performance_exact_bounds;
        state.performance_enabled = scene.performance_enabled;
        state.performance_mapping_count = scene.performance_mapping_count;
        state.perform_viewport_bounds = scene.perform_viewport_bounds;
        state.perform_content_height = scene.perform_content_height;
        state.perform_scroll = scene.perform_scroll;
        state.perform_focus_sequence = scene.perform_focus_sequence;
        state.browser_button_bounds = scene.browser_button_bounds;
        state.browser_search_bounds = scene.browser_search_bounds;
        state.browser_clear_bounds = scene.browser_clear_bounds;
        state.browser_bank_previous_bounds = scene.browser_bank_previous_bounds;
        state.browser_bank_next_bounds = scene.browser_bank_next_bounds;
        state.browser_replace_confirm_bounds = scene.browser_replace_confirm_bounds;
        state.browser_replace_cancel_bounds = scene.browser_replace_cancel_bounds;
        state.browser_list_bounds = scene.browser_list_bounds;
        state.browser_panel_bounds = scene.browser_panel_bounds;
        state.browser_content_height = scene.browser_content_height;
        state.browser_scroll = scene.browser_scroll;
        state.browser_cursor_scroll_pending = scene.browser_cursor_scroll_pending;
        state.browser_row_hits = scene.browser_row_hits;
        state.compare_entry_bounds = scene.compare_entry_bounds;
        state.compare_panel_bounds = scene.compare_panel_bounds;
        state.compare_restore_bounds = scene.compare_restore_bounds;
        state.compare_content_height = scene.compare_content_height;
        state.compare_scroll = scene.compare_scroll;
        state.compare_filter_bounds = scene.compare_filter_bounds;
        state.compare_row_hits = scene.compare_row_hits;
        // Cache only host revisions/values represented by the commands just
        // emitted. A host write overlapping snapshot or paint leaves the scene
        // dirty, so the next quiet timer repaints it instead of retaining stale
        // pixels behind a fresh acknowledgement.
        state.last_visual_revisions = scene.revisions;
        state.last_visual_values = scene.values;
        state.last_visual_structural_sequence = scene.structural_sequence;
        state.last_visual_host_tempo_revision = scene.host_tempo_revision;
    }

    fn register_run_loop(&self) {
        if self.ui_thread_error() {
            return;
        }
        let (run_loop, fd, event_handler, timer_handler, event_registered, timer_registered) = {
            let state = self.state.lock().unwrap();
            if !state.attached {
                return;
            }
            let Some(run_loop) = state.run_loop.clone() else {
                return;
            };
            let fd = state
                .native
                .as_ref()
                .and_then(|native| native.event_fd())
                .unwrap_or(-1);
            (
                run_loop,
                fd,
                state.event_handler,
                state.timer_handler,
                state.event_registered,
                state.timer_registered,
            )
        };
        let mut registered_event = false;
        let mut registered_timer = false;
        unsafe {
            if !event_registered && event_handler != 0 && fd >= 0 {
                registered_event = run_loop
                    .registerEventHandler(event_handler as *mut Linux::IEventHandler, fd)
                    == kResultOk;
            }
            if !timer_registered && timer_handler != 0 {
                registered_timer = run_loop
                    .registerTimer(timer_handler as *mut Linux::ITimerHandler, 33)
                    == kResultOk;
            }
        }
        if registered_event || registered_timer {
            let mut state = self.state.lock().unwrap();
            state.event_registered |= registered_event;
            state.timer_registered |= registered_timer;
        }
    }

    fn unregister_run_loop(&self) {
        if self.ui_thread_error() {
            return;
        }
        let (run_loop, event_handler, timer_handler, event_registered, timer_registered) = {
            let state = self.state.lock().unwrap();
            let Some(run_loop) = state.run_loop.clone() else {
                return;
            };
            (
                run_loop,
                state.event_handler,
                state.timer_handler,
                state.event_registered,
                state.timer_registered,
            )
        };
        unsafe {
            if event_registered && event_handler != 0 {
                let _ = run_loop.unregisterEventHandler(event_handler as *mut Linux::IEventHandler);
            }
            if timer_registered && timer_handler != 0 {
                let _ = run_loop.unregisterTimer(timer_handler as *mut Linux::ITimerHandler);
            }
        }
        let mut state = self.state.lock().unwrap();
        state.event_registered = false;
        state.timer_registered = false;
    }

    fn release_pointer_capture(&self) {
        let native = {
            let mut state = self.state.lock().unwrap();
            if state.pointer_grabbed {
                state.pointer_grabbed = false;
                state.native.clone()
            } else {
                None
            }
        };
        if let Some(native) = native {
            native.ungrab_pointer();
        }
    }

    #[cfg(windows)]
    fn install_native_event_handler(&self, native: Rc<NativeWindow>) {
        let view = self as *const Self as usize;
        let liveness = Rc::downgrade(&self.state.lock().unwrap().native_event_liveness);
        native.set_event_handler(Rc::new(move |event| {
            if liveness.upgrade().is_some() {
                // The liveness token is stored inside `EditorViewState`; while it
                // is strong-reachable the containing COM object storage is still
                // live. Native teardown clears this handler before destruction.
                let view = unsafe { &*(view as *const EditorView) };
                view.handle_native_event(event);
            }
        }));
    }

    fn process_visual_timer(&self) {
        let mut visual_states = [(0u64, 0f64, false); SCALAR_SURFACE_COUNT];
        let structural_sequence = {
            let scalar = self.scalar.lock().unwrap();
            for (index, visual_state) in visual_states.iter_mut().enumerate() {
                *visual_state = scalar.host_visual_state(index);
            }
            scalar.structural_sequence()
        };
        let output_peak_revision = self.output_peak_revision.load(SeqCst);
        let state_diagnostic_revision = self.state_diagnostic_revision.load(SeqCst);
        let event_drop_revision = self.event_drop_telemetry.revision();
        let host_tempo_revision = self.host_tempo_revision.load(SeqCst);
        let refresh = {
            let state = self.state.lock().unwrap();
            state.output_peak_revision != output_peak_revision
                || state.state_diagnostic_revision != state_diagnostic_revision
                || state.event_drop_revision != event_drop_revision
                || state.last_visual_host_tempo_revision != host_tempo_revision
                || state.last_visual_structural_sequence != structural_sequence
                || visual_states
                    .iter()
                    .enumerate()
                    .any(|(index, (revision, value, writing))| {
                        state.hit_regions[index].is_none()
                            || state.last_visual_revisions[index] != *revision
                            || state.last_visual_values[index].to_bits() != value.to_bits()
                            || *writing
                    })
        };
        if refresh {
            self.refresh_visual();
        }
    }

    fn logical_point(&self, x: i32, y: i32) -> LogicalPoint {
        let scale = self.state.lock().unwrap().scale_factor.max(0.01);
        LogicalPoint::new(x as f32 / scale, y as f32 / scale)
    }

    #[cfg(any(all(unix, not(target_os = "macos")), windows))]
    fn sync_browser_keyboard_focus(&self) {
        let (focused, native) = {
            let state = self.state.lock().unwrap();
            (
                state.browser_search_focused || state.exact_entry.is_some(),
                state.native.clone(),
            )
        };
        if let Some(native) = native {
            if focused {
                native.focus_keyboard();
            } else {
                native.unfocus_keyboard();
            }
        }
    }

    #[cfg(not(any(all(unix, not(target_os = "macos")), windows)))]
    fn sync_browser_keyboard_focus(&self) {}

    fn native_vst_modifiers(state: u32) -> int16 {
        let mut modifiers = 0;
        if state & SHIFT_MASK != 0 {
            modifiers |= KeyModifier_::kShiftKey as int16;
        }
        if state & ALT_MASK != 0 {
            modifiers |= KeyModifier_::kAlternateKey as int16;
        }
        if state & COMMAND_MASK != 0 {
            modifiers |= KeyModifier_::kCommandKey as int16;
        }
        if state & CONTROL_MASK != 0 {
            modifiers |= KeyModifier_::kControlKey as int16;
        }
        modifiers
    }

    fn native_browser_key_input(&self, keysym: u32, text: u8, state: u32) -> bool {
        const XK_BACKSPACE: u32 = 0xff08;
        const XK_RETURN: u32 = 0xff0d;
        const XK_ESCAPE: u32 = 0xff1b;
        const XK_DELETE: u32 = 0xffff;
        const XK_CONTROL_L: u32 = 0xffe3;
        const XK_CONTROL_R: u32 = 0xffe4;
        const XK_META_L: u32 = 0xffe7;
        const XK_META_R: u32 = 0xffe8;
        const XK_ALT_L: u32 = 0xffe9;
        const XK_ALT_R: u32 = 0xffea;
        const XK_SUPER_L: u32 = 0xffeb;
        const XK_SUPER_R: u32 = 0xffec;
        const XK_TAB: u32 = 0xff09;
        const XK_HOME: u32 = 0xff50;
        const XK_LEFT: u32 = 0xff51;
        const XK_UP: u32 = 0xff52;
        const XK_RIGHT: u32 = 0xff53;
        const XK_DOWN: u32 = 0xff54;
        const XK_END: u32 = 0xff57;
        const XK_KP_ENTER: u32 = 0xff8d;
        if matches!(
            keysym,
            XK_CONTROL_L
                | XK_CONTROL_R
                | XK_META_L
                | XK_META_R
                | XK_ALT_L
                | XK_ALT_R
                | XK_SUPER_L
                | XK_SUPER_R
        ) {
            let exact_active = self.exact_entry_active();
            if exact_active {
                self.cancel_exact_entry();
            }
            let release_focus = {
                let mut view_state = self.state.lock().unwrap();
                let release_focus = view_state.browser_search_focused;
                view_state.browser_search_focused = false;
                release_focus
            };
            if release_focus {
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
            }
            return release_focus || exact_active;
        }
        let key_code = match keysym {
            XK_BACKSPACE => VirtualKeyCodes_::KEY_BACK as int16,
            XK_RETURN => VirtualKeyCodes_::KEY_RETURN as int16,
            XK_KP_ENTER => VirtualKeyCodes_::KEY_ENTER as int16,
            XK_ESCAPE => VirtualKeyCodes_::KEY_ESCAPE as int16,
            XK_DELETE => VirtualKeyCodes_::KEY_DELETE as int16,
            XK_TAB => VirtualKeyCodes_::KEY_TAB as int16,
            XK_HOME => VirtualKeyCodes_::KEY_HOME as int16,
            XK_LEFT => VirtualKeyCodes_::KEY_LEFT as int16,
            XK_UP => VirtualKeyCodes_::KEY_UP as int16,
            XK_RIGHT => VirtualKeyCodes_::KEY_RIGHT as int16,
            XK_DOWN => VirtualKeyCodes_::KEY_DOWN as int16,
            XK_END => VirtualKeyCodes_::KEY_END as int16,
            0x20 => VirtualKeyCodes_::KEY_SPACE as int16,
            _ => 0,
        };
        let modifiers = Self::native_vst_modifiers(state);
        let handled = self.exact_key_input(char16::from(text), key_code, modifiers)
            || self.compare_key_input(char16::from(text), key_code, modifiers)
            || self.browser_key_input(char16::from(text), key_code, modifiers)
            || self.audition_key_input(key_code, modifiers);
        self.sync_browser_keyboard_focus();
        handled
    }

    fn choose_browser_match(
        &self,
        match_index: usize,
        expected_name: &str,
        mut browser: PresetBrowser,
    ) -> bool {
        let candidate = browser
            .matching_indices(factory_library())
            .get(match_index)
            .and_then(|library_index| factory_library().get(*library_index))
            .filter(|preset| preset.name == expected_name)
            .cloned();
        let Some(candidate) = candidate else {
            return false;
        };
        let structural_sequence = self.scalar.lock().unwrap().structural_sequence();
        let confirmed = {
            let state = self.state.lock().unwrap();
            state.browser_replace_confirmation.pending_view().is_some()
                && state.browser_replace_guard.as_ref().is_some_and(|guard| {
                    guard.match_index == match_index
                        && guard.expected_name == expected_name
                        && guard.structural_sequence == structural_sequence
                })
        };
        if confirmed {
            return self.confirm_browser_replace_guard();
        }
        if self
            .state
            .lock()
            .unwrap()
            .browser_replace_confirmation
            .pending_view()
            .is_some()
        {
            return false;
        }
        let draft = self.scalar.lock().unwrap().replacement_session_draft();
        let Some(draft) = draft else {
            return false;
        };
        let assessment = {
            let mut state = self.state.lock().unwrap();
            state
                .browser_replace_confirmation
                .request(
                    &draft,
                    &candidate,
                    factory_library(),
                    ReplacementFocusTarget::PresetRow {
                        match_index: Some(match_index),
                        preset_name: expected_name.to_owned(),
                    },
                )
                .ok()
        };
        let Some(assessment) = assessment else {
            return false;
        };
        match assessment.action {
            ReplacementAction::Confirm => {
                {
                    let mut state = self.state.lock().unwrap();
                    state.browser_replace_guard = Some(BrowserReplaceGuard {
                        match_index,
                        expected_name: expected_name.to_owned(),
                        structural_sequence,
                    });
                    state.browser_search_focused = true;
                }
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
                false
            }
            ReplacementAction::NoopSamePreset => {
                {
                    let mut state = self.state.lock().unwrap();
                    state
                        .browser
                        .clear_query_to_selection(factory_library(), expected_name);
                    state.browser_open = false;
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = false;
                    state.browser_search_focused = false;
                    state.browser_bank_index = None;
                    state.browser_bank_return_query = None;
                }
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
                true
            }
            ReplacementAction::SelectNow => {
                let selected = self.scalar.lock().unwrap().choose_factory_match(
                    &mut browser,
                    factory_library(),
                    match_index,
                    expected_name,
                );
                {
                    let mut state = self.state.lock().unwrap();
                    state.browser = browser;
                    if selected {
                        state.browser_open = false;
                        state.browser_scroll = 0.;
                        state.browser_cursor_scroll_pending = false;
                        state.browser_search_focused = false;
                        state.browser_bank_index = None;
                        state.browser_bank_return_query = None;
                        let _ = state.cancel_browser_replacement();
                    }
                }
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
                selected
            }
        }
    }

    fn browser_key_input(&self, key: char16, key_code: int16, modifiers: int16) -> bool {
        let host_reserved = KeyModifier_::kControlKey as int16
            | KeyModifier_::kCommandKey as int16
            | KeyModifier_::kAlternateKey as int16;
        if modifiers & host_reserved != 0 {
            let release_focus = {
                let mut state = self.state.lock().unwrap();
                let release_focus = state.browser_search_focused;
                state.browser_search_focused = false;
                release_focus
            };
            if release_focus {
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
            }
            return false;
        }
        if modifiers & KeyModifier_::kShiftKey as int16 != 0
            && (key_code == VirtualKeyCodes_::KEY_UP as int16
                || key_code == VirtualKeyCodes_::KEY_DOWN as int16)
        {
            let browser_active = {
                let state = self.state.lock().unwrap();
                state.browser_open && state.browser_search_focused
            };
            if browser_active {
                let delta = if key_code == VirtualKeyCodes_::KEY_UP as int16 {
                    -1
                } else {
                    1
                };
                return self.navigate_factory_bank(delta);
            }
        }
        let selected_name = self
            .scalar
            .lock()
            .unwrap()
            .factory_session_status()
            .map(|(name, _, _)| name)
            .unwrap_or_default();
        let (swallowed, choice) = {
            let mut state = self.state.lock().unwrap();
            if !state.browser_open || !state.browser_search_focused {
                return false;
            }
            if key_code == VirtualKeyCodes_::KEY_ESCAPE as int16 {
                if state.cancel_browser_replacement_with_focus() {
                    state.browser_search_focused = true;
                } else if state.browser_bank_index.take().is_some() {
                    let query = state.browser_bank_return_query.take().unwrap_or_default();
                    state.browser.set_query(query);
                    let restored = state
                        .browser
                        .restore_cursor_to_selection(factory_library(), &selected_name);
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = restored.is_some();
                } else {
                    let had_query = !state.browser.query().is_empty();
                    let restored = state
                        .browser
                        .clear_query_to_selection(factory_library(), &selected_name);
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = restored.is_some();
                    state.browser_bank_return_query = None;
                    if !had_query {
                        state.browser_search_focused = false;
                    }
                }
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_BACK as int16 {
                let mut query = state.browser.query().to_owned();
                query.pop();
                state.browser.set_query(query);
                state.browser_scroll = 0.;
                state.browser_bank_index = None;
                state.browser_bank_return_query = None;
                let _ = state.cancel_browser_replacement();
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_DELETE as int16 {
                let restored = state
                    .browser
                    .clear_query_to_selection(factory_library(), &selected_name);
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = restored.is_some();
                state.browser_bank_index = None;
                state.browser_bank_return_query = None;
                let _ = state.cancel_browser_replacement();
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_LEFT as int16
                || key_code == VirtualKeyCodes_::KEY_RIGHT as int16
                || key_code == VirtualKeyCodes_::KEY_HOME as int16
                || key_code == VirtualKeyCodes_::KEY_END as int16
            {
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_UP as int16
                || key_code == VirtualKeyCodes_::KEY_DOWN as int16
            {
                let delta = if key_code == VirtualKeyCodes_::KEY_UP as int16 {
                    -1
                } else {
                    1
                };
                let matches = state.browser.matching_indices(factory_library()).len();
                if state.browser.move_cursor(matches, delta).is_some() {
                    state.browser_cursor_scroll_pending = true;
                    let _ = state.cancel_browser_replacement();
                }
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_ENTER as int16
                || key_code == VirtualKeyCodes_::KEY_RETURN as int16
            {
                let choice = if let Some(guard) = state.browser_replace_guard.clone() {
                    Some((
                        guard.match_index,
                        guard.expected_name,
                        state.browser.clone(),
                    ))
                } else {
                    let matches = state.browser.matching_indices(factory_library());
                    state
                        .browser
                        .submission_index(matches.len())
                        .and_then(|index| {
                            factory_library()
                                .get(matches[index])
                                .map(|preset| (index, preset.name.clone(), state.browser.clone()))
                        })
                };
                (choice.is_some(), choice)
            } else if let Some(character) = char::from_u32(u32::from(key))
                && !character.is_control()
            {
                let mut query = state.browser.query().to_owned();
                state.browser_bank_index = None;
                state.browser_bank_return_query = None;
                let _ = state.cancel_browser_replacement();
                if query.chars().count() < 128 {
                    query.push(character);
                    state.browser.set_query(query);
                    state.browser_scroll = 0.;
                }
                (true, None)
            } else {
                (false, None)
            }
        };
        if let Some((match_index, expected_name, browser)) = choice {
            self.choose_browser_match(match_index, &expected_name, browser);
            return true;
        }
        if swallowed {
            self.refresh_visual();
        }
        if swallowed {
            self.sync_browser_keyboard_focus();
        }
        swallowed
    }

    fn matrix_topology_focus_target(&self, slot: u64, present: bool) -> usize {
        let state = self.state.lock().unwrap();
        if present {
            let occupied = state
                .matrix_remove_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .count();
            if occupied + 1 == MATRIX_SLOT_COUNT {
                matrix_depth_control_index(slot)
            } else {
                MATRIX_ADD_CONTROL
            }
        } else {
            let next = ((slot + 1)..=MATRIX_SLOT_COUNT as u64)
                .chain((1..slot).rev())
                .find(|candidate| state.matrix_remove_bounds[*candidate as usize - 1].width > 0.);
            next.map(matrix_depth_control_index)
                .unwrap_or(MATRIX_ADD_CONTROL)
        }
    }

    fn refresh_matrix_topology(&self) {
        self.refresh_visual();
        let scroll_changed = {
            let mut state = self.state.lock().unwrap();
            Self::scroll_matrix_focus_locked(&mut state)
        };
        if scroll_changed {
            self.refresh_visual();
        }
    }

    fn activate_matrix_focus(&self) -> bool {
        let control = self.state.lock().unwrap().focused_control;
        let (slot, present) = if control == MATRIX_ADD_CONTROL {
            let slot = self.state.lock().unwrap().matrix_add_slot;
            if slot == 0 {
                return false;
            }
            (slot, true)
        } else if let Some((slot, 4)) = matrix_control_parts(control) {
            (slot, false)
        } else {
            return false;
        };
        let fallback_focus_target = self.matrix_topology_focus_target(slot, present);
        let (result, before_membership, after_membership) = {
            let mut scalar = self.scalar.lock().unwrap();
            let before = scalar.matrix_route_membership();
            let result = scalar.set_matrix_route_present(slot, present);
            let after = scalar.matrix_route_membership();
            (result, before, after)
        };
        if result == kResultOk {
            let focus_target = if present {
                fallback_focus_target
            } else if let (Some((before_slots, _)), Some((after_slots, add_slot))) =
                (before_membership, after_membership)
            {
                match matrix_removal_focus_recovery(&before_slots, slot, &after_slots, add_slot) {
                    Ok(Some(recovery)) => match recovery.target {
                        MatrixRemovalFocusTarget::RowSource => {
                            matrix_choice_control_index(recovery.slot, 0)
                        }
                        MatrixRemovalFocusTarget::AddRoute => MATRIX_ADD_CONTROL,
                    },
                    _ => fallback_focus_target,
                }
            } else {
                fallback_focus_target
            };
            self.state.lock().unwrap().focused_control = focus_target;
            true
        } else {
            false
        }
    }

    fn activate_matrix_inspection_jump(&self, control: usize) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            let Some(slot) = matrix_inspection_control_parts(control) else {
                return false;
            };
            if state.page != EditorPage::Modulation
                || state.matrix_inspection_jump_bounds[slot as usize - 1].width <= 0.
            {
                return false;
            }
            state.focused_control = matrix_choice_control_index(slot, 0);
            true
        };
        if changed {
            self.refresh_matrix_topology();
        }
        changed
    }

    fn scroll_perform_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.page != EditorPage::Perform
                || state.perform_viewport_bounds.width <= 0.
                || !state.perform_viewport_bounds.contains(point)
            {
                false
            } else {
                let maximum =
                    (state.perform_content_height - state.perform_viewport_bounds.height).max(0.);
                let next = (state.perform_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.perform_scroll.to_bits() {
                    true
                } else {
                    state.perform_scroll = next;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_voice_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.page != EditorPage::Voice
                || state.voice_viewport_bounds.width <= 0.
                || !state.voice_viewport_bounds.contains(point)
            {
                false
            } else {
                let maximum =
                    (state.voice_content_height - state.voice_viewport_bounds.height).max(0.);
                let next = (state.voice_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.voice_scroll.to_bits() {
                    true
                } else {
                    state.voice_scroll = next;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_audition_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.page != EditorPage::Audition
                || state.audition_viewport_bounds.width <= 0.
                || !state.audition_viewport_bounds.contains(point)
            {
                false
            } else {
                let maximum =
                    (state.audition_content_height - state.audition_viewport_bounds.height).max(0.);
                let next = (state.audition_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.audition_scroll.to_bits() {
                    true
                } else {
                    state.audition_scroll = next;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_lfo_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation
                || state.lfo_panel_bounds.width <= 0.
                || !state.lfo_panel_bounds.contains(point)
            {
                false
            } else {
                let maximum = (state.lfo_content_height - state.lfo_panel_bounds.height).max(0.);
                if maximum <= 0. {
                    false
                } else {
                    let next = (state.lfo_scroll - delta * 24.).clamp(0., maximum);
                    if next.to_bits() != state.lfo_scroll.to_bits() {
                        state.lfo_scroll = next;
                    }
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_matrix_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.page != EditorPage::Modulation
                || state.matrix_panel_bounds.width <= 0.
                || !state.matrix_panel_bounds.contains(point)
            {
                false
            } else {
                let maximum =
                    (state.matrix_content_height - state.matrix_panel_bounds.height).max(0.);
                let next = (state.matrix_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.matrix_scroll.to_bits() {
                    true
                } else {
                    state.matrix_scroll = next;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_browser_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if !state.browser_open || !state.browser_panel_bounds.contains(point) {
                false
            } else {
                let maximum =
                    (state.browser_content_height - state.browser_list_bounds.height).max(0.);
                let next = (state.browser_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.browser_scroll.to_bits() {
                    true
                } else {
                    state.browser_scroll = next;
                    state.browser_cursor_scroll_pending = false;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn reset_output_peak(&self) -> bool {
        let mut meter = self.output_peak_meter.lock().unwrap();
        if !meter.available() {
            return false;
        }
        meter.reset_held();
        self.output_peak_revision.fetch_add(1, SeqCst);
        true
    }

    fn step_output_peak_focus(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Output {
            return false;
        }
        state.focused_control = PEAK_RESET_CONTROL;
        true
    }

    fn ensure_visible_modulation_focus(&self) -> bool {
        let mut state = self.state.lock().unwrap();
        if state.page != EditorPage::Modulation {
            return false;
        }
        let narrow = state
            .mod_section_selector_bounds
            .iter()
            .any(|bounds| bounds.width > 0.);
        let matrix_allowed = !narrow || state.modulation_section == ModulationSection::Matrix;
        let lfo_allowed = !narrow || state.modulation_section == ModulationSection::Lfo;
        let matrix_focus = state
            .matrix_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        let lfo_focus = state
            .lfo_focus_sequence
            .iter()
            .copied()
            .filter(|control| *control != usize::MAX)
            .collect::<Vec<_>>();
        let current = state.focused_control;
        if (matrix_allowed && matrix_focus.contains(&current))
            || (lfo_allowed && lfo_focus.contains(&current))
        {
            return false;
        }
        let target = if matrix_allowed {
            matrix_focus.first().or_else(|| lfo_focus.first())
        } else {
            lfo_focus.first().or_else(|| matrix_focus.first())
        };
        let Some(target) = target else {
            return false;
        };
        state.focused_control = *target;
        true
    }

    fn activate_compare_row_jump(&self, key: &str) -> bool {
        let Some(target) = compare_jump_target(key) else {
            return false;
        };
        {
            let mut state = self.state.lock().unwrap();
            let mut compare = state.draft_compare.clone();
            let mut scalar = self.scalar.lock().unwrap();
            if scalar.restore_compare(&mut compare) {
                state.draft_compare = compare;
            }
            state.page = target.page;
            if let Some(selection) = target.env_selection {
                state.env_selection = selection;
            }
            if let Some(selection) = target.filter_selection {
                state.filter_selection = selection;
            }
            if let Some(selection) = target.oscillator_selection {
                state.oscillator_selection = selection;
            }
            if let Some(selection) = target.lfo_selection {
                state.lfo_selection = selection;
            }
            if let Some(section) = target.modulation_section {
                state.modulation_section = section;
            }
            state.focused_control = target.control;
            match target.page {
                EditorPage::Modulation => {
                    let _ = Self::scroll_lfo_focus_locked(&mut state);
                    let _ = Self::scroll_matrix_focus_locked(&mut state);
                }
                EditorPage::Voice => {
                    let _ = Self::scroll_voice_focus_locked(&mut state);
                }
                EditorPage::Perform => {
                    let _ = Self::scroll_perform_focus_locked(&mut state);
                }
                _ => {}
            }
        }
        self.refresh_visual();
        true
    }

    fn compare_pointer_press(&self, point: LogicalPoint) -> bool {
        let (filter_pressed, jump_key) = {
            let state = self.state.lock().unwrap();
            if state.browser_open {
                (false, None)
            } else {
                (
                    state.compare_filter_bounds.width > 0.
                        && state.compare_filter_bounds.contains(point),
                    state
                        .compare_row_hits
                        .iter()
                        .find(|(_, bounds)| bounds.contains(point))
                        .map(|(key, _)| key.clone()),
                )
            }
        };
        if filter_pressed {
            self.state.lock().unwrap().focused_control = COMPARE_FILTER_CONTROL;
            self.refresh_visual();
            return true;
        }
        if let Some(key) = jump_key {
            return self.activate_compare_row_jump(&key);
        }
        let hit = {
            let mut state = self.state.lock().unwrap();
            if state.browser_open {
                return false;
            }
            if state.compare_entry_bounds.width > 0. && state.compare_entry_bounds.contains(point) {
                state.focused_control = COMPARE_ENTRY_CONTROL;
                Some(true)
            } else if state.compare_restore_bounds.width > 0.
                && state.compare_restore_bounds.contains(point)
            {
                state.focused_control = COMPARE_RESTORE_CONTROL;
                Some(false)
            } else if state.compare_panel_bounds.width > 0.
                && state.compare_panel_bounds.contains(point)
            {
                return true;
            } else {
                None
            }
        };
        let Some(begin) = hit else {
            return false;
        };
        let changed = {
            let mut state = self.state.lock().unwrap();
            let mut compare = state.draft_compare.clone();
            let mut scalar = self.scalar.lock().unwrap();
            let changed = if begin {
                scalar.begin_compare(&mut compare)
            } else {
                scalar.restore_compare(&mut compare)
            };
            if changed {
                state.draft_compare = compare;
                if begin {
                    state.focused_control = COMPARE_RESTORE_CONTROL;
                    state.compare_scroll = 0.;
                } else {
                    state.focused_control = COMPARE_ENTRY_CONTROL;
                }
            }
            changed
        };
        self.refresh_visual();
        changed || hit.is_some()
    }

    fn compare_key_input(&self, key: char16, key_code: int16, modifiers: int16) -> bool {
        let (browser_open, compare_panel_open, control) = {
            let state = self.state.lock().unwrap();
            (
                state.browser_open,
                state.compare_panel_bounds.width > 0.,
                state.focused_control,
            )
        };
        if browser_open {
            return false;
        }
        if control == COMPARE_FILTER_CONTROL && !compare_panel_open {
            return false;
        }
        if control == COMPARE_FILTER_CONTROL {
            if modifiers & HOST_RESERVED_MASK as int16 != 0 {
                return false;
            }
            let handled = {
                let mut state = self.state.lock().unwrap();
                if key_code == VirtualKeyCodes_::KEY_ESCAPE as int16 {
                    if state.compare_filter.is_empty() {
                        state.focused_control = COMPARE_RESTORE_CONTROL;
                    } else {
                        state.compare_filter.clear();
                        state.compare_scroll = 0.;
                    }
                    true
                } else if key_code == VirtualKeyCodes_::KEY_BACK as int16 {
                    state.compare_filter.pop();
                    state.compare_scroll = 0.;
                    true
                } else if key_code == VirtualKeyCodes_::KEY_DELETE as int16 {
                    state.compare_filter.clear();
                    state.compare_scroll = 0.;
                    true
                } else if key_code == VirtualKeyCodes_::KEY_ENTER as int16
                    || key_code == VirtualKeyCodes_::KEY_RETURN as int16
                {
                    state.focused_control = COMPARE_RESTORE_CONTROL;
                    true
                } else if key_code == VirtualKeyCodes_::KEY_SPACE as int16
                    || key_code == 0
                {
                    if let Some(character) = char::from_u32(u32::from(key))
                        && !character.is_control()
                        && state.compare_filter.len() + character.len_utf8() <= 256
                    {
                        state.compare_filter.push(character);
                        state.compare_scroll = 0.;
                    }
                    true
                } else if let Some(character) = char::from_u32(u32::from(key))
                    && !character.is_control()
                {
                    if state.compare_filter.len() + character.len_utf8() <= 256 {
                        state.compare_filter.push(character);
                        state.compare_scroll = 0.;
                    }
                    true
                } else {
                    false
                }
            };
            if handled {
                self.refresh_visual();
            }
            return handled;
        }
        if modifiers != 0
            || !(key_code == VirtualKeyCodes_::KEY_ENTER as int16
                || key_code == VirtualKeyCodes_::KEY_RETURN as int16
                || key_code == VirtualKeyCodes_::KEY_SPACE as int16)
        {
            return false;
        }
        let begin = if control == COMPARE_ENTRY_CONTROL {
            true
        } else if control == COMPARE_RESTORE_CONTROL {
            false
        } else {
            return false;
        };
        let changed = {
            let mut state = self.state.lock().unwrap();
            let mut compare = state.draft_compare.clone();
            let mut scalar = self.scalar.lock().unwrap();
            let changed = if begin {
                scalar.begin_compare(&mut compare)
            } else {
                scalar.restore_compare(&mut compare)
            };
            if changed {
                state.draft_compare = compare;
                state.focused_control = if begin {
                    state.compare_scroll = 0.;
                    COMPARE_RESTORE_CONTROL
                } else {
                    COMPARE_ENTRY_CONTROL
                };
            }
            changed
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn scroll_compare_at(&self, point: LogicalPoint, delta: f32) -> bool {
        let changed = {
            let mut state = self.state.lock().unwrap();
            if state.browser_open
                || state.compare_panel_bounds.width <= 0.
                || !state.compare_panel_bounds.contains(point)
            {
                false
            } else {
                let maximum =
                    (state.compare_content_height - state.compare_panel_bounds.height).max(0.);
                let next = (state.compare_scroll - delta * 24.).clamp(0., maximum);
                if next.to_bits() == state.compare_scroll.to_bits() {
                    true
                } else {
                    state.compare_scroll = next;
                    true
                }
            }
        };
        if changed {
            self.refresh_visual();
        }
        changed
    }

    fn page_pointer_press(&self, point: LogicalPoint) -> bool {
        enum PagePress {
            None,
            Change,
        }
        let action = {
            let mut state = self.state.lock().unwrap();
            if state.audition_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Audition {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = audition_control_index(0);
                    EditorPage::Audition
                };
                PagePress::Change
            } else if state.output_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Output {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = PEAK_RESET_CONTROL;
                    EditorPage::Output
                };
                PagePress::Change
            } else if state.perform_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Perform {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = macro_control_index(0);
                    state.perform_scroll = 0.;
                    EditorPage::Perform
                };
                PagePress::Change
            } else if state.voice_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Voice {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = voice_item_control_index(0);
                    state.voice_scroll = 0.;
                    EditorPage::Voice
                };
                PagePress::Change
            } else if state.lfo_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Modulation {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = lfo_choice_control_index(state.lfo_selection - 1, 0);
                    state.lfo_scroll = 0.;
                    EditorPage::Modulation
                };
                PagePress::Change
            } else if state.filter_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Filters {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = 0;
                    EditorPage::Filters
                };
                PagePress::Change
            } else if state.oscillator_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Oscillators {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = state.oscillator_selection + 1;
                    EditorPage::Oscillators
                };
                PagePress::Change
            } else if state.page == EditorPage::Modulation {
                if let Some(index) = state
                    .mod_section_selector_bounds
                    .iter()
                    .position(|bounds| bounds.width > 0. && bounds.contains(point))
                {
                    state.modulation_section = if index == 0 {
                        ModulationSection::Lfo
                    } else {
                        ModulationSection::Matrix
                    };
                    if index == 0 {
                        state.lfo_scroll = 0.;
                    }
                    state.focused_control = if index == 0 {
                        lfo_choice_control_index(state.lfo_selection - 1, 0)
                    } else {
                        usize::MAX
                    };
                    PagePress::Change
                } else {
                    match state.lfo_selector_bounds.iter().position(|bounds| {
                        bounds.width > 0.
                            && state.lfo_panel_bounds.contains(point)
                            && bounds.contains(point)
                    }) {
                        Some(index) => {
                            state.lfo_selection = index + 1;
                            state.lfo_scroll = 0.;
                            state.focused_control = lfo_choice_control_index(index, 0);
                            PagePress::Change
                        }
                        None => PagePress::None,
                    }
                }
            } else if state.page == EditorPage::Filters {
                match state
                    .filter_selector_bounds
                    .iter()
                    .position(|bounds| bounds.width > 0. && bounds.contains(point))
                {
                    Some(index) => {
                        state.filter_selection = index + 1;
                        state.focused_control = index;
                        PagePress::Change
                    }
                    None => PagePress::None,
                }
            } else if state.page == EditorPage::Oscillators {
                match state
                    .oscillator_selector_bounds
                    .iter()
                    .position(|bounds| bounds.width > 0. && bounds.contains(point))
                {
                    Some(index) => {
                        state.oscillator_selection = index + 1;
                        state.focused_control = index + 2;
                        PagePress::Change
                    }
                    None => PagePress::None,
                }
            } else if state.page == EditorPage::Play {
                match state
                    .env_selector_bounds
                    .iter()
                    .position(|bounds| bounds.width > 0. && bounds.contains(point))
                {
                    Some(index) if state.pointer_drag.is_none() => {
                        state.env_selection = index + 1;
                        state.focused_control = env_target_control_index(index);
                        PagePress::Change
                    }
                    _ => PagePress::None,
                }
            } else {
                PagePress::None
            }
        };
        if matches!(action, PagePress::None) {
            return false;
        }
        if self.state.lock().unwrap().page != EditorPage::Audition {
            let _ = self.release_all_audition_playback();
        }
        self.refresh_visual();
        if self.ensure_visible_modulation_focus() {
            self.refresh_visual();
        }
        true
    }

    fn cancel_browser_replace_guard(&self) -> bool {
        let canceled = {
            let mut state = self.state.lock().unwrap();
            let canceled = state.cancel_browser_replacement_with_focus();
            if canceled {
                state.browser_search_focused = true;
            }
            canceled
        };
        if canceled {
            self.refresh_visual();
            self.sync_browser_keyboard_focus();
        }
        canceled
    }

    fn confirm_browser_replace_guard(&self) -> bool {
        self.discard_stale_browser_replacement();
        let (candidate, browser) = {
            let mut state = self.state.lock().unwrap();
            let candidate = state.browser_replace_confirmation.confirm();
            (candidate, state.browser.clone())
        };
        let Some(candidate) = candidate else {
            return false;
        };
        let mut browser = browser;
        let selected = self
            .scalar
            .lock()
            .unwrap()
            .choose_factory_preset(&mut browser, &candidate);
        {
            let mut state = self.state.lock().unwrap();
            state.browser_replace_guard = None;
            if selected {
                state.browser = browser;
                state.browser_open = false;
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = false;
                state.browser_search_focused = false;
                state.browser_bank_index = None;
                state.browser_bank_return_query = None;
            }
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        selected
    }

    fn navigate_factory_bank(&self, delta: isize) -> bool {
        let selected_name = self
            .scalar
            .lock()
            .unwrap()
            .factory_session_status()
            .map(|(name, _, _)| name)
            .unwrap_or_default();
        let navigated = {
            let mut state = self.state.lock().unwrap();
            if !state.browser_open {
                return false;
            }
            let banks = factory_bank_names();
            if banks.is_empty() {
                return false;
            }
            let _ = state.cancel_browser_replacement();
            let selected_bank = presets::find(&selected_name).map(|preset| preset.bank);
            let base = state
                .browser_bank_index
                .or_else(|| {
                    banks.iter().position(|bank| {
                        state.browser.query() == scoped_factory_metadata_query("bank", bank)
                    })
                })
                .or_else(|| {
                    selected_bank
                        .and_then(|selected| banks.iter().position(|bank| *bank == selected))
                })
                .unwrap_or(0);
            let bank_count = banks.len() as isize;
            let target = (base as isize + delta).rem_euclid(bank_count) as usize;
            if state.browser_bank_index.is_none() {
                state.browser_bank_return_query = Some(state.browser.query().to_owned());
            }
            state
                .browser
                .set_query(scoped_factory_metadata_query("bank", banks[target]));
            state.browser_bank_index = Some(target);
            state.browser_scroll = 0.;
            state.browser_cursor_scroll_pending = false;
            state.browser_search_focused = true;
            true
        };
        if navigated {
            self.refresh_visual();
            self.sync_browser_keyboard_focus();
        }
        navigated
    }

    fn browser_pointer_press(&self, point: LogicalPoint) -> bool {
        let selected_name = self
            .scalar
            .lock()
            .unwrap()
            .factory_session_status()
            .map(|(name, _, _)| name)
            .unwrap_or_default();
        let mut browser_opened = false;
        let action = {
            let mut state = self.state.lock().unwrap();
            if state.browser_button_bounds.contains(point) {
                state.browser_open = !state.browser_open;
                browser_opened = state.browser_open;
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = state.browser_open;
                state.browser_search_focused = false;
                if !state.browser_open {
                    let _ = state.cancel_browser_replacement();
                }
                BrowserPress::Swallow
            } else if !state.browser_open {
                BrowserPress::None
            } else if state.browser_search_bounds.contains(point) {
                state.browser_search_focused = true;
                BrowserPress::Swallow
            } else if state.browser_clear_bounds.contains(point) {
                state.browser_bank_index = None;
                state.browser_bank_return_query = None;
                let _ = state.cancel_browser_replacement();
                if !state.browser.query().is_empty() {
                    let restored = state
                        .browser
                        .clear_query_to_selection(factory_library(), &selected_name);
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = restored.is_some();
                    state.browser_search_focused = true;
                }
                BrowserPress::Swallow
            } else if state.browser_replace_confirm_bounds.contains(point) {
                BrowserPress::ConfirmReplacement
            } else if state.browser_replace_cancel_bounds.contains(point) {
                BrowserPress::CancelReplacement
            } else if state.browser_bank_previous_bounds.contains(point) {
                BrowserPress::Bank(-1)
            } else if state.browser_bank_next_bounds.contains(point) {
                BrowserPress::Bank(1)
            } else if let Some(row) = state
                .browser_row_hits
                .iter()
                .find(|row| row.bounds.contains(point))
                .cloned()
            {
                state.browser_search_focused = false;
                BrowserPress::Row(row.match_index, row.name, state.browser.clone())
            } else {
                state.browser_search_focused = false;
                if !state.browser_panel_bounds.contains(point) {
                    state.browser_open = false;
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = false;
                    let _ = state.cancel_browser_replacement();
                }
                BrowserPress::Swallow
            }
        };
        if browser_opened {
            let _ = self.release_all_audition_playback();
        }
        match action {
            BrowserPress::None => false,
            BrowserPress::Swallow => {
                self.refresh_visual();
                self.sync_browser_keyboard_focus();
                true
            }
            BrowserPress::Row(match_index, expected_name, browser) => {
                self.choose_browser_match(match_index, &expected_name, browser);
                true
            }
            BrowserPress::Bank(delta) => self.navigate_factory_bank(delta),
            BrowserPress::ConfirmReplacement => self.confirm_browser_replace_guard(),
            BrowserPress::CancelReplacement => self.cancel_browser_replace_guard(),
        }
    }

    fn audition_pointer_press(&self, point: LogicalPoint) -> bool {
        let hit = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Audition
                || (state.audition_viewport_bounds.width > 0.
                    && !state.audition_viewport_bounds.contains(point))
            {
                return false;
            }
            state
                .audition_bounds
                .iter()
                .position(|bounds| bounds.width > 0. && bounds.contains(point))
        };
        let Some(index) = hit else {
            return false;
        };
        match index {
            0 | 1 => {
                let (native, baseline) = {
                    let state = self.state.lock().unwrap();
                    (
                        state.native.clone(),
                        if index == 0 {
                            state.audition_touch.key()
                        } else {
                            state.audition_touch.velocity()
                        },
                    )
                };
                if native.as_ref().is_some_and(|native| !native.grab_pointer()) {
                    return true;
                }
                let mut state = self.state.lock().unwrap();
                state.focused_control = audition_control_index(index);
                state.pointer_drag = Some(if index == 0 {
                    PointerDrag::AuditionKey {
                        start: point,
                        baseline,
                    }
                } else {
                    PointerDrag::AuditionVelocity {
                        start: point,
                        baseline,
                    }
                });
                state.pointer_grabbed = true;
                drop(state);
                self.refresh_visual();
                true
            }
            2 | 3 => {
                {
                    let mut state = self.state.lock().unwrap();
                    state.focused_control = audition_control_index(index);
                }
                self.audition_select_velocity(index == 2);
                self.refresh_visual();
                true
            }
            4 => {
                let latched = self.state.lock().unwrap().audition_latched_hold;
                if let Some(token) = latched {
                    let _ = self.audition_release_token(token);
                    self.refresh_visual();
                    return true;
                }
                if self.state.lock().unwrap().audition_pointer_hold.is_some() {
                    return true;
                }
                if self.state.lock().unwrap().audition_touch_cancel_suppressed {
                    return true;
                }
                let native = self.state.lock().unwrap().native.clone();
                if native.as_ref().is_some_and(|native| !native.grab_pointer()) {
                    return true;
                }
                if let Some(token) = self.audition_begin_hold() {
                    let mut state = self.state.lock().unwrap();
                    state.focused_control = audition_control_index(index);
                    state.audition_pointer_hold = Some(token);
                    state.pointer_grabbed = true;
                    drop(state);
                }
                self.refresh_visual();
                true
            }
            5 => {
                {
                    let mut state = self.state.lock().unwrap();
                    state.focused_control = audition_control_index(index);
                }
                let _ = self.audition_compare();
                self.refresh_visual();
                true
            }
            _ => false,
        }
    }

    fn audition_release_pointer_hold(&self) -> bool {
        let token = {
            let mut state = self.state.lock().unwrap();
            let token = state.audition_pointer_hold.take();
            if token.is_some() {
                state.pointer_grabbed = false;
            }
            token
        };
        let Some(token) = token else {
            return false;
        };
        self.release_pointer_capture();
        let _ = self.audition_release_token(token);
        self.refresh_visual();
        true
    }

    fn wheel_linked_transpose_at(&self, point: LogicalPoint, units: f64, fine: bool) -> bool {
        let bounds = {
            let state = self.state.lock().unwrap();
            if state.page != EditorPage::Filters || state.filter_linked_transpose.is_none() {
                return false;
            }
            state.filter_linked_transpose_bounds
        };
        if bounds.width <= 0. || !bounds.contains(point) {
            return false;
        }
        let semitones = units * if fine { 0.1 } else { 1.0 };
        let changed = {
            let mut scalar = self.scalar.lock().unwrap();
            scalar
                .capture_filter_linked_transpose()
                .and_then(|capture| scalar.commit_filter_linked_transpose(&capture, semitones))
                .unwrap_or(false)
        };
        if changed {
            self.refresh_visual();
        }
        true
    }

    pub(crate) fn handle_native_event(&self, event: NativeInputEvent) {
        const LEFT_BUTTON: u32 = 1;
        const WHEEL_UP: u32 = 4;
        const WHEEL_DOWN: u32 = 5;
        if matches!(
            event,
            NativeInputEvent::ButtonRelease {
                button: LEFT_BUTTON,
                ..
            }
        ) {
            self.state.lock().unwrap().audition_touch_cancel_suppressed = false;
        }
        match event {
            NativeInputEvent::Expose => self.refresh_visual(),
            NativeInputEvent::ButtonPress {
                x,
                y,
                button,
                state: modifiers,
            } if button == WHEEL_UP || button == WHEEL_DOWN => {
                if modifiers & HOST_RESERVED_MASK != 0 {
                    return;
                }
                let units = if button == WHEEL_UP { 1. } else { -1. };
                if self.wheel_linked_transpose_at(
                    self.logical_point(x, y),
                    f64::from(units),
                    modifiers & SHIFT_MASK != 0,
                ) || self.scroll_compare_at(self.logical_point(x, y), units)
                    || self.scroll_browser_at(self.logical_point(x, y), units)
                    || self.scroll_perform_at(self.logical_point(x, y), units)
                    || self.scroll_voice_at(self.logical_point(x, y), units)
                    || self.scroll_audition_at(self.logical_point(x, y), units)
                    || self.scroll_lfo_at(self.logical_point(x, y), units)
                    || self.scroll_matrix_at(self.logical_point(x, y), units)
                {
                    return;
                }
                let result =
                    self.step_focused_scalar(f64::from(units), modifiers & SHIFT_MASK != 0);
                if result == kResultOk {
                    self.refresh_visual();
                }
            }
            NativeInputEvent::Wheel {
                x,
                y,
                delta,
                state: modifiers,
            } => {
                if modifiers & HOST_RESERVED_MASK != 0 {
                    return;
                }
                if self.wheel_linked_transpose_at(
                    self.logical_point(x, y),
                    f64::from(delta),
                    modifiers & SHIFT_MASK != 0,
                ) || self.scroll_compare_at(self.logical_point(x, y), delta)
                    || self.scroll_browser_at(self.logical_point(x, y), delta)
                    || self.scroll_perform_at(self.logical_point(x, y), delta)
                    || self.scroll_voice_at(self.logical_point(x, y), delta)
                    || self.scroll_audition_at(self.logical_point(x, y), delta)
                    || self.scroll_lfo_at(self.logical_point(x, y), delta)
                    || self.scroll_matrix_at(self.logical_point(x, y), delta)
                {
                    return;
                }
                let result =
                    self.step_focused_scalar(f64::from(delta), modifiers & SHIFT_MASK != 0);
                if result == kResultOk {
                    self.refresh_visual();
                }
            }
            NativeInputEvent::ButtonPress {
                x,
                y,
                button: LEFT_BUTTON,
                state: modifiers,
            } => {
                let point = self.logical_point(x, y);
                if modifiers & HOST_RESERVED_MASK != 0 {
                    if modifiers & ALT_MASK == 0
                        && modifiers & (CONTROL_MASK | COMMAND_MASK) != 0
                        && let Some(control) = self.exact_activation_control_at(point)
                    {
                        self.open_exact_entry(control);
                    }
                    return;
                }
                if self.exact_entry_active() {
                    if !self.exact_entry_contains(point) {
                        self.cancel_exact_entry();
                    }
                    return;
                }
                if self.browser_pointer_press(point) {
                    return;
                }
                if self.compare_pointer_press(point) {
                    return;
                }
                if self.page_pointer_press(point) {
                    return;
                }
                if self.keybed_pointer_press(point, modifiers & SHIFT_MASK != 0) {
                    return;
                }
                if self.audition_pointer_press(point) {
                    return;
                }
                let output_reset_press = {
                    let mut state = self.state.lock().unwrap();
                    if state.page == EditorPage::Output
                        && state.output_peak_reset_bounds.width > 0.
                        && state.output_peak_reset_bounds.contains(point)
                    {
                        state.focused_control = PEAK_RESET_CONTROL;
                        true
                    } else {
                        false
                    }
                };
                if output_reset_press {
                    let _ = self.reset_output_peak();
                    self.refresh_visual();
                    return;
                }
                let env_reset_press = {
                    let mut state = self.state.lock().unwrap();
                    if state.page == EditorPage::Play
                        && state.env_reset_bounds.width > 0.
                        && state.env_reset_bounds.contains(point)
                    {
                        if state.env_reset_enabled {
                            state.focused_control = ENV_RESET_CONTROL;
                        }
                        Some((state.env_reset_enabled, state.env_selection))
                    } else {
                        None
                    }
                };
                if let Some((enabled, selection)) = env_reset_press {
                    if enabled
                        && self
                            .scalar
                            .lock()
                            .unwrap()
                            .reset_envelope_controls(selection)
                            == kResultOk
                    {
                        self.refresh_visual();
                    }
                    return;
                }
                let retrigger_press = {
                    let mut state = self.state.lock().unwrap();
                    if state.env_retrigger_bounds.contains(point) {
                        state.focused_control = ENV_RETRIGGER_CONTROL;
                        true
                    } else {
                        false
                    }
                };
                if retrigger_press {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    if self.begin_scalar_index(ENV_RETRIGGER_CONTROL) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    }
                    return;
                }
                let matrix_jump = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.matrix_viewport_bounds.contains(point)
                    {
                        None
                    } else {
                        state
                            .matrix_inspection_jump_bounds
                            .iter()
                            .position(|bounds| bounds.width > 0. && bounds.contains(point))
                            .map(|index| {
                                let control = matrix_inspection_control_index(index as u64 + 1);
                                state.focused_control = control;
                                control
                            })
                    }
                };
                if let Some(control) = matrix_jump {
                    self.activate_matrix_inspection_jump(control);
                    return;
                }
                let matrix_button = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.matrix_viewport_bounds.contains(point)
                    {
                        None
                    } else if state.matrix_add_bounds.width > 0.
                        && state.matrix_add_bounds.contains(point)
                    {
                        state.focused_control = MATRIX_ADD_CONTROL;
                        Some((MATRIX_ADD_CONTROL, state.matrix_add_slot, true))
                    } else {
                        state
                            .matrix_remove_bounds
                            .iter()
                            .enumerate()
                            .position(|(_, bounds)| bounds.width > 0. && bounds.contains(point))
                            .map(|index| {
                                let slot = index as u64 + 1;
                                let control = matrix_remove_control_index(slot);
                                state.focused_control = control;
                                (control, slot, false)
                            })
                    }
                };
                if matrix_button.is_some() && self.activate_matrix_focus() {
                    self.refresh_matrix_topology();
                    return;
                }
                if matrix_button.is_some() {
                    return;
                }
                let matrix_choice = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.matrix_viewport_bounds.contains(point)
                    {
                        None
                    } else {
                        state
                            .matrix_choice_bounds
                            .iter()
                            .position(|bounds| bounds.width > 0. && bounds.contains(point))
                            .map(|choice_index| {
                                let slot = (choice_index / MATRIX_CHOICE_LANES) as u64 + 1;
                                let lane = choice_index % MATRIX_CHOICE_LANES;
                                let control = matrix_choice_control_index(slot, lane);
                                state.focused_control = control;
                                control
                            })
                    }
                };
                if let Some(control) = matrix_choice {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    if self.step_matrix_choice(control, direction) == kResultOk {
                        self.refresh_visual();
                    }
                    return;
                }
                let voice_choice = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Voice {
                        None
                    } else {
                        state
                            .voice_choice_bounds
                            .iter()
                            .position(|bounds| {
                                bounds.width > 0.
                                    && state.voice_viewport_bounds.contains(point)
                                    && bounds.contains(point)
                            })
                            .and_then(voice_choice_item_index)
                            .map(|item| {
                                let control = voice_item_control_index(item);
                                state.focused_control = control;
                                control
                            })
                    }
                };
                if let Some(control) = voice_choice {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    let _ = self.step_voice_choice(control, direction);
                    self.refresh_visual();
                    return;
                }
                let lfo_sync_free_lane = {
                    let state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.lfo_panel_bounds.contains(point)
                    {
                        None
                    } else {
                        state
                            .lfo_sync_free_bounds
                            .iter()
                            .position(|bounds| bounds.width > 0. && bounds.contains(point))
                    }
                };
                let lfo_sync_free = lfo_sync_free_lane.map(|lane| {
                    let mut state = self.state.lock().unwrap();
                    let lfo_index = state.lfo_selection - 1;
                    let control = lfo_sync_free_control_index(lfo_index, lane);
                    let enabled = lane == 1 || state.lfo_sync_free_capture_enabled;
                    state.focused_control = control;
                    (control, enabled)
                });
                if let Some((control, enabled)) = lfo_sync_free {
                    if enabled && self.activate_lfo_sync_free(control) == kResultOk {
                        self.refresh_visual();
                    }
                    return;
                }
                let lfo_increment_lane = {
                    let state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.lfo_panel_bounds.contains(point)
                    {
                        None
                    } else {
                        state.lfo_rate_increment_views.iter().position(|button| {
                            button.as_ref().is_some_and(|button| {
                                button.bounds.width > 0. && button.bounds.contains(point)
                            })
                        })
                    }
                };
                let lfo_increment = lfo_increment_lane.map(|lane| {
                    let mut state = self.state.lock().unwrap();
                    let lfo_index = state.lfo_selection - 1;
                    let control = lfo_increment_control_index(lfo_index, lane);
                    let enabled = state.lfo_rate_increment_views[lane]
                        .as_ref()
                        .is_some_and(|button| button.enabled);
                    state.focused_control = control;
                    (control, enabled)
                });
                if let Some((control, enabled)) = lfo_increment {
                    if enabled && self.activate_lfo_increment(control) == kResultOk {
                        self.refresh_visual();
                    }
                    return;
                }
                let lfo_choice = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation
                        || !state.lfo_panel_bounds.contains(point)
                    {
                        None
                    } else {
                        state
                            .lfo_choice_bounds
                            .iter()
                            .position(|bounds| bounds.width > 0. && bounds.contains(point))
                            .inspect(|lane| {
                                state.focused_control =
                                    lfo_choice_control_index(state.lfo_selection - 1, *lane);
                            })
                            .map(|lane| lfo_choice_control_index(state.lfo_selection - 1, lane))
                    }
                };
                if let Some(control) = lfo_choice {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    if self.step_lfo_choice(control, direction) == kResultOk {
                        self.refresh_visual();
                    }
                    return;
                }
                let filter_choice = {
                    let mut state = self.state.lock().unwrap();
                    state
                        .filter_choice_bounds
                        .iter()
                        .position(|bounds| bounds.width > 0. && bounds.contains(point))
                        .inspect(|choice_index| {
                            state.focused_control =
                                filter_choice_control_index(choice_index / 3, choice_index % 3);
                        })
                        .map(|choice_index| {
                            filter_choice_control_index(choice_index / 3, choice_index % 3)
                        })
                };
                if let Some(control) = filter_choice {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    if self.begin_scalar_index(control) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    }
                    return;
                }
                let oscillator_choice = {
                    let mut state = self.state.lock().unwrap();
                    state
                        .oscillator_choice_bounds
                        .iter()
                        .position(|bounds| bounds.width > 0. && bounds.contains(point))
                        .inspect(|choice_index| {
                            state.focused_control =
                                oscillator_choice_control_index(choice_index / 2, choice_index % 2);
                        })
                        .map(|choice_index| {
                            oscillator_choice_control_index(choice_index / 2, choice_index % 2)
                        })
                };
                if let Some(control) = oscillator_choice {
                    let direction = if modifiers & SHIFT_MASK != 0 { -1. } else { 1. };
                    if self.begin_scalar_index(control) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    }
                    return;
                }
                let oscillator_integer_hit = {
                    let state = self.state.lock().unwrap();
                    state
                        .oscillator_integer_bounds
                        .iter()
                        .enumerate()
                        .find(|(_, bounds)| bounds.width > 0. && bounds.contains(point))
                        .map(|(oscillator_index, bounds)| (oscillator_index, *bounds))
                };
                let oscillator_integer =
                    oscillator_integer_hit.map(|(oscillator_index, bounds)| {
                        let mut state = self.state.lock().unwrap();
                        let control = oscillator_scalar_control_index(oscillator_index, 1);
                        state.focused_control = control;
                        let body = LogicalRect::new(
                            bounds.x + 5.,
                            bounds.y + 20.,
                            bounds.width - 10.,
                            bounds.height - 28.,
                        );
                        let direction = if !body.contains(point) {
                            0.
                        } else {
                            let zone = body.height / 3.;
                            if point.y < body.y + zone {
                                1.
                            } else if point.y >= body.bottom() - zone {
                                -1.
                            } else {
                                0.
                            }
                        };
                        let now = Instant::now();
                        let double_center = direction == 0.
                            && body.contains(point)
                            && state.oscillator_integer_last_click.is_some_and(
                                |(last_control, last_point, last_time)| {
                                    last_control == control
                                        && now.duration_since(last_time).as_millis() <= 500
                                        && (last_point.x - point.x).abs() < 8.
                                        && (last_point.y - point.y).abs() < 8.
                                },
                            );
                        state.oscillator_integer_last_click = if direction == 0. {
                            Some((control, point, now))
                        } else {
                            None
                        };
                        (control, direction, double_center)
                    });
                if let Some((control, direction, double_center)) = oscillator_integer {
                    if direction != 0. && self.begin_scalar_index(control) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else if double_center && self.begin_scalar_index(control) == kResultOk {
                        let reset = self.reset_scalar();
                        let committed = self.commit_scalar();
                        if reset == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let lfo_integer_hit = {
                    let state = self.state.lock().unwrap();
                    if state.page == EditorPage::Modulation
                        && state.lfo_panel_bounds.contains(point)
                        && state.lfo_integer_bounds.width > 0.
                        && state.lfo_integer_bounds.contains(point)
                    {
                        Some((
                            state.lfo_selection - 1,
                            state.lfo_integer_bounds,
                            state.lfo_scalar_enabled[6],
                        ))
                    } else {
                        None
                    }
                };
                if let Some((lfo_index, bounds, enabled)) = lfo_integer_hit {
                    let control = lfo_scalar_control_index(lfo_index, 6);
                    let (direction, double_center) = {
                        let mut state = self.state.lock().unwrap();
                        if enabled {
                            state.focused_control = control;
                        }
                        let body = LogicalRect::new(
                            bounds.x + 5.,
                            bounds.y + 20.,
                            bounds.width - 10.,
                            bounds.height - 28.,
                        );
                        let direction = if !enabled || !body.contains(point) {
                            0.
                        } else {
                            let zone = body.height / 3.;
                            if point.y < body.y + zone {
                                1.
                            } else if point.y >= body.bottom() - zone {
                                -1.
                            } else {
                                0.
                            }
                        };
                        let now = Instant::now();
                        let double_center = enabled
                            && direction == 0.
                            && body.contains(point)
                            && state.lfo_integer_last_click.is_some_and(
                                |(last_control, last_point, last_time)| {
                                    last_control == control
                                        && now.duration_since(last_time).as_millis() <= 500
                                        && (last_point.x - point.x).abs() < 8.
                                        && (last_point.y - point.y).abs() < 8.
                                },
                            );
                        state.lfo_integer_last_click = if direction == 0. {
                            Some((control, point, now))
                        } else {
                            None
                        };
                        (direction, double_center)
                    };
                    if direction != 0. && self.begin_scalar_index(control) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else if double_center && self.begin_scalar_index(control) == kResultOk {
                        let reset = self.reset_scalar();
                        let committed = self.commit_scalar();
                        if reset == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let voice_integer_hit = {
                    let state = self.state.lock().unwrap();
                    if state.page == EditorPage::Voice
                        && state.voice_integer_bounds.width > 0.
                        && state.voice_viewport_bounds.contains(point)
                        && state.voice_integer_bounds.contains(point)
                    {
                        Some((state.voice_integer_bounds, state.voice_lane_enabled[1]))
                    } else {
                        None
                    }
                };
                if let Some((bounds, enabled)) = voice_integer_hit {
                    let control = voice_item_control_index(1);
                    let (direction, double_center) = {
                        let mut state = self.state.lock().unwrap();
                        state.focused_control = control;
                        let body = LogicalRect::new(
                            bounds.x + 5.,
                            bounds.y + 20.,
                            bounds.width - 10.,
                            bounds.height - 28.,
                        );
                        let direction = if !enabled || !body.contains(point) {
                            0.
                        } else {
                            let zone = body.height / 3.;
                            if point.y < body.y + zone {
                                1.
                            } else if point.y >= body.bottom() - zone {
                                -1.
                            } else {
                                0.
                            }
                        };
                        let now = Instant::now();
                        let double_center = enabled
                            && direction == 0.
                            && body.contains(point)
                            && state.voice_integer_last_click.is_some_and(
                                |(last_control, last_point, last_time)| {
                                    last_control == control
                                        && now.duration_since(last_time).as_millis() <= 500
                                        && (last_point.x - point.x).abs() < 8.
                                        && (last_point.y - point.y).abs() < 8.
                                },
                            );
                        state.voice_integer_last_click = if direction == 0. {
                            Some((control, point, now))
                        } else {
                            None
                        };
                        (direction, double_center)
                    };
                    if direction != 0. && self.begin_scalar_index(control) == kResultOk {
                        let stepped = self.scalar.lock().unwrap().step_with_fine(direction, false);
                        let committed = self.commit_scalar();
                        if stepped == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else if double_center && self.begin_scalar_index(control) == kResultOk {
                        let reset = self.reset_scalar();
                        let committed = self.commit_scalar();
                        if reset == kResultOk && committed == kResultOk {
                            self.refresh_visual();
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let linked_transpose_press = {
                    let state = self.state.lock().unwrap();
                    (state.page == EditorPage::Filters
                        && state.filter_linked_transpose.is_some()
                        && state.filter_linked_transpose_bounds.width > 0.
                        && state.filter_linked_transpose_bounds.contains(point))
                    .then_some(state.filter_linked_transpose_bounds)
                };
                if let Some(bounds) = linked_transpose_press {
                    let capture = self
                        .scalar
                        .lock()
                        .unwrap()
                        .capture_filter_linked_transpose();
                    if let Ok(capture) = capture {
                        let native = self.state.lock().unwrap().native.clone();
                        if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                            let mut state = self.state.lock().unwrap();
                            state.focused_control = FILTER_LINKED_TRANSPOSE_CONTROL;
                            state.pointer_drag = Some(PointerDrag::FilterLinkedTranspose {
                                start: point,
                                width: bounds.width.max(1.),
                                fine: modifiers & SHIFT_MASK != 0,
                                capture,
                            });
                            state.pointer_grabbed = true;
                            drop(state);
                            self.refresh_visual();
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let filter_frequency_ruler = {
                    let state = self.state.lock().unwrap();
                    state
                        .filter_frequency_ruler_bounds
                        .iter()
                        .enumerate()
                        .find(|(_, bounds)| bounds.width > 0. && bounds.contains(point))
                        .map(|(index, bounds)| {
                            (
                                index + 1,
                                *bounds,
                                state.filter_frequency_rulers[index]
                                    .as_ref()
                                    .is_some_and(|ruler| ruler.editable),
                            )
                        })
                };
                if let Some((filter, bounds, editable)) = filter_frequency_ruler {
                    {
                        let mut state = self.state.lock().unwrap();
                        state.focused_control = filter_frequency_ruler_control_index(filter - 1);
                    }
                    if editable
                        && self
                            .scalar
                            .lock()
                            .unwrap()
                            .begin_filter_frequency_drag(filter)
                            == kResultOk
                    {
                        let native = self.state.lock().unwrap().native.clone();
                        if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                            let mut state = self.state.lock().unwrap();
                            state.pointer_drag = Some(PointerDrag::FilterFrequency {
                                start: point,
                                filter,
                                width: bounds.width.max(1.),
                            });
                            state.pointer_grabbed = true;
                            drop(state);
                            self.refresh_visual();
                        } else {
                            let _ = self.scalar.lock().unwrap().cancel_filter_frequency_drag();
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let filter_preview = {
                    let state = self.state.lock().unwrap();
                    state
                        .filter_preview_bounds
                        .iter()
                        .enumerate()
                        .find(|(index, bounds)| {
                            state.filter_direct_enabled[*index]
                                && bounds.width > 0.
                                && bounds.contains(point)
                        })
                        .map(|(index, bounds)| (index + 1, *bounds))
                };
                if let Some((filter, bounds)) = filter_preview {
                    if self.scalar.lock().unwrap().begin_filter_drag(filter) == kResultOk {
                        let native = self.state.lock().unwrap().native.clone();
                        if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                            let mut state = self.state.lock().unwrap();
                            state.focused_control = filter - 1;
                            state.pointer_drag = Some(PointerDrag::Filter {
                                start: point,
                                filter,
                                width: bounds.width.max(1.),
                                height: bounds.height.max(1.),
                            });
                            state.pointer_grabbed = true;
                            drop(state);
                            self.refresh_visual();
                        } else {
                            let _ = self.scalar.lock().unwrap().cancel_filter_drag();
                        }
                    }
                    return;
                }
                let oscillator_preview = {
                    let state = self.state.lock().unwrap();
                    state
                        .oscillator_preview_bounds
                        .iter()
                        .enumerate()
                        .find(|(_, bounds)| bounds.width > 0. && bounds.contains(point))
                        .map(|(index, bounds)| (index + 1, *bounds))
                };
                if let Some((oscillator, bounds)) = oscillator_preview {
                    let control = oscillator + 1;
                    let baseline = {
                        let scalar = self.scalar.lock().unwrap();
                        scalar
                            .scalar_snapshot(control)
                            .map(|(snapshot, _)| snapshot.control().normalized())
                    };
                    if let Some(baseline) = baseline
                        && self.begin_scalar_index(control) == kResultOk
                    {
                        let native = self.state.lock().unwrap().native.clone();
                        if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                            let mut state = self.state.lock().unwrap();
                            state.focused_control = control;
                            state.pointer_drag = Some(PointerDrag::Oscillator {
                                start: point,
                                oscillator,
                                width: bounds.width.max(1.),
                                baseline,
                            });
                            state.pointer_grabbed = true;
                            drop(state);
                            self.refresh_visual();
                        } else {
                            let _ = self.finish_gesture(true, false);
                        }
                    }
                    return;
                }
                let performance_press = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Perform
                        || !state.perform_viewport_bounds.contains(point)
                    {
                        None
                    } else {
                        let found = state
                            .performance_bounds
                            .iter()
                            .enumerate()
                            .take(state.performance_mapping_count)
                            .find(|(_, bounds)| bounds.width > 0. && bounds.contains(point))
                            .map(|(index, row)| {
                                (
                                    index,
                                    *row,
                                    state.performance_slider_bounds[index],
                                    state.performance_enabled[index],
                                )
                            });
                        found.map(|(index, row, slider, enabled)| {
                            if enabled {
                                state.focused_control = performance_control_index(index);
                            }
                            (index, row, slider, enabled)
                        })
                    }
                };
                if let Some((mapping, _row, slider, enabled)) = performance_press {
                    if enabled && slider.width > 0. && slider.contains(point) {
                        let host_backed = self.performance_target_host_backed(mapping);
                        let (baseline, began) = {
                            let mut scalar = self.scalar.lock().unwrap();
                            let baseline = scalar
                                .performance_mapping_views()
                                .and_then(|views| views.get(mapping).map(|view| view.position));
                            (baseline, baseline.is_some())
                        };
                        let began = began
                            && self.begin_scalar_index(performance_control_index(mapping))
                                == kResultOk;
                        if baseline.is_some() && began {
                            let native = self.state.lock().unwrap().native.clone();
                            if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                                let mut state = self.state.lock().unwrap();
                                state.pointer_drag = Some(PointerDrag::Performance {
                                    start: point,
                                    mapping,
                                    width: slider.width.max(1.),
                                    baseline: baseline.unwrap_or(0.),
                                    host_backed,
                                });
                                state.pointer_grabbed = true;
                                drop(state);
                                self.refresh_visual();
                            } else {
                                let _ = self.finish_gesture(true, false);
                            }
                        }
                    } else {
                        self.refresh_visual();
                    }
                    return;
                }
                let hit_control = {
                    let state = self.state.lock().unwrap();
                    state
                        .hit_regions
                        .iter()
                        .enumerate()
                        .position(|(index, layout)| {
                            layout.as_ref().is_some_and(|layout| {
                                rotary_control_hit(layout, point)
                                    && (state.page != EditorPage::Voice
                                        || index != voice_item_control_index(3)
                                        || state.voice_viewport_bounds.contains(point))
                            })
                        })
                        .or_else(|| {
                            state
                                .env_hit_regions
                                .iter()
                                .position(|layout| {
                                    layout
                                        .as_ref()
                                        .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(|index| ENV_CONTROL_OFFSET + index)
                        })
                        .or_else(|| {
                            state
                                .filter_hit_regions
                                .iter()
                                .position(|layout| {
                                    layout
                                        .as_ref()
                                        .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(filter_resonance_control_index)
                        })
                        .or_else(|| {
                            state
                                .oscillator_hit_regions
                                .iter()
                                .position(|layout| {
                                    layout
                                        .as_ref()
                                        .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(oscillator_hit_control_index)
                        })
                        .or_else(|| {
                            if state.page != EditorPage::Modulation
                                || !state.lfo_panel_bounds.contains(point)
                            {
                                return None;
                            }
                            state
                                .lfo_hit_regions
                                .iter()
                                .enumerate()
                                .find(|(lane, layout)| {
                                    state.lfo_scalar_enabled[*lane]
                                        && layout
                                            .as_ref()
                                            .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(|(lane, _)| {
                                    lfo_scalar_control_index(state.lfo_selection - 1, lane)
                                })
                        })
                        .or_else(|| {
                            if state.page != EditorPage::Perform
                                || !state.perform_viewport_bounds.contains(point)
                            {
                                return None;
                            }
                            state
                                .macro_hit_regions
                                .iter()
                                .position(|layout| {
                                    layout
                                        .as_ref()
                                        .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(macro_control_index)
                        })
                        .or_else(|| {
                            if state.page != EditorPage::Modulation
                                || !state.matrix_viewport_bounds.contains(point)
                            {
                                return None;
                            }
                            state
                                .matrix_hit_regions
                                .iter()
                                .enumerate()
                                .find(|(_, layout)| {
                                    layout
                                        .as_ref()
                                        .is_some_and(|layout| rotary_control_hit(layout, point))
                                })
                                .map(|(index, _)| matrix_depth_control_index(index as u64 + 1))
                        })
                };
                if let Some(control) = hit_control
                    && self.begin_scalar_index(control) == kResultOk
                {
                    let native = self.state.lock().unwrap().native.clone();
                    if native.as_ref().is_some_and(|native| native.grab_pointer()) {
                        let mut state = self.state.lock().unwrap();
                        state.focused_control = control;
                        state.pointer_drag = Some(PointerDrag::Scalar {
                            start: point,
                            control,
                        });
                        state.pointer_grabbed = true;
                        drop(state);
                        self.refresh_visual();
                    } else {
                        let _ = self.finish_gesture(true, false);
                    }
                }
            }
            NativeInputEvent::Motion { x, y, state } => {
                let point = self.logical_point(x, y);
                if self.keybed_pointer_move(point) {
                    return;
                }
                let drag = {
                    let view_state = self.state.lock().unwrap();
                    let Some(drag) = view_state.pointer_drag else {
                        return;
                    };
                    drag
                };
                if matches!(drag, PointerDrag::FilterFrequency { .. })
                    && state & HOST_RESERVED_MASK != 0
                {
                    self.state.lock().unwrap().pointer_drag = None;
                    self.release_pointer_capture();
                    let _ = self.scalar.lock().unwrap().cancel_filter_frequency_drag();
                    self.refresh_visual();
                    return;
                }
                let result = match drag {
                    PointerDrag::Scalar { start, .. } => {
                        let modifiers = rotary_input_modifiers(
                            state & SHIFT_MASK != 0,
                            state & CONTROL_MASK != 0,
                            state & ALT_MASK != 0,
                            state & COMMAND_MASK != 0,
                        );
                        self.scalar.lock().unwrap().drag_rotary(
                            point.x - start.x,
                            point.y - start.y,
                            modifiers,
                        )
                    }
                    PointerDrag::Filter {
                        start,
                        width,
                        height,
                        ..
                    } => self.scalar.lock().unwrap().drag_filter(
                        f64::from((point.x - start.x) / width),
                        f64::from((start.y - point.y) / height),
                    ),
                    PointerDrag::FilterFrequency { start, width, .. } => {
                        match filter_frequency_axis_travel(point.x - start.x, width) {
                            Ok(travel) => self.scalar.lock().unwrap().drag_filter_frequency(travel),
                            Err(_) => kResultFalse,
                        }
                    }
                    PointerDrag::FilterLinkedTranspose { .. } => kResultFalse,
                    PointerDrag::Oscillator {
                        start,
                        width,
                        baseline,
                        ..
                    } => self.scalar.lock().unwrap().change_position(
                        (baseline + f64::from((point.x - start.x) / width)).clamp(0., 1.),
                    ),
                    PointerDrag::Performance {
                        start,
                        width,
                        baseline,
                        host_backed,
                        ..
                    } => {
                        let position =
                            (baseline + f64::from((point.x - start.x) / width)).clamp(0., 1.);
                        if host_backed {
                            self.scalar.lock().unwrap().change_position(position)
                        } else {
                            self.scalar
                                .lock()
                                .unwrap()
                                .set_performance_position(position)
                        }
                    }
                    PointerDrag::AuditionKey { start, baseline } => {
                        let divisor = if state & SHIFT_MASK != 0 { 8. } else { 2. };
                        let delta = ((point.x - start.x) / divisor).round() as i32;
                        let key = (i32::from(baseline) + delta).clamp(0, 127) as u8;
                        let changed = {
                            let mut view_state = self.state.lock().unwrap();
                            if view_state.audition_touch.key() == key {
                                false
                            } else {
                                view_state.audition_touch.select_key(key).is_ok()
                            }
                        };
                        if changed { kResultOk } else { kResultFalse }
                    }
                    PointerDrag::AuditionVelocity { start, baseline } => {
                        let divisor = if state & SHIFT_MASK != 0 { 8. } else { 2. };
                        let delta = ((point.x - start.x) / divisor).round() as i32;
                        let velocity = (i32::from(baseline) + delta).clamp(1, 127) as u8;
                        let changed = {
                            let mut view_state = self.state.lock().unwrap();
                            if view_state.audition_touch.velocity() == velocity {
                                false
                            } else {
                                view_state.audition_touch.select_velocity(velocity).is_ok()
                            }
                        };
                        if changed { kResultOk } else { kResultFalse }
                    }
                };
                if result == kResultOk {
                    self.refresh_visual();
                }
            }
            NativeInputEvent::KeyPress {
                keysym,
                text,
                state,
            } => {
                let _ = self.native_browser_key_input(keysym, text, state);
            }
            NativeInputEvent::ButtonRelease {
                button: LEFT_BUTTON,
                ..
            } if self.state.lock().unwrap().keybed_pointer_captured => {
                let _ = self.keybed_release_pointer();
            }
            NativeInputEvent::ButtonRelease {
                button: LEFT_BUTTON,
                ..
            } if self.state.lock().unwrap().audition_pointer_hold.is_some() => {
                let _ = self.audition_release_pointer_hold();
            }
            NativeInputEvent::ButtonRelease {
                x,
                y,
                button: LEFT_BUTTON,
                ..
            } if self.state.lock().unwrap().pointer_drag.is_some() => {
                let point = self.logical_point(x, y);
                let drag = self.state.lock().unwrap().pointer_drag.take();
                self.release_pointer_capture();
                if let Some(PointerDrag::Filter {
                    start,
                    width,
                    height,
                    ..
                }) = drag
                {
                    let _ = self.scalar.lock().unwrap().drag_filter(
                        f64::from((point.x - start.x) / width),
                        f64::from((start.y - point.y) / height),
                    );
                    let _ = self.scalar.lock().unwrap().commit_filter_drag();
                } else if let Some(PointerDrag::FilterFrequency { start, width, .. }) = drag {
                    if let Ok(travel) = filter_frequency_axis_travel(point.x - start.x, width) {
                        let _ = self.scalar.lock().unwrap().drag_filter_frequency(travel);
                    }
                    let _ = self.scalar.lock().unwrap().commit_filter_frequency_drag();
                } else if let Some(PointerDrag::FilterLinkedTranspose {
                    start,
                    width,
                    fine,
                    capture,
                }) = drag
                {
                    let span = if fine { 4.8 } else { 48. };
                    let semitones = f64::from((point.x - start.x) / width) * span;
                    let _ = self
                        .scalar
                        .lock()
                        .unwrap()
                        .commit_filter_linked_transpose(&capture, semitones);
                } else if let Some(PointerDrag::Oscillator {
                    start,
                    width,
                    baseline,
                    ..
                }) = drag
                {
                    let _ = self.scalar.lock().unwrap().change_position(
                        (baseline + f64::from((point.x - start.x) / width)).clamp(0., 1.),
                    );
                    let _ = self.commit_scalar();
                } else if matches!(
                    drag,
                    Some(PointerDrag::AuditionKey { .. } | PointerDrag::AuditionVelocity { .. })
                ) {
                    // Audition key/velocity selection is editor-local and has no
                    // host parameter gesture to close.
                } else {
                    let _ = self.commit_scalar();
                }
                self.refresh_visual();
            }
            NativeInputEvent::CaptureLost if self.state.lock().unwrap().keybed_pointer_captured => {
                let _ = self.keybed_cancel_pointer();
            }
            NativeInputEvent::CaptureLost
                if self.state.lock().unwrap().audition_pointer_hold.is_some() =>
            {
                let _ = self.audition_release_pointer_hold();
                self.state.lock().unwrap().audition_touch_cancel_suppressed = true;
            }
            NativeInputEvent::CaptureLost if self.state.lock().unwrap().pointer_drag.is_some() => {
                let drag = self.state.lock().unwrap().pointer_drag.take();
                self.release_pointer_capture();
                if matches!(drag, Some(PointerDrag::Filter { .. })) {
                    let _ = self.scalar.lock().unwrap().cancel_filter_drag();
                } else if matches!(drag, Some(PointerDrag::FilterFrequency { .. })) {
                    let _ = self.scalar.lock().unwrap().cancel_filter_frequency_drag();
                } else if matches!(
                    drag,
                    Some(PointerDrag::AuditionKey { .. } | PointerDrag::AuditionVelocity { .. })
                ) {
                    // Editor-local selection needs no cancellation transaction.
                } else {
                    let _ = self.finish_gesture(true, false);
                }
                self.refresh_visual();
            }
            #[cfg(any(windows, target_os = "macos"))]
            NativeInputEvent::Timer => self.process_visual_timer(),
            _ => {}
        }
    }

    #[cfg(test)]
    #[cfg_attr(windows, allow(dead_code))]
    pub(crate) fn test_pointer_capture_active(&self) -> bool {
        let state = self.state.lock().unwrap();
        state.pointer_drag.is_some() || state.pointer_grabbed
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_filter_frequency_rollback_evidence(
        &self,
    ) -> Option<crate::scalar::FilterFrequencyRollbackEvidence> {
        self.scalar
            .lock()
            .unwrap()
            .test_filter_frequency_rollback_evidence()
    }

    #[cfg(test)]
    pub(crate) fn test_filter_frequency_error(&self, filter: usize) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .filter_frequency_errors
            .get(filter - 1)
            .cloned()
            .flatten()
    }

    #[cfg(test)]
    pub(crate) fn test_compare_view_snapshot(
        &self,
    ) -> Option<(bool, bool, usize, usize, usize, bool, String)> {
        let mut compare = self.state.lock().unwrap().draft_compare.clone();
        let view = self.scalar.lock().unwrap().compare_view(&mut compare)?;
        Some((
            view.compare_enabled,
            view.phase == DraftComparePhase::LoadedPatch,
            view.scalar_change_count,
            view.route_change_count,
            view.rate_pattern_change_count,
            view.preset_identity_changed,
            view.status_text,
        ))
    }

    #[cfg(test)]
    pub(crate) fn test_compare_geometry(
        &self,
    ) -> (Option<LogicalPoint>, Option<LogicalPoint>, bool, usize, f32) {
        let state = self.state.lock().unwrap();
        (
            (state.compare_entry_bounds.width > 0.).then(|| state.compare_entry_bounds.center()),
            (state.compare_restore_bounds.width > 0.)
                .then(|| state.compare_restore_bounds.center()),
            state.compare_panel_bounds.width > 0.,
            state.focused_control,
            state.compare_scroll,
        )
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_patch_diff_snapshot(&self) -> Option<PatchDiffTestSnapshot> {
        let (compare_filter, compare) = {
            let state = self.state.lock().unwrap();
            (state.compare_filter.clone(), state.draft_compare.clone())
        };
        let _ = compare;
        let view = self
            .scalar
            .lock()
            .unwrap()
            .patch_diff_view(&compare_filter, LogicalRect::new(0., 0., 800., 16.))?;
        Some((
            view.state == rizz_vm::forge::compare::PatchDiffState::Clean,
            view.total_edits,
            view.matched_edits,
            view.groups.len(),
            view.groups
                .iter()
                .flat_map(|group| group.rows.iter().map(|row| row.key.to_owned()))
                .collect(),
            view.text,
            view.accessibility_text,
        ))
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_compare_surface(
        &self,
    ) -> (Option<LogicalPoint>, String, Vec<(String, LogicalPoint)>) {
        let state = self.state.lock().unwrap();
        (
            (state.compare_filter_bounds.width > 0.).then(|| state.compare_filter_bounds.center()),
            state.compare_filter.clone(),
            state
                .compare_row_hits
                .iter()
                .map(|(key, bounds)| (key.clone(), bounds.center()))
                .collect(),
        )
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_navigation_state(
        &self,
    ) -> (&'static str, usize, usize, usize, usize, usize, bool) {
        let state = self.state.lock().unwrap();
        (
            match state.page {
                EditorPage::Play => "play",
                EditorPage::Filters => "filters",
                EditorPage::Oscillators => "oscillators",
                EditorPage::Modulation => "modulation",
                EditorPage::Voice => "voice",
                EditorPage::Perform => "perform",
                EditorPage::Audition => "audition",
                EditorPage::Output => "output",
            },
            state.focused_control,
            state.env_selection,
            state.filter_selection,
            state.oscillator_selection,
            state.lfo_selection,
            state.modulation_section == ModulationSection::Lfo,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_compare_paint_order(&self) -> Option<(usize, usize)> {
        let paint = self.last_paint_commands();
        let rotary = paint.iter().position(|command| {
            matches!(command, crate::native_view::PaintCommand::FillArc { .. })
        })?;
        let panel = paint.iter().rposition(|command| {
            matches!(
                command,
                crate::native_view::PaintCommand::FillRect {
                    color: 0x001b_222a,
                    ..
                }
            )
        })?;
        Some((rotary, panel))
    }

    #[cfg(test)]
    pub(crate) fn test_browser_state(&self) -> (bool, String, usize, usize) {
        let state = self.state.lock().unwrap();
        (
            state.browser_open,
            state.browser.query().to_owned(),
            state.browser.matching_indices(factory_library()).len(),
            state.browser_row_hits.len(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_browser_search_focused(&self) -> bool {
        self.state.lock().unwrap().browser_search_focused
    }

    #[cfg(test)]
    pub(crate) fn test_browser_cursor(&self) -> Option<usize> {
        self.state.lock().unwrap().browser.cursor()
    }

    #[cfg(test)]
    pub(crate) fn test_exact_entry_state(&self) -> Option<(usize, String, Option<String>)> {
        self.state
            .lock()
            .unwrap()
            .exact_entry
            .as_ref()
            .map(|entry| (entry.control_index, entry.text.clone(), entry.error.clone()))
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_sync_fit_entry_state(
        &self,
    ) -> Option<(
        usize,
        Option<LfoSyncFitView>,
        Option<LfoSyncFitDivisionRelation>,
    )> {
        self.state
            .lock()
            .unwrap()
            .exact_entry
            .as_ref()
            .and_then(|entry| {
                entry
                    .sync_fit
                    .as_ref()
                    .map(|fit| (fit.lfo, fit.query.clone(), fit.selected))
            })
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_sync_fit_pair_entry_state(
        &self,
    ) -> Option<(usize, Option<LfoSyncFitPairPreview>)> {
        self.state
            .lock()
            .unwrap()
            .exact_entry
            .as_ref()
            .and_then(|entry| {
                entry
                    .sync_fit
                    .as_ref()
                    .map(|fit| (fit.lfo, fit.pair_query.clone()))
            })
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_sync_fit_pair_span_state(
        &self,
    ) -> Option<(
        Option<LfoSyncSpanPairView>,
        Option<SyncFitPairSpanRelation>,
        Option<u64>,
    )> {
        self.state
            .lock()
            .unwrap()
            .exact_entry
            .as_ref()
            .and_then(|entry| {
                entry.sync_fit.as_ref().map(|fit| {
                    (
                        fit.pair_span_query.clone(),
                        fit.pair_span_selected,
                        fit.pair_tempo_bits,
                    )
                })
            })
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_playable_rotary_layout(
        &self,
        control: usize,
    ) -> Option<RotaryControlLayout> {
        self.state.lock().unwrap().hit_regions[control].clone()
    }

    #[cfg(test)]
    pub(crate) fn test_playable_readout_center(&self, control: usize) -> Option<LogicalPoint> {
        self.state.lock().unwrap().hit_regions[control]
            .as_ref()
            .map(|layout| layout.readout_rect.center())
    }

    #[cfg(test)]
    pub(crate) fn test_browser_clear_center(&self) -> LogicalPoint {
        self.state.lock().unwrap().browser_clear_bounds.center()
    }

    #[cfg(test)]
    pub(crate) fn test_browser_bank_navigation_centers(&self) -> (LogicalPoint, LogicalPoint) {
        let state = self.state.lock().unwrap();
        (
            state.browser_bank_previous_bounds.center(),
            state.browser_bank_next_bounds.center(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_browser_visible_row_names(&self) -> Vec<String> {
        self.state
            .lock()
            .unwrap()
            .browser_row_hits
            .iter()
            .map(|row| row.name.clone())
            .collect()
    }

    #[cfg(test)]
    pub(crate) fn test_browser_replace_guard(&self) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .browser_replace_guard
            .as_ref()
            .map(|guard| guard.expected_name.clone())
    }

    #[cfg(test)]
    pub(crate) fn test_browser_replace_control_centers(&self) -> (LogicalPoint, LogicalPoint) {
        let state = self.state.lock().unwrap();
        (
            state.browser_replace_confirm_bounds.center(),
            state.browser_replace_cancel_bounds.center(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_browser_first_row_center(&self) -> Option<LogicalPoint> {
        self.state
            .lock()
            .unwrap()
            .browser_row_hits
            .first()
            .map(|row| row.bounds.center())
    }

    #[cfg(test)]
    pub(crate) fn test_browser_cursor_and_scroll(&self) -> (Option<usize>, f32) {
        let state = self.state.lock().unwrap();
        (state.browser.cursor(), state.browser_scroll)
    }

    #[cfg(all(test, windows))]
    pub(crate) fn test_native_child_handle(&self) -> Option<usize> {
        self.state
            .lock()
            .unwrap()
            .native
            .as_ref()
            .map(|native| native.handle())
    }

    #[cfg(test)]
    pub(crate) fn test_browser_geometry(
        &self,
    ) -> (LogicalPoint, LogicalPoint, Option<(usize, LogicalPoint)>) {
        let state = self.state.lock().unwrap();
        (
            state.browser_button_bounds.center(),
            state.browser_search_bounds.center(),
            state
                .browser_row_hits
                .first()
                .map(|row| (row.match_index, row.bounds.center())),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_filter_geometry(&self) -> FilterTestGeometry {
        let state = self.state.lock().unwrap();
        FilterTestGeometry {
            page_button: state.filter_page_bounds.center(),
            selection: state.filter_selection,
            cutoff_centers: state
                .hit_regions
                .iter()
                .take(2)
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            cutoff_readout_centers: state
                .hit_regions
                .iter()
                .take(2)
                .filter_map(|layout| layout.as_ref().map(|layout| layout.readout_rect.center()))
                .collect(),
            resonance_centers: state
                .filter_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            preview_bounds: state.filter_preview_bounds.to_vec(),
            choice_centers: state
                .filter_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            selector_centers: state
                .filter_selector_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            frequency_inspections: state
                .filter_frequency_inspections
                .iter()
                .filter_map(Clone::clone)
                .collect(),
            pair_interval: state.filter_pair_interval.clone(),
            pair_interval_bounds: state.filter_pair_interval_bounds,
            linked_transpose: state.filter_linked_transpose.clone(),
            linked_transpose_bounds: state.filter_linked_transpose_bounds,
            frequency_rulers: state
                .filter_frequency_rulers
                .iter()
                .filter_map(Clone::clone)
                .collect(),
            frequency_ruler_bounds: state
                .filter_frequency_ruler_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .copied()
                .collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_oscillator_geometry(&self) -> OscillatorTestGeometry {
        let state = self.state.lock().unwrap();
        let center = |layout: &Option<RotaryControlLayout>| {
            layout.as_ref().map(|layout| layout.hit_region.center())
        };
        let readout_center = |layout: &Option<RotaryControlLayout>| {
            layout.as_ref().map(|layout| layout.readout_rect.center())
        };
        OscillatorTestGeometry {
            page_button: state.oscillator_page_bounds.center(),
            selection: state.oscillator_selection,
            position_centers: state.hit_regions[2..4].iter().filter_map(center).collect(),
            level_centers: state.hit_regions[4..6].iter().filter_map(center).collect(),
            local_centers: state
                .oscillator_hit_regions
                .iter()
                .filter_map(center)
                .collect(),
            local_readout_centers: state
                .oscillator_hit_regions
                .iter()
                .filter_map(readout_center)
                .collect(),
            integer_centers: state
                .oscillator_integer_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            integer_bounds: state
                .oscillator_integer_bounds
                .iter()
                .copied()
                .filter(|bounds| bounds.width > 0.)
                .collect(),
            preview_bounds: state.oscillator_preview_bounds.to_vec(),
            choice_centers: state
                .oscillator_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            selector_centers: state
                .oscillator_selector_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_env_geometry(
        &self,
    ) -> (Vec<LogicalPoint>, Option<LogicalRect>, LogicalPoint) {
        let state = self.state.lock().unwrap();
        (
            state
                .env_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            state
                .env_hit_regions
                .first()
                .and_then(|layout| layout.as_ref())
                .map(|layout| layout.hit_region),
            state.env_retrigger_bounds.center(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_env_aux_geometry(
        &self,
    ) -> (Vec<LogicalPoint>, LogicalRect, LogicalPoint, bool, usize) {
        let state = self.state.lock().unwrap();
        (
            state
                .env_selector_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            state.env_reset_bounds,
            state.env_reset_bounds.center(),
            state.env_reset_enabled,
            state.env_selection,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_lfo_choice_cycle(
        &self,
        lane: usize,
        direction: LfoChoiceCycleDirection,
    ) -> Option<rizz_vm::forge::lfo::LfoChoiceCycleView> {
        let state = self.state.lock().unwrap();
        state
            .lfo_choice_views
            .get(lane)?
            .as_ref()
            .and_then(|lane_view| lfo_choice_cycle_view(lane_view, direction).ok())
    }

    #[cfg(test)]
    pub(crate) fn test_disable_lfo_choice_alternates(&self, lane: usize) -> bool {
        let mut state = self.state.lock().unwrap();
        let Some(lane_view) = state
            .lfo_choice_views
            .get_mut(lane)
            .and_then(Option::as_mut)
        else {
            return false;
        };
        for choice in &mut lane_view.choices {
            if !choice.selected {
                choice.enabled = false;
                choice.disabled_reason = Some("test-disabled alternate".into());
            }
        }
        true
    }

    #[cfg(test)]
    pub(crate) fn test_lfo_geometry(&self) -> LfoTestGeometry {
        let state = self.state.lock().unwrap();
        LfoTestGeometry {
            page_button: state.lfo_page_bounds.center(),
            selection: state.lfo_selection,
            panel_bounds: state.lfo_panel_bounds,
            content_height: state.lfo_content_height,
            scroll: state.lfo_scroll,
            choice_centers: state
                .lfo_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            increment_centers: state
                .lfo_rate_increment_views
                .iter()
                .filter_map(|button| {
                    button
                        .as_ref()
                        .filter(|button| button.bounds.width > 0.)
                        .map(|button| button.bounds.center())
                })
                .collect(),
            increment_views: state
                .lfo_rate_increment_views
                .iter()
                .filter_map(|button| button.clone())
                .collect(),
            sync_divisions: state.lfo_sync_divisions.clone(),
            sync_free_centers: state
                .lfo_sync_free_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            sync_free_bounds: state.lfo_sync_free_bounds,
            sync_free_views: state.lfo_sync_free_views.clone(),
            sync_free_capture_text: state.lfo_sync_free_capture_text.clone(),
            sync_free_capture_error: state.lfo_sync_free_capture_error.clone(),
            sync_free_capture_enabled: state.lfo_sync_free_capture_enabled,
            sync_free_preview: state.lfo_sync_free_previews[state.lfo_selection - 1].clone(),
            rate_display: state.lfo_rate_display.clone(),
            scalar_centers: state
                .lfo_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            scalar_readout_centers: state
                .lfo_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.readout_rect.center()))
                .collect(),
            integer_center: (state.lfo_integer_bounds.width > 0.)
                .then(|| state.lfo_integer_bounds.center()),
            integer_bounds: state.lfo_integer_bounds,
            selector_centers: state
                .lfo_selector_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
        }
    }

    #[cfg(test)]
    pub(crate) fn test_matrix_geometry(&self) -> MatrixTestGeometry {
        let state = self.state.lock().unwrap();
        MatrixTestGeometry {
            page_button: state.lfo_page_bounds.center(),
            modulation_section_lfo: state.modulation_section == ModulationSection::Lfo,
            section_selector_centers: state
                .mod_section_selector_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            choice_centers: state
                .matrix_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            scalar_centers: state
                .matrix_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            remove_centers: state
                .matrix_remove_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            inspection_jump_centers: state
                .matrix_inspection_jump_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            add_center: (state.matrix_add_bounds.width > 0.)
                .then(|| state.matrix_add_bounds.center()),
            sync_ratio: state.matrix_sync_ratio.clone(),
            sync_ratio_bounds: state.matrix_sync_ratio_bounds,
            sync_phase_pair: state.matrix_sync_phase_pair.clone(),
            sync_phase_bounds: state.matrix_sync_phase_bounds,
            viewport_bounds: state.matrix_viewport_bounds,
            scroll: state.matrix_scroll,
            content_height: state.matrix_content_height,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_perform_geometry(&self) -> PerformTestGeometry {
        let state = self.state.lock().unwrap();
        PerformTestGeometry {
            page_button: state.perform_page_bounds.center(),
            macro_hit_centers: state
                .macro_hit_regions
                .iter()
                .map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            macro_readout_centers: state
                .macro_hit_regions
                .iter()
                .map(|layout| layout.as_ref().map(|layout| layout.readout_rect.center()))
                .collect(),
            performance_row_centers: state
                .performance_bounds
                .iter()
                .take(state.performance_mapping_count)
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            performance_slider_centers: state
                .performance_slider_bounds
                .iter()
                .take(state.performance_mapping_count)
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            performance_exact_centers: state
                .performance_exact_bounds
                .iter()
                .take(state.performance_mapping_count)
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            viewport_bounds: state.perform_viewport_bounds,
            scroll: state.perform_scroll,
            content_height: state.perform_content_height,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_voice_geometry(&self) -> VoiceTestGeometry {
        let state = self.state.lock().unwrap();
        VoiceTestGeometry {
            page_button: state.voice_page_bounds.center(),
            choice_centers: state
                .voice_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            scalar_centers: state
                .hit_regions
                .iter()
                .enumerate()
                .filter(|(index, layout)| *index == voice_item_control_index(3) && layout.is_some())
                .filter_map(|(_, layout)| layout.as_ref().map(|layout| layout.hit_region.center()))
                .collect(),
            integer_center: (state.voice_integer_bounds.width > 0.)
                .then(|| state.voice_integer_bounds.center()),
            integer_bounds: state.voice_integer_bounds,
            exact_readout_bounds: voice_integer_readout_bounds(state.voice_integer_bounds),
            viewport_bounds: state.voice_viewport_bounds,
            content_height: state.voice_content_height,
            scroll: state.voice_scroll,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_audition_geometry(&self) -> AuditionTestGeometry {
        let state = self.state.lock().unwrap();
        AuditionTestGeometry {
            page_button: state.audition_page_bounds.center(),
            control_centers: state
                .audition_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            control_bounds: state
                .audition_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .copied()
                .collect(),
            keybed_control_centers: state
                .keybed_control_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            keybed_white_key_centers: state
                .keybed_frame
                .as_ref()
                .map(|frame| {
                    frame
                        .white_keys
                        .iter()
                        .map(|key| key.bounds.center())
                        .collect()
                })
                .unwrap_or_default(),
            keybed_white_key_bounds: state
                .keybed_frame
                .as_ref()
                .map(|frame| frame.white_keys.iter().map(|key| key.bounds).collect())
                .unwrap_or_default(),
            keybed_black_key_centers: state
                .keybed_frame
                .as_ref()
                .map(|frame| {
                    frame
                        .black_keys
                        .iter()
                        .map(|key| key.bounds.center())
                        .collect()
                })
                .unwrap_or_default(),
            viewport_bounds: state.audition_viewport_bounds,
            scroll: state.audition_scroll,
            content_height: state.audition_content_height,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_open_audition_page(&self) {
        self.state.lock().unwrap().page = EditorPage::Audition;
    }

    #[cfg(test)]
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) fn test_audition_focus_index(&self) -> Option<usize> {
        audition_control_parts(self.state.lock().unwrap().focused_control)
    }

    #[cfg(test)]
    pub(crate) fn test_audition_state(&self) -> (u8, u8, usize) {
        let state = self.state.lock().unwrap();
        (
            state.audition_touch.key(),
            state.audition_touch.velocity(),
            state.audition_touch.held_count(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_keybed_state(&self) -> (i8, u8, usize, usize, bool) {
        let state = self.state.lock().unwrap();
        (
            state.keybed.octave(),
            state.keybed.velocity(),
            state.keybed.active_held_count(),
            state.keybed.sustained_count(),
            state.keybed.pedal(),
        )
    }

    #[cfg(test)]
    pub(crate) fn test_audition_begin_latch(&self) -> Option<u64> {
        let token = self.audition_begin_hold()?;
        self.state.lock().unwrap().audition_latched_hold = Some(token);
        Some(token.0)
    }

    #[cfg(test)]
    pub(crate) fn test_audition_release_token(&self, token: u64) -> bool {
        self.audition_release_token(AuditionHoldToken(token))
    }

    #[cfg(test)]
    pub(crate) fn test_audition_compare(&self) -> bool {
        self.audition_compare()
    }

    #[cfg(test)]
    pub(crate) fn test_audition_release_all(&self) -> bool {
        self.audition_release_all()
    }

    #[cfg(test)]
    pub(crate) fn test_output_peak_geometry(&self) -> OutputPeakTestGeometry {
        let state = self.state.lock().unwrap();
        OutputPeakTestGeometry {
            page_button: state.output_page_bounds.center(),
            reset_center: state.output_peak_reset_bounds.center(),
            reset_bounds: state.output_peak_reset_bounds,
        }
    }

    #[cfg(test)]
    pub(crate) fn test_set_matrix_route_field(
        &self,
        slot: u64,
        field: RouteField,
        wire: &serde_json::Value,
    ) -> tresult {
        self.scalar
            .lock()
            .unwrap()
            .set_matrix_route_field(slot, field, wire)
    }

    #[cfg(test)]
    pub(crate) fn test_voice_lane_enabled(&self, item: usize) -> bool {
        self.state.lock().unwrap().voice_lane_enabled[item]
    }

    #[cfg(test)]
    pub(crate) fn test_process_visual_timer(&self) {
        self.process_visual_timer();
    }

    #[cfg(test)]
    pub(crate) fn test_focused_control(&self) -> usize {
        self.state.lock().unwrap().focused_control
    }

    #[cfg(test)]
    pub(crate) fn test_paint_has_text(&self, needle: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.native.as_ref().is_some_and(|native| {
            native
                .last_paint_commands()
                .iter()
                .any(|command| matches!(command, PaintCommand::Text { text, .. } if text.contains(needle)))
        })
    }

    #[cfg(test)]
    pub(crate) fn test_paint_texts_containing(&self, needle: &str) -> Vec<String> {
        let state = self.state.lock().unwrap();
        state.native.as_ref().map_or_else(Vec::new, |native| {
            native
                .last_paint_commands()
                .iter()
                .filter_map(|command| match command {
                    PaintCommand::Text { text, .. } if text.contains(needle) => Some(text.clone()),
                    _ => None,
                })
                .collect()
        })
    }

    #[cfg(test)]
    pub(crate) fn test_choose_factory_match(
        &self,
        query: &str,
        match_index: usize,
        expected_name: Option<&str>,
    ) -> bool {
        let mut browser = PresetBrowser::new();
        browser.set_query(query);
        let matches = browser.matching_indices(factory_library());
        let expected_name = expected_name.map(str::to_owned).unwrap_or_else(|| {
            matches
                .get(match_index)
                .map(|index| factory_library()[*index].name.clone())
                .unwrap_or_default()
        });
        self.scalar.lock().unwrap().choose_factory_match(
            &mut browser,
            factory_library(),
            match_index,
            &expected_name,
        )
    }

    #[cfg(test)]
    pub(crate) fn test_factory_status(&self) -> Option<(String, String, String)> {
        let (name, factory, edit) = self.scalar.lock().unwrap().factory_session_status()?;
        Some((
            name,
            factory.visual_caption().to_owned(),
            edit.visual_caption().to_owned(),
        ))
    }

    unsafe fn platform_supported(&self, platform: FIDString) -> bool {
        #[cfg(target_os = "windows")]
        {
            (unsafe { same_c_string(platform, kPlatformTypeHWND) })
                && NativeWindow::runtime_available()
        }
        #[cfg(target_os = "macos")]
        {
            (unsafe { same_c_string(platform, kPlatformTypeNSView) })
                && NativeWindow::runtime_available()
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            (unsafe { same_c_string(platform, kPlatformTypeX11EmbedWindowID) })
                && NativeWindow::runtime_available()
        }
    }
}

impl Drop for EditorView {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        {
            let state = self.state.get_mut().unwrap_or_else(|err| err.into_inner());
            if let Some(native) = state.native.take() {
                native.enable_events(false);
                drop(native);
                if self.on_ui_thread() {
                    self.close_gesture_without_writeback();
                }
            }
        }
        // Host teardown paths differ in whether `removed` is delivered before
        // the final reference is dropped. Exact-token release is idempotent,
        // so this close fallback cannot duplicate an already-published note-off.
        let _ = self.release_all_audition_playback();
    }
}

impl Class for EditorView {
    type Interfaces = (
        IPlugView,
        IPlugViewContentScaleSupport,
        Linux::IEventHandler,
        Linux::ITimerHandler,
    );
}

impl Linux::IEventHandlerTrait for EditorView {
    unsafe fn onFDIsSet(&self, _: Linux::FileDescriptor) {
        if self.ui_thread_error() {
            return;
        }
        let native = self.state.lock().unwrap().native.clone();
        let Some(native) = native else {
            return;
        };
        for event in native.poll_events() {
            self.handle_native_event(event);
        }
    }
}

impl Linux::ITimerHandlerTrait for EditorView {
    unsafe fn onTimer(&self) {
        if self.ui_thread_error() {
            return;
        }
        // Xlib may already have read input into its client-side queue while
        // completing a paint (`XSync`) or another protocol round trip. In that
        // state the watched socket need not become readable again, so the
        // periodic timer must also drain queued events; otherwise a buffered
        // button release can strand pointer capture and the host gesture.
        let native = {
            let state = self.state.lock().unwrap();
            state.native.clone()
        };
        if let Some(native) = native {
            let mut exposure_repainted = false;
            for event in native.poll_events() {
                exposure_repainted |= matches!(event, NativeInputEvent::Expose);
                self.handle_native_event(event);
            }
            if exposure_repainted {
                return;
            }
        }
        self.process_visual_timer();
    }
}

impl IPlugViewContentScaleSupportTrait for EditorView {
    unsafe fn setContentScaleFactor(&self, factor: f32) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        // NSView sizes, pointer positions and shared commands are points.
        // AppKit's backing scale is authoritative even if a host supplies a
        // content factor as well. Never multiply the frame twice.
        if cfg!(target_os = "macos") {
            return kResultOk;
        }
        let scale = effective_scale_factor(Some(factor));
        let (frame, view, mut rect) = {
            let mut state = self.state.lock().unwrap();
            if state.scale_factor == scale {
                return kResultOk;
            }
            let old_scale = state.scale_factor;
            let logical_width = state.size.right.saturating_sub(state.size.left) as f32 / old_scale;
            let logical_height =
                state.size.bottom.saturating_sub(state.size.top) as f32 / old_scale;
            let width = scaled_extent(logical_width, scale, MAX_WIDTH);
            let height = scaled_extent(logical_height, scale, MAX_HEIGHT);
            state.scale_factor = scale;
            let mut rect = state.size;
            rect.right = rect.left.saturating_add(width);
            rect.bottom = rect.top.saturating_add(height);
            if state.frame.is_none() {
                state.size = rect;
                if let Some(native) = state.native.as_ref() {
                    native.resize(width as u32, height as u32);
                }
            }
            (state.frame.clone(), state.view, rect)
        };
        if let Some(frame) = frame
            && view != 0
        {
            let _ = unsafe { frame.resizeView(view as *mut IPlugView, &mut rect) };
        }
        self.refresh_visual();
        kResultOk
    }
}

impl IPlugViewTrait for EditorView {
    unsafe fn isPlatformTypeSupported(&self, platform: FIDString) -> tresult {
        if self.on_ui_thread() && unsafe { self.platform_supported(platform) } {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn attached(&self, parent: *mut c_void, platform: FIDString) -> tresult {
        if self.ui_thread_error()
            || parent.is_null()
            || !unsafe { self.platform_supported(platform) }
        {
            return kResultFalse;
        }
        let mut state = self.state.lock().unwrap();
        if state.attached {
            return kResultFalse;
        }
        let width = u32::try_from(state.size.right.saturating_sub(state.size.left)).unwrap_or(0);
        let height = u32::try_from(state.size.bottom.saturating_sub(state.size.top)).unwrap_or(0);
        #[cfg(not(target_os = "macos"))]
        let Some(native) = NativeWindow::create_child(parent, width, height) else {
            return kResultFalse;
        };
        #[cfg(target_os = "macos")]
        let (mut state, native) = {
            if state.parent != 0 || state.view == 0 {
                return kResultFalse;
            }
            state.parent = parent as usize; // reserve against nested attach
            let interface = state.view as *mut IPlugView;
            drop(state); // addSubview: may re-enter the host
            let editor = self as *const Self;
            let handler = Box::new(move |event| {
                // SAFETY: VST owns a live interface throughout attachment.
                // Main-thread callbacks are disabled before removal or final
                // destruction. Pin the same COM object across host reentry.
                let _pin = unsafe { ComRef::from_raw_unchecked(interface) }.to_com_ptr();
                unsafe { &*editor }.handle_native_event(event);
            });
            // SAFETY: attached validated the platform; VST supplies a valid
            // borrowed NSView, not an integer window ID.
            let child = unsafe { NativeWindow::create_child(parent, width, height, handler) };
            let mut state = self.state.lock().unwrap();
            let Some(child) = child else {
                state.parent = 0;
                return kResultFalse;
            };
            child.enable_events(true);
            (state, child)
        };
        let native = Rc::new(native);
        state.native = Some(Rc::clone(&native));
        state.attached = true;
        state.parent = parent as usize;
        // addSubview: can synchronously trigger an onSize before the native
        // child is published. Reconcile the latest frame outside the mutex.
        #[cfg(target_os = "macos")]
        let current = (
            state.size.right.saturating_sub(state.size.left) as u32,
            state.size.bottom.saturating_sub(state.size.top) as u32,
        );
        drop(state);
        #[cfg(target_os = "macos")]
        if current != (width, height) {
            native.resize(current.0, current.1);
        }
        #[cfg(windows)]
        self.install_native_event_handler(native);
        self.register_run_loop();
        self.refresh_visual();
        kResultOk
    }

    unsafe fn removed(&self) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        {
            let mut state = self.state.lock().unwrap();
            #[cfg(target_os = "macos")]
            {
                if !state.attached || state.parent == 0 {
                    return kResultFalse;
                }
                state.parent = 0;
                if let Some(native) = &state.native {
                    native.enable_events(false);
                }
            }
            state.pointer_drag.take();
            state.exact_entry = None;
            state.exact_key_consumed = None;
            state.audition_key_consumed = None;
            let _ = state.cancel_browser_replacement();
        }
        self.release_pointer_capture();
        let _ = self.release_all_audition_playback();
        self.close_gesture_without_writeback();
        self.unregister_run_loop();
        let mut state = self.state.lock().unwrap();
        if !state.attached {
            return kResultFalse;
        }
        state.attached = false;
        state.parent = 0;
        #[cfg(target_os = "macos")]
        let detached = state.native.take();
        #[cfg(not(target_os = "macos"))]
        {
            state.native = None;
        }
        // IPlugFrame remains owned by setFrame until the host explicitly
        // clears it. Detachment must not discard it: hosts may reattach the
        // same view without calling setFrame again, and run-loop callbacks
        // must be registered afresh for that new parent.
        state.hit_regions = std::array::from_fn(|_| None);
        state.env_hit_regions = std::array::from_fn(|_| None);
        state.env_retrigger_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.env_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.env_reset_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.env_reset_enabled = false;
        state.filter_hit_regions = std::array::from_fn(|_| None);
        state.filter_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.filter_preview_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.filter_direct_enabled = [false; 2];
        state.filter_frequency_rulers = std::array::from_fn(|_| None);
        state.filter_frequency_ruler_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.filter_frequency_inspections = std::array::from_fn(|_| None);
        state.filter_pair_interval = None;
        state.filter_pair_interval_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.filter_linked_transpose = None;
        state.filter_linked_transpose_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.audition_page_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.audition_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.keybed_control_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.keybed_frame = None;
        state.audition_status_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.audition_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.audition_content_height = 0.;
        state.audition_scroll = 0.;
        state.filter_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.oscillator_hit_regions = std::array::from_fn(|_| None);
        state.oscillator_integer_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.oscillator_integer_last_click = None;
        state.oscillator_focus_sequence = [usize::MAX; OSCILLATOR_FOCUS_SURFACE_COUNT];
        state.oscillator_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.oscillator_preview_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.oscillator_selector_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.lfo_hit_regions = std::array::from_fn(|_| None);
        state.lfo_integer_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.lfo_integer_last_click = None;
        state.lfo_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.lfo_choice_views = std::array::from_fn(|_| None);
        state.lfo_rate_increment_views = std::array::from_fn(|_| None);
        state.lfo_sync_divisions = None;
        state.lfo_increment_key_consumed = None;
        state.lfo_sync_free_previews = std::array::from_fn(|_| None);
        state.lfo_sync_free_host_replacements = [0; 4];
        state.lfo_sync_free_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.lfo_sync_free_views = std::array::from_fn(|_| None);
        state.lfo_sync_free_capture_text.clear();
        state.lfo_sync_free_capture_error = None;
        state.lfo_sync_free_capture_enabled = false;
        state.lfo_sync_free_key_consumed = None;
        state.lfo_scalar_enabled = [false; LFO_SCALAR_LANES];
        state.lfo_focus_sequence = [usize::MAX; LFO_FOCUS_PER_SECTION];
        state.lfo_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.pointer_drag = None;
        state.pointer_grabbed = false;
        #[cfg(target_os = "macos")]
        {
            drop(state);
            drop(detached); // removeFromSuperview: may call back into the host
        }
        kResultOk
    }

    unsafe fn onWheel(&self, distance: f32) -> tresult {
        if self.ui_thread_error() || distance == 0. {
            return kResultFalse;
        }
        let result = self.step_focused_scalar(f64::from(distance), false);
        if result == kResultOk {
            self.refresh_visual();
        }
        result
    }

    unsafe fn onKeyDown(&self, key: char16, key_code: int16, modifiers: int16) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        if key_code == VirtualKeyCodes_::KEY_ESCAPE as int16 {
            let cancelling_drag = {
                let mut state = self.state.lock().unwrap();
                state.pointer_drag.take()
            };
            if let Some(drag) = cancelling_drag {
                self.release_pointer_capture();
                if matches!(drag, PointerDrag::Filter { .. }) {
                    let _ = self.scalar.lock().unwrap().cancel_filter_drag();
                } else if matches!(drag, PointerDrag::FilterFrequency { .. }) {
                    let _ = self.scalar.lock().unwrap().cancel_filter_frequency_drag();
                } else if matches!(
                    drag,
                    PointerDrag::AuditionKey { .. } | PointerDrag::AuditionVelocity { .. }
                ) {
                    // Audition selection is editor-local; Escape only ends capture.
                } else {
                    let _ = self.finish_gesture(true, false);
                }
                self.state.lock().unwrap().escape_key_consumed = true;
                self.refresh_visual();
                return kResultOk;
            }
        }
        if self.exact_key_input(key, key_code, modifiers) {
            self.state.lock().unwrap().exact_key_consumed = Some(ConsumedKey {
                key_code,
                modifiers,
            });
            return kResultOk;
        }
        if key_code == VirtualKeyCodes_::KEY_TAB as int16 {
            let host_reserved = KeyModifier_::kControlKey as int16
                | KeyModifier_::kCommandKey as int16
                | KeyModifier_::kAlternateKey as int16;
            if modifiers & host_reserved == 0
                && (self.step_playable_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_filter_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self
                        .step_oscillator_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_lfo_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_voice_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_perform_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_audition_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_output_peak_focus())
            {
                self.refresh_visual();
                return kResultOk;
            }
            return kResultFalse;
        }
        if self.compare_key_input(key, key_code, modifiers) {
            return kResultOk;
        }
        if self.browser_key_input(key, key_code, modifiers) {
            self.state.lock().unwrap().browser_key_consumed = Some(ConsumedKey {
                key_code,
                modifiers,
            });
            return kResultOk;
        }
        if self.audition_key_input(key_code, modifiers) {
            if key_code == VirtualKeyCodes_::KEY_ENTER as int16
                || key_code == VirtualKeyCodes_::KEY_RETURN as int16
                || key_code == VirtualKeyCodes_::KEY_SPACE as int16
            {
                self.state.lock().unwrap().audition_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
            }
            return kResultOk;
        }
        if self.keybed_character_key_down(key, key_code, modifiers) {
            return kResultOk;
        }
        let matrix_space_activation = key_code == VirtualKeyCodes_::KEY_SPACE as int16 && {
            let state = self.state.lock().unwrap();
            state.page == EditorPage::Modulation
                && (state.focused_control == MATRIX_ADD_CONTROL
                    || matrix_control_parts(state.focused_control)
                        .is_some_and(|(_, lane)| lane == 4)
                    || matrix_inspection_control_parts(state.focused_control).is_some())
        };
        let lfo_increment_activation = key_code == VirtualKeyCodes_::KEY_SPACE as int16 && {
            let state = self.state.lock().unwrap();
            state.page == EditorPage::Modulation
                && lfo_increment_control_parts(state.focused_control).is_some()
        };
        let lfo_sync_free_activation = key_code == VirtualKeyCodes_::KEY_SPACE as int16 && {
            let state = self.state.lock().unwrap();
            state.page == EditorPage::Modulation
                && lfo_sync_free_control_parts(state.focused_control).is_some()
        };
        if (key_code == VirtualKeyCodes_::KEY_ENTER as int16
            || key_code == VirtualKeyCodes_::KEY_RETURN as int16
            || matrix_space_activation
            || lfo_increment_activation
            || lfo_sync_free_activation)
            && modifiers == 0
        {
            let lfo_sync_free = {
                let state = self.state.lock().unwrap();
                (state.page == EditorPage::Modulation)
                    .then_some(state.focused_control)
                    .filter(|control| lfo_sync_free_control_parts(*control).is_some())
            };
            if let Some(control) = lfo_sync_free {
                if self.activate_lfo_sync_free(control) == kResultOk {
                    self.refresh_visual();
                }
                self.state.lock().unwrap().lfo_sync_free_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
            let lfo_increment = {
                let state = self.state.lock().unwrap();
                (state.page == EditorPage::Modulation)
                    .then_some(state.focused_control)
                    .filter(|control| lfo_increment_control_parts(*control).is_some())
            };
            if let Some(control) = lfo_increment {
                if self.activate_lfo_increment(control) == kResultOk {
                    self.refresh_visual();
                }
                self.state.lock().unwrap().lfo_increment_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
            let env_button = {
                let state = self.state.lock().unwrap();
                if state.page != EditorPage::Play {
                    None
                } else if let Some(index) = env_target_control_parts(state.focused_control) {
                    Some((
                        Some(index),
                        false,
                        state.env_reset_enabled,
                        state.env_selection,
                    ))
                } else if state.focused_control == ENV_RESET_CONTROL {
                    Some((None, true, state.env_reset_enabled, state.env_selection))
                } else {
                    None
                }
            };
            if let Some((target, reset, enabled, selection)) = env_button {
                let mut activated = false;
                if let Some(index) = target {
                    let mut state = self.state.lock().unwrap();
                    state.env_selection = index + 1;
                    activated = true;
                } else if reset && enabled {
                    activated = self
                        .scalar
                        .lock()
                        .unwrap()
                        .reset_envelope_controls(selection)
                        == kResultOk;
                }
                if activated {
                    self.refresh_visual();
                }
                self.state.lock().unwrap().env_button_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
            let matrix_jump = {
                let state = self.state.lock().unwrap();
                (state.page == EditorPage::Modulation)
                    .then_some(state.focused_control)
                    .filter(|control| matrix_inspection_control_parts(*control).is_some())
            };
            if let Some(control) = matrix_jump {
                self.activate_matrix_inspection_jump(control);
                self.state.lock().unwrap().matrix_button_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
            let matrix_button = {
                let state = self.state.lock().unwrap();
                state.page == EditorPage::Modulation
                    && (state.focused_control == MATRIX_ADD_CONTROL
                        || matrix_control_parts(state.focused_control)
                            .is_some_and(|(_, lane)| lane == 4))
            };
            if matrix_button {
                if self.activate_matrix_focus() {
                    self.refresh_matrix_topology();
                }
                self.state.lock().unwrap().matrix_button_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
            let output_reset = {
                let state = self.state.lock().unwrap();
                state.page == EditorPage::Output && state.focused_control == PEAK_RESET_CONTROL
            };
            if output_reset {
                if self.reset_output_peak() {
                    self.refresh_visual();
                }
                self.state.lock().unwrap().peak_reset_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                return kResultOk;
            }
        }
        if self.filter_frequency_key_input(key_code, modifiers) {
            if let Some(index) = arrow_key_index(key_code) {
                self.state.lock().unwrap().consumed_arrow_keys[index] = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
            }
            self.refresh_visual();
            return kResultOk;
        }
        if key_code == VirtualKeyCodes_::KEY_DELETE as int16
            || key_code == VirtualKeyCodes_::KEY_HOME as int16
        {
            if modifiers != 0 {
                return kResultFalse;
            }
            let result = self.reset_focused_scalar();
            if result == kResultOk {
                self.state.lock().unwrap().reset_key_consumed = Some(ConsumedKey {
                    key_code,
                    modifiers,
                });
                self.refresh_visual();
            }
            return result;
        }
        let Some(units) = keyboard_step_units(key_code, modifiers) else {
            return kResultFalse;
        };
        let fine = modifiers & KeyModifier_::kShiftKey as int16 != 0;
        let result = self.step_focused_scalar(units, fine);
        if result == kResultOk
            && let Some(index) = arrow_key_index(key_code)
        {
            self.state.lock().unwrap().consumed_arrow_keys[index] = Some(ConsumedKey {
                key_code,
                modifiers,
            });
        }
        if result == kResultOk {
            self.refresh_visual();
        }
        result
    }

    unsafe fn onKeyUp(&self, key: char16, key_code: int16, modifiers: int16) -> tresult {
        if !self.on_ui_thread() {
            return kResultFalse;
        }
        if self.keybed_character_key_up(key, key_code) {
            return kResultOk;
        }
        let peak_reset_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.peak_reset_key_consumed, key_code, modifiers)
        };
        if peak_reset_consumed {
            return kResultOk;
        }
        let exact_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.exact_key_consumed, key_code, modifiers)
        };
        if exact_consumed {
            return kResultOk;
        }
        let browser_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.browser_key_consumed, key_code, modifiers)
        };
        if browser_consumed {
            return kResultOk;
        }
        let audition_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.audition_key_consumed, key_code, modifiers)
        };
        if audition_consumed {
            return kResultOk;
        }
        let env_button_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.env_button_key_consumed, key_code, modifiers)
        };
        if env_button_consumed {
            return kResultOk;
        }
        let matrix_button_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.matrix_button_key_consumed, key_code, modifiers)
        };
        if matrix_button_consumed {
            return kResultOk;
        }
        let lfo_increment_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.lfo_increment_key_consumed, key_code, modifiers)
        };
        if lfo_increment_consumed {
            return kResultOk;
        }
        let lfo_sync_free_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.lfo_sync_free_key_consumed, key_code, modifiers)
        };
        if lfo_sync_free_consumed {
            return kResultOk;
        }
        let reset_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.reset_key_consumed, key_code, modifiers)
        };
        if reset_consumed {
            return kResultOk;
        }
        if key_code == VirtualKeyCodes_::KEY_ESCAPE as int16 {
            let consumed = {
                let mut state = self.state.lock().unwrap();
                std::mem::replace(&mut state.escape_key_consumed, false)
            };
            return if consumed { kResultOk } else { kResultFalse };
        }
        if !is_arrow_key(key_code) {
            return kResultFalse;
        }
        let Some(index) = arrow_key_index(key_code) else {
            return kResultFalse;
        };
        let consumed = self.state.lock().unwrap().consumed_arrow_keys[index].take();
        if consumed.is_some_and(|key| key.key_code == key_code && key.modifiers == modifiers) {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn getSize(&self, size: *mut ViewRect) -> tresult {
        if self.ui_thread_error() || size.is_null() {
            return kResultFalse;
        }
        unsafe { size.write(self.state.lock().unwrap().size) };
        kResultOk
    }

    unsafe fn onSize(&self, new_size: *mut ViewRect) -> tresult {
        if self.ui_thread_error() || new_size.is_null() {
            return kResultFalse;
        }
        let new_size = unsafe { *new_size };
        if new_size.right <= new_size.left || new_size.bottom <= new_size.top {
            return kInvalidArgument;
        }
        #[cfg(target_os = "macos")]
        if new_size.right.saturating_sub(new_size.left) > MAX_WIDTH
            || new_size.bottom.saturating_sub(new_size.top) > MAX_HEIGHT
        {
            return kInvalidArgument;
        }
        let mut state = self.state.lock().unwrap();
        state.size = new_size;
        #[cfg(target_os = "macos")]
        let native = state.native.clone();
        #[cfg(target_os = "macos")]
        drop(state);
        #[cfg(not(target_os = "macos"))]
        let native = state.native.as_ref();
        if let Some(native) = native {
            let width = u32::try_from(new_size.right.saturating_sub(new_size.left)).unwrap_or(0);
            let height = u32::try_from(new_size.bottom.saturating_sub(new_size.top)).unwrap_or(0);
            native.resize(width, height);
        }
        #[cfg(not(target_os = "macos"))]
        drop(state);
        self.refresh_visual();
        kResultOk
    }

    unsafe fn onFocus(&self, focused: TBool) -> tresult {
        if !self.on_ui_thread() {
            return kResultFalse;
        }
        let (end_drag, cancel_exact) = {
            let mut state = self.state.lock().unwrap();
            state.focused = focused != 0;
            if focused == 0 {
                state.consumed_arrow_keys = [None; 4];
                state.browser_key_consumed = None;
                state.exact_key_consumed = None;
                state.matrix_button_key_consumed = None;
                state.lfo_increment_key_consumed = None;
                state.lfo_sync_free_key_consumed = None;
                state.reset_key_consumed = None;
                state.audition_key_consumed = None;
                state.escape_key_consumed = false;
                let _ = state.cancel_browser_replacement();
                (
                    state.pointer_drag.take(),
                    state.exact_entry.take().is_some(),
                )
            } else {
                (None, false)
            }
        };
        if focused == 0 {
            let _ = self.release_all_audition_playback();
        }
        if cancel_exact {
            let _ = self.finish_gesture(true, false);
        }
        if let Some(drag) = end_drag {
            self.release_pointer_capture();
            if matches!(drag, PointerDrag::Filter { .. }) {
                let _ = self.scalar.lock().unwrap().cancel_filter_drag();
            } else if matches!(drag, PointerDrag::FilterFrequency { .. }) {
                let _ = self.scalar.lock().unwrap().cancel_filter_frequency_drag();
            } else if matches!(
                drag,
                PointerDrag::AuditionKey { .. } | PointerDrag::AuditionVelocity { .. }
            ) {
                // Editor-local selection has no host transaction on blur.
            } else {
                let _ = self.finish_gesture(true, false);
            }
        }
        self.refresh_visual();
        kResultOk
    }

    unsafe fn setFrame(&self, frame: *mut IPlugFrame) -> tresult {
        if self.ui_thread_error() {
            return kResultFalse;
        }
        let frame = if frame.is_null() {
            None
        } else {
            unsafe { ComRef::from_raw(frame) }.map(|frame| frame.to_com_ptr())
        };
        #[cfg(not(target_os = "macos"))]
        let run_loop = frame
            .as_ref()
            .and_then(|frame| frame.cast::<Linux::IRunLoop>());
        #[cfg(target_os = "macos")]
        {
            // Release is host code: a final release can re-enter the view.
            // AppKit owns the timer; there is no Linux run loop to update.
            let previous = {
                let mut state = self.state.lock().unwrap();
                std::mem::replace(&mut state.frame, frame)
            };
            drop(previous);
        }
        #[cfg(not(target_os = "macos"))]
        {
            self.unregister_run_loop();
            let mut state = self.state.lock().unwrap();
            state.frame = frame;
            state.run_loop = run_loop;
            drop(state);
            self.register_run_loop();
        }
        kResultOk
    }

    unsafe fn canResize(&self) -> tresult {
        if self.on_ui_thread() && EMBEDDING_PREFERENCE.resizable {
            kResultOk
        } else {
            kResultFalse
        }
    }

    unsafe fn checkSizeConstraint(&self, rect: *mut ViewRect) -> tresult {
        if self.ui_thread_error() || rect.is_null() {
            return kResultFalse;
        }
        let rect = unsafe { &mut *rect };
        let scale = self.state.lock().unwrap().scale_factor;
        let minimum = EMBEDDING_PREFERENCE.minimum_logical_size;
        let min_width = minimum_scaled_extent(minimum.width, scale, MAX_WIDTH);
        let min_height = minimum_scaled_extent(minimum.height, scale, MAX_HEIGHT);
        let width = rect
            .right
            .saturating_sub(rect.left)
            .clamp(min_width, MAX_WIDTH);
        let height = rect
            .bottom
            .saturating_sub(rect.top)
            .clamp(min_height, MAX_HEIGHT);
        rect.right = rect.left.saturating_add(width);
        rect.bottom = rect.top.saturating_add(height);
        kResultOk
    }
}
