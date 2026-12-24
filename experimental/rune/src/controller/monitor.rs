//! Selected-instrument monitor. The device callback owns the prepared voice;
//! UI publishes by value, then reclaims replaced voices on the document thread.
//! A cancellation counter is independent of both queues: a full queue can
//! never swallow the last key-up and leave a voice sounding indefinitely.
use anyhow::{Result, ensure};
use rizz_core::{DeviceId, TrackId};
use rizz_engine::{Engine, TrackMonitor};
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

pub use rizz_engine::forge_studio::{Event as Input, StudioInstrument as Voice};
pub(super) const BLOCK: usize = rizz_engine::forge_studio::MAX_FRAMES;
const EVENTS: usize = 128;
type Target = (TrackId, DeviceId);
#[cfg(not(feature = "manifold-experimental"))]
type Player = Voice;
#[cfg(feature = "manifold-experimental")]
use super::manifold::voice::Audition;
#[cfg(feature = "manifold-experimental")]
enum Player {
    Forge(Voice),
    Dry(Box<Audition>),
    Grain(
        Box<super::manifold::grain_voice::GrainVoice>,
        Arc<AtomicU64>,
    ),
    GrainPhrase(
        Box<super::manifold::grain_voice::print::PhraseAudition>,
        Arc<AtomicU64>,
        Arc<AtomicBool>,
    ),
}

/// Lock-free meter + completion signal for a single installed phrase audition.
#[cfg(feature = "manifold-experimental")]
pub struct PhraseCue {
    meter: GrainCue,
    done: Arc<AtomicBool>,
}

#[cfg(feature = "manifold-experimental")]
impl PhraseCue {
    pub fn take(&self) -> Option<[f32; 2]> {
        self.meter.take()
    }

    pub fn done(&self) -> bool {
        self.done.load(Ordering::Acquire)
    }
}

/// One reader per installed crop. Both channels come from the same rendered
/// block. A skipped block is expendable; the callback never waits for the UI.
#[cfg(feature = "manifold-experimental")]
pub struct GrainCue(Arc<AtomicU64>);

#[cfg(feature = "manifold-experimental")]
impl GrainCue {
    fn new() -> Self {
        Self(Arc::new(AtomicU64::new(u64::MAX)))
    }

    /// Latest block's absolute stereo peaks after cue gain. `None` means no
    /// new measurement, deliberately distinct from measured digital silence.
    pub fn take(&self) -> Option<[f32; 2]> {
        let pair = self.0.swap(u64::MAX, Ordering::Relaxed);
        (pair != u64::MAX).then(|| {
            [
                f32::from_bits(pair as u32),
                f32::from_bits((pair >> 32) as u32),
            ]
        })
    }
}
#[cfg(feature = "manifold-experimental")]
impl From<Voice> for Player {
    fn from(v: Voice) -> Self {
        Self::Forge(v)
    }
}
#[cfg(feature = "manifold-experimental")]
impl Player {
    fn panic(&mut self) {
        match self {
            Self::Forge(v) => v.panic(),
            Self::Dry(v) => v.panic(),
            Self::Grain(v, meter) => {
                v.panic();
                // A replaced crop may still have a reader and an unread peak.
                meter.store(u64::MAX, Ordering::Relaxed);
            }
            Self::GrainPhrase(v, meter, done) => {
                v.panic();
                meter.store(u64::MAX, Ordering::Relaxed);
                done.store(true, Ordering::Release);
            }
        }
    }
    fn is_idle(&self) -> bool {
        match self {
            Self::Forge(v) => v.is_idle(),
            Self::Dry(v) => v.is_idle(),
            Self::Grain(v, _) => v.idle(),
            Self::GrainPhrase(v, _, _) => v.idle(),
        }
    }
    fn process_following(
        &mut self,
        events: &[Input],
        positions: &[i64],
        stopped_at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) -> Result<(), ()> {
        match self {
            Self::Forge(v) => v
                .process_following(events, positions, stopped_at, left, right)
                .map_err(|_| ()),
            Self::Dry(v) => v.process(events, left, right),
            Self::Grain(v, _) => {
                // The monitor admits only sample-zero inputs on the control
                // side. No second stream, event drain or callback allocation.
                for &event in events {
                    match event {
                        Input::NoteOn {
                            pitch, velocity, ..
                        } if velocity > 0. => v.note_on(pitch, velocity),
                        Input::NoteOff { pitch, .. } | Input::NoteOn { pitch, .. } => {
                            v.note_off(pitch)
                        }
                        Input::Panic { .. } | Input::AllNotesOff { .. } => v.panic(),
                        _ => {}
                    }
                }
                v.render(left, right);
                Ok(())
            }
            Self::GrainPhrase(v, _, done) => {
                for &event in events {
                    if matches!(event, Input::Panic { .. } | Input::AllNotesOff { .. }) {
                        v.panic();
                    }
                }
                v.render(left, right);
                if v.idle() {
                    done.store(true, Ordering::Release);
                }
                Ok(())
            }
        }
    }
}
enum Message {
    Install(Player, Option<Target>),
    Event(Input),
}

pub(super) struct Control {
    #[cfg(feature = "manifold-experimental")]
    rejected: Arc<AtomicU64>,
    tx: Producer<(u64, Message)>,
    returned: Consumer<Player>,
    cancel: Arc<AtomicU64>,
    installed: bool,
}

