use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use anyhow::{Context, Result, anyhow, bail};
use rizz_audio_io::{
    AudioBackend, AudioIo, AudioIoConfig, AudioRenderer, AudioSettings, CpalBackend, IoState,
    fake::FakeBackend,
};
use rizz_core::edit::{EditCommand, TrackMix};
use rizz_core::engine_api::{
    EngineCommandSink, EngineStatus, EngineStatusSnapshot, MeterFrame, MeterTarget, TransportCmd,
};
use rizz_core::{ConstantTempoMap, Document, Samples, TimeMap, TrackId};
use rizz_engine::{
    Collector, DspProcessorFactory, Engine, EngineConfig, EngineHandle, EngineParts, MIX_PAN_SLOT,
    MIX_VOLUME_SLOT, MediaCacheProvider, NoPlugins, RenderPlan, RetireQueue, VOLUME_FLOOR_DB,
    compile, recompile,
};
use rizz_media::MediaCache;

#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub status: EngineStatusSnapshot,
    pub position_ticks: i64,
    /// Commands drained by the renderer, not necessarily a completed fade.
    /// Only comparable within one output. Zero before the first plan block.
    pub transport_revision: u64,
    /// A Play or Seek in this revision still awaits application.
    pub transport_deferred: bool,
    pub master: Option<MeterFrame>,
    pub tracks: HashMap<TrackId, MeterFrame>,
    /// Advances once per drain that carried at least one engine meter frame.
    /// Frames carry no sequence of their own, and the transport position
    /// freezes when stopped, so this reception counter is the only honest
    /// freshness key a consumer can dedupe measurements by.
    pub meter_serial: u64,
    pub scope: Vec<f32>,
    pub null_audio: bool,
    pub device_lost: bool,
}

type Prepared = (EngineConfig, EngineHandle, RetireQueue);

/// UI-side fold: each block contributes both channel maxima, even when a
/// short transient is followed by silence before the next Studio poll.
/// RMS is the last block's reading (the queue does not carry block lengths).
#[derive(Default)]
struct MeterWindow {
    serial: u64,
    frames: HashMap<MeterTarget, MeterFrame>,
}

impl MeterWindow {
    fn drain(&mut self, mut frames: impl Iterator<Item = MeterFrame>) {
        let Some(first) = frames.next() else { return };
        self.serial = self.serial.wrapping_add(1);
        self.frames.clear();
        for frame in std::iter::once(first).chain(frames) {
            let bus = self.frames.entry(frame.target).or_insert(frame);
            bus.peak_l = bus.peak_l.max(frame.peak_l);
            bus.peak_r = bus.peak_r.max(frame.peak_r);
            bus.rms_l = frame.rms_l;
            bus.rms_r = frame.rms_r;
        }
    }
}

#[derive(Clone, Copy, Default)]
struct Head {
    playing: bool,
    deferred: bool,
    samples: i64,
    ticks: i64,
    revision: u64,
}

// One renderer writes. The UI makes one attempt, retaining its previous
// complete head on overlap. The revision alone cannot fence a stop fade:
// playing and position change again without another command being drained.
#[derive(Default)]
struct PublishedHead {
    sequence: AtomicU64,
    playing: AtomicBool,
    deferred: AtomicBool,
    samples: AtomicI64,
    ticks: AtomicI64,
    revision: AtomicU64,
}

impl PublishedHead {
    fn publish(&self, head: Head) {
        let seq = self.sequence.load(Ordering::Relaxed);
        self.sequence.store(seq.wrapping_add(1), Ordering::Relaxed);
        self.playing.store(head.playing, Ordering::Release);
        self.deferred.store(head.deferred, Ordering::Release);
        self.samples.store(head.samples, Ordering::Release);
        self.ticks.store(head.ticks, Ordering::Release);
        self.revision.store(head.revision, Ordering::Release);
        self.sequence.store(seq.wrapping_add(2), Ordering::Release);
    }

