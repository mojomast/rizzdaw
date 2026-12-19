use super::*;
use crate::{
    controller::same_c_string,
    native_view::{NativeInputEvent, NativeWindow, PaintCommand},
    scalar::{
        ENV1_CONTINUOUS_LOCAL_COUNT, ENV1_LOCAL_KEYS, FILTER_LOCAL_KEYS, HeadlessScalarAdapter,
        LFO_LOCAL_KEYS, OSCILLATOR_LOCAL_KEYS,
    },
};
use rizz_dsp::forge::params::V1;
use rizz_vm::forge::{
    Draft, FactoryModification, ForgeEditState, Preset as ForgePreset,
    browser::{
        FACTORY_BROWSER_SPACING, FactoryBrowserFrame, FactoryBrowserItem, PresetBrowser,
        factory_browser_frame, factory_browser_view,
    },
    control::{
        LogicalPoint, LogicalRect, ROTARY_HOST_BACKED_KEYS, RotaryControlLayout,
        RotaryControlPaint, RotaryControlText, RotaryPlayableFlowLayout, ScalarGestureVisualState,
        ScalarSnapshot, parse, rotary_control_hit, rotary_control_view, rotary_input_modifiers,
        rotary_playable_flow_layout,
    },
    embedding::{EMBEDDING_PREFERENCE, FALLBACK_SCALE_FACTOR, effective_scale_factor},
    envelope::{env1_adsr_view, envelope_adsr_required_height},
    filter::{
        FILTER_RESPONSE_MINIMUM_WIDTH, FilterResponseSectionView, filter_response_required_height,
    },
    lfo::{
        LFO_SECTION_COMPACT_WIDTH, LFO_SECTION_MINIMUM_WIDTH, LfoChoiceOptionView, LfoPreviewKind,
        LfoSectionView, lfo_section_required_height, lfo_section_view,
    },
    matrix::{
        MATRIX_SECTION_COMPACT_WIDTH, MATRIX_SECTION_MAX_ROWS, MATRIX_SECTION_MINIMUM_WIDTH,
        MATRIX_SECTION_SPACING as VM_MATRIX_SECTION_SPACING, MatrixChoiceOptionView,
        MatrixSectionView, matrix_section_required_height, matrix_section_view,
    },
    modulation::RouteField,
    oscillator::{
        OSCILLATOR_SECTION_COMPACT_WIDTH, OSCILLATOR_SECTION_MINIMUM_WIDTH, OscillatorScalarTaper,
        OscillatorSectionView, oscillator_section_required_height,
    },
    peak::{
        OutputPeakMeter, PEAK_INDICATOR_COMPACT_WIDTH, PEAK_INDICATOR_MINIMUM_WIDTH,
        PeakIndicatorStatus, peak_indicator_required_height, peak_indicator_view,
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
const ENV_CONTROL_OFFSET: usize = SCALAR_SURFACE_COUNT;
const ENV_CONTINUOUS_SURFACE_COUNT: usize = ENV1_CONTINUOUS_LOCAL_COUNT;
const ENV_RETRIGGER_CONTROL: usize = ENV_CONTROL_OFFSET + ENV_CONTINUOUS_SURFACE_COUNT;
const ENV_SURFACE_COUNT: usize = ENV_CONTINUOUS_SURFACE_COUNT + 1;
const FILTER_CONTROL_OFFSET: usize = ENV_CONTROL_OFFSET + ENV_SURFACE_COUNT;
const FILTER_LOCAL_SURFACE_COUNT: usize = FILTER_LOCAL_KEYS.len();
const FILTER_RESONANCE_SURFACE_COUNT: usize = 2;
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
const LFO_FOCUS_PER_SECTION: usize = 12;
pub(crate) const PEAK_RESET_CONTROL: usize = LFO_CONTROL_OFFSET + LFO_LOCAL_SURFACE_COUNT;
const MATRIX_CONTROL_OFFSET: usize = PEAK_RESET_CONTROL + 1;
const MATRIX_SLOT_COUNT: usize = MATRIX_SECTION_MAX_ROWS;
const MATRIX_CHOICE_LANES: usize = 3;
const MATRIX_SLOT_STRIDE: usize = 5;
const MATRIX_FOCUS_SURFACE_COUNT: usize = MATRIX_SLOT_COUNT * MATRIX_SLOT_STRIDE + 1;
const MATRIX_ADD_CONTROL: usize = MATRIX_CONTROL_OFFSET + MATRIX_SLOT_COUNT * MATRIX_SLOT_STRIDE;
const MATRIX_SECTION_SPACING: f32 = 8.;
const MOD_SECTION_SELECTOR_HEIGHT: f32 = 22.;
const PEAK_SECTION_SPACING: f32 = 8.;
const ENV_SECTION_SPACING: f32 = 4.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum EditorPage {
    Play,
    Filters,
    Oscillators,
    Modulation,
    Output,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ModulationSection {
    Lfo,
    Matrix,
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

fn oscillator_control_index(oscillator_index: usize, lane: usize) -> usize {
    OSC_CONTROL_OFFSET + oscillator_index * 9 + lane
}

fn oscillator_choice_control_index(oscillator_index: usize, lane: usize) -> usize {
    oscillator_control_index(oscillator_index, lane)
}

fn oscillator_scalar_control_index(oscillator_index: usize, scalar_lane: usize) -> usize {
    oscillator_control_index(oscillator_index, 2 + scalar_lane)
}

fn lfo_control_index(lfo_index: usize, lane: usize) -> usize {
    LFO_CONTROL_OFFSET + lfo_index * LFO_FOCUS_PER_SECTION + lane
}

fn lfo_choice_control_index(lfo_index: usize, lane: usize) -> usize {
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
        offset / LFO_FOCUS_PER_SECTION,
        offset % LFO_FOCUS_PER_SECTION,
    ))
}

fn matrix_control_index(slot: u64, lane: usize) -> usize {
    MATRIX_CONTROL_OFFSET + (slot as usize - 1) * MATRIX_SLOT_STRIDE + lane
}

fn matrix_choice_control_index(slot: u64, lane: usize) -> usize {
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

fn oscillator_hit_control_index(hit_index: usize) -> usize {
    let scalar_lane = match hit_index % 6 {
        0 => 0,
        continuous => continuous + 1,
    };
    oscillator_scalar_control_index(hit_index / 6, scalar_lane)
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
    Oscillator {
        start: LogicalPoint,
        oscillator: usize,
        width: f32,
        baseline: f64,
    },
}

impl PointerDrag {
    fn visual_control(&self) -> usize {
        match self {
            Self::Scalar { control, .. } => *control,
            Self::Filter { filter, .. } => filter - 1,
            Self::Oscillator { oscillator, .. } => oscillator + 1,
        }
    }
}

#[derive(Clone)]
struct BrowserRowHit {
    match_index: usize,
    name: String,
    bounds: LogicalRect,
}

enum BrowserPress {
    None,
    Swallow,
    Row(usize, String, PresetBrowser),
}

#[derive(Clone)]
struct ExactEntryState {
    control_index: usize,
    opened: String,
    text: String,
    cursor: usize,
    error: Option<String>,
}

struct EditorViewState {
    attached: bool,
    consumed_arrow_keys: [Option<ConsumedKey>; 4],
    browser_key_consumed: Option<ConsumedKey>,
    exact_key_consumed: Option<ConsumedKey>,
    reset_key_consumed: Option<ConsumedKey>,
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
    filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT],
    filter_choice_bounds: [LogicalRect; 6],
    filter_preview_bounds: [LogicalRect; 2],
    filter_direct_enabled: [bool; 2],
    page: EditorPage,
    filter_selection: usize,
    oscillator_selection: usize,
    filter_page_bounds: LogicalRect,
    oscillator_page_bounds: LogicalRect,
    output_page_bounds: LogicalRect,
    output_peak_reset_bounds: LogicalRect,
    output_peak_revision: u64,
    peak_reset_key_consumed: Option<ConsumedKey>,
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
    lfo_choice_options: [Vec<LfoChoiceOptionView>; LFO_CHOICE_LANES],
    lfo_scalar_enabled: [bool; LFO_SCALAR_LANES],
    lfo_focus_sequence: [usize; LFO_FOCUS_PER_SECTION],
    lfo_selector_bounds: [LogicalRect; 4],
    lfo_page_bounds: LogicalRect,
    modulation_section: ModulationSection,
    mod_section_selector_bounds: [LogicalRect; 2],
    matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
    matrix_choice_bounds: [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_choice_options: [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_remove_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_add_bounds: LogicalRect,
    matrix_add_slot: u64,
    matrix_panel_bounds: LogicalRect,
    matrix_viewport_bounds: LogicalRect,
    matrix_content_height: f32,
    matrix_row_pitch: f32,
    matrix_scroll: f32,
    matrix_focus_sequence: [usize; MATRIX_FOCUS_SURFACE_COUNT],
    matrix_button_key_consumed: Option<ConsumedKey>,
    pointer_drag: Option<PointerDrag>,
    pointer_grabbed: bool,
    exact_entry: Option<ExactEntryState>,
    browser: PresetBrowser,
    browser_open: bool,
    browser_scroll: f32,
    browser_cursor_scroll_pending: bool,
    browser_search_focused: bool,
    browser_button_bounds: LogicalRect,
    browser_search_bounds: LogicalRect,
    browser_clear_bounds: LogicalRect,
    browser_list_bounds: LogicalRect,
    browser_panel_bounds: LogicalRect,
    browser_content_height: f32,
    browser_row_hits: Vec<BrowserRowHit>,
    last_visual_revisions: [u64; SCALAR_SURFACE_COUNT],
    last_visual_values: [f64; SCALAR_SURFACE_COUNT],
    last_visual_structural_sequence: u64,
    size: ViewRect,
    scale_factor: f32,
    view: usize,
}

/// Minimal native editor shell. It owns platform attachment, lifetime,
/// resizing and the first scalar input path while the shared visual editor
/// remains Interface-owned.
pub(crate) struct EditorView {
    scalar: Arc<Mutex<HeadlessScalarAdapter>>,
    output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
    output_peak_revision: Arc<AtomicU64>,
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
    filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT],
    filter_choice_bounds: [LogicalRect; 6],
    filter_preview_bounds: [LogicalRect; 2],
    filter_direct_enabled: [bool; 2],
    filter_page_bounds: LogicalRect,
    oscillator_page_bounds: LogicalRect,
    output_page_bounds: LogicalRect,
    output_peak_reset_bounds: LogicalRect,
    output_peak_revision: u64,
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
    lfo_choice_options: [Vec<LfoChoiceOptionView>; LFO_CHOICE_LANES],
    lfo_scalar_enabled: [bool; LFO_SCALAR_LANES],
    lfo_focus_sequence: [usize; LFO_FOCUS_PER_SECTION],
    lfo_selector_bounds: [LogicalRect; 4],
    lfo_page_bounds: LogicalRect,
    mod_section_selector_bounds: [LogicalRect; 2],
    matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
    matrix_choice_bounds: [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_choice_options: [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
    matrix_remove_bounds: [LogicalRect; MATRIX_SLOT_COUNT],
    matrix_add_bounds: LogicalRect,
    matrix_add_slot: u64,
    matrix_panel_bounds: LogicalRect,
    matrix_viewport_bounds: LogicalRect,
    matrix_content_height: f32,
    matrix_row_pitch: f32,
    matrix_focus_sequence: [usize; MATRIX_FOCUS_SURFACE_COUNT],
    structural_sequence: u64,
    browser_button_bounds: LogicalRect,
    browser_search_bounds: LogicalRect,
    browser_clear_bounds: LogicalRect,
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
        if width < LFO_SECTION_MINIMUM_WIDTH
            || width < MATRIX_SECTION_MINIMUM_WIDTH
            || height < lfo_section_required_height(width < LFO_SECTION_COMPACT_WIDTH)
        {
            return ModulationSectionsGeometry {
                lfo: None,
                matrix: None,
                selector: false,
            };
        }
        let y = FACTORY_CHROME_HEIGHT + MATRIX_SECTION_SPACING * 0.5;
        return ModulationSectionsGeometry {
            lfo: Some(LfoSectionGeometry {
                number: selection.clamp(1, 4),
                origin: LogicalPoint::new(MATRIX_SECTION_SPACING, y),
                width,
                height,
            }),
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
    let lfo = (section == ModulationSection::Lfo
        && height >= lfo_section_required_height(width < LFO_SECTION_COMPACT_WIDTH))
    .then(|| LfoSectionGeometry {
        number: selection.clamp(1, 4),
        origin,
        width,
        height,
    });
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
    focused: bool,
    focused_control: usize,
    gesture_control: Option<usize>,
    scale: f32,
}

#[cfg(test)]
pub(crate) struct FilterTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) cutoff_centers: Vec<LogicalPoint>,
    pub(crate) resonance_centers: Vec<LogicalPoint>,
    pub(crate) preview_bounds: Vec<LogicalRect>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) selector_centers: Vec<LogicalPoint>,
}

#[cfg(test)]
pub(crate) struct OscillatorTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) position_centers: Vec<LogicalPoint>,
    pub(crate) level_centers: Vec<LogicalPoint>,
    pub(crate) local_centers: Vec<LogicalPoint>,
    pub(crate) integer_centers: Vec<LogicalPoint>,
    pub(crate) integer_bounds: Vec<LogicalRect>,
    pub(crate) preview_bounds: Vec<LogicalRect>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) selector_centers: Vec<LogicalPoint>,
}

