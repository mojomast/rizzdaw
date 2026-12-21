//! VST3 checkout: one active IAudioProcessor borrowed from the UI instance.
//! ProcessData and all COM lists are borrowed only for the synchronous process
//! call (Steinberg ivstaudioprocessor.h, ivstparameterchanges.h, ivstevents.h).

use std::cell::Cell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use clack_host::events::spaces::CoreEventSpace;
use rizz_core::plugin_api::{ParamEvent, PluginError, PluginParamChange, PluginProcessor};
use rizz_plugin::layout::{Direction, Disposition, Plan};
use vst3::Steinberg::Vst::Event_::EventTypes_::{kNoteOffEvent, kNoteOnEvent};
use vst3::Steinberg::Vst::{
    AudioBusBuffers, AudioBusBuffers__type0, Event, Event__type0, IAudioProcessor,
    IAudioProcessorTrait, IEventList, IEventListTrait, IParameterChanges, NoteOffEvent,
    NoteOnEvent, ProcessData, ProcessModes_, SymbolicSampleSizes_,
};
use vst3::Steinberg::{kInvalidArgument, kNotImplemented, kResultFalse, kResultOk, tresult};
use vst3::{Class, ComRef, ComWrapper};

use crate::{CHANGE_QUEUE_CAPACITY, InstrumentEvents, PARAM_QUEUE_CAPACITY, PluginTransport};
use params::Changes;

mod params;

#[cfg(test)]
mod tests;

// Covers the engine instrument scheduler's entire event bank (including
// reserved note releases). UI edits have their own additional budget.
const BLOCK_EVENTS: usize = 4096;

struct AudioQueues {
    edits: rtrb::Consumer<(u32, f64)>,
    changes: rtrb::Producer<PluginParamChange>,
}

struct UiQueues {
    edits: rtrb::Producer<(u32, f64)>,
    changes: rtrb::Consumer<PluginParamChange>,
    available: Option<AudioQueues>,
}

/// Non-RT endpoints. Only UI operations and checkout/retirement take the
/// mutex; the processor owns the other SPSC endpoints for its whole lifetime.
pub(crate) struct Controls {
    ids: Vec<u32>,
    ui: Mutex<UiQueues>,
    failed: AtomicBool,
    suspended: AtomicBool,
    invalid_parameters: AtomicBool,
}

impl Controls {
    pub(crate) fn new(ids: &[u32]) -> Arc<Self> {
        let mut ids = ids.to_vec();
        ids.sort_unstable();
        ids.dedup();
        let (edits, from_ui) = rtrb::RingBuffer::new(PARAM_QUEUE_CAPACITY);
        let (to_ui, changes) = rtrb::RingBuffer::new(CHANGE_QUEUE_CAPACITY);
        Arc::new(Self {
            ids,
            ui: Mutex::new(UiQueues {
                edits,
                changes,
                available: Some(AudioQueues {
                    edits: from_ui,
                    changes: to_ui,
                }),
            }),
            failed: AtomicBool::new(false),
            suspended: AtomicBool::new(false),
            invalid_parameters: AtomicBool::new(false),
        })
    }

    fn ui(&self) -> MutexGuard<'_, UiQueues> {
        self.ui.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// VST3 parameters use normalized values throughout, including automation.
    pub(crate) fn set(&self, id: u32, value: f64) -> Result<(), PluginError> {
        self.check_parameters()?;
        if !(0.0..=1.0).contains(&value) || self.ids.binary_search(&id).is_err() {
            return Err(PluginError::Other("Invalid VST3 parameter or value".into()));
        }
        self.ui()
            .edits
            .push((id, value))
            .map_err(|_| PluginError::Other("VST3 parameter queue full".into()))
    }

    pub(crate) fn pending(&self) -> bool {
        self.ui().edits.slots() != PARAM_QUEUE_CAPACITY
    }

    pub(crate) fn take_changes(&self) -> Vec<PluginParamChange> {
        let mut ui = self.ui();
        let n = ui.changes.slots();
        (0..n).filter_map(|_| ui.changes.pop().ok()).collect()
    }

    pub(crate) fn failed(&self) -> bool {
        self.failed.load(Ordering::Acquire)
    }

    pub(super) fn suspend(&self, value: bool) {
        self.suspended.store(value, Ordering::Release);
    }