    fn read(&self) -> Option<Head> {
        // Acquiring even excludes older data. Acquiring any newer field
        // orders its preceding odd store before our final sequence check.
        let seq = self.sequence.load(Ordering::Acquire);
        if seq & 1 != 0 {
            return None;
        }
        let head = Head {
            playing: self.playing.load(Ordering::Acquire),
            deferred: self.deferred.load(Ordering::Acquire),
            samples: self.samples.load(Ordering::Acquire),
            ticks: self.ticks.load(Ordering::Acquire),
            revision: self.revision.load(Ordering::Acquire),
        };
        (self.sequence.load(Ordering::Acquire) == seq).then_some(head)
    }
}

struct Renderer {
    engine: Option<Engine>,
    #[cfg(test)]
    cue: Option<super::export::selection::player::Bridge>,
    positions: Vec<i64>,
    monitor: super::monitor::Output,
    prepared: mpsc::Sender<Result<Prepared>>,
    head: Arc<PublishedHead>,
}

impl AudioRenderer for Renderer {
    #[cfg(test)]
    fn driver_changed(&mut self) {
        if let Some(cue) = &mut self.cue {
            cue.reconnect();
        }
    }

    // Called synchronously off RT for initial null and negotiated device formats.
    fn prepare(&mut self, rate: u32, max_block: usize) {
        #[cfg(test)]
        if let Some(cue) = &mut self.cue {
            cue.reconnect();
        }
        // The bridge may renegotiate block size without a rate change.
        self.positions.resize(max_block, -1);
        if self
            .engine
            .as_ref()
            .is_some_and(|e| e.config().sample_rate == rate)
        {
            return;
        }
        let config = EngineConfig::new(rate, 4096);
        let result = Engine::create(config)
            .map(
                |EngineParts {
                     engine,
                     handle,
                     retired,
                 }| {
                    self.engine = Some(engine);
                    (config, handle, retired)
                },
            )
            .map_err(|e| anyhow!("creating engine: {e}"));
        let _ = self.prepared.send(result);
    }

    fn process(&mut self, out: &mut [&mut [f32]], frames: usize) {
        if let Some(engine) = &mut self.engine {
            #[cfg(test)]
            let transport = engine.transport_revision();
            #[cfg(test)]
            {
                self.monitor.trial_cue_idle = self.cue.as_ref().map(|_| false);
            }
            // The engine owns seeks, loop wraps and stop fades. A callback
            // can span multiple source ranges even at a constant tempo.
            if let Some(positions) = self.positions.get_mut(..frames) {
                self.monitor.process(engine, out, positions);
            } else {
                // Defensive only: the bridge chunks to the prepared maximum.
                engine.process_block(out, frames);
            }
            #[cfg(test)]
            if let Some(cue) = &mut self.cue
                && frames > 0
            {
                cue.deliver(
                    engine,
                    out,
                    frames,
                    self.monitor.trial_cue_idle == Some(true)
                        && engine.transport_revision() == transport,
                );
            }
            // A submitted tempo may still be queued or skipped. Publish the
            // head using the installed map, borrowing the plan only in place.
            if let Some(plan) = engine.active_plan() {
                let samples = engine.position_samples();
                self.head.publish(Head {
                    playing: engine.is_playing(),
                    deferred: engine.has_deferred_transport(),
                    samples,
                    ticks: plan.time_map().samples_to_ticks(Samples(samples)).get(),
                    revision: engine.transport_revision(),
                });
            }
        }
    }
}

#[cfg(all(test, feature = "manifold-experimental"))]
mod grain_stop_tests;
#[cfg(all(test, feature = "manifold-experimental"))]
mod mixed_callback;
#[cfg(test)]
mod transport_admission_tests;
#[cfg(test)]
mod transport_tests;
#[cfg(test)]
mod wet_tests;

