//! Manual and bounded audio takes. The shipping worker owns the device, callback,
//! queue, create-new WAV writer, loss checks, final drain and worker join.
use super::{ClipId, Controller, EditCommand, TrackId, apply, project};
use anyhow::{Context, Result, ensure};
use rizz_core::{
    Clip, ConstantTempoMap, MediaId, MediaRef, ProjectId, Samples, Ticks, TimeMap,
    document::Blake3Hex, time::TICKS_PER_BAR,
};
use rizz_media::{ImportOptions, import::VerifiedSnapshot};
use rizz_persist::paths::canonical_path;
use std::path::{Path, PathBuf};
use std::sync::Arc;

// The shared worker's own unit tests depend on the desktop composition root.
// Rune library tests inject a deterministic input instead of opening hardware.
#[cfg(not(test))]
mod native;

/// Stable CPAL id and display name. Enumeration never starts a stream.
pub struct InputDevice {
    pub id: String,
    pub name: String,
}

/// May block inside the host driver. Call on a background thread.
pub fn input_devices() -> Result<Vec<InputDevice>, String> {
    #[cfg(not(test))]
    {
        native::devices()
    }
    #[cfg(test)]
    Err("Hardware capture disabled in unit tests".into())
}

pub const MAX_BARS: u16 = 128;
pub const MAX_PASSES: u16 = 8;
/// Largest magnitude of a future-take recording offset, in milliseconds.
/// Mirrors the Classic recorder's manual and timing-check bound.
pub const MAX_OFFSET_MS: i32 = 1000;
const MAX_WAV_BYTES: u64 = 64 << 20;

// The shipping writer uses hound's 68-byte extensible float WAV header.
// Absolute endpoints matter: even adjacent equal-tick passes can differ by a frame.
fn check_pass_sizes(stereo: bool, endpoints: impl IntoIterator<Item = u64>) -> Result<(), String> {
    let max_frames = (MAX_WAV_BYTES - 68) / if stereo { 8 } else { 4 };
    let mut previous = 0;
    for end in endpoints {
        if end <= previous {
            return Err("Choose a longer recording range closer to project start".into());
        }
        if end - previous > max_frames {
            return Err(
                "Take would exceed 64 MiB at this input rate. Shorten the recording range.".into(),
            );
        }
        previous = end;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Length {
    Manual,
    Bars(u16),
    /// Take the project loop edges at Start; transport remains stopped.
    PunchLoop,
}

#[derive(Clone)]
pub struct Settings {
    /// None follows the system default. Never fall back from a named device.
    pub device: Option<String>,
    /// Zero-based first channel. Stereo uses this and the next channel.
    pub channel: u16,
    pub stereo: bool,
    pub count_bars: u8,
    pub through_take: bool,
    pub volume: u8,
    pub length: Length,
    pub passes: u16,
    /// Future-take input timing offset in whole milliseconds, bounded to
    /// ±[`MAX_OFFSET_MS`]. Negative offsets shift earlier (audio before project
    /// start is trimmed), positive offsets shift later; existing takes and WAV
    /// files are never changed by this setting.
    pub offset_ms: i32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            device: None,
            channel: 0,
            stereo: false,
            count_bars: 0,
            through_take: false,
            volume: 50,
            length: Length::Manual,
            passes: 1,
            offset_ms: 0,
        }
    }
}

#[derive(Clone, Copy)]
struct Plan {
    punch: Option<(i64, i64)>,
    duration: Option<i64>,
    passes: u16,
}

impl Settings {
    /// Validate a future-take offset against the shared ±1000 ms bound.
    pub fn validate_offset(offset_ms: i32) -> Result<(), String> {
        if (-MAX_OFFSET_MS..=MAX_OFFSET_MS).contains(&offset_ms) {
            Ok(())
        } else {
            Err("Recording offset must be within ±1000 ms".into())
        }
    }

    fn plan(&self, ctl: &Controller) -> Result<Plan> {
        if let Err(error) = Self::validate_offset(self.offset_ms) {
            return Err(anyhow::Error::msg(error));
        }
        ensure!((1..=MAX_PASSES).contains(&self.passes), "Choose 1–8 passes");
        let (punch, duration) = match self.length {
            Length::Manual => {
                ensure!(self.passes == 1, "Multiple passes need a fixed length");
                (None, None)
            }
            Length::Bars(n) => (None, Some(i64::from(n) * TICKS_PER_BAR)),
            Length::PunchLoop => {
                let (Ticks(a), Ticks(b)) = ctl
                    .project()
                    .loop_range()
                    .context("Set a loop range before punching")?;
                ensure!(a >= 0 && b > a, "Invalid punch range");
                (Some((a, b)), Some(b - a))
            }
        };
        if let Some(len) = duration {
            let passes = i64::from(self.passes);
            ensure!(
                len > 0
                    && len <= i64::from(MAX_BARS) * TICKS_PER_BAR / passes
                    && punch.is_none_or(|(start, _)| start.checked_add(len * passes).is_some()),
                "Choose a positive duration up to 128 bars total"
            );
        }
        Ok(Plan {
            punch,
            duration,
            passes: self.passes,
        })
    }
}

