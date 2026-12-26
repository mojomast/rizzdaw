//! The real-time engine: [`Engine::process_block`] and its variants share
//! one callback path (SPEC §3.5, R-RT-01..04, R-ENG-01..05).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use rizz_core::engine_api::{EngineStatus, MeterFrame, TransportCmd};
use rizz_core::time::TimeMap;
use rizz_core::{DeviceId, Samples, Ticks, TrackId};
use rtrb::{Consumer, Producer, PushError, RingBuffer};

use crate::clock::{Clock, MonotonicClock};
use crate::config::EngineConfig;
use crate::handle::{BlockReceipt, EngineHandle, RetireQueue, next_ticket};
use crate::plan::RenderPlan;
use crate::render::{
    TrackIo, can_install, carry_devices, clear_sources, hand_over, process_graph, render_clips,
};
use crate::rt::LoadMeter;

/// Length of the transport start/stop fade (R-ENG-04).
pub const TRANSPORT_FADE_MS: f64 = 5.0;

/// Live input borrowed by [`Engine::process_block_with_monitor`]. Both methods
/// run on the audio thread: no allocation, blocking, I/O or panics.
pub trait TrackMonitor {
    /// Track and active Forge slot to address for this callback.
    fn target(&self) -> (TrackId, DeviceId);

    /// Add to the rendered score before track delay compensation and inserts.
    /// Each slice spans one graph chunk. `positions` contains source samples
    /// before latency, or -1 off the timeline. `stopped_at` is the transport
    /// position after the chunk, including any return to the stop point.
    /// Return true to keep stopped frames audible, including effect tails.
    fn mix(
        &mut self,
        positions: &[i64],
        stopped_at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) -> bool;
}

/// Errors creating an engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EngineError {
    /// Use PagedRenderer for fallible streamed exports.
    PagedMedia,
    /// Sample rate, block size or a queue capacity is out of range.
    InvalidConfig,
}

impl std::fmt::Display for EngineError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if *self == Self::PagedMedia {
            return f.write_str("paged media requires PagedRenderer");
        }
        write!(f, "invalid engine configuration: {}", EngineConfig::LIMITS)
    }
}

impl std::error::Error for EngineError {}

/// The three ends created with an engine.
pub struct EngineParts {
    /// The audio-thread side; move it into the audio callback.
    pub engine: Engine,
    /// The UI-side handle ([`rizz_core::EngineCommandSink`], status, meters,
    /// scope).
    pub handle: EngineHandle,
    /// Retired plans; give it to a [`crate::Collector`].
    pub retired: RetireQueue,
}

impl std::fmt::Debug for EngineParts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EngineParts").finish_non_exhaustive()
    }
}

/// Transport state (R-ENG-04).
#[derive(Debug, Clone)]
struct Transport {
    seek_serial: u64,
    /// Timeline is advancing (includes the stop fade).
    playing: bool,
    /// Stop fade in progress.
    stopping: bool,
    /// Fade position `0..=fade_len`; gain = `fade_pos / fade_len`.
    fade_pos: u32,
    fade_len: u32,
    position: i64,
    play_start: i64,
    // Musical resume position and original Stop target across a rate switch.
    rate_resume: Option<(Ticks, Ticks)>,
    /// Loop set by `TransportCmd::SetLoop`; overrides the plan's loop until
    /// the next plan install.
    loop_override: Option<(Option<(Ticks, Ticks)>, bool)>,
    /// Resolved loop in samples, if enabled and valid.
    loop_samples: Option<(i64, i64)>,
    // Also holds the last return intent while fading. A fresh Play resolves
    // it on the winning plan; without a seek, Play reverses the fade in place.
    pending_seek: Option<Ticks>,
    pending_play: bool,
    reset_mix: bool,
    pending_loop: Option<(u64, TransportCmd)>,
}

impl Transport {
    fn new(sample_rate: u32) -> Self {
        Self {
            seek_serial: 0,
            playing: false,
            stopping: false,
            fade_pos: 0,
            fade_len: (TRANSPORT_FADE_MS * 1e-3 * f64::from(sample_rate)).round() as u32,
            position: 0,
            play_start: 0,
            rate_resume: None,
            loop_override: None,
            loop_samples: None,
            pending_seek: None,
            pending_play: false,
            reset_mix: false,
            pending_loop: None,
        }
    }

    fn resolve_loop(&mut self, plan: Option<&RenderPlan>) {
        let Some(plan) = plan else {
            self.loop_samples = None;
            return;
        };
        let (range, enabled) = match self.loop_override {
            Some((r, e)) => (
                r.map(|(s, e)| {
                    let tm = plan.time_map();
                    (tm.ticks_to_samples(s).get(), tm.ticks_to_samples(e).get())
                }),
                e,
            ),
            None => plan.loop_samples(),
        };
        self.loop_samples = range.filter(|&(s, e)| enabled && s >= 0 && s < e);
    }