    pub(super) fn suspended(&self) -> bool {
        self.suspended.load(Ordering::Acquire)
    }

    // The retained editor handler and the checked-out processor share this
    // ID generation. An ordinary restart cannot safely retarget queued edits.
    pub(super) fn invalidate_parameters(&self) {
        self.suspend(true);
        self.invalid_parameters.store(true, Ordering::Release);
    }

    pub(super) fn parameters_valid(&self) -> bool {
        !self.invalid_parameters.load(Ordering::Acquire)
    }

    pub(super) fn check_parameters(&self) -> Result<(), PluginError> {
        if !self.parameters_valid() {
            return Err(PluginError::Unsupported(
                "VST3 parameter IDs changed or unreadable; re-instantiate the plugin".into(),
            ));
        }
        Ok(())
    }
}

struct Notes {
    events: Box<[Cell<Event>]>,
    count: Cell<usize>,
}

impl Notes {
    fn new(instrument: bool) -> ComWrapper<Self> {
        // SAFETY: zero is a valid note-on Event, with no pointer payload.
        let blank = unsafe { std::mem::zeroed::<Event>() };
        ComWrapper::new(Self {
            events: vec![Cell::new(blank); if instrument { BLOCK_EVENTS } else { 0 }]
                .into_boxed_slice(),
            count: Cell::default(),
        })
    }

    fn push(&self, offset: i32, id: i32, channel: i16, pitch: i16, velocity: f32, ppq: f64) {
        let i = self.count.get();
        let Some(slot) = self.events.get(i) else {
            return;
        };
        if !(0..16).contains(&channel)
            || !(0..=127).contains(&pitch)
            || !(0.0..=1.0).contains(&velocity)
        {
            return;
        }
        let (kind, data) = if velocity == 0.0 {
            (
                kNoteOffEvent,
                Event__type0 {
                    noteOff: NoteOffEvent {
                        channel,
                        pitch,
                        velocity,
                        noteId: id,
                        tuning: 0.0,
                    },
                },
            )
        } else {
            (
                kNoteOnEvent,
                Event__type0 {
                    noteOn: NoteOnEvent {
                        channel,
                        pitch,
                        tuning: 0.0,
                        velocity,
                        length: 0,
                        noteId: id,
                    },
                },
            )
        };
        slot.set(Event {
            busIndex: 0,
            sampleOffset: offset,
            ppqPosition: ppq,
            flags: 0,
            r#type: kind as u16,
            __field0: data,
        });
        self.count.set(i + 1);
    }
}

impl Class for Notes {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Notes {
    unsafe fn getEventCount(&self) -> i32 {
        self.count.get() as i32
    }

    unsafe fn getEvent(&self, index: i32, event: *mut Event) -> tresult {
        let i = index as usize;
        if event.is_null() {
            return kInvalidArgument;
        }
        let Some(slot) = self.events.get(i).filter(|_| i < self.count.get()) else {
            return kResultFalse;
        };
        // SAFETY: IEventList::getEvent requires a writable Event reference.
        unsafe { event.write(slot.get()) };
        kResultOk
    }

    unsafe fn addEvent(&self, _: *mut Event) -> tresult {
        kResultFalse // Input list only.
    }
}

/// Each physical bus has a slot. Inactive slots have zero channels in
/// production; the opt-in P2 adapter supplies an array of null pointers.
/// Rebind before each call: native code has mutable access to both tables.
struct Side {
    buses: Vec<AudioBusBuffers>,
    channels: Vec<Vec<*mut f32>>,
    main: bool,
}

impl Side {
    fn new(plan: &Plan<'_>, dir: Direction) -> Self {
        let channels: Vec<_> = plan
            .ports(dir)
            .map(|(_, port, action)| {
                debug_assert!(matches!(
                    action,
                    Disposition::Main | Disposition::Deactivate
                ));
                vec![null_mut(); port.channels as usize]
            })
            .collect();
        Self::from_channels(channels, plan.main(dir).is_some())
    }

    fn production(count: usize, main: bool) -> Self {
        let channels = (0..count)
            .map(|i| {
                if main && i == 0 {
                    vec![null_mut(); 2]
                } else {
                    Vec::new()
                }
            })
            .collect();
        Self::from_channels(channels, main)
    }