struct Pass {
    path: PathBuf,
    tick: i64,
    spec: hound::WavSpec,
    frames: u32,
}

struct Verified {
    file: Pass,
    hash: Blake3Hex,
}

struct Failure {
    reason: String,
    paths: Vec<PathBuf>,
}

impl From<String> for Failure {
    fn from(reason: String) -> Self {
        Self {
            reason,
            paths: Vec::new(),
        }
    }
}

type Delivery = Result<Vec<Pass>, Failure>;
type Progress = (i64, i64, &'static str, Arc<[f32]>);

trait Input {
    fn stop(&mut self);
    fn poll(&mut self) -> Option<Delivery>;
    fn progress(&self, bpm: f64) -> Option<Progress>;
    fn pass(&self) -> u16 {
        1
    }
    fn beats_left(&self) -> u8 {
        0
    }
    fn click_error(&self) -> Option<&str> {
        None
    }
}

#[derive(Clone, Copy)]
struct Target {
    project: ProjectId,
    track: TrackId,
}

impl Target {
    fn check(self, ctl: &Controller) -> Result<()> {
        ensure!(ctl.project().meta().id == self.project, "Project changed");
        let track = ctl
            .project()
            .track(self.track)
            .context("Armed track missing")?;
        rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)
    }
}

fn fingerprint(path: &Path) -> Result<Blake3Hex> {
    let meta = path.symlink_metadata()?;
    ensure!(meta.is_file() && meta.len() > 0, "Missing or empty take");
    ensure!(
        meta.len() <= MAX_WAV_BYTES,
        "WAV exceeds the 64 MiB import limit. Split a copy into smaller files before importing."
    );
    Ok(rizz_media::to_hex(&rizz_media::hash_file(path)?))
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    Armed(Target),
    Running {
        target: Target,
        input: Box<dyn Input>,
        tick: i64,
        bpm: f64,
        plan: Plan,
        stopping: bool,
        cancel: bool,
    },
    Ready {
        target: Target,
        tick: i64,
        files: Vec<Verified>,
        bpm: f64,
        duration: Option<i64>,
    },
    Unimportable {
        target: Target,
        tick: i64,
        paths: Vec<PathBuf>,
        selected: usize,
        reason: String,
    },
}

#[derive(Default)]
pub struct Capture(Stage);

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Armed,
    Recording,
    Opening,
    Finalizing,
    Ready,
    Unimportable,
}

impl Capture {
    pub fn phase(&self) -> Phase {
        match &self.0 {
            Stage::Idle => Phase::Idle,
            Stage::Armed(_) => Phase::Armed,
            Stage::Running { stopping: true, .. } => Phase::Finalizing,
            Stage::Running { input, bpm, .. } => match input.progress(*bpm) {
                Some((_, _, "Recording", _)) => Phase::Recording,
                Some((_, _, "Finalizing", _)) => Phase::Finalizing,
                _ => Phase::Opening,
            },
            Stage::Ready { .. } => Phase::Ready,
            Stage::Unimportable { .. } => Phase::Unimportable,
        }
    }

    pub fn track(&self) -> Option<TrackId> {
        match &self.0 {
            Stage::Idle => None,
            Stage::Armed(target)
            | Stage::Running { target, .. }
            | Stage::Ready { target, .. }
            | Stage::Unimportable { target, .. } => Some(target.track),
        }
    }

    pub fn tick(&self) -> Option<i64> {
        match &self.0 {
            Stage::Running { tick, .. }
            | Stage::Ready { tick, .. }
            | Stage::Unimportable { tick, .. } => Some(*tick),
            _ => None,
        }
    }

    pub fn progress(&self) -> Option<(f64, Arc<[f32]>)> {
        let Stage::Running { input, bpm, .. } = &self.0 else {
            return None;
        };
        let (_, ticks, _, peaks) = input.progress(*bpm)?;
        Some((
            ticks as f64 * 60. / (*bpm * rizz_core::time::PPQ as f64),
            peaks,
        ))
    }

    pub fn path(&self) -> Option<&Path> {
        match &self.0 {
            Stage::Ready { files, .. } => files.first().map(|v| v.file.path.as_path()),
            Stage::Unimportable {
                paths, selected, ..
            } => paths.get(*selected).map(PathBuf::as_path),
            _ => None,
        }
    }