    /// Only the installed winner changes musical time. Queued seeks run
    /// afterwards, against its map, and can still target outside the loop.
    fn install_plan(&mut self, previous: Option<&RenderPlan>, next: &RenderPlan) {
        let old_loop = self.loop_samples;
        self.loop_override = None;
        self.resolve_loop(Some(next));
        let Some(old) = previous.map(RenderPlan::time_map) else {
            return;
        };
        let new = next.time_map();
        if old.tempo() == new.tempo() {
            return;
        }
        // Same engine rate. Preserve rounded tick anchors (notably Seek),
        // but don't quantize the running head to an integer tick.
        let project = |sample| {
            let tick = old.samples_to_ticks(Samples(sample));
            if old.ticks_to_samples(tick).get() == sample {
                new.ticks_to_samples(tick).get()
            } else {
                (sample as f64 * old.tempo().get() / new.tempo().get()).round() as i64
            }
        };
        let same_loop = old_loop
            .zip(self.loop_samples)
            .filter(|&((s, e), range)| (project(s), project(e)) == range);
        let remap = |sample| {
            let mapped = project(sample);
            // Rounding the final frame up to the exclusive end would lose
            // the loop. Only constrain positions already inside this loop.
            if let Some(((s, e), (start, end))) = same_loop
                && (s..e).contains(&sample)
            {
                return mapped.max(start).min(end - 1);
            }
            mapped
        };
        self.position = remap(self.position);
        self.play_start = remap(self.play_start);
    }

    fn seek_samples(&mut self, s: i64) {
        self.seek_serial = self.seek_serial.wrapping_add(1);
        self.reset_mix = true;
        self.position = s.max(0);
        if self.playing {
            // A seek while playing moves the return point of Stop as well.
            self.play_start = self.position;
        }
    }

    fn resume_pending(&mut self, plan: &RenderPlan, installed: u64) {
        if let Some((order, cmd)) = self.pending_loop.take() {
            self.apply(order, cmd, Some(plan), installed);
        }
        if let Some(t) = self.pending_seek.take() {
            self.seek_samples(plan.time_map().ticks_to_samples(t).get());
        }
        if std::mem::take(&mut self.pending_play) {
            self.apply(installed, TransportCmd::Play, Some(plan), installed);
        }
    }

    fn start_position(&mut self, plan: Option<&RenderPlan>, position: i64) -> i64 {
        if let Some((cursor, start)) = self.rate_resume.take()
            && let Some(map) = plan.map(RenderPlan::time_map)
            && map.ticks_to_samples(cursor).get() == position
        {
            return map.ticks_to_samples(start).get();
        }
        position
    }

    /// Commands for a blocked plan stay in musical time. Do not leave them
    /// in the queue: Stop must still reach the audible graph under pressure.
    fn apply(&mut self, order: u64, cmd: TransportCmd, plan: Option<&RenderPlan>, installed: u64) {
        match cmd {
            TransportCmd::Play if plan.is_none() => self.pending_play = true,
            TransportCmd::Play => {
                if !self.playing {
                    self.playing = true;
                    self.stopping = false;
                    self.play_start = self.start_position(plan, self.position);
                    self.fade_pos = 0;
                } else if self.stopping {
                    self.stopping = false;
                }
            }
            TransportCmd::Stop => {
                // A prepared resume can be cancelled before its first block.
                // In that case the replacement never saw its Seek + Play.
                if let Some((_, start)) = self.rate_resume.take() {
                    self.seek_tick(start, plan);
                }
                self.pending_play = false;
                if self.playing && !self.stopping {
                    if self.fade_len == 0 || self.fade_pos == 0 {
                        self.halt();
                    } else {
                        self.stopping = true;
                    }
                }
            }
            TransportCmd::Seek(t) => {
                self.rate_resume = self.rate_resume.filter(|&(cursor, _)| cursor == t);
                self.seek_tick(t, plan);
            }
            // Loop overrides expire at the next successful install, even
            // if both queues drain in one block or retirement stalls.
            TransportCmd::SetLoop(..) if order < installed => {}
            TransportCmd::SetLoop(..) if plan.is_none() => {
                self.pending_loop = Some((order, cmd));
            }
            TransportCmd::SetLoop(range, enabled) => {
                self.loop_override = Some((range, enabled));
                self.resolve_loop(plan);
            }
        }
    }

    fn seek_tick(&mut self, tick: Ticks, plan: Option<&RenderPlan>) {
        match plan {
            Some(p) => self.seek_samples(p.time_map().ticks_to_samples(tick).get()),
            None => self.pending_seek = Some(tick),
        }
    }

    fn halt(&mut self) {
        self.seek_serial = self.seek_serial.wrapping_add(1);
        self.reset_mix = true;
        self.playing = false;
        self.stopping = false;
        self.fade_pos = 0;
        self.position = self.play_start;
    }