pub(super) struct Output {
    #[cfg(feature = "manifold-experimental")]
    rejected: Arc<AtomicU64>,
    rx: Consumer<(u64, Message)>,
    retired: Producer<Player>,
    cancel: Arc<AtomicU64>,
    epoch: u64,
    voice: Option<Player>,
    target: Option<Target>,
    tail: usize,
    #[cfg(test)]
    pub(super) trial_return_frames: Option<usize>,
    #[cfg(test)]
    pub(super) trial_cue_idle: Option<bool>,
    pending_return: Option<Player>,
    inputs: Vec<Input>,
    left: Vec<f32>,
    right: Vec<f32>,
    sounding: bool,
}

pub(super) fn channel() -> (Control, Output) {
    let (tx, rx) = RingBuffer::new(EVENTS);
    let (retired, returned) = RingBuffer::new(2);
    let cancel = Arc::new(AtomicU64::new(0));
    #[cfg(feature = "manifold-experimental")]
    let rejected = Arc::new(AtomicU64::new(0));
    (
        Control {
            #[cfg(feature = "manifold-experimental")]
            rejected: rejected.clone(),
            tx,
            returned,
            cancel: cancel.clone(),
            installed: false,
        },
        Output {
            #[cfg(feature = "manifold-experimental")]
            rejected,
            rx,
            retired,
            cancel,
            epoch: 0,
            voice: None,
            target: None,
            tail: 0,
            #[cfg(test)]
            trial_return_frames: None,
            #[cfg(test)]
            trial_cue_idle: None,
            pending_return: None,
            inputs: Vec::with_capacity(EVENTS),
            left: vec![0.; BLOCK],
            right: vec![0.; BLOCK],
            sounding: false,
        },
    )
}

impl Control {
    #[cfg(feature = "manifold-experimental")]
    fn take_rejection(&self) -> bool {
        let tag = self.rejected.swap(0, Ordering::AcqRel);
        tag != 0 && tag == self.cancel.load(Ordering::Acquire)
    }

    pub(super) fn silence(&self) {
        self.cancel.fetch_add(1, Ordering::Release);
    }

    pub(super) fn install(&mut self, instrument: Voice) -> Result<()> {
        self.publish(instrument, None)
    }

    pub(super) fn install_track(
        &mut self,
        instrument: Voice,
        track: TrackId,
        slot: DeviceId,
    ) -> Result<()> {
        self.publish(instrument, Some((track, slot)))
    }

    fn publish(&mut self, instrument: impl Into<Player>, target: Option<Target>) -> Result<()> {
        self.silence();
        self.installed = false;
        while self.returned.pop().is_ok() {}
        // Don't let control-side patch churn retain a queue of large voices.
        let epoch = self.cancel.load(Ordering::Relaxed);
        ensure!(
            self.tx.slots() == EVENTS
                && self
                    .tx
                    .push((epoch, Message::Install(instrument.into(), target)))
                    .is_ok(),
            "Finish the current keyboard block first"
        );
        self.installed = true;
        Ok(())
    }

    pub(super) fn inputs(&mut self, inputs: &[Input]) -> Result<()> {
        if inputs.is_empty() {
            return Ok(());
        }
        ensure!(self.installed, "Choose an instrument first");
        // Reserve before scanning, so even an oversized drain costs at most
        // EVENTS checks. No prefix is visible until fill_from_iter commits
        // the entire chunk (including both halves of a wrapping write).
        let Ok(chunk) = self.tx.write_chunk_uninit(inputs.len()) else {
            self.silence();
            anyhow::bail!("Keyboard input full · released held notes");
        };
        if inputs.iter().any(|input| input.sample() != 0) {
            self.silence();
            anyhow::bail!("Live keyboard events must target the next block");
        }
        let epoch = self.cancel.load(Ordering::Relaxed);
        chunk.fill_from_iter(inputs.iter().map(|&input| (epoch, Message::Event(input))));
        Ok(())
    }
}

impl Output {
    fn reset_if_requested(&mut self) {
        let now = self.cancel.load(Ordering::Acquire);
        if now != self.epoch {
            self.epoch = now;
            self.inputs.clear();
            self.sounding = false;
            if let Some(voice) = &mut self.voice {
                voice.panic();
            }
        }
    }

    #[cfg(test)]
    fn mix(&mut self, out: &mut [&mut [f32]], frames: usize) {
        self.mix_following(out, &vec![-1; frames], 0);
    }

    #[cfg(test)]
    pub(super) fn mix_following(
        &mut self,
        out: &mut [&mut [f32]],
        positions: &[i64],
        stopped_at: i64,
    ) {
        if positions.is_empty() {
            return;
        }
        self.begin();
        self.add(out, positions, stopped_at, 0.25);
    }

    /// Take one input snapshot per device callback, even when the engine
    /// must split it into multiple graph chunks.
    pub(super) fn process(
        &mut self,
        engine: &mut Engine,
        out: &mut [&mut [f32]],
        positions: &mut [i64],
    ) {
        let frames = positions.len();
        if frames == 0 {
            engine.process_block(out, frames);
            return;
        }
        #[cfg(test)]
        let prior_epoch = self.epoch;
        self.begin();
        // For the cue trial, observe the entire block. An empty output can
        // still contain a playing transport or an as-yet inaudible echo.
        #[cfg(test)]
        if let Some(idle) = &mut self.trial_cue_idle {
            *idle = false;
            if !self.sounding && self.tail == 0 {
                engine.process_block_with_positions(out, frames, positions);
                // A panic or an installation without a key can leave both
                // the bus and queue empty, but still preempts an older cue.
                *idle = positions.iter().all(|&p| p < 0)
                    && self.rx.slots() == 0
                    && self.cancel.load(Ordering::Acquire) == prior_epoch;
                return;
            }
        }
        if !self.sounding && self.tail == 0 {
            engine.process_block(out, frames);
        } else if let Some(target) = self.target {
            let tail = engine.config().sample_rate as usize * 2;
            #[cfg(test)]
            let tail = self.trial_return_frames.unwrap_or(tail);
            let mut source = Routed {
                output: self,
                target,
                tail,
            };
            if !engine.process_block_with_monitor(out, frames, &mut source) {
                // A deleted/replaced slot cannot inherit the old key state,
                // and a later undo must not replay the queued attack.
                self.cancel_voice();
            }
        } else {
            // Unbound patch previews have no owning track.
            engine.process_block_with_positions(out, frames, positions);
            // A rate change can replace the engine before the document
            // thread detects it. Never add an old preview over the new
            // engine's no-plan silence, or hold its key through a fault.
            if !engine.is_faulted() && engine.active_plan().is_some() {
                self.add(out, positions, engine.position_samples(), 0.25);
            } else {
                self.cancel_voice();
            }
        }
    }