    /// One-based selection among all WAVs returned by a failed writer batch.
    pub fn recovery_file(&self) -> Option<(usize, usize)> {
        match &self.0 {
            Stage::Unimportable {
                paths, selected, ..
            } => Some((*selected + 1, paths.len())),
            _ => None,
        }
    }

    pub fn next_recovery_file(&mut self) {
        if let Stage::Unimportable {
            paths, selected, ..
        } = &mut self.0
            && !paths.is_empty()
        {
            *selected = (*selected + 1) % paths.len();
        }
    }

    pub fn pass(&self) -> u16 {
        match &self.0 {
            Stage::Running { input, .. } => input.pass(),
            Stage::Ready { files, .. } => files.len() as u16,
            _ => 0,
        }
    }

    pub fn import_error(&self) -> Option<&str> {
        match &self.0 {
            Stage::Unimportable { reason, .. } => Some(reason),
            _ => None,
        }
    }

    pub fn beats_left(&self) -> u8 {
        match &self.0 {
            Stage::Running {
                input,
                stopping: false,
                ..
            } => input.beats_left(),
            _ => 0,
        }
    }

    pub fn click_error(&self) -> Option<&str> {
        match &self.0 {
            Stage::Running { input, .. } => input.click_error(),
            _ => None,
        }
    }

    pub fn arm(&mut self, ctl: &mut Controller, track: TrackId) -> Result<()> {
        ensure!(
            matches!(self.0, Stage::Idle),
            "Cancel the previous take first"
        );
        let frame = ctl.telemetry();
        ensure!(
            !frame.null_audio && !frame.device_lost && !frame.status.fault_reset,
            "Recording requires a live audio device"
        );
        let target = Target {
            project: ctl.project().meta().id,
            track,
        };
        target.check(ctl)?;
        self.0 = Stage::Armed(target);
        Ok(())
    }

    pub fn start(&mut self, ctl: &mut Controller, stereo: bool) -> Result<()> {
        self.start_configured(
            ctl,
            Settings {
                stereo,
                ..Settings::default()
            },
        )
    }

    pub fn start_configured(&mut self, ctl: &mut Controller, settings: Settings) -> Result<()> {
        // Bound before the shared worker adds the route width to a u16.
        ensure!(settings.channel < 64, "Choose a first channel from 1 to 64");
        ensure!(settings.count_bars <= 2, "Choose up to two count-in bars");
        ensure!(settings.volume <= 100, "Click level exceeds 100%");
        let plan = settings.plan(ctl)?;
        self.start_plan(ctl, plan, move |folder, bpm, tick| {
            #[cfg(not(test))]
            {
                native::open(folder, bpm, tick, settings, plan.punch)
            }
            #[cfg(test)]
            {
                let _ = (folder, bpm, tick, settings);
                anyhow::bail!("Hardware capture disabled in unit tests")
            }
        })
    }

    #[cfg(test)]
    fn start_with(
        &mut self,
        ctl: &mut Controller,
        open: impl FnOnce(PathBuf, f64, i64) -> Result<Box<dyn Input>>,
    ) -> Result<()> {
        let plan = Settings::default().plan(ctl)?;
        self.start_plan(ctl, plan, open)
    }

    fn start_plan(
        &mut self,
        ctl: &mut Controller,
        plan: Plan,
        open: impl FnOnce(PathBuf, f64, i64) -> Result<Box<dyn Input>>,
    ) -> Result<()> {
        let Stage::Armed(target) = self.0 else {
            anyhow::bail!("Arm a track first")
        };
        target.check(ctl)?;
        let frame = ctl.telemetry();
        ensure!(
            !frame.null_audio && !frame.device_lost && !frame.status.fault_reset,
            "Recording requires a live audio device"
        );
        ensure!(
            !frame.status.playing && !ctl.audio.playback_pending_or_active(),
            "Stop playback before recording"
        );
        let tick = plan.punch.map_or(frame.position_ticks.max(0), |(a, _)| a);
        if let Some(duration) = plan.duration {
            check_end(ctl, tick, duration)?;
        }
        let bpm = ctl.project().tempo().get();
        let folder = canonical_path(ctl.source().parent().context("No project folder")?)?;
        ensure!(folder.to_str().is_some(), "Recording folder must be UTF-8");
        self.0 = Stage::Running {
            target,
            input: open(folder, bpm, tick)?,
            tick,
            bpm,
            plan,
            stopping: false,
            cancel: false,
        };
        Ok(())
    }