    /// Frames until the next timeline discontinuity. Native plugins require
    /// a fresh process context at the first frame after each jump.
    fn contiguous(&self, mut len: usize) -> usize {
        if self.playing {
            if let Some((_, end)) = self.loop_samples.filter(|&(_, end)| self.position < end) {
                len = len.min(usize::try_from(end - self.position).unwrap_or(usize::MAX));
            }
            if self.stopping {
                len = len.min(self.fade_pos as usize);
            }
        }
        len
    }

    /// Renders clip sources for `n` frames, splitting at the loop end and at
    /// the end of a stop fade, and fills `tgain` with the fade gain.
    fn run(
        &mut self,
        plan: &RenderPlan,
        rt: &mut crate::plan::RtState,
        n: usize,
        tgain: &mut [f32],
        positions: &mut [i64],
    ) {
        let mut off = 0;
        while off < n {
            if !self.playing {
                tgain[off..n].fill(0.0);
                break;
            }
            let len = self.contiguous(n - off);
            let ahead = self.loop_samples.filter(|&(_, end)| self.position < end);
            // MAX is the exclusive timeline limit, not a sample to repeat.
            // Past it the cleared sources stay silent, but output, fades and
            // device tails still advance. len is bounded by cfg.max_block.
            let end = self.position.saturating_add(len as i64);
            // Capture the actual source range even for plans that don't
            // need an internal rt.positions buffer. MAX stays exclusive.
            let segment = self.position..end;
            if let Some(dst) = positions.get_mut(off..) {
                for (slot, sample) in dst.iter_mut().zip(segment.clone()) {
                    *slot = sample;
                }
            }
            render_clips(plan, rt, off, segment);
            for g in &mut tgain[off..off + len] {
                if self.stopping {
                    self.fade_pos = self.fade_pos.saturating_sub(1);
                } else if self.fade_pos < self.fade_len {
                    self.fade_pos += 1;
                }
                *g = if self.fade_len == 0 {
                    1.0
                } else {
                    self.fade_pos as f32 / self.fade_len as f32
                };
            }
            self.position = end;
            off += len;
            if let Some((ls, le)) = ahead
                && end == le
            {
                self.position = ls;
            }
            if self.stopping && self.fade_pos == 0 {
                // Commit on the last fade frame, before monitor and stream
                // bookkeeping. Retain the tick for a possibly blocked winner.
                if let Some(t) = self.pending_seek {
                    self.play_start = plan.time_map().ticks_to_samples(t).get().max(0);
                }
                self.halt();
            }
        }
    }
}

/// The audio-thread side of the engine.
///
/// Create with [`Engine::create`]; move into the audio callback (or a
/// [`crate::NullAudioIo`] / [`crate::OfflineRenderer`]) and call
/// [`Engine::process_block`] once per callback.
pub struct Engine {
    prepared: crate::prepared::Receiver,
    cfg: EngineConfig,
    plans: Consumer<Arc<RenderPlan>>,
    cmds: Consumer<(u64, TransportCmd)>,
    // Count the same successful submissions as EngineHandle. Compilation
    // generations need not reflect submission order.
    consumed: u64,
    staged_order: u64,
    installed: u64,
    // Plan identity at block completion, independent of transport ordering.
    receipt: Arc<BlockReceipt>,
    command_ticket: u64,
    retire: Producer<Arc<RenderPlan>>,
    meters: Producer<MeterFrame>,
    scope: Producer<f32>,
    status: Arc<EngineStatus>,
    clock: Box<dyn Clock>,
    active: Option<Arc<RenderPlan>>,
    /// Newest claimed candidate. Retained across retirement backpressure;
    /// never rendered until its pre-links are complete.
    staged: Option<Arc<RenderPlan>>,
    /// Retired plan that did not fit into the retire queue (R-RT-02).
    holding: Option<Arc<RenderPlan>>,
    transport: Transport,
    load: LoadMeter,
    tgain: Box<[f32]>,
    faulted: bool,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("cfg", &self.cfg)
            .field("active", &self.active.as_ref().map(|p| p.generation()))
            .field("staged", &self.staged.as_ref().map(|p| p.generation()))
            .field("holding", &self.holding.as_ref().map(|p| p.generation()))
            .field("transport", &self.transport)
            .field("faulted", &self.faulted)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// Creates an engine with the real monotonic clock.
    ///
    /// # Errors
    /// [`EngineError::InvalidConfig`].
    pub fn create(cfg: EngineConfig) -> Result<EngineParts, EngineError> {
        Self::with_clock(cfg, Box::new(MonotonicClock::new()))
    }