    fn from_channels(channels: Vec<Vec<*mut f32>>, main: bool) -> Self {
        let buses = channels
            .iter()
            .map(|c| AudioBusBuffers {
                numChannels: c.len() as i32,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 {
                    channelBuffers32: null_mut(),
                },
            })
            .collect();
        Self {
            buses,
            channels,
            main,
        }
    }

    fn bind(&mut self, samples: &mut [Vec<f32>; 2]) -> *mut AudioBusBuffers {
        for (i, (bus, ptrs)) in self.buses.iter_mut().zip(&mut self.channels).enumerate() {
            bus.numChannels = ptrs.len() as i32;
            if ptrs.is_empty() {
                // CR-006: reset even if native code overwrote an inactive slot.
                bus.__field0.channelBuffers32 = null_mut();
                bus.silenceFlags = 0;
                continue;
            }
            bus.__field0.channelBuffers32 = ptrs.as_mut_ptr();
            if self.main && i == 0 {
                for (channel, buffer) in ptrs.iter_mut().zip(samples.iter_mut()) {
                    *channel = buffer.as_mut_ptr();
                }
                bus.silenceFlags = 0;
            } else {
                // ivstaudioprocessor.h: only inactive sample addresses may
                // be null. The array itself still has numChannels entries.
                ptrs.fill(null_mut());
                bus.silenceFlags = u64::MAX >> (64 - ptrs.len());
            }
        }
        if self.buses.is_empty() {
            null_mut()
        } else {
            self.buses.as_mut_ptr()
        }
    }
}

pub(super) struct Tables {
    inputs: Side,
    outputs: Side,
    block: usize,
}

impl Tables {
    /// Counts include every inactive bus, including instrument inputs.
    pub(super) fn production(counts: [usize; 2], instrument: bool, block: usize) -> Self {
        Self {
            inputs: Side::production(counts[0], !instrument),
            outputs: Side::production(counts[1], true),
            block,
        }
    }

    pub(super) fn counts(&self) -> [usize; 2] {
        [self.inputs.buses.len(), self.outputs.buses.len()]
    }

    pub(super) fn new(plan: &Plan<'_>, block: usize) -> Self {
        Self {
            inputs: Side::new(plan, Direction::Input),
            outputs: Side::new(plan, Direction::Output),
            block,
        }
    }
}

pub(crate) struct VstProcessor {
    processor: *mut IAudioProcessor,
    controls: Arc<Controls>,
    queues: Option<AudioQueues>,
    started: bool,
    instrument: bool,
    tables: Tables,
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
    automation: ComWrapper<Changes>,
    input_values: Vec<(u32, f64)>,
    feedback: ComWrapper<Changes>,
    notes: ComWrapper<Notes>,
}

// SAFETY: checkout gives exclusive processing access until drop. The instance
// keeps the activated processor and module alive. The COM lists (and their
// internal Rc/Cell storage) move together, never escaping a process call or
// shared with the controller, and are accessed on just the processing thread.
unsafe impl Send for VstProcessor {}

impl VstProcessor {
    /// The UI must retain the active component and plugin library, and not
    /// allow another checkout or deactivation, until this processor retires.
    #[cfg(test)]
    pub(super) fn new(
        processor: *mut IAudioProcessor,
        controls: Arc<Controls>,
        tables: Tables,
    ) -> Self {
        Self::with_parameter_values(processor, controls, tables, &[])
    }

    pub(super) fn with_parameter_values(
        processor: *mut IAudioProcessor,
        controls: Arc<Controls>,
        tables: Tables,
        values: &[(u32, f64)],
    ) -> Self {
        let input_values = controls
            .ids
            .iter()
            .map(|&id| {
                let value = values
                    .iter()
                    .find(|&&(value_id, _)| value_id == id)
                    .map_or(f64::NAN, |&(_, value)| value);
                (id, value)
            })
            .collect();
        let max_block = tables.block;
        let instrument = !tables.inputs.main;
        let queues = controls.ui().available.take();
        let [inputs, outputs] = tables.counts();
        let valid = queues.is_some()
            && !processor.is_null()
            && inputs <= rizz_plugin::layout::MAX_PORTS
            && (instrument || inputs != 0)
            && (1..=rizz_plugin::layout::MAX_PORTS).contains(&outputs)
            && (1..=i32::MAX as usize).contains(&max_block);
        controls.failed.store(!valid, Ordering::Release);
        let size = if valid { max_block } else { 0 };
        Self {
            processor,
            queues,
            started: false,
            instrument,
            tables,
            input: std::array::from_fn(|_| vec![0.0; if instrument { 0 } else { size }]),
            output: std::array::from_fn(|_| vec![0.0; size]),
            automation: Changes::new(&controls.ids, BLOCK_EVENTS + PARAM_QUEUE_CAPACITY, false),
            input_values,
            feedback: Changes::new(&controls.ids, CHANGE_QUEUE_CAPACITY, true),
            notes: Notes::new(instrument),
            controls,
        }
    }

