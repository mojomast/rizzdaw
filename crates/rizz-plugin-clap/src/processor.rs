//! The RT-side half of a CLAP plugin (R-PLUG-02, R-PLUG-03, R-RT-01).
//!
//! All buffers are allocated in [`ClapProcessor::new`] on the main thread:
//! audio channel buffers sized for `max_block`, the clack port descriptors
//! with full capacity, and a bounded input event list. `process` then only
//! copies samples, fills the preallocated event list, and calls the plugin.
//! Plugin output events go to the main thread through a wait-free `rtrb`
//! queue; if it is full they are dropped and counted.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};

use clack_host::events::UnknownEvent;
use clack_host::events::event_types::{NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::io::{InputEventBuffer, OutputEventBuffer, TryPushError};
use clack_host::events::spaces::CoreEventSpace;
use clack_host::prelude::*;
use rizz_core::plugin_api::{ParamEvent, PluginParamChange, PluginProcessor};

use crate::PluginTransport;
use crate::host::{HostFlags, RizzHost};
use crate::instance::ports::Ports;
use rizz_plugin::layout::{Direction, Role};

// Desired key states, not an unbounded MIDI FIFO: even if UI and RT fall out
// of step, losing a release (and hence a stuck note) is impossible.
pub(crate) struct Keyboard(pub [AtomicU8; 128]);

impl Keyboard {
    pub(crate) fn new() -> Self {
        Self(std::array::from_fn(|_| AtomicU8::new(0)))
    }
}

enum Message {
    Parameter(ParamValueEvent),
    On(NoteOnEvent),
    Off(NoteOffEvent),
}

/// Fixed-capacity scratch, populated in sample order by the plan scheduler.
pub struct InstrumentEvents(Vec<Message>);

impl InstrumentEvents {
    /// Borrow the scheduled native events in sample order for other backends.
    pub(crate) fn iter(&self) -> impl Iterator<Item = &UnknownEvent> {
        self.0.iter().map(|event| match event {
            Message::On(e) => e.as_unknown(),
            Message::Off(e) => e.as_unknown(),
            Message::Parameter(e) => e.as_unknown(),
        })
    }

    /// Allocate once at compilation, never in process.
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        Self(Vec::with_capacity(capacity))
    }

    /// Begin a new process block.
    pub fn clear(&mut self) {
        self.0.clear();
    }

    /// Remaining event slots.
    #[must_use]
    pub fn remaining(&self) -> usize {
        self.0.capacity() - self.0.len()
    }

    /// Queue a native note event on channel zero (zero velocity means note-off).
    pub fn note(&mut self, at: u32, id: u32, key: u8, velocity: u8) {
        self.note_channel(at, id, 0, key, velocity);
    }

    /// Queue a native note event on one MIDI channel (zero velocity means note-off).
    /// Channels outside the MIDI1 `0..16` range are invalid and are not queued.
    pub fn note_channel(&mut self, at: u32, id: u32, channel: u8, key: u8, velocity: u8) {
        if self.remaining() == 0 || channel >= 16 {
            return;
        }
        let address = Pckn::new(0u16, u16::from(channel), u16::from(key), id);
        self.0.push(if velocity == 0 {
            Message::Off(NoteOffEvent::new(at, address, 0.0))
        } else {
            Message::On(NoteOnEvent::new(at, address, f64::from(velocity) / 127.))
        });
    }

    /// Queue a global parameter step (plain units).
    pub fn parameter(&mut self, at: u32, id: u32, value: f64) {
        if self.remaining() > 0
            && value.is_finite()
            && let Some(id) = ClapId::from_raw(id)
        {
            self.0.push(Message::Parameter(ParamValueEvent::new(
                at,
                id,
                Pckn::match_all(),
                value,
            )));
        }
    }
}

// Queued UI edits always precede the timeline, even at offset zero.
struct EventList<'a>(&'a [ParamValueEvent], &'a [Message]);