    /// Creates an engine with an injected clock (R-RT-04 tests).
    ///
    /// # Errors
    /// [`EngineError::InvalidConfig`].
    pub fn with_clock(
        cfg: EngineConfig,
        clock: Box<dyn Clock>,
    ) -> Result<EngineParts, EngineError> {
        if !cfg.is_valid() {
            return Err(EngineError::InvalidConfig);
        }
        let (plan_tx, plan_rx) = RingBuffer::new(cfg.plan_queue_capacity);
        let (prepared_tx, prepared) = crate::prepared::channel(cfg);
        let (cmd_tx, cmd_rx) = RingBuffer::new(cfg.command_queue_capacity);
        let (retire_tx, retire_rx) = RingBuffer::new(cfg.retire_queue_capacity);
        let (meter_tx, meter_rx) = RingBuffer::new(cfg.meter_queue_capacity);
        let (scope_tx, scope_rx) = RingBuffer::new(cfg.scope_queue_capacity);
        let status = Arc::new(EngineStatus::new());
        let receipt = Arc::new(BlockReceipt::default());
        status.set_stream_format(cfg.sample_rate, cfg.max_block as u32);
        let engine = Self {
            prepared,
            cfg,
            plans: plan_rx,
            cmds: cmd_rx,
            consumed: 0,
            staged_order: 0,
            installed: 0,
            receipt: Arc::clone(&receipt),
            command_ticket: 1,
            retire: retire_tx,
            meters: meter_tx,
            scope: scope_tx,
            status: Arc::clone(&status),
            clock,
            active: None,
            staged: None,
            holding: None,
            transport: Transport::new(cfg.sample_rate),
            load: LoadMeter::new(),
            tgain: vec![0.0; cfg.max_block].into_boxed_slice(),
            faulted: false,
        };
        Ok(EngineParts {
            engine,
            handle: EngineHandle::new(
                prepared_tx,
                plan_tx,
                cmd_tx,
                status,
                meter_rx,
                scope_rx,
                receipt,
            ),
            retired: RetireQueue::new(retire_rx),
        })
    }

    /// Engine configuration.
    #[must_use]
    pub fn config(&self) -> EngineConfig {
        self.cfg
    }

    /// Shared status block.
    #[must_use]
    pub fn status(&self) -> &Arc<EngineStatus> {
        &self.status
    }

    /// The installed plan, if any (inspection; do not keep clones on the
    /// audio thread).
    #[must_use]
    pub fn active_plan(&self) -> Option<&Arc<RenderPlan>> {
        self.active.as_ref()
    }

    /// Whether a retired plan is waiting in the local holding slot (R-RT-02).
    #[must_use]
    pub fn has_held_plan(&self) -> bool {
        self.holding.is_some()
    }

    /// Whether the engine is in silence-and-reset after a panic (§8).
    #[must_use]
    pub fn is_faulted(&self) -> bool {
        self.faulted
    }

    /// Whether the transport is playing (including a stop fade).
    #[must_use]
    pub fn is_playing(&self) -> bool {
        self.transport.playing
    }

    /// Compare across a callback to detect drained transport commands, even
    /// a stopped seek or a Play/Stop pair that advances no timeline frames.
    /// Only meaningful on the same engine; this is a wrapping identity.
    #[must_use]
    pub fn transport_revision(&self) -> u64 {
        self.command_ticket
    }

    /// A drained Play or Seek still awaits application. The previous graph
    /// can be playing (including a stop fade) or stopped in the meantime.
    #[must_use]
    pub fn has_deferred_transport(&self) -> bool {
        self.transport.pending_play || self.transport.pending_seek.is_some()
    }

    /// Playhead in samples.
    #[must_use]
    pub fn position_samples(&self) -> i64 {
        self.transport.position
    }

    /// Consume the retired driver on the control thread, after the old
    /// stream has stopped. Include commands accepted since its last callback
    /// and those deferred behind a plan swap. A loop override expires when
    /// the replacement plan is installed.
    #[must_use]
    pub fn into_rate_change_transport(mut self, replacement: &mut Engine) -> (Ticks, bool) {
        let t = &self.transport;
        let tick_at = |sample| {
            self.active.as_ref().map_or(Ticks(0), |plan| {
                plan.time_map().samples_to_ticks(Samples(sample))
            })
        };
        let mut seek = t.pending_seek;
        // The automatic Seek + Play may still be queued on an intermediate
        // driver. Only that first matching Seek can reuse the old Stop point.
        let mut inherited = t
            .rate_resume
            .filter(|&(cursor, _)| seek.is_none_or(|tick| tick == cursor));
        let mut playing = t.pending_play || (t.playing && !t.stopping);
        for _ in 0..self.cmds.slots() {
            let Ok((_, cmd)) = self.cmds.pop() else { break };
            match cmd {
                TransportCmd::Play => playing = true,
                TransportCmd::Stop => {
                    if let Some((_, start)) = inherited.take() {
                        seek = Some(start);
                    }
                    playing = false;
                }
                TransportCmd::Seek(tick) => {
                    inherited = inherited.filter(|&(cursor, _)| seek.is_none() && tick == cursor);
                    seek = Some(tick);
                }
                TransportCmd::SetLoop(..) => {}
            }
        }
        // Stop returns to play_start after its fade. A later Play cancels
        // that fade; Seek while rolling also moves the return point.
        let sample = if t.playing && !playing {
            t.play_start
        } else {
            t.position
        };
        let cursor = seek.unwrap_or_else(|| tick_at(sample));
        let resume = playing && !self.faulted;
        if resume && t.playing && seek.is_none() {
            replacement.transport.rate_resume = Some((cursor, tick_at(t.play_start)));
        } else if !self.faulted && (resume || seek.is_none()) {
            // Also covers replacement while the UI still owns the resume pair.
            replacement.transport.rate_resume = inherited;
        }
        (cursor, resume)
    }