    pub(crate) const PRINT_EVENT_LIMIT: usize = BLOCK_EVENTS;

    // VST3 represents an automation jump as the old value followed by the new
    // value at the next sample position. Native parameter events are already
    // steps, so preserve their exact edge instead of turning them into a ramp.
    fn push_step(
        automation: &Changes,
        input_values: &mut [(u32, f64)],
        id: u32,
        at: i32,
        value: f64,
    ) {
        let index = input_values.binary_search_by_key(&id, |&(parameter, _)| parameter);
        if at > 0
            && let Ok(index) = index
            && input_values[index].1.is_finite()
            && input_values[index].1 != value
        {
            automation.push(id, at - 1, input_values[index].1);
        }
        automation.push(id, at, value);
        if let Ok(index) = index {
            input_values[index].1 = value;
        }
    }

    pub(crate) fn play(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        events: &InstrumentEvents,
        time: Option<PluginTransport>,
    ) {
        let frames = l.len().min(r.len());
        self.process_audio(&[], &mut [l, r], frames, &[], Some(events), time);
    }

    pub(crate) fn render(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        events: &[ParamEvent],
        time: Option<PluginTransport>,
    ) {
        self.process_audio(inputs, outputs, frames, events, None, time);
    }

    fn process_audio(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        events: &[ParamEvent],
        timeline: Option<&InstrumentEvents>,
        time: Option<PluginTransport>,
    ) {
        let frames = outputs.iter().map(|b| b.len()).fold(frames, usize::min);
        let mut params = events.iter().take(BLOCK_EVENTS).peekable();
        let mut messages = timeline
            .into_iter()
            .flat_map(InstrumentEvents::iter)
            .take(BLOCK_EVENTS)
            .peekable();
        let mut offset = 0;
        while offset < frames {
            let n = (frames - offset).min(self.output[0].len());
            if n == 0 || self.controls.failed() || self.controls.suspended() {
                for dst in outputs.iter_mut() {
                    dst[offset..frames].fill(0.0);
                }
                break;
            }
            let end = offset + n;
            let block = time.map(|t| t.offset(offset));
            let mut context = block.map(PluginTransport::vst);
            self.automation.reset(n as i32);
            self.feedback.reset(n as i32);
            self.notes.count.set(0);
            // A missing checkout has zero-length output and exits above.
            if self.queues.is_none() {
                break;
            }
            // Don't acknowledge queued edits to save_state until process has
            // actually succeeded. UI steps precede the timeline at offset 0.
            let edits = if offset == 0 {
                let queues = self.queues.as_mut().unwrap();
                let count = queues.edits.slots();
                queues.edits.read_chunk(count).ok()
            } else {
                None
            };
            if let Some(batch) = &edits {
                let (a, b) = batch.as_slices();
                for &(id, value) in a.iter().chain(b) {
                    Self::push_step(&self.automation, &mut self.input_values, id, 0, value);
                }
            }
            while let Some(e) = params.next_if(|e| (e.sample_offset as usize) < end) {
                if let Some(at) = (e.sample_offset as usize).checked_sub(offset) {
                    Self::push_step(
                        &self.automation,
                        &mut self.input_values,
                        e.param_id,
                        at as i32,
                        e.value,
                    );
                }
            }
            while let Some(e) = messages.next_if(|e| (e.header().time() as usize) < end) {
                let Some(at) = (e.header().time() as usize).checked_sub(offset) else {
                    continue;
                };
                let ppq = block.map_or(0.0, |t| t.offset(at).ppq());
                match e.as_core_event() {
                    Some(CoreEventSpace::ParamValue(p)) => {
                        if let Some(id) = p.param_id() {
                            Self::push_step(
                                &self.automation,
                                &mut self.input_values,
                                id.get(),
                                at as i32,
                                p.value(),
                            );
                        }
                    }
                    Some(CoreEventSpace::NoteOn(on)) => {
                        let note = on.as_raw();
                        self.notes.push(
                            at as i32,
                            note.note_id,
                            note.channel,
                            note.key,
                            note.velocity as f32,
                            ppq,
                        );
                    }
                    Some(CoreEventSpace::NoteOff(off)) => {
                        let note = off.as_raw();
                        self.notes
                            .push(at as i32, note.note_id, note.channel, note.key, 0.0, ppq);
                    }
                    _ => {}
                }
            }

            if !self.instrument {
                for (ch, buf) in self.input.iter_mut().enumerate() {
                    match inputs.get(ch).and_then(|src| src.get(offset..end)) {
                        Some(src) => buf[..n].copy_from_slice(src),
                        None => buf[..n].fill(0.0),
                    }
                }
            }
            for dst in &mut self.output {
                dst[..n].fill(0.0);
            }
            let mut data = ProcessData {
                processMode: ProcessModes_::kRealtime as _,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as _,
                numSamples: n as i32,
                numInputs: self.tables.inputs.buses.len() as i32,
                numOutputs: self.tables.outputs.buses.len() as i32,
                inputs: self.tables.inputs.bind(&mut self.input),
                outputs: self.tables.outputs.bind(&mut self.output),
                inputParameterChanges: self
                    .automation
                    .as_com_ref::<IParameterChanges>()
                    .map_or(null_mut(), |p| p.as_ptr()),
                outputParameterChanges: self
                    .feedback
                    .as_com_ref::<IParameterChanges>()
                    .map_or(null_mut(), |p| p.as_ptr()),
                inputEvents: if self.instrument {
                    self.notes
                        .as_com_ref::<IEventList>()
                        .map_or(null_mut(), |p| p.as_ptr())
                } else {
                    null_mut()
                },
                outputEvents: null_mut(),
                processContext: context.as_mut().map_or(null_mut(), std::ptr::from_mut),
            };
            // SAFETY: the checkout retains the active processor, and the
            // buffers, pointers and lists above live for the entire call.
            let ok = unsafe { ComRef::from_raw(self.processor) }.is_some_and(|p| unsafe {
                if !self.started {
                    // Steinberg's base AudioEffect returns kNotImplemented
                    // when there is no processing-state work to do.
                    let result = p.setProcessing(1);
                    self.started = result == kResultOk || result == kNotImplemented;
                }
                // The plugin can invalidate the checkout in setProcessing.
                self.started && !self.controls.suspended() && p.process(&mut data) == kResultOk
            });
            // A synchronous restart notification inside process also invalidates
            // this chunk. Leave the edit batch uncommitted and discard feedback.
            if self.controls.suspended() {
                for dst in outputs.iter_mut() {
                    dst[offset..frames].fill(0.0);
                }
                break;
            }
            if ok {
                if let Some(batch) = edits {
                    batch.commit_all();
                }
                if let Some(queues) = self.queues.as_mut() {
                    self.feedback.publish(&mut queues.changes);
                }
            } else {
                self.controls.failed.store(true, Ordering::Release);
            }
            for (ch, dst) in outputs.iter_mut().enumerate() {
                let dst = &mut dst[offset..end];
                if let Some(src) = self
                    .output
                    .get(ch)
                    .filter(|_| ok && self.tables.outputs.buses[0].silenceFlags & (1 << ch) == 0)
                {
                    dst.copy_from_slice(&src[..n]);
                } else {
                    dst.fill(0.0);
                }
            }
            offset = end;
        }
    }
}

impl PluginProcessor for VstProcessor {
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        events: &[ParamEvent],
    ) {
        self.render(inputs, outputs, frames, events, None);
    }
}

impl Drop for VstProcessor {
    fn drop(&mut self) {
        // SAFETY: checkout extends through retirement, before deactivation.
        if self.started
            && let Some(p) = unsafe { ComRef::from_raw(self.processor) }
        {
            let result = unsafe { p.setProcessing(0) };
            if result != kResultOk && result != kNotImplemented {
                self.controls.failed.store(true, Ordering::Release);
            }
        }
        if let Some(queues) = self.queues.take() {
            self.controls.ui().available = Some(queues);
        }
    }
}