impl InputEventBuffer for EventList<'_> {
    fn len(&self) -> u32 {
        (self.0.len() + self.1.len()) as u32
    }

    fn get(&self, index: u32) -> Option<&UnknownEvent> {
        let i = index as usize;
        if let Some(param) = self.0.get(i) {
            return Some(param.as_unknown());
        }
        Some(match self.1.get(i - self.0.len())? {
            Message::On(e) => e.as_unknown(),
            Message::Off(e) => e.as_unknown(),
            Message::Parameter(e) => e.as_unknown(),
        })
    }
}

/// Maximum number of parameter events delivered per block (host queue plus
/// the block's events). Queued edits carry over; excess caller-supplied
/// block events are dropped and counted.
pub const MAX_EVENTS_PER_BLOCK: usize = 512;

/// Counters shared between the processor and its instance (RT-safe atomics).
#[derive(Debug, Default)]
pub struct ProcessorStats {
    /// Blocks processed.
    pub blocks: AtomicU64,
    /// Blocks where the plugin reported an error (output was silenced).
    pub errors: AtomicU64,
    /// Invalid input events and events dropped because a block had too many.
    pub dropped_input_events: AtomicU64,
    /// Plugin output events dropped because the main-thread queue was full.
    pub dropped_output_events: AtomicU64,
}

/// Forwards plugin output events into the main-thread queue without
/// allocating (implements clack's output event list).
struct RtOutputEvents<'a> {
    to_host: &'a mut rtrb::Producer<PluginParamChange>,
    stats: &'a ProcessorStats,
}

impl OutputEventBuffer for RtOutputEvents<'_> {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if let Some(change) = event_to_change(event)
            && self.to_host.push(change).is_err()
        {
            self.stats
                .dropped_output_events
                .fetch_add(1, Ordering::Relaxed);
        }
        // Always accept: refusing would only make the plugin retry.
        Ok(())
    }
}

/// Maps a plugin output event to a parameter change (RT-safe). Other events
/// (notes, MIDI) are not routed in Phase 1.
pub(crate) fn event_to_change(event: &UnknownEvent) -> Option<PluginParamChange> {
    match event.as_core_event()? {
        CoreEventSpace::ParamValue(e) => e
            .param_id()
            .map(|id| PluginParamChange::Value(id.get(), e.value())),
        CoreEventSpace::ParamGestureBegin(e) => e
            .param_id()
            .map(|id| PluginParamChange::GestureBegin(id.get())),
        CoreEventSpace::ParamGestureEnd(e) => e
            .param_id()
            .map(|id| PluginParamChange::GestureEnd(id.get())),
        _ => None,
    }
}

/// Audio buffers for one side (inputs or outputs): `ports[port][channel]`.
pub(crate) struct PortBuffers {
    ports: Vec<Vec<Vec<f32>>>,
    descriptors: AudioPorts,
    masks: Vec<u64>,
    main: bool,
}

impl PortBuffers {
    pub fn new(layout: &Ports, dir: Direction, max_block: usize) -> Self {
        let side = layout.side(dir);
        let ports: Vec<Vec<Vec<f32>>> = side
            .iter()
            .map(|p| (0..p.channels).map(|_| vec![0.0; max_block]).collect())
            .collect();
        let masks = side
            .iter()
            .map(|p| {
                if p.role != Role::Main && (dir == Direction::Input || layout.disabled()) {
                    u64::MAX >> (64 - p.channels)
                } else {
                    0
                }
            })
            .collect();
        let total: usize = ports.iter().map(Vec::len).sum();
        Self {
            // clack-host 0.2.0's pointer repair after growth uses the
            // wrong end index. Size for ALL channels before first use.
            descriptors: AudioPorts::with_capacity(total, ports.len()),
            ports,
            masks,
            main: side.first().is_some_and(|p| p.role == Role::Main),
        }
    }

    pub fn main(&self) -> Option<&[Vec<f32>]> {
        self.ports.first().filter(|_| self.main).map(Vec::as_slice)
    }