    pub fn stop(&mut self) {
        if let Stage::Running {
            input, stopping, ..
        } = &mut self.0
            && !*stopping
        {
            *stopping = true;
            input.stop();
        }
    }

    /// Even on cancel, wait for the writer and preserve any WAV it has saved.
    /// Removing a file by name here could delete a replacement or imported WAV.
    pub fn cancel(&mut self) {
        self.stop();
        if let Stage::Running { cancel, .. } = &mut self.0 {
            *cancel = true;
        } else {
            self.0 = Stage::Idle;
        }
    }

    pub fn running(&self) -> bool {
        matches!(self.0, Stage::Running { .. })
    }

    pub fn poll(&mut self) -> Result<()> {
        let Stage::Running {
            input,
            target,
            cancel,
            plan,
            tick,
            bpm,
            ..
        } = &mut self.0
        else {
            return Ok(());
        };
        let Some(delivery) = input.poll() else {
            return Ok(());
        };
        let (target, cancel, plan, tick, bpm) = (*target, *cancel, *plan, *tick, *bpm);
        self.0 = Stage::Idle;
        let mut failed = |paths: Vec<PathBuf>, selected: usize, reason: String| {
            if !paths.is_empty() {
                self.0 = Stage::Unimportable {
                    target,
                    tick,
                    paths,
                    selected,
                    reason: reason.clone(),
                };
            }
            Err(anyhow::Error::msg(reason))
        };
        let batch = match delivery {
            Err(e) if cancel && e.paths.is_empty() && e.reason == "Recording cancelled" => {
                return Ok(());
            }
            Err(e) => return failed(e.paths, 0, e.reason),
            Ok(_) if cancel => return Ok(()),
            Ok(batch) => batch,
        };
        let paths = batch.iter().map(|file| file.path.clone()).collect();
        if batch.len() != usize::from(plan.passes) {
            return failed(paths, 0, "Incomplete pass set".into());
        }
        let mut files = Vec::new();
        for (i, file) in batch.into_iter().enumerate() {
            if file.tick != tick {
                return failed(paths, i, "Unexpected take position".into());
            }
            let hash = match fingerprint(&file.path) {
                Ok(hash) => hash,
                Err(error) => return failed(paths, i, format!("{error:#}")),
            };
            files.push(Verified { file, hash });
        }
        self.0 = Stage::Ready {
            target,
            tick,
            files,
            bpm,
            duration: plan.duration,
        };
        Ok(())
    }

    pub fn commit(&mut self, ctl: &mut Controller) -> Result<ClipId> {
        let Stage::Ready {
            target,
            tick,
            files,
            bpm,
            duration,
        } = &self.0
        else {
            anyhow::bail!("No finished take")
        };
        target.check(ctl)?;
        ensure!(
            duration.is_none() || ctl.project().tempo().get() == *bpm,
            "Restore recording tempo before committing"
        );
        let clip = commit_files(ctl, target.track, *tick, *duration, files)?;
        self.0 = Stage::Idle;
        Ok(clip)
    }
}

fn check_end(ctl: &Controller, tick: i64, duration: i64) -> Result<i64> {
    let end = tick
        .checked_add(duration)
        .context("Take end out of range")?;
    ensure!(
        tick >= 0
            && duration > 0
            && ctl.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
        "Take out of range"
    );
    Ok(end)
}

// The same placement exclusions as WAV import, including the legacy side map.
fn placement(
    data: &rizz_core::Passthrough,
    legacy: Option<&serde_json::Map<String, serde_json::Value>>,
) -> Result<()> {
    let fields: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(data.as_json().unwrap_or("{}"))?;
    for map in std::iter::once(&fields).chain(legacy) {
        ensure!(
            ["locked", "org.rizzdaw.locked"]
                .iter()
                .all(|k| map.get(*k).is_none_or(|v| v.as_bool() == Some(false))),
            "Track or clip is locked"
        );
        ensure!(
            !map.contains_key("org.rizzdaw.comp.v1")
                && !map.contains_key("org.rizzdaw.crossfade.v1"),
            "Resolve comps and crossfades first"
        );
    }
    Ok(())
}