// Cross the actual device renderer boundary, including same-rate driver
// renegotiation. No clip in this plan can account for the audible signal.
#[test]
fn renderer_follows_queued_seek_and_loop_with_one_live_attack() -> Result<()> {
    use rizz_core::{ProjectId, ProjectMeta, TempoBpm, Ticks};
    let (_control, monitor) = super::monitor::follow_tests::monitor(0.)?;
    let (prepared, rx) = mpsc::channel();
    let mut renderer = Renderer {
        engine: None,
        cue: None,
        positions: Vec::new(),
        monitor,
        prepared,
        head: Arc::default(),
    };
    renderer.prepare(48_000, 128);
    let (config, mut handle, _retired) = rx.try_recv()??;
    renderer.prepare(48_000, 5280);
    let doc = Document::new(ProjectMeta::new(
        ProjectId::new(),
        "Follow",
        "2026-01-01T00:00:00Z",
        "1",
    ))
    .with_tempo(TempoBpm::new(100.)?);
    let plan = compile(
        &doc,
        &MediaCacheProvider::new(Arc::new(MediaCache::new())),
        &DspProcessorFactory::new(),
        &NoPlugins,
        config,
    )
    .map_err(|r| anyhow!("test plan: {:?}", r.errors))?;
    handle.submit_plan(Arc::new(plan))?;
    let mut left = vec![0.; 5280];
    let mut right = left.clone();
    // At rest the playhead holds the level open even after 3840 frames.
    handle.transport(TransportCmd::Seek(Ticks(960)))?;
    renderer.process(&mut [&mut left, &mut right], 5280);
    let audible = |xs: &[f32]| xs.iter().any(|s| s.abs() > 1e-3);
    assert!(audible(&left[4400..]));
    assert_eq!(renderer.head.read().unwrap().ticks, 960);
    // Wrap at frame 1200. The same note crosses the opening a second time
    // at frame 4320, beyond the engine and voice scratch chunk boundaries.
    handle.transport(TransportCmd::SetLoop(Some((Ticks(856), Ticks(1000))), true))?;
    handle.transport(TransportCmd::Play)?;
    renderer.process(&mut [&mut left, &mut right], 5280);
    for channel in [&left, &right] {
        assert!(audible(&channel[..1200]));
        assert!(channel[1800..4320].iter().all(|&s| s == 0.));
        assert!(audible(&channel[4320..]));
    }
    assert_eq!(renderer.head.read().unwrap().ticks, 992);
    Ok(())
}

pub(super) struct Audio {
    // Drop the stream/engine before the producer, plan pin and retire collector.
    io: Option<AudioIo>,
    pub(super) monitor: super::monitor::Control,
    prepared: mpsc::Receiver<Result<Prepared>>,
    lost: bool,
    // The callback's playing flag lags accepted commands until the next block.
    play_requested: bool,
    pub(super) handle: EngineHandle,
    pub(super) plan: Arc<RenderPlan>,
    _collector: Collector,
    backend: Arc<EngineStatus>,
    config: EngineConfig,
    head: Arc<PublishedHead>,
    last_head: Head,
    accepted_revision: u64,
    // Validate queued seeks against the most recently submitted plan.
    pub map: ConstantTempoMap,
    pub cache: Arc<MediaCache>,
    project: PathBuf,
    meters: MeterWindow,
    // Drop only after the engine, pinned plan and retire collector.
    pub(super) plugins: super::plugins::Rack,
}

impl Audio {
    pub fn start(
        doc: &Document,
        path: &Path,
        null: bool,
        warnings: &mut Vec<String>,
    ) -> Result<Self> {
        if null {
            return Self::with_backend(doc, path, true, warnings, Box::new(FakeBackend::new()));
        }
        Self::start_recovering(
            doc,
            path,
            warnings,
            CpalBackend::new()
                .map_err(anyhow::Error::from)
                .map(|b| Box::new(b) as Box<dyn AudioBackend>),
        )
    }

    /// Real output is the default, but a missing or unopenable device must
    /// never keep the project itself from opening: fall back to the null
    /// driver with a warning, so the session loads silent and the output can
    /// be retried from Settings.
    fn start_recovering(
        doc: &Document,
        path: &Path,
        warnings: &mut Vec<String>,
        real: anyhow::Result<Box<dyn AudioBackend>>,
    ) -> Result<Self> {
        let real = match real {
            Ok(backend) => backend,
            Err(error) => {
                warnings.push(format!(
                    "No audio output device available ({error}). Playback is silent; retry output from Settings when a device is connected."
                ));
                return Self::with_backend(doc, path, true, warnings, Box::new(FakeBackend::new()));
            }
        };
        match Self::with_backend(doc, path, false, warnings, real) {
            Ok(audio) => Ok(audio),
            Err(error) => {
                warnings.push(format!(
                    "Audio output failed to start ({error}). Playback is silent; retry output from Settings when a device is connected."
                ));
                Self::with_backend(doc, path, true, warnings, Box::new(FakeBackend::new()))
            }
        }
    }