    fn cancel_voice(&mut self) {
        self.inputs.clear();
        self.sounding = false;
        self.tail = 0;
        if let Some(voice) = &mut self.voice {
            voice.panic();
        }
    }

    fn begin(&mut self) {
        // Snapshot the producer once. Concurrent new events wait for the next block.
        let count = self.rx.slots().min(EVENTS);
        self.reset_if_requested();
        for _ in 0..count {
            if let Some(old) = self.pending_return.take()
                && let Err(rtrb::PushError::Full(old)) = self.retired.push(old)
            {
                self.pending_return = Some(old);
                break;
            }
            let Ok((epoch, message)) = self.rx.pop() else {
                break;
            };
            match message {
                Message::Install(mut voice, target) => {
                    #[cfg(feature = "manifold-experimental")]
                    if epoch != self.epoch && matches!(voice, Player::GrainPhrase(..)) {
                        voice.panic();
                        self.pending_return = Some(voice);
                        self.sounding = false;
                        continue;
                    }
                    #[cfg(feature = "manifold-experimental")]
                    let auto_sound = match &voice {
                        Player::GrainPhrase(v, _, done) => {
                            if v.idle() {
                                done.store(true, Ordering::Release);
                                false
                            } else {
                                true
                            }
                        }
                        _ => false,
                    };
                    #[cfg(not(feature = "manifold-experimental"))]
                    let auto_sound = false;
                    self.pending_return = self.voice.replace(voice);
                    self.target = target;
                    self.tail = 0;
                    self.inputs.clear();
                    self.sounding = auto_sound;
                }
                Message::Event(input) if epoch == self.epoch => {
                    self.inputs.push(input);
                    self.sounding = true;
                }
                _ => {}
            }
        }
        if let Some(old) = self.pending_return.take()
            && let Err(rtrb::PushError::Full(old)) = self.retired.push(old)
        {
            self.pending_return = Some(old);
        }
        self.reset_if_requested();
    }

    fn add(&mut self, out: &mut [&mut [f32]], positions: &[i64], stopped_at: i64, gain: f32) {
        if !self.sounding {
            return;
        }
        let Some(voice) = &mut self.voice else {
            return;
        };
        for (i, run) in positions.chunks(BLOCK).enumerate() {
            let start = i * BLOCK;
            let n = run.len();
            let (left, right) = (&mut self.left[..n], &mut self.right[..n]);
            left.fill(0.);
            right.fill(0.);
            if voice
                .process_following(&self.inputs, run, stopped_at, left, right)
                .is_err()
            {
                voice.panic();
                #[cfg(feature = "manifold-experimental")]
                if matches!(voice, Player::Dry(_)) {
                    self.rejected.store(self.epoch, Ordering::Release);
                }
            }
            self.inputs.clear();
            #[cfg(feature = "manifold-experimental")]
            if let Player::Grain(_, meter) | Player::GrainPhrase(_, meter, _) = voice {
                let peak = |samples: &[f32]| {
                    let v = samples
                        .iter()
                        .filter(|v| v.is_finite())
                        .fold(0_f32, |m, v| m.max(v.abs()));
                    u64::from((v * gain.abs()).to_bits())
                };
                meter.store(peak(left) | (peak(right) << 32), Ordering::Relaxed);
            }
            for (channel, values) in out.iter_mut().zip([left, right]) {
                if let Some(dst) = channel.get_mut(start..start + n) {
                    for (sample, value) in dst.iter_mut().zip(values) {
                        if value.is_finite() {
                            *sample += *value * gain;
                        }
                    }
                }
            }
        }
        // Gate and DSP state, never a peak threshold: a silent phase of an
        // automated chord, pedal hold or release may sound again later.
        self.sounding = !voice.is_idle();
    }
}

struct Routed<'a> {
    output: &'a mut Output,
    target: Target,
    tail: usize,
}

impl TrackMonitor for Routed<'_> {
    fn target(&self) -> Target {
        self.target
    }

    fn mix(
        &mut self,
        positions: &[i64],
        stopped_at: i64,
        left: &mut [f32],
        right: &mut [f32],
    ) -> bool {
        let output = &mut *self.output;
        if output.sounding {
            let playing = output.voice.as_ref().is_some_and(|voice| !voice.is_idle())
                || output
                    .inputs
                    .iter()
                    .any(|event| matches!(event, Input::NoteOn {velocity, ..} if *velocity > 0.));
            // Match the scored source gain before inserts and the fader.
            output.add(&mut [left, right], positions, stopped_at, 1.);
            if playing {
                output.tail = self.tail;
                return true;
            }
        }
        // As for hosted instruments, leave the stopped bus open for
        // two seconds after synthesis ends. Controller traffic alone
        // must not reopen (or indefinitely extend) unrelated effect tails.
        let monitor = output.tail > 0;
        output.tail = output.tail.saturating_sub(positions.len());
        monitor
    }
}