    /// Driver stream reconfiguration, including a same-rate device change.
    pub fn invalidate_playback(&mut self) {
        self.prepared.invalidate();
    }

    /// Driver helper: sets the playhead in samples (not while the audio
    /// thread runs elsewhere; the engine is `&mut`).
    pub fn set_position_samples(&mut self, pos: i64) {
        self.prepared.invalidate();
        // Direct driver seeks bypass the handle's transport queue.
        self.receipt.invalidate_rolling();
        // Retirement backpressure can retain the return tick even after halt.
        // A later driver seek supersedes it before the next plan can install.
        self.transport.pending_seek = None;
        self.transport.seek_samples(pos);
    }

    /// Driver helper for offline rendering: starts playback from the current
    /// position **without** the start fade, so the very first sample is at
    /// full gain (R-ENG-06; the fade exists to avoid clicks in live play).
    pub fn start_without_fade(&mut self) {
        self.prepared.invalidate();
        if self.transport.stopping {
            self.transport.pending_seek = None;
        }
        self.transport.playing = true;
        self.transport.stopping = false;
        self.transport.play_start = self.transport.position;
        self.transport.fade_pos = self.transport.fade_len;
    }

    /// Counts an xrun reported by the audio driver (R-RT-04).
    pub fn report_xrun(&self) {
        self.status.add_xrun();
    }

    /// The real-time callback (§3.5, R-RT-01): renders `frames`
    /// frames into the planar channels `out` (channel 0 = left, 1 = right,
    /// others silent; a single channel receives the mono sum). Capped to the
    /// shortest channel, or zero frames when no output channel is supplied.
    ///
    /// No allocation, locks, blocking, logging, or plan drops on the RT path.
    /// Without an installed plan it writes silence and advances nothing
    /// (R-RT-03). A host panic switches to silence-and-reset (§8); that last
    /// resort cannot make the panic machinery or its hook RT-safe.
    pub fn process_block(&mut self, out: &mut [&mut [f32]], frames: usize) {
        self.process_callback(out, frames, &mut [], &mut [], None, None);
    }

    /// Like [`Self::process_block`], borrowing a live source for this call only.
    /// Returns true if the callback completed and invoked [`TrackMonitor::mix`]
    /// on the matching active Forge slot, independent of mute or tail activity.
    pub fn process_block_with_monitor(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        source: &mut dyn TrackMonitor,
    ) -> bool {
        self.process_callback(out, frames, &mut [], &mut [], Some(source), None)
    }

    /// Like [`Self::process_block`], also reporting each frame's source
    /// timeline sample before device latency, including start and stop fades.
    /// The entire scratch slice is overwritten: stopped, faulted and otherwise
    /// unrendered slots receive `-1`. Short scratch captures just the prefix
    /// without limiting audio processing.
    pub fn process_block_with_positions(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        positions: &mut [i64],
    ) {
        self.process_callback(out, frames, &mut [], positions, None, None);
    }

    /// The optional offline tap borrows its destination for this call only.
    pub(crate) fn process_with_tap(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        mut tap: Option<(TrackId, &mut [[f32; 2]])>,
    ) {
        self.process_with_taps(out, frames, tap.as_mut_slice(), None);
    }

    pub(crate) fn process_with_taps(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        taps: &mut [(TrackId, &mut [[f32; 2]])],
        measurement: Option<&mut crate::offline::MasterWindow>,
    ) {
        self.process_callback(out, frames, taps, &mut [], None, measurement);
    }

    fn process_callback(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        taps: &mut [(TrackId, &mut [[f32; 2]])],
        positions: &mut [i64],
        source: Option<&mut dyn TrackMonitor>,
        measurement: Option<&mut crate::offline::MasterWindow>,
    ) -> bool {
        let t0 = self.clock.now();
        positions.fill(-1);
        let frames = frames.min(out.iter().map(|c| c.len()).min().unwrap_or(0));
        let result = catch_unwind(AssertUnwindSafe(|| {
            self.process_inner(out, frames, taps, positions, source, measurement)
        }));
        let routed = match result {
            Ok(routed) => routed,
            Err(payload) => {
                // Do not deallocate the payload on the audio thread.
                std::mem::forget(payload);
                self.enter_fault();
                silence(out, frames);
                positions.fill(-1);
                false
            }
        };
        self.status.set_playing(self.transport.playing);
        self.status.set_position_samples(self.transport.position);
        self.status.set_stream_format(
            self.cfg.sample_rate,
            u32::try_from(frames).unwrap_or(u32::MAX),
        );
        if frames > 0 {
            let elapsed = self.clock.now().saturating_sub(t0).as_secs_f64();
            let block_s = frames as f64 / f64::from(self.cfg.sample_rate);
            let load = elapsed / block_s * 100.0;
            let (avg, max) = self.load.record(load, block_s);
            self.status.set_callback_load(avg, max);
            if load > 100.0 {
                self.status.add_xrun();
            }
        }
        // Both ordinary and prepared swaps have resolved. A fault can leave
        // a failed graph in active while the retirement slot is occupied.
        let generation = self
            .active
            .as_deref()
            .filter(|_| !self.faulted)
            .map_or(0, RenderPlan::generation);
        // A deferred seek can be popped before its plan is installable.
        // Publish only after the reset has run and playback is moving.
        let rolling = generation != 0
            && frames != 0
            && self.transport.playing
            && !self.transport.stopping
            && !self.transport.reset_mix
            && self.transport.pending_seek.is_none();
        self.receipt
            .publish(generation, if rolling { self.command_ticket } else { 0 });
        routed
    }

