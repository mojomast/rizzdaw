//! Forge VST3 adapter. DSP, voice allocation, modulation and patch expansion
//! remain in the canonical rizz-dsp/rizz-engine implementation; this crate is
//! only the host ABI, MIDI identity mapping, state persistence and scheduling.
#![cfg_attr(windows, allow(clippy::unnecessary_cast))]

use rizz_core::time::TempoBpm;
use rizz_dsp::forge::{params::DESCRIPTORS, presets};
use rizz_engine::forge_live::{
    ALL_NOTES_OFF, AdapterEvent, AutomationBlock, BEND, ControlState, Generation,
    GenerationExchange, MAX_HOST_EVENTS, MAX_POINTS, PANIC, PARAM_COUNT, PRESSURE, PROGRAM,
    ParameterBank, RecipeStateClass, RenderState, SUSTAIN, WHEEL, decode_session_state,
    default_normalized, encode_session_state, factory_patch, flush_automation_params, normalized,
    normalized_program, patch_parameters, program_count, program_index_for_normalized,
    program_steps, push_adapter,
};
use rizz_vm::forge::{
    control::{parse as parse_forge_control, readout as forge_readout, wire as forge_wire},
    peak::{OutputLevelMeasurement, OutputPeakMeter},
};
use std::{
    ffi::c_void,
    ptr::null_mut,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{
            AtomicBool, AtomicI64, AtomicU32, AtomicU64,
            Ordering::{Acquire, Relaxed, Release, SeqCst},
        },
    },
    thread::JoinHandle,
    time::{Duration, Instant},
};
use vst3::{Class, ComPtr, ComRef, ComWrapper, Steinberg::Vst::*, Steinberg::*, uid};

mod audition;
mod controller;
mod editor;
mod native_view;
mod processor;
mod scalar;

const AUDIO: i32 = MediaTypes_::kAudio as i32;
const EVENT: i32 = MediaTypes_::kEvent as i32;
const INPUT: i32 = BusDirections_::kInput as i32;
const OUTPUT: i32 = BusDirections_::kOutput as i32;
#[cfg_attr(not(windows), allow(clippy::unnecessary_cast))]
const DEFAULT_ACTIVE: u32 = BusInfo_::BusFlags_::kDefaultActive as u32;
const FLOAT: i32 = SymbolicSampleSizes_::kSample32 as i32;

// Append-only host automation IDs. Never derive these from registry ordering;
// retired entries become tombstones in docs/forge-plugin-integration.md.
const ID_FILTER1_CUTOFF: ParamID = 0x4647_0001;
const ID_FILTER2_CUTOFF: ParamID = 0x4647_0002;
const ID_OSC1_POS: ParamID = 0x4647_0003;
const ID_OSC2_POS: ParamID = 0x4647_0004;
const ID_OSC1_LEVEL: ParamID = 0x4647_0005;
const ID_OSC2_LEVEL: ParamID = 0x4647_0006;
const ID_GLIDE_TIME: ParamID = 0x4647_0007;
const ID_WHEEL: ParamID = 0x4647_0101;
const ID_PRESSURE: ParamID = 0x4647_0102;
const ID_BEND: ParamID = 0x4647_0103;
const ID_SUSTAIN: ParamID = 0x4647_0104;
const ID_ALL_NOTES_OFF: ParamID = 0x4647_0105;
const ID_PANIC: ParamID = 0x4647_0106;
const ID_PROGRAM_CHANGE: ParamID = 0x4647_0107;

const PROGRAM_LIST_ID: ProgramListID = 0;

const TRACKED_EDITOR_ECHOES: usize = 8;
// Presentation-only tempo evidence sentinel. Valid host tempo is stored as its
// ordinary f64 bit pattern; this distinct NaN bit pattern preserves whether an
// invalid value was explicitly supplied instead of erasing that evidence.
const HOST_TEMPO_INVALID_SUPPLIED_BITS: u64 = 0x7ff8_0000_0000_0001;
// Presentation-only exact transport-tick evidence. State 0 means no usable
// host musical position has been observed, 1 means the value is an exact
// integer 960-PPQ tick and 2 means the newest supplied position is invalid or
// not exactly representable as an integer tick.
const HOST_PROJECT_TICK_UNAVAILABLE: u64 = 0;
const HOST_PROJECT_TICK_VALID: u64 = 1;
const HOST_PROJECT_TICK_INVALID: u64 = 2;
// End-of-gesture synchronization is only recognizable in the few host process
// callbacks immediately surrounding endEdit and for a short control-thread
// interval while stopped. Outside both bounds, the same baseline value is an
// ordinary undo/reset/automation write.
const EDITOR_LIFECYCLE_PROCESS_BLOCKS: u64 = 4;
const EDITOR_LIFECYCLE_MILLISECONDS: u64 = 100;

const PARAM_IDS: [ParamID; PARAM_COUNT] = [
    ID_FILTER1_CUTOFF,
    ID_FILTER2_CUTOFF,
    ID_OSC1_POS,
    ID_OSC2_POS,
    ID_OSC1_LEVEL,
    ID_OSC2_LEVEL,
    ID_GLIDE_TIME,
    ID_WHEEL,
    ID_PRESSURE,
    ID_BEND,
    ID_SUSTAIN,
    ID_ALL_NOTES_OFF,
    ID_PANIC,
    ID_PROGRAM_CHANGE,
];

fn param_index(id: ParamID) -> Option<usize> {
    PARAM_IDS.iter().position(|&candidate| candidate == id)
}

fn ascii<const N: usize>(s: &str) -> [char8; N] {
    let mut buf = [0; N];
    for (dst, byte) in buf.iter_mut().take(N.saturating_sub(1)).zip(s.bytes()) {
        *dst = byte as char8;
    }
    buf
}

fn wide_array<const N: usize>(s: &str) -> [char16; N] {
    let mut buf = [0; N];
    for (dst, unit) in buf
        .iter_mut()
        .take(N.saturating_sub(1))
        .zip(s.encode_utf16())
    {
        *dst = unit;
    }
    buf
}

fn wide(s: &str) -> String128 {
    wide_array(s)
}


#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct EventDropSnapshot {
    pub total: u64,
    pub host_input: u64,
    pub adapter_queue: u64,
    pub live_queue: u64,
}

/// Cumulative bounded-event diagnostic counters. The audio lane performs only
/// atomic increments; editor polling reads snapshots off the audio callback.
pub(crate) struct EventDropTelemetry {
    total: AtomicU64,
    host_input: AtomicU64,
    adapter_queue: AtomicU64,
    live_queue: AtomicU64,
    revision: AtomicU64,
}

impl EventDropTelemetry {
    fn new() -> Self {
        Self {
            total: AtomicU64::new(0),
            host_input: AtomicU64::new(0),
            adapter_queue: AtomicU64::new(0),
            live_queue: AtomicU64::new(0),
            revision: AtomicU64::new(0),
        }
    }

    fn record(&self, host_input: u64, adapter_queue: u64, live_queue: u64) {
        let dropped = host_input
            .saturating_add(adapter_queue)
            .saturating_add(live_queue);
        if dropped == 0 {
            return;
        }
        self.host_input.fetch_add(host_input, SeqCst);
        self.adapter_queue.fetch_add(adapter_queue, SeqCst);
        self.live_queue.fetch_add(live_queue, SeqCst);
        self.total.fetch_add(dropped, SeqCst);
        self.revision.fetch_add(1, SeqCst);
    }