// Unlike arbitrary WAV import we already know the exact geometry from the
// joined writer. Reserve all resident planes before decoding the first pass.
fn commit_files(
    ctl: &mut Controller,
    track: TrackId,
    tick: i64,
    duration: Option<i64>,
    files: &[Verified],
) -> Result<ClipId> {
    ctl.audio.ensure_ready()?;
    let target = ctl.project().track(track).context("Missing track")?;
    placement(target.passthrough(), ctl.extensions.tracks.get(&track))?;
    for clip in target.clips() {
        placement(clip.passthrough(), ctl.extensions.clips.get(&clip.id()))?;
    }
    let folder = canonical_path(ctl.source().parent().context("Missing project folder")?)?;
    let mut next = ctl.project().clone();
    let rate = ctl.audio.map.sample_rate();
    let mut remaining = ctl.import_remaining;
    let mut workspace = 0;
    let mut last = None;
    let mut ids = Vec::new();
    for (i, Verified { file, hash }) in files.iter().enumerate() {
        ensure!(
            fingerprint(&file.path)? == *hash,
            "Take changed since recording"
        );
        let spec = file.spec;
        let frames = u64::from(file.frames);
        let native = ConstantTempoMap::new(next.tempo(), spec.sample_rate)?;
        let len = native
            .samples_to_ticks(Samples(i64::from(file.frames)))
            .get();
        ensure!(duration.is_none_or(|d| d == len), "Unexpected take length");
        let end = check_end(ctl, tick, len)?;
        if files.len() > 1 {
            ensure!(
                target.clips().iter().all(|c| c.end().get() <= tick
                    || c.start().get() >= end
                    || (c.start().get() == tick && c.end().get() == end)),
                "Clear partial overlaps before stacking takes"
            );
        }
        let extra = if rate == spec.sample_rate {
            0
        } else {
            (frames * u64::from(rate)).div_ceil(u64::from(spec.sample_rate))
        };
        let cost = frames
            .checked_add(extra)
            .and_then(|n| n.checked_mul(4 * u64::from(spec.channels)))
            .context("Recording too large")?;
        remaining = remaining
            .checked_sub(cost)
            .context("Resident import budget exhausted")?;
        if extra != 0 {
            workspace = workspace.max(cost);
        }
        let id = MediaId::new();
        let mut media = MediaRef::new(
            id,
            file.path.to_str().context("Invalid path")?,
            hash.clone(),
            spec.channels,
            spec.sample_rate,
            frames,
        )?;
        if let Ok(relative) = file.path.strip_prefix(&folder) {
            media = media.with_path_relative(Some(
                relative
                    .to_string_lossy()
                    .replace(std::path::MAIN_SEPARATOR, "/"),
            ));
        }
        let name = if files.len() > 1 {
            format!("Take {}", i + 1)
        } else {
            file.path
                .file_stem()
                .context("Missing take name")?
                .to_string_lossy()
                .into_owned()
        };
        let clip = Clip::new(ClipId::new(), id, Ticks(tick), Ticks(len))?.with_name(name);
        last = Some(clip.id());
        ids.push(id);
        next = apply(&next, &EditCommand::AddMedia { media })?;
        next = apply(&next, &EditCommand::AddClip { track, clip })?;
    }
    let last = last.context("No takes")?;
    ensure!(remaining >= workspace, "Insufficient conversion workspace");
    let limit = project::admission(&next, rate, ctl.source())?
        .min(remaining)
        .min(MAX_WAV_BYTES);
    let mut warnings = Vec::new();
    let mut publish = || -> Result<()> {
        for (verified, id) in files.iter().zip(&ids) {
            let file = &verified.file;
            let snapshot = VerifiedSnapshot::capture(&file.path, &next.media()[id], limit)?;
            let wav = hound::WavReader::new(snapshot.bytes())?;
            ensure!(
                wav.spec() == file.spec && wav.duration() == file.frames,
                "Take geometry changed"
            );
            let decoded = snapshot.import(ImportOptions {
                engine_rate: Some(rate),
                cache: Some(ctl.audio.cache.clone()),
                ..Default::default()
            })?;
            warnings.extend(decoded.warnings.iter().map(ToString::to_string));
        }
        ctl.audio.rebuild(&next)
    };
    if let Err(error) = publish() {
        for id in ids {
            ctl.audio.cache.evict(id);
        }
        return Err(error);
    }
    ctl.warnings.extend(warnings);
    ctl.import_remaining = remaining;
    ctl.history.end_gesture();
    ctl.history.push("Record audio", next);
    Ok(last)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_audio_io::fake::{FakeBackend, FakeDevice};
    use std::fs;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct FakeInput {
        stopped: bool,
        result: Option<Delivery>,
    }

    impl Input for FakeInput {
        fn stop(&mut self) {
            self.stopped = true;
        }
        fn poll(&mut self) -> Option<Delivery> {
            if self.stopped {
                self.result.take()
            } else {
                None
            }
        }
        fn progress(&self, _: f64) -> Option<Progress> {
            Some((0, 192, "Recording", Arc::from([0.25])))
        }
    }

    fn setup() -> Result<(Folder, Controller, FakeBackend)> {
        let folder = Folder(std::env::temp_dir().join(format!("rec-{}", ProjectId::new())));
        fs::create_dir(&folder.0)?;
        let source = Controller::create(&folder.0.join("song.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        let mut take = Capture::default();
        assert!(take.arm(&mut ctl, track).is_err());
        assert!(take.phase() == Phase::Idle);
        let backend = FakeBackend::new();
        backend.add_device(FakeDevice::new("test", "Test"));
        backend.set_default(Some("test"));
        ctl.audio = super::super::Audio::with_backend(
            ctl.project(),
            &source,
            false,
            &mut vec![],
            Box::new(backend.clone()),
        )?;
        backend.render(256).unwrap();
        Ok((folder, ctl, backend))
    }

    fn fake_take(ctl: &mut Controller) -> Result<Capture> {
        fake_batch(ctl, Settings::default())
    }

    fn fake_batch(ctl: &mut Controller, settings: Settings) -> Result<Capture> {
        let track = ctl.project().tracks()[0].id();
        let mut take = Capture::default();
        take.arm(ctl, track)?;
        let plan = settings.plan(ctl)?;
        take.start_plan(ctl, plan, |folder, _, tick| {
            let path = folder.join("Take-test.wav");
            let mut wav = b"RIFF".to_vec();
            wav.extend(19236u32.to_le_bytes());
            wav.extend(b"WAVEfmt ");
            wav.extend(16u32.to_le_bytes());
            wav.extend([3, 0, 1, 0]);
            wav.extend(48000u32.to_le_bytes());
            wav.extend(192000u32.to_le_bytes());
            wav.extend([4, 0, 32, 0]);
            wav.extend(b"data");
            wav.extend(19200u32.to_le_bytes());
            for _ in 0..4800 {
                wav.extend(0.25f32.to_le_bytes());
            }
            let mut files = Vec::new();
            for i in 0..plan.passes {
                let path = if i == 0 {
                    path.clone()
                } else {
                    folder.join(format!("Take-{i}.wav"))
                };
                wav[44] = i as u8;
                fs::write(&path, &wav)?;
                files.push(Pass {
                    path,
                    tick,
                    spec: hound::WavSpec {
                        channels: 1,
                        bits_per_sample: 32,
                        sample_rate: 48000,
                        sample_format: hound::SampleFormat::Float,
                    },
                    frames: 4800,
                });
            }
            Ok(Box::new(FakeInput {
                stopped: false,
                result: Some(Ok(files)),
            }))
        })?;
        take.poll()?;
        assert!(take.phase() == Phase::Recording);
        assert!(take.commit(ctl).is_err());
        Ok(take)
    }

    #[test]
    fn punch_batch_is_one_comp_ready_edit_or_none() -> Result<()> {
        let (folder, mut ctl, backend) = setup()?;
        ctl.set_loop(Some((960, 1152)), true)?;
        backend.render(256).unwrap();
        let before = ctl.project().clone();
        let budget = ctl.import_remaining;
        let mut take = fake_batch(
            &mut ctl,
            Settings {
                length: Length::PunchLoop,
                passes: 2,
                ..Default::default()
            },
        )?;
        assert_eq!(take.tick(), Some(960));
        take.stop();
        take.poll()?;
        assert_eq!(take.pass(), 2);
        let path = folder.0.join("Take-1.wav");
        let bytes = fs::read(&path)?;
        fs::write(&path, b"replacement")?;
        assert!(take.commit(&mut ctl).is_err());
        fs::write(&path, bytes)?;
        ctl.import_remaining = 57_643; // two mono buffers plus one WAV, minus one byte
        assert!(take.commit(&mut ctl).is_err());
        assert_eq!(ctl.import_remaining, 57_643);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(take.phase() == Phase::Ready);
        ctl.import_remaining = budget;
        let id = take.commit(&mut ctl)?;
        let stack = ctl.take_stack(id)?;
        assert_eq!(stack.takes.len(), 2);
        assert_eq!(stack.takes[1].id(), id);
        assert_eq!(stack.regions, vec![(1, 960..1152)]);
        assert_eq!(ctl.import_remaining, budget - 38_400);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        assert_eq!(ctl.take_stack(id)?.takes.len(), 2);
        Ok(())
    }

    #[test]
    fn fixed_pass_preflight_includes_header_and_individual_rounded_lengths() {
        // 128 bars in 4/4 at 120 BPM, 48 kHz. Two 64-bar stereo passes fit.
        assert!(
            check_pass_sizes(true, [12_288_000])
                .unwrap_err()
                .contains("64 MiB")
        );
        assert!(check_pass_sizes(false, [12_288_000]).is_ok());
        assert!(check_pass_sizes(true, [6_144_000, 12_288_000]).is_ok());
        assert!(check_pass_sizes(false, [16_777_199]).is_ok());
        assert!(check_pass_sizes(false, [16_777_200]).is_err());
        assert!(check_pass_sizes(true, [8_388_599, 16_777_198]).is_ok());
        assert!(check_pass_sizes(true, [8_388_599, 16_777_199]).is_err());
    }

    #[test]
    fn interrupted_batch_keeps_every_path_without_offering_commit() -> Result<()> {
        let (folder, mut ctl, _backend) = setup()?;
        let paths = [folder.0.join("full.wav"), folder.0.join("partial.wav")];
        for path in &paths {
            fs::write(path, b"kept")?;
        }
        let mut take = Capture::default();
        let track = ctl.project().tracks()[0].id();
        take.arm(&mut ctl, track)?;
        let plan = Settings {
            length: Length::Bars(1),
            passes: 3,
            ..Default::default()
        }
        .plan(&ctl)?;
        take.start_plan(&mut ctl, plan, |_, _, _| {
            Ok(Box::new(FakeInput {
                stopped: true,
                result: Some(Err(Failure {
                    reason: "Input interrupted".into(),
                    paths: paths.to_vec(),
                })),
            }))
        })?;
        assert!(take.poll().is_err());
        assert_eq!(take.import_error(), Some("Input interrupted"));
        assert!(take.phase() == Phase::Unimportable);
        for (i, path) in paths.iter().enumerate() {
            assert_eq!(take.recovery_file(), Some((i + 1, 2)));
            assert_eq!(take.path(), Some(path.as_path()));
            assert!(take.commit(&mut ctl).is_err());
            take.next_recovery_file();
        }
        assert_eq!(take.path(), Some(paths[0].as_path()));
        take.cancel();
        assert!(take.phase() == Phase::Idle);
        assert!(!ctl.undo_stack().is_dirty());
        for path in paths {
            assert_eq!(fs::read(path)?, b"kept");
        }
        Ok(())
    }

    #[test]
    fn failed_verification_selects_bad_pass_and_keeps_earlier_pass() -> Result<()> {
        let (folder, mut ctl, _backend) = setup()?;
        let mut take = fake_batch(
            &mut ctl,
            Settings {
                length: Length::Bars(1),
                passes: 2,
                ..Default::default()
            },
        )?;
        let bad = canonical_path(&folder.0)?.join("Take-1.wav");
        fs::write(&bad, [])?;
        take.stop();
        assert!(take.poll().is_err());
        assert_eq!(take.path(), Some(bad.as_path()));
        assert_eq!(take.recovery_file(), Some((2, 2)));
        take.next_recovery_file();
        assert_eq!(
            take.path(),
            Some(canonical_path(&folder.0)?.join("Take-test.wav").as_path())
        );
        assert!(take.commit(&mut ctl).is_err());
        Ok(())
    }

    #[test]
    fn bounded_plans_obey_worker_limits() -> Result<()> {
        let (_folder, ctl, _backend) = setup()?;
        let plan = |length, passes| {
            Settings {
                length,
                passes,
                ..Default::default()
            }
            .plan(&ctl)
        };
        assert!(!Settings::default().stereo);
        assert_eq!(Settings::default().offset_ms, 0);
        assert!(Settings::validate_offset(-MAX_OFFSET_MS).is_ok());
        assert!(Settings::validate_offset(MAX_OFFSET_MS).is_ok());
        assert!(Settings::validate_offset(-MAX_OFFSET_MS - 1).is_err());
        assert!(Settings::validate_offset(MAX_OFFSET_MS + 1).is_err());
        assert_eq!(plan(Length::Bars(16), 8)?.duration, Some(61_440));
        for offset_ms in [-MAX_OFFSET_MS, MAX_OFFSET_MS] {
            assert!(
                Settings {
                    offset_ms,
                    ..Default::default()
                }
                .plan(&ctl)
                .is_ok()
            );
        }
        for (length, passes) in [
            (Length::Manual, 2),
            (Length::Bars(1), 0),
            (Length::Bars(0), 1),
            (Length::Bars(17), 8),
            (Length::Bars(1), 9),
        ] {
            assert!(plan(length, passes).is_err());
        }
        Ok(())
    }

    #[test]
    fn invalid_settings_cannot_reach_worker_or_consume_arm() -> Result<()> {
        let (_folder, mut ctl, _backend) = setup()?;
        let mut take = Capture::default();
        let track = ctl.project().tracks()[0].id();
        take.arm(&mut ctl, track)?;
        for (channel, count_bars, volume, reason) in [
            (u16::MAX, 0, 50, "channel"),
            (0, 3, 50, "count-in"),
            (0, 2, 101, "level"),
        ] {
            let settings = Settings {
                channel,
                count_bars,
                volume,
                stereo: true,
                ..Settings::default()
            };
            let error = take.start_configured(&mut ctl, settings).unwrap_err();
            assert!(error.to_string().contains(reason));
            assert!(take.phase() == Phase::Armed);
        }
        for offset_ms in [-MAX_OFFSET_MS - 1, MAX_OFFSET_MS + 1] {
            let settings = Settings {
                offset_ms,
                ..Settings::default()
            };
            let error = take.start_configured(&mut ctl, settings).unwrap_err();
            assert!(error.to_string().contains("offset"), "{error}");
            assert!(take.phase() == Phase::Armed);
        }
        Ok(())
    }

    #[test]
    fn failed_start_keeps_arm_and_worker_failure_cannot_commit() -> Result<()> {
        let (_folder, mut ctl, _backend) = setup()?;
        let mut take = Capture::default();
        let track = ctl.project().tracks()[0].id();
        take.arm(&mut ctl, track)?;
        let error = take.start_with(&mut ctl, |_, _, _| anyhow::bail!("spawn failed"));
        assert!(error.is_err());
        assert!(take.phase() == Phase::Armed);
        take.start_with(&mut ctl, |_, _, _| {
            Ok(Box::new(FakeInput {
                stopped: true,
                result: Some(Err(Failure::from("Input interrupted".to_owned()))),
            }))
        })?;
        assert_eq!(take.poll().unwrap_err().to_string(), "Input interrupted");
        assert!(take.phase() == Phase::Idle);
        assert!(take.commit(&mut ctl).is_err());
        assert!(!ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[test]
    fn stop_then_commit_pins_the_start_and_is_one_edit() -> Result<()> {
        let (_folder, mut ctl, backend) = setup()?;
        ctl.seek(960)?;
        backend.render(256).unwrap();
        let before = ctl.project().clone();
        let mut take = fake_take(&mut ctl)?;
        ctl.seek(0)?;
        backend.render(256).unwrap();
        take.stop();
        assert!(take.phase() == Phase::Finalizing);
        take.poll()?;
        assert!(take.phase() == Phase::Ready);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        let id = take.commit(&mut ctl)?;
        let clip = ctl.project().tracks()[0].clip(id).unwrap();
        assert_eq!((clip.start(), clip.length()), (Ticks(960), Ticks(192)));
        assert_eq!(ctl.native_audio(clip.media()).unwrap().frames(), 4800);
        assert!(take.commit(&mut ctl).is_err());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn oversized_take_stays_recoverable_until_dismissed() -> Result<()> {
        let (folder, mut ctl, _backend) = setup()?;
        let mut take = fake_take(&mut ctl)?;
        let path = canonical_path(&folder.0)?.join("Take-test.wav");
        let size = 64 * 1024 * 1024 + 1;
        fs::OpenOptions::new()
            .write(true)
            .open(&path)?
            .set_len(size)?;
        take.stop();
        assert!(take.poll().is_err());
        take.poll()?;
        assert!(take.phase() == Phase::Unimportable);
        assert!(!take.running());
        assert_eq!(take.path(), Some(path.as_path()));
        assert!(take.import_error().unwrap().contains("64 MiB"));
        assert!(take.commit(&mut ctl).is_err());
        let track = ctl.project().tracks()[0].id();
        assert!(take.arm(&mut ctl, track).is_err());
        assert!(!ctl.undo_stack().is_dirty());
        take.cancel();
        assert!(take.phase() == Phase::Idle);
        assert_eq!(fs::metadata(path)?.len(), size);
        Ok(())
    }

    #[test]
    fn cancel_drains_without_placing_or_deleting() -> Result<()> {
        let (folder, mut ctl, _backend) = setup()?;
        let mut take = fake_take(&mut ctl)?;
        take.cancel();
        assert!(take.running());
        take.poll()?;
        assert!(take.phase() == Phase::Idle);
        assert!(folder.0.join("Take-test.wav").is_file());
        assert!(!ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[test]
    fn replacement_after_stop_is_neither_imported_nor_deleted() -> Result<()> {
        let (_folder, mut ctl, _backend) = setup()?;
        let mut take = fake_take(&mut ctl)?;
        take.stop();
        take.poll()?;
        let path = take.path().unwrap().to_owned();
        let mut replacement = fs::read(&path)?;
        replacement[44] ^= 1;
        fs::write(&path, &replacement)?;
        assert!(take.commit(&mut ctl).is_err());
        assert!(take.phase() == Phase::Ready);
        take.cancel();
        assert_eq!(fs::read(path)?, replacement);
        assert!(!ctl.undo_stack().is_dirty());
        Ok(())
    }
}