    fn enter_fault(&mut self) {
        self.faulted = true;
        self.status.set_fault_reset(true);
        self.transport.halt();
        self.transport.pending_play = false;
        if self.holding.is_none()
            && let Some(p) = self.active.take()
        {
            self.retire_plan(p);
        }
    }

    fn retire_plan(&mut self, p: Arc<RenderPlan>) {
        if let Err(PushError::Full(p)) = self.retire.push(p) {
            // Never drop on the audio thread: hold it (R-RT-02).
            self.holding = Some(p);
            self.status.add_missed_plan();
        }
    }

    /// Fold a bounded snapshot, leaving the audible graph untouched. The
    /// previous *submitted* plan may own processors needed by the next one.
    /// Returns whether the entire snapshot has been resolved. A held old
    /// graph alone does not prevent commands for an already installed plan.
    fn swap_plans(&mut self, count: usize, defer: bool) -> bool {
        if let Some(p) = self.holding.take()
            && let Err(PushError::Full(p)) = self.retire.push(p)
        {
            self.holding = Some(p);
            return count == 0 && self.staged.is_none();
        }
        // A fault with an occupied holding slot left the failed graph here.
        // Never carry its state into a recovery plan.
        if self.faulted
            && let Some(failed) = self.active.take()
        {
            self.retire_plan(failed);
        }
        for _ in 0..count {
            if self.holding.is_some() {
                return false;
            }
            let Ok(next) = self.plans.peek() else { break };
            let claimed = next.config.sample_rate == self.cfg.sample_rate && next.claim();
            if claimed && let Some(prev) = self.staged.as_deref() {
                // SAFETY: both one-shot claims succeeded here, hence distinct
                // cells. Keep the queue and staging slot owning their Arcs for
                // the entire borrow. Only this consumer can remove the head.
                unsafe { carry_devices(prev, prev.rt_mut(), next, next.rt_mut(), false) };
            }
            let Ok(next) = self.plans.pop() else { break };
            self.consumed = self.consumed.wrapping_add(1);
            if claimed {
                self.staged_order = self.consumed;
            }
            if !claimed {
                self.retire_plan(next);
            } else if let Some(skipped) = self.staged.replace(next) {
                self.retire_plan(skipped);
            }
        }
        if !defer && self.holding.is_none() {
            self.install_staged();
        }
        self.staged.is_none()
    }

    fn install_staged(&mut self) {
        let Some(next) = self.staged.as_deref() else {
            return;
        };
        // SAFETY: staged and active were claimed exclusively in swap_plans.
        // Their Arcs remain in separate engine slots until all borrows end.
        let rt = unsafe { next.rt_mut() };
        if !can_install(next, rt, self.active.as_deref()) {
            if let Some(incomplete) = self.staged.take() {
                self.retire_plan(incomplete);
                if self.holding.is_none() {
                    self.status.add_missed_plan();
                }
            }
            return;
        }
        if let Some(old) = self.active.as_deref() {
            // SAFETY: distinct claimed plans, as above. No other RT borrows.
            unsafe { hand_over(old, old.rt_mut(), next, rt) };
        }
        self.transport.install_plan(self.active.as_deref(), next);
        self.installed = self.staged_order;
        std::mem::swap(&mut self.active, &mut self.staged);
        if let Some(old) = self.staged.take() {
            self.retire_plan(old);
        }
        self.faulted = false;
    }