    pub(super) fn with_backend(
        doc: &Document,
        path: &Path,
        null: bool,
        warnings: &mut Vec<String>,
        driver: Box<dyn AudioBackend>,
    ) -> Result<Self> {
        Self::configured(
            doc,
            path,
            null,
            warnings,
            driver,
            AudioSettings::default(),
            None,
            #[cfg(test)]
            None,
        )
    }

    #[cfg(test)]
    pub(super) fn cue_trial(
        doc: &Document,
        path: &Path,
        driver: FakeBackend,
        rate: u32,
        cue: Option<super::export::selection::player::Bridge>,
    ) -> Result<Self> {
        let mut warnings = Vec::new();
        let audio = Self::configured(
            doc,
            path,
            false,
            &mut warnings,
            Box::new(driver),
            AudioSettings {
                sample_rate: Some(rate),
                buffer_size: Some(512),
                ..Default::default()
            },
            None,
            cue,
        )?;
        anyhow::ensure!(warnings.is_empty(), "trial device: {warnings:?}");
        Ok(audio)
    }

    #[cfg_attr(test, allow(clippy::too_many_arguments))]
    fn configured(
        doc: &Document,
        path: &Path,
        null: bool,
        warnings: &mut Vec<String>,
        driver: Box<dyn AudioBackend>,
        request: AudioSettings,
        previous: Option<(&Self, bool)>,
        #[cfg(test)] cue: Option<super::export::selection::player::Bridge>,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let head = Arc::<PublishedHead>::default();
        let (monitor, monitor_output) = super::monitor::channel();
        let renderer = Box::new(Renderer {
            #[cfg(test)]
            cue,
            monitor: monitor_output,
            positions: Vec::new(),
            engine: None,
            prepared: tx,
            head: head.clone(),
        });
        let backend = Arc::new(EngineStatus::new());
        let settings = AudioIoConfig {
            auto_reconnect: false,
            null_sample_rate: previous.map_or(48_000, |(old, _)| old.config.sample_rate),
            ..Default::default()
        };
        let mut io = AudioIo::new(driver, renderer, backend.clone(), settings);
        if !null {
            io.open(request).context("opening audio output")?;
        }
        let (config, mut handle, retired) =
            rx.try_iter().last().context("audio not prepared")??;
        let collector = Collector::spawn(retired)?;
        let cache = match previous {
            Some((old, _)) if old.config.sample_rate == config.sample_rate => old.cache.clone(),
            Some((_, true)) => bail!(
                "Rate change would invalidate undo media. Reopen the saved project before changing rate."
            ),
            _ => super::project::decode(doc, path, config.sample_rate, warnings)?,
        };
        let codec = super::project::Builtins;
        let processors = DspProcessorFactory::new();
        let forge = rizzdaw_cli::forge::ProjectForge::new(path, &codec, &processors);
        let plan = compile(
            doc,
            &MediaCacheProvider::new(cache.clone()),
            &forge,
            &NoPlugins,
            config,
        )
        .map_err(|r| anyhow!("compiling audio: {:?}", r.errors))?;
        warnings.extend(plan.report().warnings.iter().map(|w| w.message.clone()));
        let map = *plan.time_map();
        let plan = Arc::new(plan);
        handle.submit_plan(plan.clone())?;
        Ok(Self {
            io: Some(io),
            monitor,
            prepared: rx,
            lost: false,
            play_requested: false,
            handle,
            plan,
            _collector: collector,
            backend,
            config,
            head,
            last_head: Head::default(),
            accepted_revision: 1,
            map,
            cache,
            project: path.to_path_buf(),
            meters: MeterWindow::default(),
            plugins: Default::default(),
        })
    }

    // poll() can synchronously reopen the device and prepare a different engine.
    // The plan, media rate and handle all belong to the original engine. Tear
    // down the stream instead of accepting edits against those stale objects.
    fn poll_connected(&mut self) -> bool {
        if let Some(io) = &mut self.io {
            io.poll();
            self.lost = matches!(io.state(), IoState::Lost { .. });
            if !self.lost
                && matches!(self.prepared.try_recv(), Err(mpsc::TryRecvError::Empty))
                && !self.handle.status().snapshot().fault_reset
                && !self.backend.snapshot().fault_reset
            {
                return true;
            }
            self.io = None;
            self.play_requested = false;
        }
        false
    }