    pub fn output(&mut self, n: usize) -> OutputAudioBuffers<'_> {
        self.prepare(n, &[], 0)
    }

    fn prepare(&mut self, n: usize, inputs: &[&[f32]], offset: usize) -> OutputAudioBuffers<'_> {
        let channels = self.main().map_or(0, <[Vec<f32>]>::len);
        for (ch, buf) in self.ports.iter_mut().flatten().enumerate() {
            if ch < channels
                && let Some(src) = inputs.get(ch)
            {
                buf[..n].copy_from_slice(&src[offset..offset + n]);
            } else {
                buf[..n].fill(0.);
            }
        }
        let mut audio = self
            .descriptors
            .with_output_buffers(self.ports.iter_mut().map(|port| AudioPortBuffer {
                latency: 0,
                channels: AudioPortBufferType::f32_output_only(
                    port.iter_mut().map(|b| &mut b[..n]),
                ),
            }));
        for (buffer, &mask) in audio.as_raw_buffers().iter_mut().zip(&self.masks) {
            buffer.constant_mask = mask;
        }
        audio
    }

    pub fn input(&mut self, n: usize, inputs: &[&[f32]], offset: usize) -> InputAudioBuffers<'_> {
        // The clack input builder sets a bit per PORT, not per channel.
        // Build writable descriptors first; publish only a shared view.
        let raw = self.prepare(n, inputs, offset).into_raw_buffers();
        // SAFETY: each pointer references a distinct initialized n-frame
        // f32 slice in self, borrowed through the returned buffer's lifetime.
        unsafe { InputAudioBuffers::from_raw_buffers(raw, n as u32) }
    }
}

/// RT-side CLAP processor (implements [`PluginProcessor`]).
pub struct ClapProcessor {
    audio: PluginAudioProcessor<RizzHost>,
    flags: Arc<HostFlags>,
    inputs: PortBuffers,
    outputs: PortBuffers,
    events: Vec<ParamValueEvent>,
    from_host: rtrb::Consumer<ParamEvent>,
    to_host: rtrb::Producer<PluginParamChange>,
    stats: Arc<ProcessorStats>,
    max_block: usize,
    steady_time: u64,
}

impl ClapProcessor {
    /// Builds the processor and all its buffers (main thread).
    pub(crate) fn new(
        audio: StoppedPluginAudioProcessor<RizzHost>,
        layout: &Ports,
        flags: Arc<HostFlags>,
        max_block: usize,
        from_host: rtrb::Consumer<ParamEvent>,
        to_host: rtrb::Producer<PluginParamChange>,
        stats: Arc<ProcessorStats>,
    ) -> Self {
        Self {
            audio: audio.into(),
            inputs: PortBuffers::new(layout, Direction::Input, max_block),
            outputs: PortBuffers::new(layout, Direction::Output, max_block),
            flags,
            events: Vec::with_capacity(MAX_EVENTS_PER_BLOCK),
            from_host,
            to_host,
            stats,
            max_block,
            steady_time: 0,
        }
    }