    /// Private worker engine. Install once, replay linearly, and relinquish
    /// exclusive access without ever reopening the plan's one-shot claim.
    pub(crate) fn replay(
        plan: RenderPlan,
        target: i64,
        current: impl Fn() -> bool,
    ) -> Result<Arc<RenderPlan>, crate::SeekError> {
        use crate::SeekError;
        use rizz_core::engine_api::EngineCommandSink;
        let cfg = plan.config();
        let EngineParts {
            mut engine,
            mut handle,
            ..
        } = Self::create(cfg).map_err(|_| SeekError::InvalidPlan)?;
        handle
            .submit_plan(Arc::new(plan))
            .map_err(|_| SeekError::InvalidPlan)?;
        engine.process_block(&mut [], 0);
        engine.transport.loop_samples = None;
        engine.start_without_fade();
        let mut discard = vec![0.; cfg.max_block];
        while engine.position_samples() < target {
            if !current() {
                return Err(SeekError::Stale);
            }
            let before = engine.position_samples();
            let n = (target - before).min(cfg.max_block as i64) as usize;
            engine.process_block(&mut [&mut discard], n);
            if engine.is_faulted() || engine.position_samples() != before + n as i64 {
                return Err(SeekError::InvalidPlan);
            }
        }
        engine.active.take().ok_or(SeekError::InvalidPlan)
    }

    fn install_prepared(&mut self) {
        if self.holding.is_some() {
            return;
        }
        let Some((plan, sample)) = self.prepared.take() else {
            return;
        };
        let Some(sample) = sample else {
            self.retire_plan(plan);
            return;
        };
        // The worker already claimed and primed every device. Neither hand_over
        // nor seek_samples is appropriate: both would destroy replayed history.
        let mut transport = Transport::new(self.cfg.sample_rate);
        transport.install_plan(None, &plan);
        // This is a seek within the same revision, not an ordinary document
        // install. Keep a runtime loop (including an explicit disable) while
        // using the linear prefix that was replayed without any wraps.
        transport.loop_override = self.transport.loop_override;
        transport.resolve_loop(Some(&plan));
        if let Some((order, cmd)) = self.transport.pending_loop.take() {
            transport.apply(order, cmd, Some(&plan), self.installed);
        }
        transport.position = sample;
        transport.play_start = self.transport.start_position(Some(&plan), sample);
        transport.playing = true;
        transport.fade_pos = transport.fade_len;
        self.transport = transport;
        if let Some(old) = self.active.replace(plan) {
            self.retire_plan(old);
        }
        self.faulted = false;
    }

    /// Inspect exactly the readable command prefix that will be drained.
    /// Plans are sampled first: acquiring a later edit must also see any
    /// preceding Stop. Conversely, a command arriving between reads carries
    /// the producer's successful plan count. Extend only through that count,
    /// never to a fresh queue tail (which could follow an unseen Stop).
    fn command_boundary(&mut self, mut plans: usize, commands: usize) -> (usize, bool) {
        let mut stop = self.transport.stopping && !self.transport.pending_play;
        if commands != 0
            && let Ok(chunk) = self.cmds.read_chunk(commands)
        {
            let (a, b) = chunk.as_slices();
            if let Some((order, _)) = b.last().or_else(|| a.last()) {
                let needed = order.wrapping_sub(self.consumed);
                if needed <= self.cfg.plan_queue_capacity as u64 {
                    plans = plans.max(needed as usize);
                }
            }
            for (_, cmd) in a.iter().chain(b).rev() {
                match cmd {
                    TransportCmd::Stop => stop = true,
                    TransportCmd::Play => stop = false,
                    _ => continue,
                }
                break;
            }
        }
        let fading = self.transport.playing && self.transport.fade_pos != 0;
        (
            plans,
            stop && fading && self.active.is_some() && !self.faulted,
        )
    }

    fn apply_boundary(&mut self, prepared: bool, plans: usize, commands: usize) -> (bool, bool) {
        let (plans, defer) = self.command_boundary(plans, commands);
        let ready = self.swap_plans(plans, defer);
        // 2. Stop still reaches the audible graph. Until halt, keep seeks
        // and loop edits in musical time, just like a blocked plan swap.
        let plan = self
            .active
            .as_deref()
            .filter(|_| ready && !defer && !self.faulted);
        if let Some(plan) = plan {
            self.transport.resume_pending(plan, self.installed);
        }
        for _ in 0..commands {
            let Ok((order, cmd)) = self.cmds.pop() else {
                break;
            };
            self.command_ticket = next_ticket(self.command_ticket);
            self.transport.apply(order, cmd, plan, self.installed);
        }
        if prepared && ready {
            self.install_prepared();
        }
        (ready, defer)
    }