    pub(super) fn ensure_ready(&mut self) -> Result<()> {
        if self.poll_connected() {
            return Ok(());
        }
        if self.lost {
            bail!("audio device lost; reopen project");
        }
        bail!("audio fault or engine replacement; reopen project")
    }

    #[cfg(test)]
    pub(super) fn inject_fault(&self, backend: bool) {
        if backend {
            self.backend.set_fault_reset(true);
        } else {
            self.handle.status().set_fault_reset(true);
        }
    }

    /// An accepted Play precedes device telemetry; an accepted Stop can
    /// precede the end of the stop fade. Guard both intervals.
    pub(super) fn playback_pending_or_active(&self) -> bool {
        self.play_requested || self.handle.status().snapshot().playing
    }

    pub fn send(&mut self, command: TransportCmd) -> Result<()> {
        self.ensure_ready()?;
        self.handle.transport(command)?;
        // Mirror EngineHandle's nonzero command_ticket (starts at 1).
        // All Rune transport submissions go through this successful push.
        self.accepted_revision = self.accepted_revision.wrapping_add(1).max(1);
        // Only a successfully queued Stop can cancel a queued Play.
        match command {
            TransportCmd::Play => self.play_requested = true,
            TransportCmd::Stop => self.play_requested = false,
            TransportCmd::Seek(_) | TransportCmd::SetLoop(..) => {}
        }
        Ok(())
    }

    // Same scalar parameter path as the desktop. Retain the pinned plan's
    // atomic parameter block, never borrow a processor on the UI thread.
    pub fn write_param(&self, device: rizz_core::DeviceId, key: &str, value: f32) -> bool {
        let (Some(block), Some(descs)) = (
            self.plan.device_params(device),
            self.plan.device_param_descs(device),
        ) else {
            return false;
        };
        let Some((index, desc)) = descs.iter().enumerate().find(|(_, d)| d.key == key) else {
            return false;
        };
        block.set(index, desc.clamp(value));
        true
    }