    /// Processes at most `max_block` frames starting at `offset` within the
    /// caller's buffers. `events` are the block events with offsets in
    /// `offset..offset + n`.
    fn process_chunk(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        range: std::ops::Range<usize>,
        events: &[ParamEvent],
        timeline: &[Message],
        time: Option<PluginTransport>,
    ) {
        let (offset, n) = (range.start, range.len());
        let transport = time.map(|t| t.offset(offset).clap());
        // 1. Events: queued host changes (offset 0, first chunk only), then the
        //    block's events for this chunk. Capacity is preallocated.
        self.events.clear();
        // Snapshot once and borrow the FIFO prefix. A pop here would tell
        // the UI the edit was applied *before* the plugin had even seen it.
        let queued = if offset == 0 {
            let n = self.from_host.slots().min(MAX_EVENTS_PER_BLOCK);
            self.from_host.read_chunk(n).ok()
        } else {
            None
        };
        if let Some(chunk) = &queued {
            let (a, b) = chunk.as_slices();
            for &e in a.iter().chain(b) {
                push_event(&mut self.events, &self.stats, 0, e);
            }
        }
        for e in events {
            let at = e.sample_offset as usize;
            if at >= offset && at < offset + n {
                // `at - offset < n <= max_block`, so this fits in u32.
                let local = u32::try_from(at - offset).unwrap_or(0);
                push_event(&mut self.events, &self.stats, local, *e);
            }
        }

        // 2. Render the complete physical layout, or suspend on a rescan.
        let Self {
            audio,
            inputs: in_bufs,
            outputs: out_bufs,
            events: ev_list,
            to_host,
            stats,
            steady_time,
            ..
        } = self;

        let ok = !self.flags.ports_invalid.load(Ordering::Acquire)
            && match audio.ensure_processing_started() {
                Ok(started) => {
                    let input_audio = in_bufs.input(n, inputs, offset);
                    let mut output_audio = out_bufs.output(n);
                    let list = EventList(ev_list, timeline);
                    let input_events = InputEvents::from_buffer(&list);
                    let mut rt_out = RtOutputEvents {
                        to_host,
                        stats: stats.as_ref(),
                    };
                    let mut output_events = OutputEvents::from_buffer(&mut rt_out);
                    started
                        .process(
                            &input_audio,
                            &mut output_audio,
                            &input_events,
                            &mut output_events,
                            Some(*steady_time),
                            transport.as_ref(),
                        )
                        .is_ok()
                }
                Err(_) => false,
            };
        // Release the slots only after a successful call. On failure the
        // uncommitted chunk stays queued for retry or inactive flush.
        if ok && let Some(chunk) = queued {
            chunk.commit_all();
        }
        *steady_time = steady_time.wrapping_add(n as u64);

        // 3. Output audio: main output port channels to the caller.
        let main_out = self.outputs.main();
        for (ch, dst) in outputs.iter_mut().enumerate() {
            let dst = &mut dst[offset..offset + n];
            match main_out.and_then(|p| p.get(ch)) {
                Some(src) if ok => dst.copy_from_slice(&src[..n]),
                _ => dst.fill(0.0),
            }
        }
        if !ok {
            self.stats.errors.fetch_add(1, Ordering::Relaxed);
        }
    }

    pub(crate) fn play(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        events: &InstrumentEvents,
        time: Option<PluginTransport>,
    ) {
        let n = l.len().min(r.len()).min(self.max_block);
        if n > 0 {
            self.process_chunk(&[], &mut [l, r], 0..n, &[], &events.0, time);
            self.stats.blocks.fetch_add(1, Ordering::Relaxed);
        }
    }
}

fn push_event(list: &mut Vec<ParamValueEvent>, stats: &ProcessorStats, at: u32, e: ParamEvent) {
    if list.len() < list.capacity()
        && e.value.is_finite()
        && let Some(id) = ClapId::from_raw(e.param_id)
    {
        list.push(ParamValueEvent::new(at, id, Pckn::match_all(), e.value));
    } else {
        stats.dropped_input_events.fetch_add(1, Ordering::Relaxed);
    }
}

impl PluginProcessor for ClapProcessor {
    /// RT-safe on the host side (R-RT-01): no allocation, locks, or I/O.
    /// Blocks longer than the activation's `max_block` are split into chunks.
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

impl ClapProcessor {
    pub(crate) fn render(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        events: &[ParamEvent],
        time: Option<PluginTransport>,
    ) {
        let frames = inputs
            .iter()
            .map(|b| b.len())
            .chain(outputs.iter().map(|b| b.len()))
            .fold(frames, usize::min);
        let mut offset = 0;
        let mut first = true;
        while offset < frames || first {
            let n = (frames - offset).min(self.max_block);
            if n == 0 {
                break;
            }
            self.process_chunk(inputs, outputs, offset..offset + n, events, &[], time);
            offset += n;
            first = false;
        }
        self.stats.blocks.fetch_add(1, Ordering::Relaxed);
    }
}

impl Drop for ClapProcessor {
    /// Stops processing (CLAP `stop_processing`) on the thread that drops the
    /// processor (the collector thread, never the audio thread, R-RT-02).
    fn drop(&mut self) {
        if self.audio.is_started() {
            let _ = self.audio.stop_processing();
        }
    }
}