impl super::DocumentController {
    #[cfg(feature = "manifold-experimental")]
    pub fn install_grain_preview(
        &mut self,
        voice: Box<super::manifold::grain_voice::GrainVoice>,
        rate: u32,
    ) -> Result<()> {
        self.install_metered_grain_preview(voice, rate).map(drop)
    }

    #[cfg(feature = "manifold-experimental")]
    pub fn install_metered_grain_preview(
        &mut self,
        voice: Box<super::manifold::grain_voice::GrainVoice>,
        rate: u32,
    ) -> Result<GrainCue> {
        self.audio.ensure_ready()?;
        ensure!(
            rate == self.render_rate(),
            "Audio device rate changed · prepare grains again"
        );
        let meter = GrainCue::new();
        self.audio
            .monitor
            .publish(Player::Grain(voice, meter.0.clone()), None)?;
        Ok(meter)
    }

    #[cfg(feature = "manifold-experimental")]
    pub fn install_grain_phrase_audition(
        &mut self,
        audition: Box<super::manifold::grain_voice::print::PhraseAudition>,
        rate: u32,
    ) -> Result<PhraseCue> {
        self.audio.ensure_ready()?;
        ensure!(
            rate == self.render_rate(),
            "Audio device rate changed · audition grains again"
        );
        let meter = GrainCue::new();
        let done = Arc::new(AtomicBool::new(audition.idle()));
        self.audio.monitor.publish(
            Player::GrainPhrase(audition, meter.0.clone(), done.clone()),
            None,
        )?;
        Ok(PhraseCue { meter, done })
    }

    /// Match the immutable snapshot used by the preparation worker. The
    /// callback independently checks the actual installed track and slot.
    pub fn install_track_monitor(
        &mut self,
        instrument: Voice,
        rate: u32,
        track: &Arc<rizz_core::Track>,
    ) -> Result<()> {
        self.audio.ensure_ready()?;
        ensure!(
            rate == self.render_rate(),
            "Audio device rate changed · play again"
        );
        ensure!(
            self.project()
                .track(track.id())
                .is_some_and(|current| Arc::ptr_eq(current, track))
                && rizz_engine::forge_score::live_midi(track),
            "Instrument changed · play again"
        );
        let Some(slot) = track.native_instrument().filter(|slot| slot.enabled) else {
            anyhow::bail!("Choose an enabled Forge instrument first");
        };
        self.audio
            .monitor
            .install_track(instrument, track.id(), slot.id)
    }

    /// An explicit pre-mix audition. Only printed sources follow the track mixer.
    #[cfg(feature = "manifold-experimental")]
    pub fn install_manifold_preview(
        &mut self,
        voice: Box<Audition>,
        track: &Arc<rizz_core::Track>,
    ) -> Result<()> {
        use super::manifold::{Source, inspect};
        self.audio.ensure_ready()?;
        ensure!(
            voice.rate == self.render_rate()
                && self
                    .project()
                    .track(track.id())
                    .is_some_and(|current| Arc::ptr_eq(current, track))
                && matches!(inspect(self.project(),track.id(),true)?, Source::Native(state) if state.instance()==voice.owner)
                && !rizz_engine::freeze::is_frozen(track),
            "Manifold source changed · play again"
        );
        self.audio.monitor.publish(Player::Dry(voice), None)
    }

    /// Accept a worker-prepared voice only on the device it was prepared for.
    pub fn install_monitor(&mut self, instrument: Voice, rate: u32) -> Result<()> {
        self.audio.ensure_ready()?;
        ensure!(
            rate == self.render_rate(),
            "Audio device rate changed · play again"
        );
        self.audio.monitor.install(instrument)
    }

    /// Producer side only. Preparation runs outside the audio owner, with
    /// the negotiated device rate. Input is stamped at the next block edge.
    pub fn arm_monitor(&mut self, patch: &str) -> Result<()> {
        use rizz_core::TimeMap;
        self.audio.ensure_ready()?;
        self.audio.monitor.silence();
        let mut instrument = Voice::prepare(patch, self.audio.map.sample_rate(), BLOCK)
            .map_err(|_| anyhow::anyhow!("Cannot prepare this Forge patch for live input"))?;
        instrument.set_transport(self.project().tempo().get(), 0, 0.);
        self.audio.monitor.install(instrument)
    }

    pub fn monitor_input(&mut self, input: Input) -> Result<()> {
        self.monitor_inputs(&[input])
    }

    /// Publish one ordered batch for the next block. An empty drain is a
    /// no-op; a nonzero offset or insufficient space cancels all held and
    /// queued notes rather than losing a release.
    pub fn monitor_inputs(&mut self, inputs: &[Input]) -> Result<()> {
        self.audio.monitor.inputs(inputs)
    }

    pub fn panic_monitor(&self) {
        self.audio.monitor.silence();
    }

    #[cfg(feature = "manifold-experimental")]
    pub fn take_manifold_rejection(&self) -> bool {
        self.audio.monitor.take_rejection()
    }
}