    fn process_inner(
        &mut self,
        out: &mut [&mut [f32]],
        frames: usize,
        taps: &mut [(TrackId, &mut [[f32; 2]])],
        positions: &mut [i64],
        source: Option<&mut dyn TrackMonitor>,
        mut measurement: Option<&mut crate::offline::MasterWindow>,
    ) -> bool {
        // 1. Prepared results are cancellable by both ordinary queues.
        let prepared = self.prepared.pending();
        let plans = self.plans.slots();
        let commands = self.cmds.slots();
        let (ready, defer) = self.apply_boundary(prepared, plans, commands);
        // 3. Never-stall fallback (R-RT-03).
        if self.faulted || self.active.is_none() {
            silence(out, frames);
            return false;
        }
        let Self {
            active,
            transport,
            tgain,
            meters,
            scope,
            status,
            ..
        } = self;
        let Some(plan) = active.as_deref() else {
            return false;
        };
        // Resolve once against the actual winner, after both swap paths.
        let mut monitor = source.filter(|_| frames != 0).and_then(|source| {
            let (track, slot) = source.target();
            let index = plan.find_track(track)?;
            let forge = plan.tracks.get(index)?.forge.as_ref()?;
            (forge.id == slot).then_some((index, source))
        });
        let mut routed = false;
        // SAFETY: the active plan was claimed in swap_plans or moved from
        // the consumed private replay engine. No other RT borrow survives.
        let rt = unsafe { plan.rt_mut() };
        if let Some(stream) = &mut rt.stream {
            stream.begin(transport.seek_serial);
        }
        let chunk = plan.config.max_block.min(tgain.len()).max(1);
        let mut off = 0;
        let mut clipped = 0u64;
        while off < frames {
            let n = chunk.min(frames - off);
            let n = if plan.sync_plugins {
                transport.contiguous(n)
            } else {
                n
            };
            let time = rizz_plugin_clap::PluginTransport::new(
                plan.time_map(),
                transport.position,
                transport.playing,
                transport.loop_samples,
            );
            if std::mem::take(&mut transport.reset_mix) {
                rt.history.reset();
                for (t, info) in rt.tracks.iter_mut().zip(&plan.tracks) {
                    if let Some(modulation) = &mut t.modulation {
                        modulation.reset();
                    }
                    t.pdc.reset();
                    t.clip_delay.reset();
                    t.signal_delay.reset();
                    for (device, descriptor) in t.devices.iter_mut().zip(&info.devices) {
                        for binding in &descriptor.modulation {
                            binding.reset_observation();
                        }
                        if let Some(key) = &mut device.key {
                            if let Some(meter) = &descriptor.key_peak {
                                meter.reset();
                            }
                            key.main_delay.reset();
                            key.input.delay.reset();
                            if let Some(p) = &mut device.proc {
                                p.reset_detector();
                            }
                        }
                    }
                    for input in t.inputs.iter_mut().chain(&mut t.side) {
                        input.delay.reset();
                    }
                    if let Some(channel) = &mut t.channel {
                        channel.reset();
                    }
                }
            }
            clear_sources(rt, n);
            let chunk_positions = positions.get_mut(off..).unwrap_or_default();
            transport.run(plan, rt, n, &mut tgain[..n], chunk_positions);
            let io = if let Some((index, source)) = &mut monitor {
                Some(TrackIo::Monitor {
                    index: *index,
                    source: *source,
                    stopped_at: transport.position,
                })
            } else if taps.is_empty() {
                None
            } else {
                Some(TrackIo::Capture(taps, off))
            };
            routed |= process_graph(plan, rt, n, &tgain[..n], meters, time, io);
            let (ml, mr) = (&rt.master.l[..n], &rt.master.r[..n]);
            // Offline only. Never split a processor block to measure a trim:
            // a host or effect may depend on the original block boundaries.
            if let Some(window) = measurement.as_deref_mut() {
                window.observe(off, ml, mr);
            }
            for i in 0..n {
                let l = final_sample(ml[i], &mut clipped);
                let r = final_sample(mr[i], &mut clipped);
                match out.len() {
                    0 => {}
                    1 => out[0][off + i] = 0.5 * (l + r),
                    _ => {
                        out[0][off + i] = l;
                        out[1][off + i] = r;
                    }
                }
                // Full scope queue: drop samples (never block).
                let _ = scope.push(0.5 * (l + r));
            }
            for ch in out.iter_mut().skip(2) {
                ch[off..off + n].fill(0.0);
            }
            off += n;
        }
        if let Some(stream) = &mut rt.stream {
            stream.finish(
                transport.seek_serial,
                transport.position,
                transport.loop_samples,
            );
        }
        if clipped > 0 {
            status.add_master_clips(clipped);
        }
        // Hand over only after the last borrow of the retiring RT state.
        // A held retirement can block a staged or even unread winner, but
        // must not block commands if the current map was already final.
        if defer && !self.transport.playing && (ready || self.holding.is_none()) {
            if ready {
                self.transport.pending_seek = None; // committed at halt
            } else {
                self.install_staged();
            }
            if let Some(plan) = self.active.as_deref() {
                self.transport.resume_pending(plan, self.installed);
            }
        }
        routed
    }
}

/// Final device write: scrub non-finite and hard-clip to [-1, 1]
/// (R-RT-03).
#[inline]
fn final_sample(x: f32, clipped: &mut u64) -> f32 {
    if !x.is_finite() {
        return 0.0;
    }
    if x.abs() > 1.0 {
        *clipped += 1;
        x.clamp(-1.0, 1.0)
    } else {
        x
    }
}

fn silence(out: &mut [&mut [f32]], frames: usize) {
    for ch in out.iter_mut() {
        let n = frames.min(ch.len());
        ch[..n].fill(0.0);
    }
}

#[cfg(test)]
mod monitor_tests;
#[cfg(test)]
mod position_tests;