    pub(crate) fn snapshot(&self) -> EventDropSnapshot {
        EventDropSnapshot {
            total: self.total.load(SeqCst),
            host_input: self.host_input.load(SeqCst),
            adapter_queue: self.adapter_queue.load(SeqCst),
            live_queue: self.live_queue.load(SeqCst),
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision.load(SeqCst)
    }
}

struct Plugin {
    // Control data is mutable only off the audio callback. The mutex is never
    // taken by `process`. It serializes patch preparation with host-visible
    // writes to the newest parameter bank.
    control: Arc<Mutex<ControlState>>,
    // Host edit handler is used only by control/UI threads, never by audio.
    component_handler: Arc<Mutex<Option<ComPtr<IComponentHandler>>>>,
    // Host-originated replacement/automation revisions. UI-owned gesture
    // cancellation compares these atomics and never overwrites a superseding
    // host value; the audio callback only performs atomic increments.
    param_revisions: Arc<[AtomicU64; PARAM_COUNT]>,
    // Last authoritative host/structural values, write sequences, and active
    // writer counts. These atomics let control/UI cancellation reconcile a
    // concurrent host write without taking locks or allocating in the audio callback.
    host_values: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_active: Arc<[AtomicU64; PARAM_COUNT]>,
    // Bounded per-parameter rings of values most recently published by editor
    // gestures. They let the audio lane recognize delayed host echoes of older
    // drag points without allocation or locks; differing host values remain
    // authoritative. Active gestures honor generation-scoped matches; a clean
    // endEdit additionally has a narrowly bounded window for the final
    // in-flight notification and baseline synchronization.
    editor_echo_values: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_sequences: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_generations: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gestures_active: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_baselines: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_process_blocks: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_milliseconds: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_processing_epochs: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_host_invalidations: Arc<[AtomicU64; PARAM_COUNT]>,
    process_block_counter: Arc<AtomicU64>,
    processing_epoch: Arc<AtomicU64>,
    // Bitset of host automation lanes that were accepted as authoritative
    // writes for the process call currently being annotated. Exact echoes of
    // editor-published values do not enter the bitset or invalidate gestures.
    automation_revision_mask: AtomicU32,
    // Consumer-owned headless scalar adapter state, one adapter per editor
    // view. These adapters are control/UI-thread only and are closed during
    // teardown before the component handler drops.
    scalar_adapters: Mutex<Vec<Weak<Mutex<scalar::HeadlessScalarAdapter>>>>,
    // Bounded editor-audition playback router. Control/UI publication is
    // serialized outside the audio callback; audio consumes fixed-size commands
    // without allocation, locks or wall-clock timing.
    audition_router: Arc<audition::AuditionRouter>,
    // Latest host tempo/transport context for read-only editor inspection. The
    // audio callback publishes only atomics: zero tempo bits means no tempo
    // observed yet and NaN means the newest host context explicitly has no
    // usable canonical tempo; transport state 0/1/2 means unavailable,
    // stopped or playing.
    host_tempo_bits: Arc<AtomicU64>,
    host_transport_state: Arc<AtomicU64>,
    host_project_tick: Arc<AtomicI64>,
    host_project_tick_state: Arc<AtomicU64>,
    host_tempo_revision: Arc<AtomicU64>,
    // Lock-free cumulative bounded-event diagnostic counters. Audio records
    // only atomic increments; the editor polls and paints them off-callback.
    event_drop_telemetry: Arc<EventDropTelemetry>,
    // Lock-free measured-output channel. Audio publishes block peaks only;
    // the control-side program worker owns the single per-instance meter.
    output_peak_feed: OutputPeakFeed,
    output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
    output_peak_revision: Arc<AtomicU64>,
    // Control/UI-only host-state diagnostic. Audio never reads or writes it;
    // the revision lets open editors repaint after a rejected host state even
    // though that rejection correctly performs no structural mutation.
    state_diagnostic: Arc<Mutex<Option<String>>>,
    state_diagnostic_revision: Arc<AtomicU64>,
    // Host-neutral audio-owned generation exchange. VST3 host process calls
    // are serialized; control hands off fully prepared replacements only.
    exchange: Arc<GenerationExchange>,
    // Structural replacement context shared with the bounded program worker.
    structural: StructuralContext,
    // Latest queue-only host program request. The audio lane only writes these
    // atomics; the polling control worker prepares off the audio thread.
    program_request: Arc<AtomicU64>,
    program_shutdown: Arc<AtomicBool>,
    program_worker: Mutex<Option<JoinHandle<()>>>,
    #[cfg(test)]
    program_worker_gate: Arc<AtomicBool>,
    events_in: AtomicBool,
    audio_out: AtomicBool,
    active: AtomicBool,
    processing: AtomicBool,
    tail: AtomicU32,
}

#[derive(Clone)]
struct HostGestureChannel {
    control: Arc<Mutex<ControlState>>,
    component_handler: Arc<Mutex<Option<ComPtr<IComponentHandler>>>>,
    structural: StructuralContext,
    param_revisions: Arc<[AtomicU64; PARAM_COUNT]>,
    host_values: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_active: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_echo_values: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_sequences: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_generations: Arc<[[AtomicU64; TRACKED_EDITOR_ECHOES]; PARAM_COUNT]>,
    editor_echo_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gestures_active: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_baselines: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_process_blocks: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_milliseconds: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_processing_epochs: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_host_invalidations: Arc<[AtomicU64; PARAM_COUNT]>,
    process_block_counter: Arc<AtomicU64>,
    processing_epoch: Arc<AtomicU64>,
}

fn monotonic_milliseconds() -> u64 {
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    EPOCH
        .get_or_init(Instant::now)
        .elapsed()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

impl HostGestureChannel {
    fn structural_sequence(&self) -> u64 {
        self.structural.structural_published.load(SeqCst)
    }

    fn local_edit_sequence(&self) -> u64 {
        self.structural.local_edit_published.load(SeqCst)
    }

    fn host_replacement_sequence(&self) -> u64 {
        self.structural.host_replacement_published.load(SeqCst)
    }

    fn replace_local_patch(&self, patch: &serde_json::Value) -> bool {
        self.structural
            .replace_local_patch_preserving_params(patch.to_string())
    }

    fn replace_local_patch_with_host_scalar(
        &self,
        patch: &serde_json::Value,
        index: usize,
        value: f64,
    ) -> bool {
        self.structural
            .replace_local_patch_with_host_scalar(patch.to_string(), index, value)
    }

    fn select_factory_preset(&self, name: &str) -> bool {
        self.structural.select_factory_preset(name)
    }

    fn notify_param_values_changed(&self) -> tresult {
        let handler = self.component_handler.lock().unwrap().clone();
        handler.as_ref().map_or(kResultFalse, |handler| unsafe {
            handler.restartComponent(RestartFlags_::kParamValuesChanged)
        })
    }

    fn begin_edit(&self, index: usize) -> tresult {
        if index >= PARAM_COUNT {
            return kInvalidArgument;
        }
        let handler = self.component_handler.lock().unwrap().clone();
        let result = handler.as_ref().map_or(kResultFalse, |handler| unsafe {
            handler.beginEdit(PARAM_IDS[index])
        });
        if result == kResultOk {
            self.editor_gesture_generations[index].fetch_add(1, SeqCst);
            self.editor_gestures_active[index].fetch_add(1, SeqCst);
        }
        result
    }

    fn note_editor_gesture_baseline(&self, index: usize, value: f64) {
        if index < PARAM_COUNT {
            self.editor_gesture_baselines[index].store(value.to_bits(), SeqCst);
        }
    }

    fn perform_edit(&self, index: usize, value: f64) -> tresult {
        if index >= PARAM_COUNT || !(0.0..=1.0).contains(&value) {
            return kInvalidArgument;
        }
        if index == PROGRAM {
            return kInvalidArgument;
        }
        if !self.write_value_only(index, value) {
            return kResultFalse;
        }
        self.notify_perform_edit(index, value)
    }

    fn notify_perform_edit(&self, index: usize, value: f64) -> tresult {
        if index >= PARAM_COUNT || !(0.0..=1.0).contains(&value) || index == PROGRAM {
            return kInvalidArgument;
        }
        let sequence = self.editor_echo_write_sequences[index].fetch_add(1, SeqCst) + 1;
        let slot = ((sequence - 1) as usize) % TRACKED_EDITOR_ECHOES;
        self.editor_echo_values[index][slot].store(value.to_bits(), SeqCst);
        self.editor_echo_generations[index][slot]
            .store(self.editor_gesture_generations[index].load(SeqCst), SeqCst);
        self.editor_echo_sequences[index][slot].store(sequence, SeqCst);
        let handler = self.component_handler.lock().unwrap().clone();
        handler.as_ref().map_or(kResultFalse, |handler| unsafe {
            handler.performEdit(PARAM_IDS[index], value)
        })
    }

    fn end_edit(&self, index: usize) -> tresult {
        if index >= PARAM_COUNT {
            return kInvalidArgument;
        }
        let _ = self.editor_gestures_active[index]
            .try_update(SeqCst, SeqCst, |active| Some(active.saturating_sub(1)));
        let generation = self.editor_gesture_generations[index].load(SeqCst);
        if self.editor_gesture_host_invalidations[index].load(SeqCst) != generation {
            self.editor_gesture_end_generations[index].store(generation, SeqCst);
            self.editor_gesture_end_process_blocks[index]
                .store(self.process_block_counter.load(SeqCst), SeqCst);
            self.editor_gesture_end_milliseconds[index].store(monotonic_milliseconds(), SeqCst);
            self.editor_gesture_end_processing_epochs[index]
                .store(self.processing_epoch.load(SeqCst), SeqCst);
        }
        let handler = self.component_handler.lock().unwrap().clone();
        handler.as_ref().map_or(kResultFalse, |handler| unsafe {
            handler.endEdit(PARAM_IDS[index])
        })
    }

    fn value(&self, index: usize) -> f64 {
        self.control
            .lock()
            .map(|control| f64::from_bits(control.current_params.values[index].load(Relaxed)))
            .unwrap_or(0.)
    }

    fn revision(&self, index: usize) -> u64 {
        self.param_revisions[index].load(SeqCst)
    }

    fn host_write_sequence(&self, index: usize) -> u64 {
        self.host_write_sequences[index].load(SeqCst)
    }

    fn host_write_active(&self, index: usize) -> u64 {
        self.host_write_active[index].load(SeqCst)
    }

    fn host_write_in_progress(&self, index: usize) -> bool {
        self.host_write_active(index) != 0
    }

    fn authoritative_host_value(&self, index: usize) -> f64 {
        f64::from_bits(self.host_values[index].load(SeqCst))
    }

    fn write_value_only(&self, index: usize, value: f64) -> bool {
        let Ok(control) = self.control.lock() else {
            return false;
        };
        control.current_params.values[index].store(value.to_bits(), Relaxed);
        true
    }

    fn write_value_if_current(&self, index: usize, expected: f64, value: f64) -> bool {
        let Ok(control) = self.control.lock() else {
            return false;
        };
        control.current_params.values[index]
            .compare_exchange(expected.to_bits(), value.to_bits(), SeqCst, SeqCst)
            .is_ok()
    }
}

#[derive(Clone)]
struct StructuralContext {
    control: Arc<Mutex<ControlState>>,
    exchange: Arc<GenerationExchange>,
    param_revisions: Arc<[AtomicU64; PARAM_COUNT]>,
    host_values: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    host_write_active: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_echo_write_sequences: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_end_generations: Arc<[AtomicU64; PARAM_COUNT]>,
    editor_gesture_host_invalidations: Arc<[AtomicU64; PARAM_COUNT]>,
    structural_sequence: Arc<AtomicU64>,
    structural_published: Arc<AtomicU64>,
    local_edit_published: Arc<AtomicU64>,
    host_replacement_published: Arc<AtomicU64>,
}

impl StructuralContext {
    fn next_sequence(&self) -> u64 {
        self.structural_sequence
            .fetch_add(1, SeqCst)
            .wrapping_add(1)
    }

    fn begin_host_replacement_write(&self, values: &[f64; PARAM_COUNT]) {
        for index in 0..PARAM_COUNT {
            if index < 7 {
                // Patch replacement changes the semantic meaning of every
                // scalar value. Retire pre-replacement editor echo history and
                // end any clean lifecycle window so a later host value matching
                // a stale drag endpoint cannot be swallowed as synchronization.
                let generation = self.editor_gesture_generations[index].load(SeqCst);
                if generation != 0 {
                    self.editor_gesture_host_invalidations[index].store(generation, SeqCst);
                }
                self.editor_gesture_end_generations[index].store(0, SeqCst);
                self.editor_echo_write_sequences[index]
                    .fetch_add(TRACKED_EDITOR_ECHOES as u64, SeqCst);
            }
            self.host_write_active[index].fetch_add(1, SeqCst);
            self.host_write_sequences[index].fetch_add(1, SeqCst);
            self.host_values[index].store(values[index].to_bits(), SeqCst);
        }
    }

    fn end_host_replacement_write(&self) {
        for index in 0..PARAM_COUNT {
            self.param_revisions[index].fetch_add(1, SeqCst);
            self.host_write_sequences[index].fetch_add(1, SeqCst);
            self.host_write_active[index].fetch_sub(1, SeqCst);
        }
    }

    /// Replace the patch through the canonical prepared-generation path.
    /// Structural sequence ordering is convergent rather than lock-order
    /// dependent: an older request may publish first, but can never publish
    /// after a newer completed replacement.
    fn replace_patch_classified(
        &self,
        patch: String,
        params: [f64; PARAM_COUNT],
        recipe_state: RecipeStateClass,
        sequence: Option<u64>,
    ) -> Option<u64> {
        let queue_only = sequence.is_some();
        let sequence = sequence.unwrap_or_else(|| self.next_sequence());
        let values = std::array::from_fn(|index| normalized(index, params[index]));
        let Ok(mut control) = self.control.lock() else {
            return None;
        };
        if queue_only
            && program_index_for_normalized(f64::from_bits(
                control.current_params.values[PROGRAM].load(Relaxed),
            )) == program_index_for_normalized(params[PROGRAM])
        {
            // A queue point for the already selected program is not a value
            // change. Treat it as a no-op so host initial/duplicate playback
            // cannot erase edits or retrigger a structural replacement.
            return None;
        }
        let was_dirty = control.dirty;
        self.exchange.reclaim_retired();
        match control.prepare_generation(&patch, values) {
            Ok(prepared) => {
                if sequence <= self.structural_published.load(SeqCst) {
                    control.dirty = was_dirty;
                    return None;
                }
                control.patch_json = patch;
                control.dirty = true;
                control.recipe_state = recipe_state;
                self.begin_host_replacement_write(&values);
                self.structural_published.store(sequence, SeqCst);
                self.host_replacement_published.store(sequence, SeqCst);
                self.exchange.publish(&mut control, prepared);
                self.end_host_replacement_write();
                Some(sequence)
            }
            Err(_) => None,
        }
    }

    fn replace_local_patch_preserving_params(&self, patch: String) -> bool {
        let Ok(mut patch_json) = serde_json::from_str::<serde_json::Value>(&patch) else {
            return false;
        };
        if !patch_json.get("set").is_some_and(|set| set.is_object()) {
            patch_json["set"] = serde_json::json!({});
        }
        let Ok(mut control) = self.control.lock() else {
            return false;
        };
        let values: [f64; PARAM_COUNT] = std::array::from_fn(|index| {
            f64::from_bits(control.current_params.values[index].load(Relaxed))
        });
        let recipe_state = control.recipe_state;
        let Some(set) = patch_json
            .get_mut("set")
            .and_then(|set| set.as_object_mut())
        else {
            return false;
        };
        for index in 0..7 {
            set.insert(
                DESCRIPTORS[index].key.into(),
                serde_json::json!(values[index]),
            );
        }
        let Ok(patch) = serde_json::to_string(&patch_json) else {
            return false;
        };
        let sequence = self.next_sequence();
        let normalized_values = std::array::from_fn(|index| normalized(index, values[index]));
        let was_dirty = control.dirty;
        self.exchange.reclaim_retired();
        let Ok(mut prepared) = control.prepare_generation(&patch, normalized_values) else {
            return false;
        };
        prepared.carry_writeback_values = true;
        if sequence <= self.structural_published.load(SeqCst) {
            control.dirty = was_dirty;
            return false;
        }
        control.patch_json = patch;
        control.dirty = true;
        control.recipe_state = recipe_state;
        self.begin_host_replacement_write(&normalized_values);
        self.structural_published.store(sequence, SeqCst);
        self.exchange.publish(&mut control, prepared);
        self.end_host_replacement_write();
        self.local_edit_published.store(sequence, SeqCst);
        true
    }

    fn replace_local_patch_with_host_scalar(
        &self,
        patch: String,
        scalar_index: usize,
        scalar_value: f64,
    ) -> bool {
        if scalar_index >= 7 || !(0.0..=1.0).contains(&scalar_value) {
            return false;
        }
        let Ok(mut patch_json) = serde_json::from_str::<serde_json::Value>(&patch) else {
            return false;
        };
        if !patch_json.get("set").is_some_and(|set| set.is_object()) {
            patch_json["set"] = serde_json::json!({});
        }
        let Ok(mut control) = self.control.lock() else {
            return false;
        };
        let mut values: [f64; PARAM_COUNT] = std::array::from_fn(|index| {
            f64::from_bits(control.current_params.values[index].load(Relaxed))
        });
        values[scalar_index] = scalar_value;
        let recipe_state = control.recipe_state;
        let Some(set) = patch_json
            .get_mut("set")
            .and_then(|set| set.as_object_mut())
        else {
            return false;
        };
        for index in 0..7 {
            set.insert(
                DESCRIPTORS[index].key.into(),
                serde_json::json!(values[index]),
            );
        }
        let Ok(patch) = serde_json::to_string(&patch_json) else {
            return false;
        };
        let sequence = self.next_sequence();
        let normalized_values = std::array::from_fn(|index| normalized(index, values[index]));
        let was_dirty = control.dirty;
        self.exchange.reclaim_retired();
        let Ok(mut prepared) = control.prepare_generation(&patch, normalized_values) else {
            return false;
        };
        prepared.carry_writeback_values = true;
        if sequence <= self.structural_published.load(SeqCst) {
            control.dirty = was_dirty;
            return false;
        }
        control.patch_json = patch;
        control.dirty = true;
        control.recipe_state = recipe_state;
        self.begin_host_replacement_write(&normalized_values);
        self.structural_published.store(sequence, SeqCst);
        self.exchange.publish(&mut control, prepared);
        self.end_host_replacement_write();
        self.local_edit_published.store(sequence, SeqCst);
        true
    }

    fn select_factory_program(&self, program: usize, sequence: Option<u64>) -> bool {
        let Some(preset) = presets::ALL.get(program) else {
            return false;
        };
        let patch = preset.patch_json();
        let mut params = patch_parameters(&patch);
        params[PROGRAM] = normalized_program(program);
        self.replace_patch_classified(patch, params, RecipeStateClass::Exact, sequence)
            .is_some()
    }

    fn select_factory_preset(&self, name: &str) -> bool {
        let Some((program, _)) = presets::ALL
            .iter()
            .enumerate()
            .find(|(_, preset)| preset.name == name)
        else {
            return false;
        };
        self.select_factory_program(program, None)
    }
}

#[derive(Clone)]
pub(crate) struct OutputPeakFeed {
    left_peak_bits: Arc<AtomicU32>,
    right_peak_bits: Arc<AtomicU32>,
    sequence: Arc<AtomicU64>,
}

pub(crate) struct OutputPeakSample {
    pub(crate) sequence: u64,
    pub(crate) measurement: Option<OutputLevelMeasurement>,
}

impl OutputPeakFeed {
    fn new() -> Self {
        Self {
            left_peak_bits: Arc::new(AtomicU32::new(0)),
            right_peak_bits: Arc::new(AtomicU32::new(0)),
            sequence: Arc::new(AtomicU64::new(0)),
        }
    }

    /// Publish measured peak magnitudes for one valid stereo output block.
    /// This is audio-thread safe: it performs bounded arithmetic and atomic
    /// operations only. Peaks accumulate until the control-side meter service
    /// consumes them, so fast offline blocks cannot overwrite earlier peaks.
    fn publish_output_block(&self, left: &[f32], right: &[f32]) {
        let mut left_peak = 0f32;
        let mut right_peak = 0f32;
        for sample in left {
            if !sample.is_finite() {
                return;
            }
            left_peak = left_peak.max(sample.abs());
        }
        for sample in right {
            if !sample.is_finite() {
                return;
            }
            right_peak = right_peak.max(sample.abs());
        }
        let start = self.sequence.load(Relaxed);
        self.sequence.store(start.wrapping_add(1), Relaxed);
        self.left_peak_bits.fetch_max(left_peak.to_bits(), Relaxed);
        self.right_peak_bits
            .fetch_max(right_peak.to_bits(), Relaxed);
        self.sequence.store(start.wrapping_add(2), Release);
    }

    /// Consume accumulated peaks on a control/UI thread. A torn concurrent
    /// publication is folded back into the accumulators and retried briefly;
    /// no measurement is fabricated when a consistent sample is unavailable.
    fn take_measurement(&self) -> Option<OutputPeakSample> {
        for _ in 0..8 {
            let before = self.sequence.load(Acquire);
            if before & 1 != 0 {
                continue;
            }
            let left_bits = self.left_peak_bits.swap(0, Acquire);
            let right_bits = self.right_peak_bits.swap(0, Acquire);
            let after = self.sequence.load(Acquire);
            if before == after {
                let measurement = OutputLevelMeasurement::new(
                    f32::from_bits(left_bits),
                    f32::from_bits(right_bits),
                )
                .ok();
                return Some(OutputPeakSample {
                    sequence: before,
                    measurement,
                });
            }
            if left_bits != 0 {
                self.left_peak_bits.fetch_max(left_bits, Relaxed);
            }
            if right_bits != 0 {
                self.right_peak_bits.fetch_max(right_bits, Relaxed);
            }
        }
        None
    }
}

fn service_output_peak_meter(
    feed: &OutputPeakFeed,
    meter: &Arc<Mutex<OutputPeakMeter>>,
    revision: &Arc<AtomicU64>,
    last_sequence: &mut u64,
    stale_polls: &mut u32,
) {
    let Some(sample) = feed.take_measurement() else {
        return;
    };
    if sample.sequence != *last_sequence {
        *last_sequence = sample.sequence;
        *stale_polls = 0;
        if let Some(measurement) = sample.measurement {
            let mut guard = meter.lock().unwrap();
            let before = *guard;
            if guard.observe(measurement).is_ok() && *guard != before {
                revision.fetch_add(1, SeqCst);
            }
        }
        return;
    }
    *stale_polls = stale_polls.saturating_add(1);
    // At the two-millisecond service cadence, fifty unchanged process
    // sequences mean roughly one hundred milliseconds without host output
    // measurement. Silence inside live processing still advances the sequence;
    // only a genuinely absent process stream becomes unavailable.
    if *stale_polls >= 50 {
        let mut guard = meter.lock().unwrap();
        if guard.available() {
            guard.mark_unavailable();
            revision.fetch_add(1, SeqCst);
        }
    }
}

const PROGRAM_REQUEST_INDEX_BITS: u64 = 16;
const PROGRAM_WORKER_POLL: Duration = Duration::from_millis(2);

fn encode_program_request(sequence: u64, program: usize) -> u64 {
    (sequence << PROGRAM_REQUEST_INDEX_BITS) | (program + 1) as u64
}

fn decode_program_request(request: u64) -> Option<(u64, usize)> {
    let program_plus_one = request & ((1 << PROGRAM_REQUEST_INDEX_BITS) - 1);
    if program_plus_one == 0 {
        return None;
    }
    let program = (program_plus_one - 1) as usize;
    (program < program_count()).then_some((request >> PROGRAM_REQUEST_INDEX_BITS, program))
}

fn spawn_program_worker(
    structural: StructuralContext,
    request: Arc<AtomicU64>,
    shutdown: Arc<AtomicBool>,
    output_peak_feed: OutputPeakFeed,
    output_peak_meter: Arc<Mutex<OutputPeakMeter>>,
    output_peak_revision: Arc<AtomicU64>,
    #[cfg(test)] gate: Arc<AtomicBool>,
) -> Option<JoinHandle<()>> {
    std::thread::Builder::new()
        .name("forge-program-worker".into())
        .spawn(move || {
            let mut seen = 0;
            let mut peak_sequence = 0;
            let mut peak_stale_polls = 0;
            while !shutdown.load(SeqCst) {
                #[cfg(test)]
                if !gate.load(SeqCst) {
                    std::thread::sleep(PROGRAM_WORKER_POLL);
                    continue;
                }
                let word = request.load(Acquire);
                if word != 0 && word != seen {
                    seen = word;
                    if let Some((sequence, program)) = decode_program_request(word) {
                        structural.select_factory_program(program, Some(sequence));
                    }
                }
                service_output_peak_meter(
                    &output_peak_feed,
                    &output_peak_meter,
                    &output_peak_revision,
                    &mut peak_sequence,
                    &mut peak_stale_polls,
                );
                std::thread::sleep(PROGRAM_WORKER_POLL);
            }
        })
        .ok()
}

// The host serializes audio processing for one component. Control-thread code
// communicates only by atomics and ownership-transfer pointers, never by
// accessing `render` directly.
unsafe impl Sync for Plugin {}

impl Plugin {
    fn new() -> Self {
        let patch = factory_patch();
        let values = patch_parameters(&patch);
        let bank = Arc::new(ParameterBank::new(values));
        let control = Arc::new(Mutex::new(ControlState {
            patch_json: patch,
            ..ControlState::new(bank.clone())
        }));
        let component_handler = Arc::new(Mutex::new(None));
        let param_revisions = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let host_values = Arc::new(std::array::from_fn(|index| {
            AtomicU64::new(values[index].to_bits())
        }));
        let host_write_sequences = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let host_write_active = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let exchange = Arc::new(GenerationExchange::new(Generation::with_bank(bank)));
        let structural_sequence = Arc::new(AtomicU64::new(0));
        let structural_published = Arc::new(AtomicU64::new(0));
        let editor_echo_values = Arc::new(std::array::from_fn(|_| {
            std::array::from_fn(|_| AtomicU64::new(0))
        }));
        let editor_echo_sequences = Arc::new(std::array::from_fn(|_| {
            std::array::from_fn(|_| AtomicU64::new(0))
        }));
        let editor_echo_generations = Arc::new(std::array::from_fn(|_| {
            std::array::from_fn(|_| AtomicU64::new(0))
        }));
        let editor_echo_write_sequences = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_generations = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gestures_active = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_baselines = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_end_generations = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_end_process_blocks =
            Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_end_milliseconds = Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_end_processing_epochs =
            Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let editor_gesture_host_invalidations =
            Arc::new(std::array::from_fn(|_| AtomicU64::new(0)));
        let structural = StructuralContext {
            control: control.clone(),
            exchange: exchange.clone(),
            param_revisions: param_revisions.clone(),
            host_values: host_values.clone(),
            host_write_sequences: host_write_sequences.clone(),
            host_write_active: host_write_active.clone(),
            editor_echo_write_sequences: editor_echo_write_sequences.clone(),
            editor_gesture_generations: editor_gesture_generations.clone(),
            editor_gesture_end_generations: editor_gesture_end_generations.clone(),
            editor_gesture_host_invalidations: editor_gesture_host_invalidations.clone(),
            structural_sequence,
            structural_published,
            local_edit_published: Arc::new(AtomicU64::new(u64::MAX)),
            host_replacement_published: Arc::new(AtomicU64::new(0)),
        };
        let host_tempo_bits = Arc::new(AtomicU64::new(0));
        let host_transport_state = Arc::new(AtomicU64::new(0));
        let host_project_tick = Arc::new(AtomicI64::new(0));
        let host_project_tick_state = Arc::new(AtomicU64::new(HOST_PROJECT_TICK_UNAVAILABLE));
        let host_tempo_revision = Arc::new(AtomicU64::new(0));
        let event_drop_telemetry = Arc::new(EventDropTelemetry::new());
        let output_peak_feed = OutputPeakFeed::new();
        let output_peak_meter = Arc::new(Mutex::new(OutputPeakMeter::default()));
        let output_peak_revision = Arc::new(AtomicU64::new(0));
        let state_diagnostic = Arc::new(Mutex::new(None));
        let state_diagnostic_revision = Arc::new(AtomicU64::new(0));
        let program_request = Arc::new(AtomicU64::new(0));
        let program_shutdown = Arc::new(AtomicBool::new(false));
        #[cfg(test)]
        let program_worker_gate = Arc::new(AtomicBool::new(true));
        #[cfg(test)]
        let worker = spawn_program_worker(
            structural.clone(),
            program_request.clone(),
            program_shutdown.clone(),
            output_peak_feed.clone(),
            output_peak_meter.clone(),
            output_peak_revision.clone(),
            program_worker_gate.clone(),
        );
        #[cfg(not(test))]
        let worker = spawn_program_worker(
            structural.clone(),
            program_request.clone(),
            program_shutdown.clone(),
            output_peak_feed.clone(),
            output_peak_meter.clone(),
            output_peak_revision.clone(),
        );
        let process_block_counter = Arc::new(AtomicU64::new(0));
        let processing_epoch = Arc::new(AtomicU64::new(0));
        Self {
            control,
            component_handler,
            param_revisions,
            host_values,
            host_write_sequences,
            host_write_active,
            editor_echo_values,
            editor_echo_sequences,
            editor_echo_generations,
            editor_echo_write_sequences,
            editor_gesture_generations,
            editor_gestures_active,
            editor_gesture_baselines,
            editor_gesture_end_generations,
            editor_gesture_end_process_blocks,
            editor_gesture_end_milliseconds,
            editor_gesture_end_processing_epochs,
            editor_gesture_host_invalidations,
            process_block_counter,
            automation_revision_mask: AtomicU32::new(0),
            scalar_adapters: Mutex::new(Vec::new()),
            audition_router: Arc::new(audition::AuditionRouter::new()),
            host_tempo_bits,
            host_transport_state,
            host_project_tick,
            host_project_tick_state,
            host_tempo_revision,
            event_drop_telemetry,
            output_peak_feed,
            output_peak_meter,
            output_peak_revision,
            state_diagnostic,
            state_diagnostic_revision,
            exchange,
            structural,
            program_request,
            program_shutdown,
            program_worker: Mutex::new(worker),
            #[cfg(test)]
            program_worker_gate,
            events_in: AtomicBool::new(true),
            audio_out: AtomicBool::new(true),
            active: AtomicBool::new(false),
            processing: AtomicBool::new(false),
            processing_epoch,
            tail: AtomicU32::new(0),
        }
    }

    fn value(&self, index: usize) -> f64 {
        self.editor_channel().value(index)
    }

    fn editor_scalar_adapter(&self) -> Arc<Mutex<scalar::HeadlessScalarAdapter>> {
        let adapter = Arc::new(Mutex::new(scalar::HeadlessScalarAdapter::new(
            self.editor_channel(),
        )));
        let mut registered = self.scalar_adapters.lock().unwrap();
        registered.retain(|adapter| adapter.strong_count() != 0);
        registered.push(Arc::downgrade(&adapter));
        adapter
    }

    fn close_editor_scalar_gestures(&self) {
        let adapters = {
            let mut registered = self.scalar_adapters.lock().unwrap();
            registered.retain(|adapter| adapter.strong_count() != 0);
            registered
                .iter()
                .filter_map(Weak::upgrade)
                .collect::<Vec<_>>()
        };
        for adapter in adapters {
            if let Ok(mut scalar) = adapter.lock() {
                let _ = scalar.close_without_writeback();
            }
        }
    }

    fn editor_channel(&self) -> HostGestureChannel {
        HostGestureChannel {
            control: self.control.clone(),
            component_handler: self.component_handler.clone(),
            structural: self.structural.clone(),
            param_revisions: self.param_revisions.clone(),
            host_values: self.host_values.clone(),
            host_write_sequences: self.host_write_sequences.clone(),
            host_write_active: self.host_write_active.clone(),
            editor_echo_values: self.editor_echo_values.clone(),
            editor_echo_sequences: self.editor_echo_sequences.clone(),
            editor_echo_generations: self.editor_echo_generations.clone(),
            editor_echo_write_sequences: self.editor_echo_write_sequences.clone(),
            editor_gesture_generations: self.editor_gesture_generations.clone(),
            editor_gestures_active: self.editor_gestures_active.clone(),
            editor_gesture_baselines: self.editor_gesture_baselines.clone(),
            editor_gesture_end_generations: self.editor_gesture_end_generations.clone(),
            editor_gesture_end_process_blocks: self.editor_gesture_end_process_blocks.clone(),
            editor_gesture_end_milliseconds: self.editor_gesture_end_milliseconds.clone(),
            editor_gesture_end_processing_epochs: self.editor_gesture_end_processing_epochs.clone(),
            editor_gesture_host_invalidations: self.editor_gesture_host_invalidations.clone(),
            process_block_counter: self.process_block_counter.clone(),
            processing_epoch: self.processing_epoch.clone(),
        }
    }

    fn tracked_editor_echo_sequence(&self, index: usize, value: f64) -> Option<u64> {
        if index >= PARAM_COUNT {
            return None;
        }
        let active = self.editor_gestures_active[index].load(SeqCst) != 0;
        let generation = self.editor_gesture_generations[index].load(SeqCst);
        let just_ended = generation != 0
            && self.editor_gesture_end_generations[index].load(SeqCst) == generation;
        if !active && !just_ended {
            return None;
        }
        let newest_before = self.editor_echo_write_sequences[index].load(SeqCst);
        if newest_before == 0 {
            return None;
        }
        let bits = value.to_bits();
        let gesture_generation = self.editor_gesture_generations[index].load(SeqCst);
        let matched = (0..TRACKED_EDITOR_ECHOES)
            .filter_map(|slot| {
                let sequence = self.editor_echo_sequences[index][slot].load(SeqCst);
                // The newest perform notification may still be in flight when
                // a host immediately reopens the same control. That exception
                // is valid only for the cleanly ended immediately preceding
                // generation inside the same few-process-callback lifecycle
                // window; ordinary prior history cannot masquerade as input.
                let echo_generation = self.editor_echo_generations[index][slot].load(SeqCst);
                let current_generation = echo_generation == gesture_generation;
                let end_block = self.editor_gesture_end_process_blocks[index].load(SeqCst);
                let previous_inflight = sequence == newest_before
                    && echo_generation != 0
                    && echo_generation + 1 == gesture_generation
                    && self.editor_gesture_end_generations[index].load(SeqCst) == echo_generation
                    && self
                        .process_block_counter
                        .load(SeqCst)
                        .saturating_sub(end_block)
                        <= EDITOR_LIFECYCLE_PROCESS_BLOCKS;
                (sequence != 0
                    && sequence <= newest_before
                    && newest_before - sequence < TRACKED_EDITOR_ECHOES as u64
                    && (current_generation || previous_inflight)
                    && self.editor_echo_values[index][slot].load(SeqCst) == bits)
                    .then_some(sequence)
            })
            .max();
        // Once the gesture closes, only its latest perform notification can be
        // attributed to host lifecycle latency. Repeating an earlier ring value
        // is indistinguishable from deliberate host automation and remains
        // authoritative, while the final in-flight perform echo cannot reopen
        // the just-ended gesture or close the baseline-restoration window.
        if matched.is_some_and(|sequence| active || sequence == newest_before)
            && self.editor_echo_write_sequences[index].load(SeqCst) == newest_before
        {
            matched
        } else {
            None
        }
    }

    #[cfg(test)]
    fn is_tracked_editor_echo(&self, index: usize, value: f64) -> bool {
        self.tracked_editor_echo_sequence(index, value).is_some()
    }

    fn editor_lifecycle_synchronization(&self, index: usize) -> bool {
        let generation = self.editor_gesture_generations[index].load(SeqCst);
        if generation == 0 || self.editor_gesture_end_generations[index].load(SeqCst) != generation
        {
            return false;
        }
        // Only live processing in the same activation epoch can demonstrate
        // endEdit synchronization. A stopped flush, or the first block after a
        // restart, cannot be distinguished from undo/reset input and therefore
        // remains authoritative even when the process counter has not advanced.
        let end_epoch = self.editor_gesture_end_processing_epochs[index].load(SeqCst);
        if end_epoch == 0
            || !self.processing.load(SeqCst)
            || self.processing_epoch.load(SeqCst) != end_epoch
        {
            return false;
        }
        // The process-block half expires even when offline or realtime
        // processing races ahead faster than wall time; the wall-time half
        // expires input if a host stalls processing inside one activation
        // epoch. Both bounds are deliberate: outside either one, the baseline
        // is ordinary authoritative host input again.
        let end_block = self.editor_gesture_end_process_blocks[index].load(SeqCst);
        if self
            .process_block_counter
            .load(SeqCst)
            .saturating_sub(end_block)
            > EDITOR_LIFECYCLE_PROCESS_BLOCKS
        {
            return false;
        }
        let end_milliseconds = self.editor_gesture_end_milliseconds[index].load(SeqCst);
        monotonic_milliseconds().saturating_sub(end_milliseconds) <= EDITOR_LIFECYCLE_MILLISECONDS
    }

    fn consume_editor_lifecycle_baseline_echo(&self, index: usize, value: f64) -> bool {
        index < 7
            && self.editor_gesture_baselines[index].load(SeqCst) == value.to_bits()
            && self.editor_lifecycle_synchronization(index)
    }

    fn begin_host_value_write(&self, index: usize, value: f64) {
        if index < 7 {
            // A remaining accepted host write ends the narrow window in which a
            // host's end-of-gesture baseline restoration can be treated as a
            // lifecycle echo. Remember the invalidation across endEdit so a
            // later authoritative return to the original baseline cannot be
            // misclassified as that restoration.
            let generation = self.editor_gesture_generations[index].load(SeqCst);
            if generation != 0 {
                self.editor_gesture_host_invalidations[index].store(generation, SeqCst);
            }
            self.editor_gesture_end_generations[index].store(0, SeqCst);
        }
        self.host_write_active[index].fetch_add(1, SeqCst);
        self.host_write_sequences[index].fetch_add(1, SeqCst);
        self.host_values[index].store(value.to_bits(), SeqCst);
    }

    fn end_host_value_write(&self, index: usize) {
        self.param_revisions[index].fetch_add(1, SeqCst);
        self.host_write_sequences[index].fetch_add(1, SeqCst);
        self.host_write_active[index].fetch_sub(1, SeqCst);
    }

    fn filter_editor_echoes(
        &self,
        automation: &mut AutomationBlock,
        _params: &[AtomicU64; PARAM_COUNT],
    ) {
        // Echo suppression applies only to editor-backed scalar parameters.
        // Performance/program commands are momentary even when their value is
        // unchanged (for example a zero-valued panic), so their queues must
        // always reach the shared runtime.
        for index in 0..7 {
            let count = automation.count[index];
            if count == 0 {
                continue;
            }
            let points = &automation.points[index][..count];
            let baseline_bits = self.editor_gesture_baselines[index].load(SeqCst);
            let in_lifecycle_process_window = self.editor_lifecycle_synchronization(index);
            // REAPER can restore the gesture baseline immediately around
            // endEdit as a zero-frame point or a constant full-block ramp. The
            // shape must start at sample zero and consist only of that exact
            // baseline; a single nonzero-offset point is sample-accurate host
            // automation, not lifecycle synchronization. The epoch, process
            // callback and wall-clock bounds above prevent this narrow ambiguity
            // from persisting into later undo/reset writes or across a restart.
            let lifecycle_baseline_queue = in_lifecycle_process_window
                && points[0].0 == 0
                && points
                    .iter()
                    .all(|(_, value)| value.to_bits() == baseline_bits);
            if lifecycle_baseline_queue {
                automation.count[index] = 0;
                continue;
            }
            if count > 1 {
                // A multi-point non-baseline queue carries sample-timed host
                // automation. Even when its values happen to match ordered
                // editor perform notifications, value membership/order cannot
                // prove that it is an echo, so it remains authoritative.
                continue;
            }
            let point = points[0];
            if point.0 == 0 && self.tracked_editor_echo_sequence(index, point.1).is_some() {
                automation.count[index] = 0;
            }
        }
    }

    fn note_host_automation(
        &self,
        automation: &AutomationBlock,
        frames: i32,
        _params: &[AtomicU64; PARAM_COUNT],
    ) {
        let mut mask = 0u32;
        for (index, count) in automation.count.iter().enumerate() {
            if *count > 0 {
                // Echo-only scalar queues were removed before this point. Any
                // remaining queue is an accepted host edit and must invalidate
                // open editor gestures even when its endpoint equals the bank
                // or a recently editor-published value.
                let value = automation.final_value(index, frames);
                mask |= 1 << index;
                self.begin_host_value_write(index, value);
            }
        }
        self.automation_revision_mask.store(mask, SeqCst);
    }

    fn finish_host_automation(&self, automation: &AutomationBlock) {
        let mask = self.automation_revision_mask.load(SeqCst);
        for (index, count) in automation.count.iter().enumerate() {
            if *count > 0 && mask & (1 << index) != 0 {
                self.end_host_value_write(index);
            }
        }
        self.automation_revision_mask.store(0, SeqCst);
    }

    /// Publish a fully prepared generation. Runs off the audio thread with
    /// `control` held; a previously unconsumed prepared generation is dropped
    /// here because it never entered the audio callback. The control-visible
    /// bank changes immediately, while audio adopts the matching render and
    /// bank together at the next block boundary.
    fn publish_generation(&self, control: &mut ControlState, prepared: Box<Generation>) {
        self.exchange.publish(control, prepared);
    }

    /// Reclaim audio-retired states on a control thread. This is the only
    /// place heavyweight render resources are destroyed after a handoff.
    fn reclaim_retired(&self) {
        self.exchange.reclaim_retired();
    }

    /// Apply a prepared state at an audio block boundary through the shared
    /// host-neutral exchange.
    fn apply_published(&self) {
        unsafe { self.exchange.apply_published() };
    }

    /// Begin a host automation gesture for a live host-backed parameter.
    /// Control/UI threads only; the audio callback never uses this path.
    #[allow(dead_code)] // Used by the editor harness now and IPlugView binding next.
    fn host_begin_edit(&self, index: usize) -> tresult {
        self.editor_channel().begin_edit(index)
    }

    /// Perform a host automation gesture and update the controller-visible
    /// value. The local value is intentionally updated even when no host
    /// handler is available; the result distinguishes that missing automation
    /// notification instead of silently claiming it.
    #[allow(dead_code)] // Used by the editor harness now and IPlugView binding next.
    fn host_perform_edit(&self, index: usize, value: f64) -> tresult {
        self.editor_channel().perform_edit(index, value)
    }

    /// Select a factory preset from the plugin editor. The patch swap itself is
    /// internal to this single-component plugin; notify the host once with
    /// kParamValuesChanged instead of emitting performEdit for every affected
    /// parameter. kResultFalse means the local selection succeeded but no host
    /// handler was available for that notification.
    #[allow(dead_code)] // Used by the editor harness now and IPlugView binding next.
    fn host_select_factory_preset(&self, name: &str) -> tresult {
        if !self.select_factory_preset(name) {
            return kInvalidArgument;
        }
        let handler = self.component_handler.lock().unwrap().clone();
        handler.as_ref().map_or(kResultFalse, |handler| unsafe {
            handler.restartComponent(RestartFlags_::kParamValuesChanged)
        })
    }

    #[allow(dead_code)] // Used by the editor harness now and IPlugView binding next.
    fn host_end_edit(&self, index: usize) -> tresult {
        self.editor_channel().end_edit(index)
    }

    /// Queue the latest host program-change value for control-thread
    /// preparation. The audio lane performs only atomic operations here; the
    /// sequence reserves ordering before the worker ever touches shared state.
    fn request_program_change(&self, value: f64) {
        let program = program_index_for_normalized(value);
        let sequence = self.structural.next_sequence();
        self.program_request
            .store(encode_program_request(sequence, program), Release);
    }

    fn stop_program_worker(&self) {
        self.program_shutdown.store(true, SeqCst);
        let mut worker = self
            .program_worker
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        if let Some(worker) = worker.take() {
            let _ = worker.join();
        }
        self.program_request.store(0, Release);
    }

    fn request_live_reset(&self) {
        self.exchange.request_live_reset();
    }
}

impl Drop for Plugin {
    fn drop(&mut self) {
        self.stop_program_worker();
        self.close_editor_scalar_gestures();
    }
}

impl Class for Plugin {
    type Interfaces = (
        IComponent,
        IAudioProcessor,
        IEditController,
        IMidiMapping,
        IRemapParamID,
        IUnitInfo,
        IProcessContextRequirements,
        IPrefetchableSupport,
    );
}

const fn assert_send_sync<T: Send + Sync>() {}
const _: () = assert_send_sync::<Plugin>();

impl IPluginBaseTrait for Plugin {
    unsafe fn initialize(&self, _: *mut FUnknown) -> tresult {
        kResultOk
    }
    unsafe fn terminate(&self) -> tresult {
        self.stop_program_worker();
        self.close_editor_scalar_gestures();
        *self.component_handler.lock().unwrap() = None;
        let _control = self.control.lock();
        self.reclaim_retired();
        self.exchange.drop_published();
        kResultOk
    }
}

impl IMidiMappingTrait for Plugin {
    unsafe fn getMidiControllerAssignment(
        &self,
        bus_index: i32,
        channel: i16,
        controller: CtrlNumber,
        id: *mut ParamID,
    ) -> tresult {
        if bus_index != 0 || !(0..16).contains(&channel) || id.is_null() {
            return kInvalidArgument;
        }
        use ControllerNumbers_::*;
        let parameter = match controller {
            x if x == kCtrlModWheel as i16 => ID_WHEEL,
            x if x == kAfterTouch as i16 => ID_PRESSURE,
            x if x == kPitchBend as i16 => ID_BEND,
            x if x == kCtrlSustainOnOff as i16 => ID_SUSTAIN,
            x if x == kCtrlAllNotesOff as i16 => ID_ALL_NOTES_OFF,
            x if x == kCtrlAllSoundsOff as i16 => ID_PANIC,
            _ => return kResultFalse,
        };
        unsafe { id.write(parameter) };
        kResultOk
    }
}

impl IRemapParamIDTrait for Plugin {
    unsafe fn getCompatibleParamID(
        &self,
        plugin_to_replace_uid: *const TUID,
        old_param_id: ParamID,
        new_param_id: *mut ParamID,
    ) -> tresult {
        if plugin_to_replace_uid.is_null() || new_param_id.is_null() {
            return kInvalidArgument;
        }
        let plugin_to_replace_uid = unsafe { plugin_to_replace_uid.read_unaligned() };
        if plugin_to_replace_uid != CLASS_ID || !PARAM_IDS.contains(&old_param_id) {
            return kResultFalse;
        }
        unsafe { new_param_id.write(old_param_id) };
        kResultTrue
    }
}

struct Factory;

impl Class for Factory {
    type Interfaces = (IPluginFactory3,);
}

impl IPluginFactoryTrait for Factory {
    unsafe fn getFactoryInfo(&self, info: *mut PFactoryInfo) -> tresult {
        if info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(PFactoryInfo {
                vendor: ascii("RizzDAW"),
                url: ascii("https://github.com/mojomast/rizzdaw"),
                email: ascii(""),
                flags: PFactoryInfo_::FactoryFlags_::kUnicode as i32,
            })
        };
        kResultOk
    }

    unsafe fn countClasses(&self) -> i32 {
        1
    }

    unsafe fn getClassInfo(&self, index: i32, info: *mut PClassInfo) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(PClassInfo {
                cid: CLASS_ID,
                cardinality: i32::MAX,
                category: ascii("Audio Module Class"),
                name: ascii("Forge"),
            })
        };
        kResultOk
    }

    unsafe fn createInstance(
        &self,
        cid: FIDString,
        iid: FIDString,
        obj: *mut *mut c_void,
    ) -> tresult {
        if obj.is_null() {
            return kInvalidArgument;
        }
        unsafe { obj.write_unaligned(null_mut()) };
        if cid.is_null() || iid.is_null() {
            return kInvalidArgument;
        }
        let cid = unsafe { cid.cast::<TUID>().read_unaligned() };
        if cid != CLASS_ID {
            return kNoInterface;
        }
        let plugin = ComWrapper::new(Plugin::new());
        let Some(base) = plugin.as_com_ref::<FUnknown>() else {
            return kNoInterface;
        };
        let ptr = base.as_ptr();
        unsafe { ((*(*ptr).vtbl).queryInterface)(ptr, iid.cast(), obj) }
    }
}