#[cfg(test)]
pub(super) mod follow_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::midi_input::{Input as Midi, Writer};
    use std::time::Instant;

    const TYPING_ON: Input = Input::NoteOn {
        sample: 0,
        channel: 0,
        pitch: 60,
        note_id: 0x10000,
        velocity: 96. / 127.,
    };

    fn voice() -> Result<Voice> {
        Ok(Voice::prepare(r#"{"version":1,"set":{}}"#, 48_000, BLOCK)?)
    }

    #[test]
    fn stopped_bus_drains_after_release_and_wheel_alone_cannot_reopen_it() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        let target = (TrackId::new(), DeviceId::new());
        ctl.install_track(voice()?, target.0, target.1)?;
        let mut block = |events: &[Input]| -> Result<(bool, bool, f32)> {
            ctl.inputs(events)?;
            audio.begin();
            let mut left = [0.; 480];
            let mut right = [0.; 480];
            let open = Routed {
                output: &mut audio,
                target,
                tail: 96_000,
            }
            .mix(&[-1; 480], 0, &mut left, &mut right);
            Ok((
                open,
                audio.sounding,
                left.iter().map(|x| x.abs()).fold(0., f32::max),
            ))
        };
        let wheel = Input::Wheel {
            sample: 0,
            value: 0.7,
        };
        assert_eq!(block(&[wheel])?, (false, false, 0.));
        assert!(block(&[TYPING_ON])?.2 > 0.);
        let (open, sounding, peak) = block(&[Input::Panic { sample: 0 }])?;
        assert!(open && !sounding && peak > 0.);
        // The voice sleeps after the panic fade, but the graph can still
        // deliver the full two-second return even with controller traffic.
        for _ in 0..200 {
            assert_eq!(block(&[wheel])?, (true, false, 0.));
        }
        assert_eq!(block(&[wheel])?, (false, false, 0.));
        assert!(block(&[TYPING_ON])?.2 > 0.);
        Ok(())
    }

    fn drain(midi: &mut Midi, writer: &mut Writer, packets: &[[u8; 3]]) -> Vec<Input> {
        let now = Instant::now();
        for packet in packets {
            writer.receive(0, packet, now);
        }
        assert!(midi.poll(now, 120.));
        midi.take_monitor_events().unwrap()
    }

    fn peak(audio: &mut Output) -> f32 {
        let mut left = [0.; 1024];
        let mut right = [0.; 1024];
        rizz_engine::alloc_guard::assert_no_alloc(|| {
            audio.mix_following(&mut [&mut left, &mut right], &[-1; 1024], 0);
        });
        left.iter()
            .chain(&right)
            .map(|v| v.abs())
            .fold(0., f32::max)
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn grain_monitor_releases_and_cancels_on_the_shared_bus() -> Result<()> {
        use crate::controller::manifold::grain_voice::GrainVoice;
        assert!(rizz_engine::alloc_guard::is_installed());
        let (mut ctl, mut audio) = channel();
        let grain = GrainVoice::prepare(vec![0.2; 9600], 48000, 48000)?;
        let meter = GrainCue::new();
        ctl.publish(Player::Grain(Box::new(grain), meter.0.clone()), None)?;
        assert_eq!(peak(&mut audio), 0.);
        assert_eq!(meter.take(), None);
        ctl.inputs(&[TYPING_ON])?;
        assert_eq!(peak(&mut audio), 0.);
        assert_eq!(meter.take(), Some([0., 0.]));
        assert!((0..6).any(|_| {
            let actual = peak(&mut audio);
            let [l, r] = meter.take().unwrap();
            assert_eq!(actual, l.max(r));
            assert_eq!(meter.take(), None);
            actual > 0.
        }));
        ctl.inputs(&[Input::NoteOff {
            sample: 0,
            channel: 0,
            pitch: 60,
            note_id: 0x10000,
        }])?;
        for _ in 0..4 {
            peak(&mut audio);
        }
        assert_eq!(peak(&mut audio), 0.);
        ctl.inputs(&[TYPING_ON])?;
        assert!((0..6).any(|_| peak(&mut audio) > 0.));
        ctl.silence();
        assert_eq!(peak(&mut audio), 0.);
        ctl.inputs(&[TYPING_ON])?;
        assert!((0..6).any(|_| peak(&mut audio) > 0.));
        // Leave the audible peak unread across a replacement without a key.
        ctl.install(voice()?)?;
        assert_eq!(peak(&mut audio), 0.);
        assert_eq!(meter.take(), None);
        ctl.inputs(&[TYPING_ON])?;
        assert!(peak(&mut audio) > 0.);
        // The grain buffer and its last callback-side meter reference were
        // handed back together, not freed by either guarded callback.
        let retired = ctl.returned.pop().unwrap();
        assert!(matches!(&retired, Player::Grain(_, m) if Arc::ptr_eq(m, &meter.0)));
        drop(retired);
        assert_eq!(Arc::strong_count(&meter.0), 1);
        Ok(())
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn native_overflow_and_pitch_refusal_are_atomic_and_epoch_bound() -> Result<()> {
        use crate::controller::{
            DocumentController,
            manifold::{Source, inspect},
        };
        assert!(rizz_engine::alloc_guard::is_installed());
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&folder.path().join("Live.rizz"))?;
        let mut session = DocumentController::open(path, true)?;
        let before = session.project().clone();
        let id = session.add_manifold_track(&before)?;
        let Source::Native(state) = inspect(session.project(), id, true)? else {
            anyhow::bail!("missing live part")
        };
        let (mut ctl, mut audio) = channel();
        ctl.publish(Player::Dry(Audition::prepare(&state, 48000)?), None)?;
        let low = Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch: 16,
            note_id: 1,
            velocity: 0.7,
        };
        ctl.inputs(&[TYPING_ON, low])?;
        assert_eq!(peak(&mut audio), 0.);
        assert!(ctl.take_rejection());
        assert!(!ctl.take_rejection());
        ctl.inputs(&[TYPING_ON])?;
        assert!(peak(&mut audio) > 0.);
        ctl.inputs(
            &[Input::Bend {
                sample: 0,
                value: 0.5,
            }; 65],
        )?;
        assert_eq!(peak(&mut audio), 0.);
        assert!(ctl.take_rejection());
        ctl.inputs(&[low])?;
        assert_eq!(peak(&mut audio), 0.);
        ctl.silence();
        assert!(
            !ctl.take_rejection(),
            "a retired epoch cannot stop the next keyboard"
        );
        ctl.inputs(&[TYPING_ON])?;
        assert!(peak(&mut audio) > 0.);
        ctl.install(voice()?)?;
        ctl.inputs(&[TYPING_ON])?;
        assert!(peak(&mut audio) > 0.);
        assert!(matches!(ctl.returned.pop(), Ok(Player::Dry(_))));
        Ok(())
    }

    #[test]
    fn midi_sustain_is_channel_local_and_pedal_lift_releases_the_voice() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        ctl.install(voice()?)?;
        let mut midi = Midi::new();
        let mut writer = midi.inject("two channels");
        let attacks = drain(
            &mut midi,
            &mut writer,
            &[[0xb0, 64, 127], [0x90, 60, 96], [0x91, 60, 96]],
        );
        let on = |channel| Input::NoteOn {
            sample: 0,
            channel,
            pitch: 60,
            note_id: 0x20000 + i32::from(channel) * 128 + 60,
            velocity: 96. / 127.,
        };
        assert_eq!(attacks, [on(0), on(1)]);
        ctl.inputs(&attacks)?;
        assert!(peak(&mut audio) > 1e-6);

        let releases = drain(&mut midi, &mut writer, &[[0x80, 60, 0], [0x81, 60, 0]]);
        let off = |channel| Input::NoteOff {
            sample: 0,
            channel,
            pitch: 60,
            note_id: 0x20000 + i32::from(channel) * 128 + 60,
        };
        assert_eq!(releases, [off(1)]);
        ctl.inputs(&releases)?;
        // Beyond the unpedalled voice's release, channel 0 must still sound.
        for _ in 0..12 {
            assert!(peak(&mut audio) > 1e-6);
        }
        let lift = drain(&mut midi, &mut writer, &[[0xb0, 64, 0]]);
        assert_eq!(lift, [off(0)]);
        ctl.inputs(&lift)?;
        assert!(peak(&mut audio) > 1e-6, "normal release has a tail");
        for _ in 0..10 {
            peak(&mut audio);
        }
        assert_eq!(peak(&mut audio), 0.);
        Ok(())
    }

    #[test]
    fn midi_release_preserves_same_pitch_typing_key_after_voice_swap() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        ctl.install(voice()?)?;
        assert_eq!(peak(&mut audio), 0.);
        ctl.install(voice()?)?;
        let mut midi = Midi::new();
        let mut writer = midi.inject("unison");
        ctl.inputs(&[TYPING_ON])?;
        ctl.inputs(&drain(&mut midi, &mut writer, &[[0x90, 60, 96]]))?;
        assert!(peak(&mut audio) > 1e-6);
        assert!(ctl.returned.pop().is_ok(), "old voice returned off-thread");

        ctl.inputs(&drain(&mut midi, &mut writer, &[[0x80, 60, 0]]))?;
        for _ in 0..12 {
            assert!(peak(&mut audio) > 1e-6);
        }
        ctl.inputs(&[Input::NoteOff {
            sample: 0,
            channel: 0,
            pitch: 60,
            note_id: 0x10000,
        }])?;
        for _ in 0..12 {
            peak(&mut audio);
        }
        assert_eq!(peak(&mut audio), 0.);
        Ok(())
    }

    #[test]
    fn midi_burst_with_one_slot_left_publishes_nothing_and_recovers() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        ctl.install(voice()?)?;
        let mut midi = Midi::new();
        let mut writer = midi.inject("chord");
        let chord = drain(&mut midi, &mut writer, &[[0x90, 60, 96], [0x90, 64, 96]]);
        ctl.inputs(&[TYPING_ON; 126])?; // Install occupies the first slot.
        assert_eq!(audio.rx.slots(), 127);
        assert!(ctl.inputs(&chord).is_err());
        assert_eq!(audio.rx.slots(), 127, "no prefix of the chord was queued");
        assert_eq!(peak(&mut audio), 0., "older attacks were cancelled");

        ctl.inputs(&drain(&mut midi, &mut writer, &[[0x90, 67, 96]]))?;
        assert!(peak(&mut audio) > 1e-6);
        ctl.inputs(&drain(&mut midi, &mut writer, &[[0x90, 72, 96]]))?;
        ctl.silence();
        peak(&mut audio); // Allow the panic fade on the already sounding key.
        assert_eq!(peak(&mut audio), 0., "queued MIDI attack did not restart");
        Ok(())
    }

    #[test]
    fn invalid_batches_cancel_without_publishing_and_full_wrapped_batch_fits() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        ctl.inputs(&[])?;
        assert!(ctl.inputs(&[TYPING_ON]).is_err());
        ctl.install(voice()?)?;
        ctl.inputs(&[TYPING_ON])?;
        assert!(
            ctl.inputs(&[TYPING_ON, Input::AllNotesOff { sample: 1 }])
                .is_err()
        );
        assert_eq!(audio.rx.slots(), 2);
        assert_eq!(peak(&mut audio), 0.);
        assert!(ctl.inputs(&[TYPING_ON; 129]).is_err());
        assert_eq!(audio.rx.slots(), 0);

        // The tail is two slots past the physical start of the ring.
        let mut full = [Input::Wheel {
            sample: 0,
            value: 0.,
        }; 128];
        full[127] = TYPING_ON;
        ctl.inputs(&full)?;
        ctl.inputs(&[])?;
        assert_eq!(audio.rx.slots(), 128);
        assert!(peak(&mut audio) > 1e-6, "last event reached the same block");
        assert_eq!(audio.rx.slots(), 0);
        Ok(())
    }

    #[test]
    fn stale_key_waiting_for_voice_retirement_never_resumes_after_focus_loss() -> Result<()> {
        assert!(rizz_engine::alloc_guard::is_installed());
        let (mut ctl, mut audio) = channel();
        ctl.install(voice()?)?;
        audio.begin();
        ctl.install(voice()?)?;
        ctl.inputs(&[TYPING_ON])?;
        // Force the consumer-side full-ring branch after publication. The
        // producer normally drains these credits before each replacement.
        for _ in 0..2 {
            assert!(audio.retired.push(voice()?.into()).is_ok());
        }
        assert_eq!(peak(&mut audio), 0.);
        assert!(audio.pending_return.is_some());
        assert_eq!(audio.rx.slots(), 1);
        ctl.silence();
        assert_eq!(peak(&mut audio), 0.);
        assert_eq!(audio.rx.slots(), 1);
        drop(ctl.returned.pop().unwrap());
        assert_eq!(peak(&mut audio), 0.);
        assert!(audio.pending_return.is_none());
        assert_eq!(audio.rx.slots(), 0);
        ctl.inputs(&[TYPING_ON])?;
        assert!(peak(&mut audio) > 1e-6);
        Ok(())
    }

    #[test]
    fn overflow_cancels_stale_attacks_and_recovers_on_next_block() -> Result<()> {
        let (mut ctl, mut audio) = channel();
        let voice = Voice::prepare(&rizz_engine::forge_live::factory_patch(), 48000, BLOCK)
            .map_err(|_| anyhow::anyhow!("prepare"))?;
        ctl.install(voice)?;
        let on = Input::NoteOn {
            sample: 0,
            channel: 0,
            pitch: 60,
            note_id: 7,
            velocity: 0.8,
        };
        for _ in 1..EVENTS {
            ctl.inputs(&[on])?;
        }
        assert!(
            ctl.inputs(&[Input::NoteOff {
                sample: 0,
                channel: 0,
                pitch: 60,
                note_id: 7
            }])
            .is_err()
        );
        let mut l = [0.; 512];
        let mut r = [0.; 512];
        audio.mix(&mut [&mut l, &mut r], 512);
        assert!(l.iter().chain(&r).all(|&v| v == 0.));
        ctl.inputs(&[on])?;
        audio.mix(&mut [&mut l, &mut r], 512);
        assert!(l.iter().chain(&r).any(|&v| v.abs() > 1e-8));
        ctl.silence();
        for _ in 0..3 {
            l.fill(0.);
            r.fill(0.);
            audio.mix(&mut [&mut l, &mut r], 512);
        }
        assert!(l.iter().chain(&r).all(|&v| v == 0.));
        Ok(())
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn grain_phrase_audition_ignores_note_on_signals_done_on_idle_and_reclaims_off_callback()
    -> Result<()> {
        use super::super::manifold::grain_voice::{
            GrainVoice,
            print::{Note as PhraseNote, render_audition},
        };
        let mut src = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let s = (std::f32::consts::TAU * 220.0 * (i as f32 / 48_000.0)).sin() * 0.6;
            src.push(s);
            src.push(s * 0.8);
        }
        let make_audition =
            || -> Result<Box<super::super::manifold::grain_voice::print::PhraseAudition>> {
                let voice = GrainVoice::prepare(src.clone(), 48_000, 48_000)?;
                let notes = [PhraseNote {
                    pitch: 60,
                    start: 0,
                    end: 1024,
                    velocity: 1.0,
                }];
                Ok(Box::new(render_audition(voice, 48_000, &notes)?))
            };

        let (mut ctl, mut audio) = channel();
        let meter = GrainCue::new();
        let done = Arc::new(AtomicBool::new(false));
        ctl.publish(
            Player::GrainPhrase(make_audition()?, meter.0.clone(), done.clone()),
            None,
        )?;
        assert!(!done.load(Ordering::Acquire));

        // Send NoteOn while GrainPhrase is installed: it must be ignored without
        // panicking, while GrainPhrase renders its own nonzero stereo PCM.
        ctl.inputs(&[TYPING_ON])?;
        let mut max_pcm = 0.0_f32;
        let mut blocks = 0_usize;
        let mut l = [0.0_f32; 512];
        let mut r = [0.0_f32; 512];
        while !done.load(Ordering::Acquire) && blocks < 512 {
            l.fill(0.);
            r.fill(0.);
            audio.mix(&mut [&mut l, &mut r], 512);
            for &v in l.iter().chain(&r) {
                assert!(v.is_finite());
                max_pcm = max_pcm.max(v.abs());
            }
            blocks += 1;
        }
        assert!(
            done.load(Ordering::Acquire),
            "phrase must signal done within bounded blocks"
        );
        assert!(max_pcm > 1e-4, "expected nonzero phrase PCM, got {max_pcm}");

        // Once idle, subsequent blocks remain silent and done stays true.
        l.fill(0.);
        r.fill(0.);
        audio.mix(&mut [&mut l, &mut r], 512);
        assert!(l.iter().chain(&r).all(|&v| v == 0.));
        assert!(done.load(Ordering::Acquire));

        // Replacing the player must reclaim the old GrainPhrase via the returned
        // ring on the document thread, never freeing on the audio callback.
        let meter2 = GrainCue::new();
        let done2 = Arc::new(AtomicBool::new(false));
        ctl.publish(
            Player::GrainPhrase(make_audition()?, meter2.0.clone(), done2.clone()),
            None,
        )?;
        l.fill(0.);
        r.fill(0.);
        audio.mix(&mut [&mut l, &mut r], 512);
        // Send a harmless event so the callback flushes `pending_return` to `retired`.
        ctl.inputs(&[TYPING_ON])?;
        l.fill(0.);
        r.fill(0.);
        audio.mix(&mut [&mut l, &mut r], 512);
        let retired = ctl
            .returned
            .pop()
            .expect("old GrainPhrase must be returned off-callback for main-thread reclamation");
        assert!(matches!(
            &retired,
            Player::GrainPhrase(_, m, d) if Arc::ptr_eq(m, &meter.0) && Arc::ptr_eq(d, &done)
        ));
        drop(retired);
        assert_eq!(Arc::strong_count(&meter.0), 1);
        assert_eq!(Arc::strong_count(&done), 1);
        Ok(())
    }

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn grain_phrase_stop_before_first_block_stays_silent_retires_stale_and_replays_cleanly()
    -> Result<()> {
        use super::super::manifold::grain_voice::{
            GrainVoice,
            print::{Note as PhraseNote, render_audition},
        };
        let mut src = Vec::with_capacity(4800 * 2);
        for i in 0..4800 {
            let s = (std::f32::consts::TAU * 220.0 * (i as f32 / 48_000.0)).sin() * 0.6;
            src.push(s);
            src.push(s * 0.8);
        }
        let make_audition =
            || -> Result<Box<super::super::manifold::grain_voice::print::PhraseAudition>> {
                let voice = GrainVoice::prepare(src.clone(), 48_000, 48_000)?;
                let notes = [PhraseNote {
                    pitch: 60,
                    start: 0,
                    end: 1024,
                    velocity: 1.0,
                }];
                Ok(Box::new(render_audition(voice, 48_000, &notes)?))
            };

        let (mut ctl, mut audio) = channel();

        // 1. Ordinary key install + silence() before first block stays silent without NoteOn,
        //    while preserving normal key install semantics for later NoteOn.
        let ordinary = Voice::prepare(&rizz_engine::forge_live::factory_patch(), 48000, BLOCK)
            .map_err(|_| anyhow::anyhow!("prepare"))?;
        ctl.install(ordinary)?;
        ctl.silence();
        let mut l = [0.0_f32; 512];
        let mut r = [0.0_f32; 512];
        for _ in 0..3 {
            l.fill(0.);
            r.fill(0.);
            audio.mix(&mut [&mut l, &mut r], 512);
            assert!(
                l.iter().chain(&r).all(|&v| v == 0.),
                "ordinary voice stopped before first block must stay silent"
            );
        }
        ctl.inputs(&[TYPING_ON])?;
        l.fill(0.);
        r.fill(0.);
        audio.mix(&mut [&mut l, &mut r], 512);
        assert!(
            l.iter().chain(&r).any(|&v| v.abs() > 1e-6),
            "ordinary key voice must still respond to later NoteOn"
        );

        // 2. Publish nonempty GrainPhrase, call silence() BEFORE the first mix, then mix without NoteOn.
        let stale_meter = GrainCue::new();
        let stale_done = Arc::new(AtomicBool::new(false));
        ctl.publish(
            Player::GrainPhrase(make_audition()?, stale_meter.0.clone(), stale_done.clone()),
            None,
        )?;
        ctl.silence();

        for block_idx in 0..32 {
            l.fill(0.);
            r.fill(0.);
            audio.mix(&mut [&mut l, &mut r], 512);
            assert!(
                l.iter().chain(&r).all(|&v| v == 0.),
                "cancelled GrainPhrase must stay silent on block {block_idx}"
            );
        }
        assert!(
            stale_done.load(Ordering::Acquire),
            "cancelled GrainPhrase cue must report done"
        );
        assert!(
            stale_meter.take().is_none(),
            "cancelled GrainPhrase meter cue must be invalidated"
        );

        // Stale phrase must be retired off-callback for main-thread reclamation.
        let retired = ctl
            .returned
            .pop()
            .expect("stale GrainPhrase must be retired off-callback");
        assert!(matches!(
            &retired,
            Player::GrainPhrase(_, m, d)
                if Arc::ptr_eq(m, &stale_meter.0) && Arc::ptr_eq(d, &stale_done)
        ));
        drop(retired);
        assert_eq!(Arc::strong_count(&stale_meter.0), 1);
        assert_eq!(Arc::strong_count(&stale_done), 1);

        // 3. Fresh replay WITHOUT any injected NoteOn events must render nonzero PCM and complete.
        let fresh_meter = GrainCue::new();
        let fresh_done = Arc::new(AtomicBool::new(false));
        ctl.publish(
            Player::GrainPhrase(make_audition()?, fresh_meter.0.clone(), fresh_done.clone()),
            None,
        )?;
        let mut max_pcm = 0.0_f32;
        let mut blocks = 0_usize;
        while !fresh_done.load(Ordering::Acquire) && blocks < 512 {
            l.fill(0.);
            r.fill(0.);
            audio.mix(&mut [&mut l, &mut r], 512);
            for &v in l.iter().chain(&r) {
                assert!(v.is_finite());
                max_pcm = max_pcm.max(v.abs());
            }
            blocks += 1;
        }
        assert!(
            fresh_done.load(Ordering::Acquire),
            "fresh GrainPhrase replay must complete within bounded blocks"
        );
        assert!(
            max_pcm > 1e-4,
            "fresh GrainPhrase replay must produce nonzero PCM without injected events, got {max_pcm}"
        );
        l.fill(0.);
        r.fill(0.);
        audio.mix(&mut [&mut l, &mut r], 512);
        assert!(l.iter().chain(&r).all(|&v| v == 0.));
        Ok(())
    }
}