#[cfg(test)]
pub(crate) struct LfoTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) scalar_centers: Vec<LogicalPoint>,
    pub(crate) integer_center: Option<LogicalPoint>,
    pub(crate) integer_bounds: LogicalRect,
    pub(crate) selector_centers: Vec<LogicalPoint>,
}

#[cfg(test)]
pub(crate) struct MatrixTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) section_selector_centers: Vec<LogicalPoint>,
    pub(crate) choice_centers: Vec<LogicalPoint>,
    pub(crate) scalar_centers: Vec<LogicalPoint>,
    pub(crate) remove_centers: Vec<LogicalPoint>,
    pub(crate) add_center: Option<LogicalPoint>,
    pub(crate) viewport_bounds: LogicalRect,
    pub(crate) scroll: f32,
}

#[cfg(test)]
pub(crate) struct OutputPeakTestGeometry {
    pub(crate) page_button: LogicalPoint,
    pub(crate) reset_center: LogicalPoint,
    pub(crate) reset_bounds: LogicalRect,
}

impl EditorView {
    pub(crate) fn new(
        scalar: Arc<Mutex<HeadlessScalarAdapter>>,
        output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
        output_peak_revision: Arc<AtomicU64>,
    ) -> Self {
        Self {
            scalar,
            output_peak_meter,
            output_peak_revision,
            ui_thread: std::thread::current().id(),
            state: Mutex::new(EditorViewState {
                attached: false,
                consumed_arrow_keys: [None; 4],
                escape_key_consumed: false,
                browser_key_consumed: None,
                exact_key_consumed: None,
                reset_key_consumed: None,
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
                filter_hit_regions: std::array::from_fn(|_| None),
                filter_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                filter_preview_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                filter_direct_enabled: [false; 2],
                page: EditorPage::Play,
                filter_selection: 1,
                oscillator_selection: 1,
                filter_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                oscillator_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_peak_reset_bounds: LogicalRect::new(0., 0., 0., 0.),
                output_peak_revision: 0,
                peak_reset_key_consumed: None,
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
                lfo_choice_options: std::array::from_fn(|_| Vec::new()),
                lfo_scalar_enabled: [true; LFO_SCALAR_LANES],
                lfo_focus_sequence: [usize::MAX; LFO_FOCUS_PER_SECTION],
                lfo_selector_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                lfo_page_bounds: LogicalRect::new(0., 0., 0., 0.),
                modulation_section: ModulationSection::Lfo,
                mod_section_selector_bounds: std::array::from_fn(|_| {
                    LogicalRect::new(0., 0., 0., 0.)
                }),
                matrix_hit_regions: std::array::from_fn(|_| None),
                matrix_choice_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                matrix_choice_options: std::array::from_fn(|_| Vec::new()),
                matrix_remove_bounds: std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.)),
                matrix_add_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_add_slot: 0,
                matrix_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_viewport_bounds: LogicalRect::new(0., 0., 0., 0.),
                matrix_content_height: 0.,
                matrix_row_pitch: 0.,
                matrix_scroll: 0.,
                matrix_focus_sequence: [usize::MAX; MATRIX_FOCUS_SURFACE_COUNT],
                matrix_button_key_consumed: None,
                pointer_drag: None,
                pointer_grabbed: false,
                exact_entry: None,
                browser: PresetBrowser::new(),
                browser_open: false,
                browser_scroll: 0.,
                browser_cursor_scroll_pending: false,
                browser_search_focused: false,
                browser_button_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_search_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_clear_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_list_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_panel_bounds: LogicalRect::new(0., 0., 0., 0.),
                browser_content_height: 0.,
                browser_row_hits: Vec::new(),
                last_visual_revisions: [0; SCALAR_SURFACE_COUNT],
                last_visual_values: [f64::NAN; SCALAR_SURFACE_COUNT],
                last_visual_structural_sequence: 0,
                size: default_rect(),
                scale_factor: FALLBACK_SCALE_FACTOR,
                view: 0,
            }),
        }
    }

    pub(crate) fn set_view_ptr(&self, view: *mut IPlugView) {
        self.state.lock().unwrap().view = view as usize;
    }

    fn on_ui_thread(&self) -> bool {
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

    fn begin_scalar_index(&self, index: usize) -> tresult {
        if index < SCALAR_SURFACE_COUNT {
            self.begin_scalar(DESCRIPTORS[index].key)
        } else if index < ENV_CONTROL_OFFSET + ENV_SURFACE_COUNT {
            self.begin_scalar(ENV1_LOCAL_KEYS[index - ENV_CONTROL_OFFSET])
        } else if index < FILTER_CONTROL_OFFSET + FILTER_LOCAL_SURFACE_COUNT {
            self.begin_scalar(FILTER_LOCAL_KEYS[index - FILTER_CONTROL_OFFSET])
        } else if index < OSC_CONTROL_OFFSET + OSC_LOCAL_SURFACE_COUNT {
            self.begin_scalar(OSCILLATOR_LOCAL_KEYS[index - OSC_CONTROL_OFFSET])
        } else if index < LFO_CONTROL_OFFSET + LFO_LOCAL_SURFACE_COUNT {
            self.begin_scalar(LFO_LOCAL_KEYS[index - LFO_CONTROL_OFFSET])
        } else if let Some((slot, 3)) = matrix_control_parts(index) {
            self.begin_scalar(&format!("matrix.{slot}.depth"))
        } else {
            kInvalidArgument
        }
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
        let plain = snapshot
            .control()
            .plain()
            .unwrap_or_else(|| snapshot.control().normalized());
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
        state
            .hit_regions
            .get(entry.control_index)
            .and_then(Option::as_ref)
            .is_some_and(|layout| layout.readout_rect.contains(point))
    }

    fn exact_activation_control_at(&self, point: LogicalPoint) -> Option<usize> {
        let state = self.state.lock().unwrap();
        state.hit_regions.iter().position(|layout| {
            layout.as_ref().is_some_and(|layout| {
                rotary_control_hit(layout, point) && layout.readout_rect.contains(point)
            })
        })
    }

    fn open_exact_entry(&self, control_index: usize) -> bool {
        if control_index >= SCALAR_SURFACE_COUNT {
            return false;
        }
        {
            let state = self.state.lock().unwrap();
            if state
                .exact_entry
                .as_ref()
                .is_some_and(|entry| entry.control_index == control_index)
            {
                return true;
            }
        }
        if self.exact_entry_active() {
            self.cancel_exact_entry();
        }
        let opening = {
            let scalar = self.scalar.lock().unwrap();
            scalar
                .scalar_snapshot(control_index)
                .map(|(snapshot, _)| Self::exact_opening_text(&snapshot))
        };
        let Some(opening) = opening else {
            return false;
        };
        if self.begin_scalar_index(control_index) != kResultOk {
            return false;
        }
        {
            let mut state = self.state.lock().unwrap();
            state.focused_control = control_index;
            state.exact_entry = Some(ExactEntryState {
                control_index,
                cursor: opening.len(),
                text: opening.clone(),
                opened: opening,
                error: None,
            });
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        true
    }

    fn cancel_exact_entry(&self) -> bool {
        let had_entry = {
            let mut state = self.state.lock().unwrap();
            state.exact_entry.take().is_some()
        };
        if !had_entry {
            return false;
        }
        let _ = self.finish_gesture(true, false);
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        true
    }

    fn exact_parse_error(control_index: usize, text: &str) -> Option<String> {
        let key = DESCRIPTORS.get(control_index)?.key;
        let descriptor = V1::get(key)?;
        parse(descriptor, text).err()
    }

    fn confirm_exact_entry(&self) -> bool {
        let Some(entry) = ({
            let state = self.state.lock().unwrap();
            state.exact_entry.clone()
        }) else {
            return false;
        };
        if entry.text == entry.opened {
            self.cancel_exact_entry();
            return true;
        }
        if let Some(error) = Self::exact_parse_error(entry.control_index, &entry.text) {
            // Feed the malformed input through the open transaction as well:
            // the shared reducer rejects it before mutation while keeping the
            // same transaction retryable for the correction.
            let _ = self.scalar.lock().unwrap().type_text(&entry.text);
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
        let typed = self.scalar.lock().unwrap().type_text(&entry.text);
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
                let (page, focused_control, browser_search_focused) = {
                    let state = self.state.lock().unwrap();
                    (
                        state.page,
                        state.focused_control,
                        state.browser_search_focused,
                    )
                };
                return page == EditorPage::Play
                    && focused_control < SCALAR_SURFACE_COUNT
                    && !browser_search_focused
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
            }
        })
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
        let current = state.focused_control;
        let next = if current < ROTARY_HOST_BACKED_KEYS.len() {
            if reverse {
                current
                    .checked_sub(1)
                    .unwrap_or(ROTARY_HOST_BACKED_KEYS.len() - 1)
            } else {
                (current + 1) % ROTARY_HOST_BACKED_KEYS.len()
            }
        } else if reverse {
            ROTARY_HOST_BACKED_KEYS.len() - 1
        } else {
            0
        };
        state.focused_control = next;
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
        let visible = if matrix_visible.contains(&current) {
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
        Self::scroll_matrix_focus_locked(&mut state);
        true
    }

    fn scroll_matrix_focus_locked(state: &mut EditorViewState) -> bool {
        let next = state.focused_control;
        let opening = state.matrix_scroll;
        let maximum_scroll =
            (state.matrix_content_height - state.matrix_panel_bounds.height).max(0.);
        if next == MATRIX_ADD_CONTROL {
            state.matrix_scroll = maximum_scroll;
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
            let options = &state.lfo_choice_options[lane];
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
            (LFO_LOCAL_KEYS[control - LFO_CONTROL_OFFSET], wire)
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
        layout: &RotaryControlLayout,
        entry: &ExactEntryState,
        scale: f32,
    ) {
        let rect = layout.readout_rect;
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
        let text = clipped_text(&entry.text, rect.width - inset * 2., font_size);
        push_left_text(
            commands,
            &text,
            LogicalPoint::new(rect.x + inset, text_top),
            font_size,
            0x00f2_f6f4,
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
            "OUTPUT / MEASURED PEAK",
            LogicalPoint::new(title.x + 10., title.y + 4.),
            8.5,
            0x0089_d7c4,
            scale,
        );
        let status = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.status_text, status.width - 20., 8.5),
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

    fn push_env1_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &rizz_vm::forge::Draft,
        input: EnvSectionPaintInput,
        hit_regions: &mut [Option<RotaryControlLayout>; ENV_CONTINUOUS_SURFACE_COUNT],
        retrigger_bounds: &mut LogicalRect,
    ) -> Option<()> {
        let EnvSectionPaintInput {
            origin,
            width,
            height,
            focused,
            focused_control,
            gesture_control,
            scale,
        } = input;
        let view = env1_adsr_view(draft, width, height).ok()?;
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
        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&view.status_text, width - 16., 8.5),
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
        let sample_count = view.preview.samples.len();
        if sample_count > 1 {
            let plot_width = (preview.width - 8.).max(1.);
            let plot_height = (preview.height - 8.).max(1.);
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
            let plot_height = (preview.height - 8.).max(1.);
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
        push_left_text(
            commands,
            &clipped_text(&view.status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );

        let filter_index = view.number - 1;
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
        push_left_text(
            commands,
            &clipped_text(&view.axis_text, geometry.width - 16., 7.5),
            LogicalPoint::new(axis_bounds.x + 8., axis_bounds.y + 4.),
            7.5,
            0x0072_7f89,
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
            oscillator_hit_regions[hit_slot] = Some(rotary.layout);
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
        scale: f32,
        hit_regions: &mut [Option<RotaryControlLayout>; LFO_CONTINUOUS_SCALAR_LANES],
        integer_bounds: &mut LogicalRect,
        choice_bounds: &mut [LogicalRect; LFO_CHOICE_LANES],
        choice_options: &mut [Vec<LfoChoiceOptionView>; LFO_CHOICE_LANES],
        scalar_enabled: &mut [bool; LFO_SCALAR_LANES],
        focus_sequence: &mut [usize; LFO_FOCUS_PER_SECTION],
        selector_bounds: &mut [LogicalRect; 4],
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        push_logical_fill_rect(commands, panel, 0x0012_171d, scale);
        Self::push_rect_outline(commands, panel, 0x0039_434e, scale);

        let title_bounds = logical_offset_rect(view.frame.title_bounds, origin);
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
        let status_bounds = logical_offset_rect(view.frame.status_bounds, origin);
        push_left_text(
            commands,
            &clipped_text(&status_text, geometry.width - 16., 8.5),
            LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 4.),
            8.5,
            0x0072_7f89,
            scale,
        );

        let lfo_index = view.number - 1;
        let mut mark_focus = |focus_order: usize, control: usize, enabled: bool| {
            if enabled && (1..=LFO_FOCUS_PER_SECTION).contains(&focus_order) {
                focus_sequence[focus_order - 1] = control;
            }
        };
        let choices = [
            &view.shape,
            &view.sync,
            &view.origin,
            &view.global,
            &view.bipolar,
        ];
        for (lane, choice) in choices.into_iter().enumerate() {
            let bounds = logical_offset_rect(choice.bounds, origin);
            let control = lfo_choice_control_index(lfo_index, lane);
            mark_focus(choice.focus_order, control, true);
            choice_bounds[lane] = bounds;
            choice_options[lane] = choice.choices.clone();
            Self::push_filter_choice_commands(
                commands,
                bounds,
                &choice.caption,
                &choice.value,
                focused && focused_control == control,
                scale,
            );
        }

        let preview = logical_offset_rect(view.preview.bounds, origin);
        push_logical_fill_rect(commands, preview, 0x000c_1115, scale);
        let gate_height = if view.preview.gate_samples.is_some() {
            20.
        } else {
            0.
        };
        let graph = LogicalRect::new(
            preview.x,
            preview.y,
            preview.width,
            (preview.height - gate_height).max(1.),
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

        for (scalar_lane, scalar) in view.scalar_controls.iter().enumerate() {
            let bounds = logical_offset_rect(scalar.bounds, origin);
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
            let snapshot = ScalarSnapshot::bind(draft, &scalar.key)?;
            let gesture = if active {
                ScalarGestureVisualState::Active
            } else {
                ScalarGestureVisualState::Idle
            };
            let rotary = rotary_control_view(
                bounds,
                &snapshot,
                focused && focused_control == control && scalar.enabled,
                gesture,
            )
            .ok()?;
            Self::push_rotary_control_commands_dimmed(
                commands,
                &rotary.paint,
                &rotary.text,
                gesture,
                !scalar.enabled,
                scale,
            );
            hit_regions[scalar_lane] = Some(rotary.layout);
        }
        Some(())
    }

    #[allow(clippy::too_many_arguments)]
    fn push_matrix_section_commands(
        commands: &mut Vec<PaintCommand>,
        draft: &Draft,
        geometry: MatrixSectionGeometry,
        view: &MatrixSectionView,
        focused: bool,
        focused_control: usize,
        gesture_control: Option<usize>,
        scale: f32,
        matrix_scroll: f32,
        hit_regions: &mut [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT],
        choice_bounds: &mut [LogicalRect; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
        choice_options: &mut [Vec<MatrixChoiceOptionView>; MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES],
        remove_bounds: &mut [LogicalRect; MATRIX_SLOT_COUNT],
        add_bounds: &mut LogicalRect,
        add_slot: &mut u64,
        panel_bounds: &mut LogicalRect,
        viewport_bounds: &mut LogicalRect,
        content_height_out: &mut f32,
        row_height_out: &mut f32,
        focus_sequence: &mut [usize; MATRIX_FOCUS_SURFACE_COUNT],
    ) -> Option<()> {
        let origin = geometry.origin;
        let panel = LogicalRect::new(origin.x, origin.y, geometry.width, geometry.height);
        *panel_bounds = panel;
        let content_top = view
            .rows
            .first()
            .map(|row| row.bounds.y)
            .unwrap_or(view.frame.status_bounds.bottom() + VM_MATRIX_SECTION_SPACING);
        let viewport = LogicalRect::new(
            origin.x,
            origin.y + content_top,
            geometry.width,
            (geometry.height - content_top).max(0.),
        );
        *viewport_bounds = viewport;
        let visible_content_height = viewport.height.max(1.);
        let content_height = (view.frame.height - content_top).max(0.);
        *content_height_out = view.frame.height;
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
                origin.y + rect.y - scroll,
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
            hit_regions[slot_index] = Some(rotary.layout);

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

        commands.push(PaintCommand::PopClip);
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
            filter_selection,
            oscillator_selection,
            lfo_selection,
            modulation_section,
            matrix_scroll,
        ) = {
            let state = self.state.lock().unwrap();
            (
                state.page,
                state.filter_selection,
                state.oscillator_selection,
                state.lfo_selection,
                state.modulation_section,
                state.matrix_scroll,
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
        let output_peak_geometry = if page == EditorPage::Output {
            output_peak_geometry(logical_width, surface_height)
        } else {
            None
        };
        // Read the revision before copying the meter. A concurrent update then
        // leaves the scene intentionally stale and the next timer repaints it;
        // the opposite order could acknowledge a newer revision with older pixels.
        let output_peak_revision = self.output_peak_revision.load(SeqCst);
        let output_peak_meter = *self.output_peak_meter.lock().unwrap();
        let (
            snapshots,
            session,
            structural_sequence,
            filter_views,
            oscillator_views,
            lfo_view,
            matrix_view,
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
                lfo_section_view(draft, geometry.number, geometry.width, geometry.height).ok()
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
            (
                snapshots,
                session,
                structural_sequence,
                filter_views,
                oscillator_views,
                lfo_view,
                matrix_view,
            )
        };
        let snapshots = snapshots?;
        let (session_draft, local_changes) = session?;
        let filter_views = filter_views?;
        let oscillator_views = oscillator_views?;
        let (
            browser,
            browser_open,
            browser_scroll,
            browser_cursor_scroll_pending,
            browser_search_focused,
            exact_entry,
        ) = {
            let state = self.state.lock().unwrap();
            (
                state.browser.clone(),
                state.browser_open,
                state.browser_scroll,
                state.browser_cursor_scroll_pending,
                state.browser_search_focused,
                state.exact_entry.clone(),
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
        let mut filter_hit_regions: [Option<RotaryControlLayout>; FILTER_RESONANCE_SURFACE_COUNT] =
            std::array::from_fn(|_| None);
        let mut filter_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut filter_preview_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut filter_direct_enabled = [false; 2];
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
        let mut lfo_choice_options: [Vec<LfoChoiceOptionView>; LFO_CHOICE_LANES] =
            std::array::from_fn(|_| Vec::new());
        let mut lfo_scalar_enabled = [false; LFO_SCALAR_LANES];
        let mut lfo_focus_sequence = [usize::MAX; LFO_FOCUS_PER_SECTION];
        let mut lfo_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_hit_regions: [Option<RotaryControlLayout>; MATRIX_SLOT_COUNT] =
            std::array::from_fn(|_| None);
        let mut matrix_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_choice_options: [Vec<MatrixChoiceOptionView>;
            MATRIX_SLOT_COUNT * MATRIX_CHOICE_LANES] = std::array::from_fn(|_| Vec::new());
        let mut matrix_remove_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut matrix_add_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_add_slot = 0;
        let mut matrix_panel_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_viewport_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut matrix_content_height = 0.;
        let mut matrix_row_pitch = 0.;
        let mut matrix_focus_sequence = [usize::MAX; MATRIX_FOCUS_SURFACE_COUNT];
        let mut mod_section_selector_bounds =
            std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        let mut output_peak_reset_bounds = LogicalRect::new(0., 0., 0., 0.);
        let mut revisions = [0; SCALAR_SURFACE_COUNT];
        let mut values = [0.; SCALAR_SURFACE_COUNT];

        push_logical_fill_rect(
            &mut commands,
            LogicalRect::new(0., 0., logical_width, FACTORY_CHROME_HEIGHT),
            0x0017_2027,
            scale,
        );
        let name = clipped_text(session_draft.name(), 150., 10.);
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
        let compact_header = logical_width < 560.;
        let browser_width = if compact_header { 36. } else { 70. };
        let output_width = if compact_header { 36. } else { 60. };
        let filter_width = if compact_header { 36. } else { 68. };
        let page_width = if compact_header { 26. } else { 44. };
        let header_gap = if compact_header { 6. } else { 8. };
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
        let filter_page_bounds = LogicalRect::new(
            (output_page_bounds.x - filter_width - header_gap).max(8.),
            4.,
            filter_width,
            22.,
        );
        let lfo_page_bounds = LogicalRect::new(
            (filter_page_bounds.x - page_width - header_gap).max(8.),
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
        let factory_width = factory_modification.visual_caption().len() as f32 * 6.;
        let factory_fits = 174. + factory_width + 8. <= oscillator_page_bounds.x;
        if factory_fits {
            push_left_text(
                &mut commands,
                factory_modification.visual_caption(),
                LogicalPoint::new(174., 8.),
                9.,
                factory_color,
                scale,
            );
        }
        let edit_status_x = 174. + factory_width + 12.;
        let edit_status_width = edit_state.visual_caption().len() as f32 * 6.;
        if factory_fits && edit_status_x + edit_status_width + 8. <= oscillator_page_bounds.x {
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
            if compact_header { "Flt" } else { "Filters" },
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
            if compact_header { "Out" } else { "Output" },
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
            } else if compact_header {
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
            push_left_text(
                &mut browser_commands,
                &clipped_text(&view.status_text, frame.width - 16., 8.5),
                LogicalPoint::new(status_bounds.x + 8., status_bounds.y + 5.),
                8.5,
                0x0072_7f89,
                scale,
            );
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
                if exact_entry
                    .as_ref()
                    .is_some_and(|entry| entry.control_index == index)
                {
                    Self::push_exact_entry_commands(
                        &mut commands,
                        &view.layout,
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
                let _ = Self::push_env1_section_commands(
                    &mut commands,
                    &session_draft,
                    EnvSectionPaintInput {
                        origin: env_origin,
                        width: env_width,
                        height: env_height,
                        focused,
                        focused_control,
                        gesture_control,
                        scale,
                    },
                    &mut env_hit_regions,
                    &mut env_retrigger_bounds,
                );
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
                    scale,
                    &mut lfo_hit_regions,
                    &mut lfo_integer_bounds,
                    &mut lfo_choice_bounds,
                    &mut lfo_choice_options,
                    &mut lfo_scalar_enabled,
                    &mut lfo_focus_sequence,
                    &mut lfo_selector_bounds,
                );
            }
            if let (Some(geometry), Some(matrix_view)) = (matrix_geometry, matrix_view) {
                let _ = Self::push_matrix_section_commands(
                    &mut commands,
                    &session_draft,
                    geometry,
                    &matrix_view,
                    focused,
                    focused_control,
                    gesture_control,
                    scale,
                    matrix_scroll,
                    &mut matrix_hit_regions,
                    &mut matrix_choice_bounds,
                    &mut matrix_choice_options,
                    &mut matrix_remove_bounds,
                    &mut matrix_add_bounds,
                    &mut matrix_add_slot,
                    &mut matrix_panel_bounds,
                    &mut matrix_viewport_bounds,
                    &mut matrix_content_height,
                    &mut matrix_row_pitch,
                    &mut matrix_focus_sequence,
                );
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
        }
        commands.extend(browser_commands);
        Some(PaintedVisualScene {
            commands,
            hit_regions,
            env_hit_regions,
            env_retrigger_bounds,
            filter_hit_regions,
            filter_choice_bounds,
            filter_preview_bounds,
            filter_direct_enabled,
            filter_page_bounds,
            oscillator_page_bounds,
            output_page_bounds,
            output_peak_reset_bounds,
            output_peak_revision,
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
            lfo_choice_options,
            lfo_scalar_enabled,
            lfo_focus_sequence,
            lfo_selector_bounds,
            lfo_page_bounds,
            mod_section_selector_bounds,
            matrix_hit_regions,
            matrix_choice_bounds,
            matrix_choice_options,
            matrix_remove_bounds,
            matrix_add_bounds,
            matrix_add_slot,
            matrix_panel_bounds,
            matrix_viewport_bounds,
            matrix_content_height,
            matrix_row_pitch,
            matrix_focus_sequence,
            structural_sequence,
            browser_button_bounds,
            browser_search_bounds,
            browser_clear_bounds,
            browser_list_bounds,
            browser_panel_bounds,
            browser_content_height,
            browser_scroll: scene_browser_scroll,
            browser_cursor_scroll_pending: scene_browser_cursor_scroll_pending,
            browser_row_hits,
            revisions,
            values,
        })
    }

    fn refresh_visual(&self) {
        if self.ui_thread_error() {
            return;
        }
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
        state.filter_hit_regions = scene.filter_hit_regions;
        state.filter_choice_bounds = scene.filter_choice_bounds;
        state.filter_preview_bounds = scene.filter_preview_bounds;
        state.filter_direct_enabled = scene.filter_direct_enabled;
        state.filter_page_bounds = scene.filter_page_bounds;
        state.oscillator_page_bounds = scene.oscillator_page_bounds;
        state.output_page_bounds = scene.output_page_bounds;
        state.output_peak_reset_bounds = scene.output_peak_reset_bounds;
        state.output_peak_revision = scene.output_peak_revision;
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
        state.lfo_choice_options = scene.lfo_choice_options;
        state.lfo_scalar_enabled = scene.lfo_scalar_enabled;
        state.lfo_focus_sequence = scene.lfo_focus_sequence;
        state.lfo_selector_bounds = scene.lfo_selector_bounds;
        state.lfo_page_bounds = scene.lfo_page_bounds;
        state.mod_section_selector_bounds = scene.mod_section_selector_bounds;
        state.matrix_hit_regions = scene.matrix_hit_regions;
        state.matrix_choice_bounds = scene.matrix_choice_bounds;
        state.matrix_choice_options = scene.matrix_choice_options;
        state.matrix_remove_bounds = scene.matrix_remove_bounds;
        state.matrix_add_bounds = scene.matrix_add_bounds;
        state.matrix_add_slot = scene.matrix_add_slot;
        state.matrix_panel_bounds = scene.matrix_panel_bounds;
        state.matrix_viewport_bounds = scene.matrix_viewport_bounds;
        state.matrix_content_height = scene.matrix_content_height;
        state.matrix_row_pitch = scene.matrix_row_pitch;
        state.matrix_focus_sequence = scene.matrix_focus_sequence;
        state.browser_button_bounds = scene.browser_button_bounds;
        state.browser_search_bounds = scene.browser_search_bounds;
        state.browser_clear_bounds = scene.browser_clear_bounds;
        state.browser_list_bounds = scene.browser_list_bounds;
        state.browser_panel_bounds = scene.browser_panel_bounds;
        state.browser_content_height = scene.browser_content_height;
        state.browser_scroll = scene.browser_scroll;
        state.browser_cursor_scroll_pending = scene.browser_cursor_scroll_pending;
        state.browser_row_hits = scene.browser_row_hits;
        // Cache only host revisions/values represented by the commands just
        // emitted. A host write overlapping snapshot or paint leaves the scene
        // dirty, so the next quiet timer repaints it instead of retaining stale
        // pixels behind a fresh acknowledgement.
        state.last_visual_revisions = scene.revisions;
        state.last_visual_values = scene.values;
        state.last_visual_structural_sequence = scene.structural_sequence;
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
        let refresh = {
            let state = self.state.lock().unwrap();
            state.output_peak_revision != output_peak_revision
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
            _ => 0,
        };
        let modifiers = Self::native_vst_modifiers(state);
        let handled = self.exact_key_input(char16::from(text), key_code, modifiers)
            || self.browser_key_input(char16::from(text), key_code, modifiers);
        self.sync_browser_keyboard_focus();
        handled
    }

    fn choose_browser_match(
        &self,
        match_index: usize,
        expected_name: &str,
        mut browser: PresetBrowser,
    ) -> bool {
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
            }
        }
        self.refresh_visual();
        self.sync_browser_keyboard_focus();
        selected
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
                let had_query = !state.browser.query().is_empty();
                let restored = state
                    .browser
                    .clear_query_to_selection(factory_library(), &selected_name);
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = restored.is_some();
                if !had_query {
                    state.browser_search_focused = false;
                }
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_BACK as int16 {
                let mut query = state.browser.query().to_owned();
                query.pop();
                state.browser.set_query(query);
                state.browser_scroll = 0.;
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_DELETE as int16 {
                let restored = state
                    .browser
                    .clear_query_to_selection(factory_library(), &selected_name);
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = restored.is_some();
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
                }
                (true, None)
            } else if key_code == VirtualKeyCodes_::KEY_ENTER as int16
                || key_code == VirtualKeyCodes_::KEY_RETURN as int16
            {
                let matches = state.browser.matching_indices(factory_library());
                let choice = state
                    .browser
                    .submission_index(matches.len())
                    .and_then(|index| {
                        factory_library()
                            .get(matches[index])
                            .map(|preset| (index, preset.name.clone(), state.browser.clone()))
                    });
                (choice.is_some(), choice)
            } else if let Some(character) = char::from_u32(u32::from(key))
                && !character.is_control()
            {
                let mut query = state.browser.query().to_owned();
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
        let focus_target = self.matrix_topology_focus_target(slot, present);
        if self
            .scalar
            .lock()
            .unwrap()
            .set_matrix_route_present(slot, present)
            == kResultOk
        {
            self.state.lock().unwrap().focused_control = focus_target;
            true
        } else {
            false
        }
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

    fn page_pointer_press(&self, point: LogicalPoint) -> bool {
        enum PagePress {
            None,
            Change,
        }
        let action = {
            let mut state = self.state.lock().unwrap();
            if state.output_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Output {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = PEAK_RESET_CONTROL;
                    EditorPage::Output
                };
                PagePress::Change
            } else if state.lfo_page_bounds.contains(point) {
                state.page = if state.page == EditorPage::Modulation {
                    state.focused_control = Self::osc1_index();
                    EditorPage::Play
                } else {
                    state.focused_control = lfo_choice_control_index(state.lfo_selection - 1, 0);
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
                    state.focused_control = if index == 0 {
                        lfo_choice_control_index(state.lfo_selection - 1, 0)
                    } else {
                        usize::MAX
                    };
                    PagePress::Change
                } else {
                    match state
                        .lfo_selector_bounds
                        .iter()
                        .position(|bounds| bounds.width > 0. && bounds.contains(point))
                    {
                        Some(index) => {
                            state.lfo_selection = index + 1;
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
            } else {
                PagePress::None
            }
        };
        if matches!(action, PagePress::None) {
            return false;
        }
        self.refresh_visual();
        if self.ensure_visible_modulation_focus() {
            self.refresh_visual();
        }
        true
    }

    fn browser_pointer_press(&self, point: LogicalPoint) -> bool {
        let selected_name = self
            .scalar
            .lock()
            .unwrap()
            .factory_session_status()
            .map(|(name, _, _)| name)
            .unwrap_or_default();
        let action = {
            let mut state = self.state.lock().unwrap();
            if state.browser_button_bounds.contains(point) {
                state.browser_open = !state.browser_open;
                state.browser_scroll = 0.;
                state.browser_cursor_scroll_pending = state.browser_open;
                state.browser_search_focused = false;
                BrowserPress::Swallow
            } else if !state.browser_open {
                BrowserPress::None
            } else if state.browser_search_bounds.contains(point) {
                state.browser_search_focused = true;
                BrowserPress::Swallow
            } else if state.browser_clear_bounds.contains(point) {
                if !state.browser.query().is_empty() {
                    let restored = state
                        .browser
                        .clear_query_to_selection(factory_library(), &selected_name);
                    state.browser_scroll = 0.;
                    state.browser_cursor_scroll_pending = restored.is_some();
                    state.browser_search_focused = true;
                }
                BrowserPress::Swallow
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
                }
                BrowserPress::Swallow
            }
        };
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
        }
    }

    pub(crate) fn handle_native_event(&self, event: NativeInputEvent) {
        const LEFT_BUTTON: u32 = 1;
        const WHEEL_UP: u32 = 4;
        const WHEEL_DOWN: u32 = 5;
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
                if self.scroll_browser_at(self.logical_point(x, y), units)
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
                if self.scroll_browser_at(self.logical_point(x, y), delta)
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
                if self.page_pointer_press(point) {
                    return;
                }
                if self.browser_pointer_press(point) {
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
                let lfo_choice = {
                    let mut state = self.state.lock().unwrap();
                    if state.page != EditorPage::Modulation {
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
                let hit_control = {
                    let state = self.state.lock().unwrap();
                    state
                        .hit_regions
                        .iter()
                        .position(|layout| {
                            layout
                                .as_ref()
                                .is_some_and(|layout| rotary_control_hit(layout, point))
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
                            if state.page != EditorPage::Modulation {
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
                let drag = {
                    let view_state = self.state.lock().unwrap();
                    let Some(drag) = view_state.pointer_drag else {
                        return;
                    };
                    drag
                };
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
                    PointerDrag::Oscillator {
                        start,
                        width,
                        baseline,
                        ..
                    } => self.scalar.lock().unwrap().change_position(
                        (baseline + f64::from((point.x - start.x) / width)).clamp(0., 1.),
                    ),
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
                } else {
                    let _ = self.commit_scalar();
                }
                self.refresh_visual();
            }
            NativeInputEvent::CaptureLost if self.state.lock().unwrap().pointer_drag.is_some() => {
                let drag = self.state.lock().unwrap().pointer_drag.take();
                self.release_pointer_capture();
                if matches!(drag, Some(PointerDrag::Filter { .. })) {
                    let _ = self.scalar.lock().unwrap().cancel_filter_drag();
                } else {
                    let _ = self.finish_gesture(true, false);
                }
                self.refresh_visual();
            }
            #[cfg(windows)]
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
    pub(crate) fn test_exact_entry_state(&self) -> Option<(usize, String, Option<String>)> {
        self.state
            .lock()
            .unwrap()
            .exact_entry
            .as_ref()
            .map(|entry| (entry.control_index, entry.text.clone(), entry.error.clone()))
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
            cutoff_centers: state
                .hit_regions
                .iter()
                .take(2)
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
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
        }
    }

    #[cfg(test)]
    pub(crate) fn test_oscillator_geometry(&self) -> OscillatorTestGeometry {
        let state = self.state.lock().unwrap();
        let center = |layout: &Option<RotaryControlLayout>| {
            layout.as_ref().map(|layout| layout.hit_region.center())
        };
        OscillatorTestGeometry {
            page_button: state.oscillator_page_bounds.center(),
            position_centers: state.hit_regions[2..4].iter().filter_map(center).collect(),
            level_centers: state.hit_regions[4..6].iter().filter_map(center).collect(),
            local_centers: state
                .oscillator_hit_regions
                .iter()
                .filter_map(center)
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
    pub(crate) fn test_lfo_geometry(&self) -> LfoTestGeometry {
        let state = self.state.lock().unwrap();
        LfoTestGeometry {
            page_button: state.lfo_page_bounds.center(),
            choice_centers: state
                .lfo_choice_bounds
                .iter()
                .filter(|bounds| bounds.width > 0.)
                .map(|bounds| bounds.center())
                .collect(),
            scalar_centers: state
                .lfo_hit_regions
                .iter()
                .filter_map(|layout| layout.as_ref().map(|layout| layout.hit_region.center()))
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
            add_center: (state.matrix_add_bounds.width > 0.)
                .then(|| state.matrix_add_bounds.center()),
            viewport_bounds: state.matrix_viewport_bounds,
            scroll: state.matrix_scroll,
        }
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
            let _ = platform;
            false
        }
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            (unsafe { same_c_string(platform, kPlatformTypeX11EmbedWindowID) })
                && NativeWindow::runtime_available()
        }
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
        let Some(native) = NativeWindow::create_child(parent, width, height) else {
            return kResultFalse;
        };
        let native = Rc::new(native);
        state.native = Some(Rc::clone(&native));
        state.attached = true;
        state.parent = parent as usize;
        drop(state);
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
            state.pointer_drag.take();
            state.exact_entry = None;
            state.exact_key_consumed = None;
        }
        self.release_pointer_capture();
        self.close_gesture_without_writeback();
        self.unregister_run_loop();
        let mut state = self.state.lock().unwrap();
        if !state.attached {
            return kResultFalse;
        }
        state.attached = false;
        state.parent = 0;
        state.native = None;
        // IPlugFrame remains owned by setFrame until the host explicitly
        // clears it. Detachment must not discard it: hosts may reattach the
        // same view without calling setFrame again, and run-loop callbacks
        // must be registered afresh for that new parent.
        state.hit_regions = std::array::from_fn(|_| None);
        state.env_hit_regions = std::array::from_fn(|_| None);
        state.env_retrigger_bounds = LogicalRect::new(0., 0., 0., 0.);
        state.filter_hit_regions = std::array::from_fn(|_| None);
        state.filter_choice_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.filter_preview_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.filter_direct_enabled = [false; 2];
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
        state.lfo_choice_options = std::array::from_fn(|_| Vec::new());
        state.lfo_scalar_enabled = [false; LFO_SCALAR_LANES];
        state.lfo_focus_sequence = [usize::MAX; LFO_FOCUS_PER_SECTION];
        state.lfo_selector_bounds = std::array::from_fn(|_| LogicalRect::new(0., 0., 0., 0.));
        state.pointer_drag = None;
        state.pointer_grabbed = false;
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
                    || self
                        .step_oscillator_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_lfo_focus(modifiers & KeyModifier_::kShiftKey as int16 != 0)
                    || self.step_output_peak_focus())
            {
                self.refresh_visual();
                return kResultOk;
            }
            return kResultFalse;
        }
        if self.browser_key_input(key, key_code, modifiers) {
            self.state.lock().unwrap().browser_key_consumed = Some(ConsumedKey {
                key_code,
                modifiers,
            });
            return kResultOk;
        }
        if (key_code == VirtualKeyCodes_::KEY_ENTER as int16
            || key_code == VirtualKeyCodes_::KEY_RETURN as int16)
            && modifiers == 0
        {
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

    unsafe fn onKeyUp(&self, _: char16, key_code: int16, modifiers: int16) -> tresult {
        if !self.on_ui_thread() {
            return kResultFalse;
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
        let matrix_button_consumed = {
            let mut state = self.state.lock().unwrap();
            take_consumed_key(&mut state.matrix_button_key_consumed, key_code, modifiers)
        };
        if matrix_button_consumed {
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
        let mut state = self.state.lock().unwrap();
        state.size = new_size;
        if let Some(native) = state.native.as_ref() {
            let width = u32::try_from(new_size.right.saturating_sub(new_size.left)).unwrap_or(0);
            let height = u32::try_from(new_size.bottom.saturating_sub(new_size.top)).unwrap_or(0);
            native.resize(width, height);
        }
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
                state.reset_key_consumed = None;
                state.escape_key_consumed = false;
                (
                    state.pointer_drag.take(),
                    state.exact_entry.take().is_some(),
                )
            } else {
                (None, false)
            }
        };
        if cancel_exact {
            let _ = self.finish_gesture(true, false);
        }
        if let Some(drag) = end_drag {
            self.release_pointer_capture();
            if matches!(drag, PointerDrag::Filter { .. }) {
                let _ = self.scalar.lock().unwrap().cancel_filter_drag();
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
        let run_loop = frame
            .as_ref()
            .and_then(|frame| frame.cast::<Linux::IRunLoop>());
        self.unregister_run_loop();
        {
            let mut state = self.state.lock().unwrap();
            state.frame = frame;
            state.run_loop = run_loop;
        }
        self.register_run_loop();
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