impl IPluginFactory2Trait for Factory {
    unsafe fn getClassInfo2(&self, index: i32, info: *mut PClassInfo2) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(PClassInfo2 {
                cid: CLASS_ID,
                cardinality: i32::MAX,
                category: ascii("Audio Module Class"),
                name: ascii("Forge"),
                classFlags: 0,
                subCategories: ascii("Instrument|Synth"),
                vendor: ascii("RizzDAW"),
                version: ascii(env!("CARGO_PKG_VERSION")),
                sdkVersion: ascii("VST 3.8.0"),
            })
        };
        kResultOk
    }
}

impl IPluginFactory3Trait for Factory {
    unsafe fn getClassInfoUnicode(&self, index: i32, info: *mut PClassInfoW) -> tresult {
        if index != 0 || info.is_null() {
            return kInvalidArgument;
        }
        unsafe {
            info.write(PClassInfoW {
                cid: CLASS_ID,
                cardinality: i32::MAX,
                category: ascii("Audio Module Class"),
                name: wide_array("Forge"),
                classFlags: 0,
                subCategories: ascii("Instrument|Synth"),
                vendor: wide_array("RizzDAW"),
                version: wide_array(env!("CARGO_PKG_VERSION")),
                sdkVersion: wide_array("VST 3.8.0"),
            })
        };
        kResultOk
    }

    unsafe fn setHostContext(&self, _: *mut FUnknown) -> tresult {
        // Forge does not need host run-loop or application services at module
        // scope. Accepting the context is explicit rather than an error.
        kResultOk
    }
}

// Stable release identity. Do not regenerate after publishing a build.
const CLASS_ID: TUID = uid(0x52495A5A, 0x464F5247, 0x4553594E, 1);

#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub extern "C" fn ModuleEntry(_: *mut c_void) -> bool {
    true
}

#[cfg(target_os = "linux")]
#[unsafe(no_mangle)]
pub extern "C" fn ModuleExit() -> bool {
    true
}

#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "C" fn InitDll() -> bool {
    true
}

#[cfg(windows)]
#[unsafe(no_mangle)]
pub extern "C" fn ExitDll() -> bool {
    true
}

#[unsafe(no_mangle)]
pub extern "system" fn GetPluginFactory() -> *mut IPluginFactory {
    ComWrapper::new(Factory)
        .to_com_ptr::<IPluginFactory>()
        .map_or(null_mut(), ComPtr::into_raw)
}

#[cfg(test)]
mod tests;