    pub fn fast_mix(&mut self, command: &EditCommand) -> Result<bool> {
        if let EditCommand::SetParam { device, key, value } = command {
            self.ensure_ready()?;
            return Ok(self.write_param(*device, key, *value));
        }
        if let EditCommand::SetMasterVolume { volume_db } = command {
            self.ensure_ready()?;
            self.plan
                .master_mix_params()
                .set(MIX_VOLUME_SLOT, volume_db.get().max(VOLUME_FLOOR_DB));
            return Ok(true);
        }
        let EditCommand::SetTrackMix { track, mix } = command else {
            return Ok(false);
        };
        self.ensure_ready()?;
        let Some(params) = self.plan.track_mix_params(*track) else {
            return Ok(false);
        };
        match mix {
            TrackMix::Volume(db) => params.set(MIX_VOLUME_SLOT, db.get().max(VOLUME_FLOOR_DB)),
            TrackMix::Pan(pan) => params.set(MIX_PAN_SLOT, *pan),
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub fn rebuild(&mut self, doc: &Document) -> Result<()> {
        // Compilation can fall back to the compatibility WAV, or skip a
        // disabled slot. Neither permits an unsavable wrapper in history.
        // Check the score in memory before touching the host or live plan.
        for track in doc.tracks() {
            let Some(slot) = track.native_instrument() else {
                continue;
            };
            if super::forge::live_midi(track) {
                // Plan compilation skips disabled MIDI. Use the same in-memory
                // validation as Save; never resolve a print file during rebuild.
                if !slot.enabled {
                    let dsp = DspProcessorFactory::new();
                    let forge = rizzdaw_cli::forge::ProjectForge::new(
                        &self.project,
                        &super::project::Builtins,
                        &dsp,
                    );
                    forge.verify(doc, track, slot).with_context(|| {
                        format!("Keep valid MIDI on disabled Forge track {}", track.name())
                    })?;
                }
            } else {
                let map = ConstantTempoMap::new(doc.tempo(), self.config.sample_rate)?;
                rizz_engine::forge_score::read(doc, track, slot.id, &map, &mut Default::default())
                    .map_err(|why| {
                        anyhow!("Keep the Forge print on {} intact: {why}", track.name())
                    })?;
            }
        }
        self.ensure_ready()?;
        let transition = self.plugins.transition(doc);
        let doc = transition.as_ref().unwrap_or(doc);
        let live = self.plugins.checkpoint();
        let result = self.submit(doc);
        if result.is_err() {
            self.plugins.rollback(&live);
        }
        result
    }

    fn submit(&mut self, doc: &Document) -> Result<()> {
        self.plugins.prepare(doc)?;
        let codec = super::project::Builtins;
        let processors = DspProcessorFactory::new();
        let forge = rizzdaw_cli::forge::ProjectForge::new(&self.project, &codec, &processors);
        let plan = recompile(
            doc,
            &MediaCacheProvider::new(self.cache.clone()),
            &forge,
            &rizz_engine::plugin_node::ClapPluginProvider::new(&self.plugins.host),
            self.config,
            &self.plan,
        )
        .map_err(|r| anyhow!("recompiling audio: {:?}", r.errors))?;
        self.plugins.validate(doc, &plan)?;
        let plan = Arc::new(plan);
        self.ensure_ready()?;
        self.handle.submit_plan(plan.clone())?;
        self.map = *plan.time_map();
        self.plan = plan;
        self.plugins.retire(doc);
        Ok(())
    }

    pub fn telemetry(&mut self) -> Telemetry {
        if self.ensure_ready().is_err() {
            return Telemetry {
                status: EngineStatusSnapshot {
                    fault_reset: !self.lost,
                    ..Default::default()
                },
                device_lost: self.lost,
                null_audio: true,
                ..Default::default()
            };
        }
        if let Some(head) = self.head.read() {
            self.last_head = head;
        }
        let mut status = self.handle.status().snapshot();
        status.playing = self.last_head.playing;
        status.position_samples = self.last_head.samples;
        let backend = self.backend.snapshot();
        status.sample_rate = self.config.sample_rate;
        status.block_size = backend.block_size;
        status.xrun_count = status.xrun_count.saturating_add(backend.xrun_count);
        status.fault_reset |= backend.fault_reset;
        self.meters
            .drain(std::iter::from_fn(|| self.handle.pop_meter()));
        let mut tracks = HashMap::with_capacity(self.meters.frames.len());
        for &frame in self.meters.frames.values() {
            if let MeterTarget::Track(id) = frame.target {
                tracks.insert(id, frame);
            }
        }
        let mut scope = Vec::new();
        while let Some(sample) = self.handle.pop_scope() {
            scope.push(sample);
        }
        Telemetry {
            status,
            position_ticks: self.last_head.ticks,
            transport_revision: self.last_head.revision,
            transport_deferred: self.last_head.deferred,
            tracks,
            master: self.meters.frames.get(&MeterTarget::Master).copied(),
            meter_serial: self.meters.serial,
            scope,
            null_audio: !matches!(
                self.io.as_ref().map(AudioIo::state),
                Some(IoState::Running { .. })
            ),
            device_lost: false,
        }
    }
}

impl super::DocumentController {
    /// Latest accepted transport revision and requested playback state.
    /// Neither implies that a callback has run yet.
    pub fn requested_transport(&self) -> (u64, bool) {
        (self.audio.accepted_revision, self.audio.play_requested)
    }

    pub fn output_name(&self) -> &str {
        match self.audio.io.as_ref().map(AudioIo::state) {
            Some(IoState::Running { device_name, .. }) => device_name,
            None | Some(IoState::Lost { .. }) => "Device unavailable",
            _ => "Silent driver",
        }
    }

    pub fn configure_output(&mut self, request: Option<AudioSettings>) -> Result<()> {
        let driver: Box<dyn AudioBackend> = if request.is_some() {
            Box::new(CpalBackend::new()?)
        } else {
            Box::new(FakeBackend::new())
        };
        self.replace_output(request, driver)
    }

    pub(super) fn replace_output(
        &mut self,
        request: Option<AudioSettings>,
        driver: Box<dyn AudioBackend>,
    ) -> Result<()> {
        anyhow::ensure!(
            !self.needs_plugin_poll(),
            "Reopen with effects offline to change output"
        );
        anyhow::ensure!(!self.history.in_gesture(), "Finish the current edit first");
        // Play can still be queued when the device fails. Retry may precede
        // the next telemetry poll; only a live engine can finish a stop fade.
        if self.audio.playback_pending_or_active() && self.audio.poll_connected() {
            bail!("Stop playback to change output");
        }
        // Stage the stream, engine, and immutable render plan before touching
        // the existing output. At the same rate, retain media from undo too.
        let mut warnings = Vec::new();
        let mut staged = Audio::configured(
            self.project(),
            self.source(),
            request.is_none(),
            &mut warnings,
            driver,
            request.unwrap_or_default(),
            Some((
                &self.audio,
                self.history.can_undo() || self.history.can_redo(),
            )),
            #[cfg(test)]
            None,
        )?;
        staged.ensure_ready()?;
        if !Arc::ptr_eq(&staged.cache, &self.audio.cache) {
            self.import_remaining =
                super::project::snapshot_limit(self.project(), staged.config.sample_rate)?;
        }
        staged.plugins.host.adopt_cache(self.plugin_cache().clone());
        self.audio = staged;
        self.warnings = warnings;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::{ProjectId, ProjectMeta};

    fn empty_doc() -> Document {
        Document::new(ProjectMeta::new(
            ProjectId::new(),
            "Audio fallback",
            "2026-01-01T00:00:00Z",
            "0.1.0",
        ))
    }

    #[test]
    fn missing_output_device_falls_back_to_null_with_warning() -> Result<()> {
        let doc = empty_doc();
        let source = std::env::temp_dir().join("audio-fallback.rizz");
        let mut warnings = Vec::new();
        let mut audio = Audio::start_recovering(
            &doc,
            &source,
            &mut warnings,
            Err(anyhow::anyhow!("simulated absent device")),
        )?;
        assert!(
            audio.telemetry().null_audio,
            "falls back to the null driver"
        );
        assert!(
            warnings
                .iter()
                .any(|w| w.contains("No audio output device")),
            "the musician sees why playback is silent: {warnings:?}"
        );
        assert!(
            warnings.iter().any(|w| w.contains("Settings")),
            "the warning points at the retry path: {warnings:?}"
        );
        Ok(())
    }

    #[test]
    fn failing_output_open_also_degrades_to_null() -> Result<()> {
        // Even when a device exists but the stream cannot be opened (driver
        // error, exclusive-mode grab), the project still opens — silent —
        // rather than refusing to load the musician's work.
        let doc = empty_doc();
        let source = std::env::temp_dir().join("audio-fallback.rizz");
        let mut warnings = Vec::new();
        let backend = FakeBackend::new();
        backend.add_device(rizz_audio_io::fake::FakeDevice::new("test", "Test"));
        backend.set_default(Some("test"));
        backend.set_fail_open(Some(rizz_audio_io::AudioIoError::NoDevice));
        let mut audio = Audio::start_recovering(
            &doc,
            &source,
            &mut warnings,
            Ok(Box::new(backend) as Box<dyn AudioBackend>),
        )?;
        assert!(
            audio.telemetry().null_audio,
            "open failure falls back to the null driver"
        );
        assert!(
            warnings.iter().any(|w| w.contains("failed to start")),
            "the warning names the open failure: {warnings:?}"
        );
        Ok(())
    }

    #[test]
    fn working_device_stays_real_without_warnings() -> Result<()> {
        let doc = empty_doc();
        let source = std::env::temp_dir().join("audio-fallback.rizz");
        let mut warnings = Vec::new();
        let backend = FakeBackend::new();
        backend.add_device(rizz_audio_io::fake::FakeDevice::new("test", "Test"));
        backend.set_default(Some("test"));
        let mut audio = Audio::start_recovering(
            &doc,
            &source,
            &mut warnings,
            Ok(Box::new(backend) as Box<dyn AudioBackend>),
        )?;
        assert!(
            !audio.telemetry().null_audio,
            "a working device never falls back"
        );
        assert!(warnings.is_empty(), "no fallback warnings: {warnings:?}");
        Ok(())
    }
}
