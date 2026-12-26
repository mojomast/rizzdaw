//! Bounded browser waveform decode and independent preview audition.
//!
//! Decode, peaks and level analysis run on a latest-wins worker. Audition uses
//! its own default-output CPAL stream and never shares the project transport
//! or engine callback. After stream setup the playback cursor performs no
//! allocation, locking, I/O or panicking indexing.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SizedSample, SupportedStreamConfig};
use rizz_media::{
    DecodeLimit, DecodedBuffer, PeakCache, PeakPyramid, resample_buffer,
    resample_buffer_with_progress,
};

mod level;
use level::preview_gain;

/// About 32 seconds at 44.1 kHz, and less at higher source rates.
pub const PREVIEW_MAX_FRAMES: u64 = 1_411_200;
pub const PREVIEW_MAX_PACKETS: u64 = 2_048;
pub const PREVIEW_CACHE_BYTES: usize = 32 << 20;
const NO_SEEK: u64 = u64::MAX;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PreviewKey {
    pub path: PathBuf,
    pub size: u64,
    pub modified_ms: u64,
}

pub struct PreviewData {
    pub key: PreviewKey,
    pub audio: Arc<DecodedBuffer>,
    /// Playback copy preconverted toward the current default output rate on the
    /// decode worker. Often this is the same allocation as `audio`.
    pub playback: Arc<DecodedBuffer>,
    /// Static audition metadata for `playback`; never applied to either buffer.
    trim: f32,
    pub peaks: Arc<PeakPyramid>,
    pub truncated: bool,
    pub expected_frames: Option<u64>,
    pub warnings: Vec<String>,
}

impl PreviewData {
    pub fn bytes(&self) -> usize {
        let audio = self.audio.frames() * self.audio.num_channels() * std::mem::size_of::<f32>();
        let playback =
            self.playback.frames() * self.playback.num_channels() * std::mem::size_of::<f32>();
        audio + usize::from(!Arc::ptr_eq(&self.audio, &self.playback)) * playback
    }

    pub fn duration_seconds(&self) -> f64 {
        self.audio.duration_secs()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum PreviewStatus {
    #[default]
    Idle,
    Loading(f32),
    Ready,
    Failed(String),
}

struct DecodeTask {
    generation: u64,
    key: PreviewKey,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    rx: mpsc::Receiver<Result<PreviewData, String>>,
    handle: Option<JoinHandle<()>>,
}

type Converted = (Arc<DecodedBuffer>, f32);

// One mismatch conversion per Browser, including cancelled work still retiring.
// The worker never owns a host, device, stream, UI, or permission to play.
struct Conversion {
    generation: u64,
    cancel: Arc<AtomicBool>,
    // Stop drops the receiver, including any completed but undelivered PCM.
    result: Option<mpsc::Receiver<Result<Converted, String>>>,
    handle: JoinHandle<()>,
}

impl Conversion {
    fn start(source: Arc<DecodedBuffer>, rate: u32, generation: u64) -> Result<Self, String> {
        if !conversion_fits(&source, rate) {
            return Err("preview exceeds output conversion limit".into());
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let (tx, result) = mpsc::sync_channel(1);
        let handle = std::thread::Builder::new()
            .name("browser-rate-conversion".into())
            .spawn(move || {
                let convert = move || {
                    let cancelled = || flag.load(Ordering::Acquire);
                    if cancelled() {
                        return Err("preview cancelled".into());
                    }
                    let converted = if source.sample_rate() == rate {
                        source
                    } else {
                        Arc::new(
                            resample_buffer_with_progress(&source, rate, &mut |_| !cancelled())
                                .map_err(|e| e.to_string())?,
                        )
                    };
                    let trim = measure(&converted, cancelled)?;
                    Ok((converted, trim))
                };
                let _ = tx.send(convert());
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            generation,
            cancel,
            result: Some(result),
            handle,
        })
    }
}

struct ProjectRecording {
    anchor: PathBuf,
    media: Arc<rizz_core::MediaRef>,
    native: Arc<DecodedBuffer>,
}

/// Latest-wins preview decoder, small bounded memory cache and audition owner.
pub struct BrowserPreview {
    peak_cache: Arc<PeakCache>,
    generation: u64,
    task: Option<DecodeTask>,
    conversion: Option<Conversion>,
    current: Option<Arc<PreviewData>>,
    status: PreviewStatus,
    cache: HashMap<PreviewKey, Arc<PreviewData>>,
    cache_order: VecDeque<PreviewKey>,
    cache_bytes: usize,
    audition: Audition,
    volume: f32,
    normalize: bool,
    looping: bool,
    wants_play: bool,
    start_fraction: f64,
    playback_error: Option<String>,
}

impl Drop for BrowserPreview {
    fn drop(&mut self) {
        self.stop();
        self.cancel_task();
    }
}

impl BrowserPreview {
    pub fn new(config_dir: impl Into<PathBuf>) -> Self {
        Self {
            peak_cache: Arc::new(PeakCache::new(config_dir.into().join("peaks"))),
            generation: 0,
            task: None,
            conversion: None,
            current: None,
            status: PreviewStatus::Idle,
            cache: HashMap::new(),
            cache_order: VecDeque::new(),
            cache_bytes: 0,
            audition: Audition::default(),
            volume: 0.8,
            normalize: false,
            looping: false,
            wants_play: false,
            start_fraction: 0.0,
            playback_error: None,
        }
    }

    pub fn volume(&self) -> f32 {
        self.volume
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.volume = finite(volume).clamp(0.0, 1.0);
        self.update_gain();
    }

    pub fn normalize(&self) -> bool {
        self.normalize
    }

    pub fn set_normalize(&mut self, enabled: bool) {
        self.normalize = enabled;
        self.update_gain();
    }

    fn trim(&self) -> Option<f32> {
        self.audition
            .playing
            .as_ref()
            .map(|p| p.trim)
            .or_else(|| self.current.as_ref().map(|data| data.trim))
    }

    /// The suggested trim excludes the user's independent volume control.
    pub fn normalization_db(&self) -> Option<f32> {
        self.trim().map(|trim| 20.0 * trim.log10())
    }

    fn update_gain(&mut self) {
        if let Some(playing) = &self.audition.playing {
            playing.shared.volume.store(
                preview_gain(self.volume, self.normalize, playing.trim).to_bits(),
                Ordering::Relaxed,
            );
        }
    }

    pub fn looping(&self) -> bool {
        self.looping
    }

    pub fn set_looping(&mut self, looping: bool) {
        self.looping = looping;
        self.audition.set_looping(looping);
    }

    pub fn status(&self) -> &PreviewStatus {
        &self.status
    }

    pub fn current(&self) -> Option<&Arc<PreviewData>> {
        self.current.as_ref()
    }

    pub fn playback_error(&self) -> Option<&str> {
        self.playback_error.as_deref()
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.current
            .as_ref()
            .map(|data| data.key.path.as_path())
            .or_else(|| self.task.as_ref().map(|task| task.key.path.as_path()))
    }

    pub fn peak_cache(&self) -> Arc<PeakCache> {
        self.peak_cache.clone()
    }

    pub fn is_busy(&self) -> bool {
        self.task.is_some()
    }

    /// Select a file. `size` and `modified_ms` come from directory/index
    /// metadata already collected on a worker, so this method performs no I/O.
    pub fn select(&mut self, path: impl Into<PathBuf>, size: u64, modified_ms: u64) {
        self.select_with_output(path, size, modified_ms, true);
    }

    /// Select a file, optionally reusing the last successful playback rate.
    /// Silent/null environments must pass `false` so waveform decoding remains
    /// independent of an unavailable or slow audio device service.
    pub fn select_with_output(
        &mut self,
        path: impl Into<PathBuf>,
        size: u64,
        modified_ms: u64,
        output_enabled: bool,
    ) {
        let key = PreviewKey {
            path: path.into(),
            size,
            modified_ms,
        };
        self.start_decode(key, None, output_enabled);
    }

    /// The display path is only a hint. Resolve and check the PCM in the same
    /// cancellable task as decoding; never reuse a path-stamped file preview.
    pub fn select_project(
        &mut self,
        hint: &Path,
        anchor: &Path,
        media: Arc<rizz_core::MediaRef>,
        native: Arc<DecodedBuffer>,
        output_enabled: bool,
    ) {
        self.clear();
        let key = PreviewKey {
            path: hint.to_owned(),
            size: 0,
            modified_ms: 0,
        };
        let recording = ProjectRecording {
            anchor: anchor.to_owned(),
            media,
            native,
        };
        self.start_decode(key, Some(recording), output_enabled);
    }

    fn start_decode(
        &mut self,
        key: PreviewKey,
        project: Option<ProjectRecording>,
        output_enabled: bool,
    ) {
        if self.current.as_ref().is_some_and(|data| data.key == key)
            || self.task.as_ref().is_some_and(|task| task.key == key)
        {
            return;
        }
        self.stop();
        self.cancel_task();
        self.generation = self.generation.wrapping_add(1).max(1);
        self.current = None;
        self.playback_error = None;
        self.start_fraction = 0.0;
        self.wants_play = true;
        // Audition policy is the shared rizz-vm semantics: files the catalogue
        // model recognizes as loops start out looping, everything else starts
        // one-shot. The toggle remains live after selection, so this is only
        // the fresh default for a newly chosen file.
        let display = key.path.to_string_lossy().into_owned();
        let looped = rizz_vm::browser::catalog::file(&display, &display, false)
            .is_some_and(|sample| sample.category == "Loops");
        self.set_looping(looped);
        let stamped = key.size != 0 || key.modified_ms != 0;
        if stamped && let Some(data) = self.cache.get(&key).cloned() {
            self.current = Some(data);
            self.status = PreviewStatus::Ready;
            return;
        }
        let generation = self.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let (tx, rx) = mpsc::channel();
        let worker_key = key.clone();
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let rate_hint = if output_enabled {
            self.audition.last_rate
        } else {
            None
        };
        let peaks = self.peak_cache.clone();
        let handle = std::thread::Builder::new()
            .name("rune-browser-preview".into())
            .spawn(move || {
                decode_preview(
                    worker_key,
                    project,
                    worker_cancel,
                    worker_progress,
                    peaks,
                    rate_hint,
                    tx,
                );
            })
            .ok();
        if handle.is_none() {
            self.status = PreviewStatus::Failed("could not start preview worker".into());
            self.wants_play = false;
            return;
        }
        self.task = Some(DecodeTask {
            generation,
            key,
            cancel,
            progress,
            rx,
            handle,
        });
        self.status = PreviewStatus::Loading(0.0);
    }

    /// Render a Forge factory preset offline and select it through the same
    /// waveform/audition path as a decoded file. `key` is a MIDI note chosen
    /// by the caller; `bpm` is the project tempo used for synced modulation.
    pub fn select_forge_preset(
        &mut self,
        preset: &'static str,
        bpm: f64,
        key_note: u8,
        output_enabled: bool,
    ) {
        let factory = match super::forge::factory_preset(preset) {
            Ok(factory) => factory,
            Err(message) => {
                // A stale preview must not keep sounding or replace this error.
                self.clear();
                self.status = PreviewStatus::Failed(message);
                return;
            }
        };
        let raw = factory.patch_json();
        let index = rizz_dsp::forge::presets::ALL
            .iter()
            .position(|candidate| candidate.name == preset)
            .unwrap_or(0) as u64;
        let key = PreviewKey {
            path: PathBuf::from(format!("forge-presets/{preset}/{bpm:.3}/{key_note}")),
            size: raw.len() as u64,
            modified_ms: index + 1,
        };
        if self.current.as_ref().is_some_and(|data| data.key == key)
            || self.task.as_ref().is_some_and(|task| task.key == key)
        {
            return;
        }
        self.stop();
        self.cancel_task();
        self.generation = self.generation.wrapping_add(1).max(1);
        self.current = None;
        self.playback_error = None;
        self.start_fraction = 0.0;
        self.wants_play = true;
        if let Some(data) = self.cache.get(&key).cloned() {
            self.current = Some(data);
            self.status = PreviewStatus::Ready;
            return;
        }
        let generation = self.generation;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0f32.to_bits()));
        let (tx, rx) = mpsc::channel();
        let worker_key = key.clone();
        let worker_cancel = cancel.clone();
        let worker_progress = progress.clone();
        let rate_hint = if output_enabled {
            self.audition.last_rate
        } else {
            None
        };
        let handle = std::thread::Builder::new()
            .name("rune-forge-preview".into())
            .spawn(move || {
                render_forge_preview(ForgePreviewRequest {
                    key: worker_key,
                    preset,
                    bpm,
                    key_note,
                    cancel: worker_cancel,
                    progress: worker_progress,
                    rate_hint,
                    tx,
                });
            })
            .ok();
        if handle.is_none() {
            self.status = PreviewStatus::Failed("could not start Forge preview worker".into());
            self.wants_play = false;
            return;
        }
        self.task = Some(DecodeTask {
            generation,
            key,
            cancel,
            progress,
            rx,
            handle,
        });
        self.status = PreviewStatus::Loading(0.0);
    }

    pub fn clear(&mut self) {
        self.stop();
        self.cancel_task();
        self.current = None;
        self.status = PreviewStatus::Idle;
        self.start_fraction = 0.0;
        self.playback_error = None;
    }

    fn cancel_task(&mut self) {
        if let Some(task) = self.task.take() {
            task.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Collect completed decodes. Returns whether visible state changed.
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(task) = &mut self.task {
            if matches!(self.status, PreviewStatus::Loading(_)) {
                let progress = f32::from_bits(task.progress.load(Ordering::Relaxed));
                self.status = PreviewStatus::Loading(progress);
            }
            match task.rx.try_recv() {
                Ok(result) => {
                    let current_generation = task.generation == self.generation;
                    if let Some(handle) = task.handle.take() {
                        let _ = handle.join();
                    }
                    self.task = None;
                    if current_generation {
                        match result {
                            Ok(data) => {
                                let data = Arc::new(data);
                                self.insert_cache(data.clone());
                                self.current = Some(data);
                                self.status = PreviewStatus::Ready;
                            }
                            Err(error) => {
                                self.status = PreviewStatus::Failed(error);
                                self.wants_play = false;
                            }
                        }
                        changed = true;
                    } else if let Ok(data) = result {
                        // A superseded decode is still useful if its file key is
                        // exact, but it must never become the visible selection.
                        self.insert_cache(Arc::new(data));
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.task = None;
                    self.status = PreviewStatus::Failed("preview worker stopped".into());
                    self.wants_play = false;
                    changed = true;
                }
            }
        }
        changed
    }

    fn insert_cache(&mut self, data: Arc<PreviewData>) {
        let key = data.key.clone();
        // Zero/zero means the caller did not know the file stamp (for example a
        // favourite file outside the scanned library). Do not let that sentinel
        // make later edits of the same path permanently stale.
        if (key.size == 0 && key.modified_ms == 0) || self.cache.contains_key(&key) {
            return;
        }
        let bytes = data.bytes();
        if bytes > PREVIEW_CACHE_BYTES {
            return;
        }
        while self.cache_bytes + bytes > PREVIEW_CACHE_BYTES {
            let Some(old_key) = self.cache_order.pop_front() else {
                break;
            };
            if let Some(old) = self.cache.remove(&old_key) {
                self.cache_bytes = self.cache_bytes.saturating_sub(old.bytes());
            }
        }
        self.cache_bytes += bytes;
        self.cache_order.push_back(key.clone());
        self.cache.insert(key, data);
    }

    /// Start newly decoded previews when audible output is allowed, update
    /// volume/loop state, and retire finished streams. Returns true while the
    /// caller should keep repainting playback position.
    pub fn sync_playback(&mut self, audible: bool) -> bool {
        if !audible {
            self.stop();
            return false;
        }
        if self.wants_play && self.current.is_some() {
            self.wants_play = false;
            self.play_current();
        }
        self.audition.poll();
        self.audition.is_playing()
    }

    pub fn play_current(&mut self) {
        let Some(data) = self.current.as_ref().cloned() else {
            return;
        };
        // A fresh request waits for an old cancelled worker to retire. Never
        // consume its result, even on reselecting the same cached buffer.
        let ready = if let Some(task) = self.conversion.take() {
            if !task.handle.is_finished() {
                self.conversion = Some(task);
                self.wants_play = true;
                return;
            }
            let obsolete =
                task.cancel.load(Ordering::Acquire) || task.generation != self.generation;
            if obsolete {
                None
            } else {
                let result = task.result.and_then(|rx| rx.try_recv().ok());
                match result.unwrap_or_else(|| Err("preview conversion worker failed".into())) {
                    Ok(converted) => Some(converted),
                    Err(error) => {
                        self.playback_error = Some(error);
                        return;
                    }
                }
            }
        } else {
            None
        };
        let retry = ready.is_some();
        let (audio, trim) = ready.unwrap_or_else(|| (data.playback.clone(), data.trim));
        let start = (self.start_fraction.clamp(0.0, 1.0) * data.audio.frames() as f64) as usize;
        match self.audition.play_inner(
            audio,
            self.looping,
            self.volume,
            start,
            data.audio.frames(),
            Some(PreviewLevel {
                original: &data.audio,
                trim,
                enabled: self.normalize,
            }),
        ) {
            Ok(None) => self.playback_error = None,
            Ok(Some(_)) if retry => {
                self.playback_error =
                    Some("Output rate changed again · press Play to retry".into());
            }
            Ok(Some(rate)) => match Conversion::start(data.audio.clone(), rate, self.generation) {
                Ok(task) => {
                    self.conversion = Some(task);
                    self.wants_play = true;
                    self.playback_error = None;
                }
                Err(error) => self.playback_error = Some(error),
            },
            Err(error) => self.playback_error = Some(error),
        }
    }

    /// Stop immediately, but let Studio authorize a start from its next
    /// transport snapshot, even for a ready cached preview in a float.
    pub fn request_toggle(&mut self, allowed: bool) {
        if self.wants_play || self.audition.is_playing() {
            self.toggle_playback(false);
        } else if allowed && (self.task.is_some() || self.current.is_some()) {
            self.wants_play = true;
        }
    }

    pub fn toggle_playback(&mut self, audible: bool) {
        if self.wants_play {
            self.stop();
        } else if self.audition.is_playing() {
            if let Some(data) = self.current.as_ref()
                && let Some(position) = self.audition.position()
            {
                self.start_fraction = position as f64 / data.audio.frames().max(1) as f64;
            }
            self.stop();
        } else if audible && self.task.is_some() {
            // Re-arm a stopped decode without starting a second worker.
            self.wants_play = true;
        } else if audible {
            self.play_current();
        }
    }

    pub fn stop(&mut self) {
        // A pending decode may still populate the waveform, but it must
        // not restart playback after the musician pressed Stop.
        self.wants_play = false;
        if let Some(task) = &mut self.conversion {
            task.cancel.store(true, Ordering::Release);
            task.result = None;
        }
        self.audition.stop();
    }

    /// Stop audible and pending playback without discarding the decoded
    /// preview: the selection may become visible again, and replaying it
    /// must not cost another decode.
    pub fn silence(&mut self) {
        self.stop();
        self.wants_play = false;
    }

    /// Whether a completed decode will start playback uninvited.
    pub fn playback_pending(&self) -> bool {
        self.wants_play
    }

    pub fn is_playing(&self) -> bool {
        self.audition.is_playing()
    }

    pub fn position_fraction(&self) -> f64 {
        if let (Some(data), Some(position)) = (self.current.as_ref(), self.audition.position()) {
            return (position as f64 / data.audio.frames().max(1) as f64).clamp(0.0, 1.0);
        }
        if self.is_playing() {
            0.0
        } else {
            self.start_fraction.clamp(0.0, 1.0)
        }
    }

    pub fn seek_fraction(&mut self, fraction: f64) {
        let fraction = fraction.clamp(0.0, 1.0);
        self.start_fraction = fraction;
        if let Some(data) = self.current.as_ref() {
            let frame = (fraction * data.audio.frames() as f64) as usize;
            self.audition.seek(frame);
        }
    }
}

/// Peaks for a decoded preview: persistent only under the content identity
/// the verified decode proved for the exact bytes it decoded. An exact-limit
/// prefix, a truncated decode, an unknown source length or a file replaced
/// across the window all arrive as `None` and stay transient in memory -
/// never one file's peaks published under another's content hash.
fn preview_peaks(
    identity: Option<blake3::Hash>,
    audio: &Arc<DecodedBuffer>,
    peak_cache: &PeakCache,
) -> Arc<PeakPyramid> {
    match identity {
        Some(hash) => peak_cache.get_or_build(&hash, audio).0,
        None => Arc::new(PeakPyramid::from_buffer(audio)),
    }
}

// Bound even a very low-rate file expanded to a high-rate output. Oversized
// conversions leave the waveform usable and report an error on audition.
fn conversion_fits(audio: &DecodedBuffer, rate: u32) -> bool {
    const MAX_OUTPUT_FRAMES: u64 = 8_388_608;
    (8_000..=384_000).contains(&rate)
        && (1_000..=768_000).contains(&audio.sample_rate())
        && (audio.frames() as u64).saturating_mul(u64::from(rate))
            <= MAX_OUTPUT_FRAMES * u64::from(audio.sample_rate())
}

fn measure(audio: &DecodedBuffer, cancelled: impl FnMut() -> bool) -> Result<f32, String> {
    level::analyze(
        audio.channel(0),
        audio.channel(1),
        audio.sample_rate(),
        cancelled,
    )
    .ok_or_else(|| "preview cancelled".into())
}

fn prepare_playback(
    audio: &Arc<DecodedBuffer>,
    rate_hint: Option<u32>,
    cancel: &AtomicBool,
) -> Result<(Arc<DecodedBuffer>, f32), String> {
    let cancelled = || cancel.load(Ordering::Relaxed);
    let playback = if !cancelled() {
        rate_hint
            .filter(|&rate| {
                !cancelled() && rate != audio.sample_rate() && conversion_fits(audio, rate)
            })
            .and_then(|rate| resample_buffer_with_progress(audio, rate, &mut |_| !cancelled()).ok())
            .map(Arc::new)
    } else {
        None
    }
    .unwrap_or_else(|| audio.clone());
    let trim = measure(&playback, cancelled)?;
    Ok((playback, trim))
}

fn decode_preview(
    mut key: PreviewKey,
    project: Option<ProjectRecording>,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    peak_cache: Arc<PeakCache>,
    rate_hint: Option<u32>,
    tx: mpsc::Sender<Result<PreviewData, String>>,
) {
    let outcome = (|| {
        if let Some(source) = &project {
            use rizz_persist::paths::{MediaLocation, resolve_verified_media};
            if cancel.load(Ordering::Relaxed) {
                return Err("preview cancelled".into());
            }
            key.path = match resolve_verified_media(&source.media, Some(&source.anchor))
                .map_err(|e| e.to_string())?
            {
                MediaLocation::Relative(path) | MediaLocation::Absolute(path) => path,
                MediaLocation::Missing => return Err("Project audio missing".into()),
            };
        }
        let limit = DecodeLimit {
            max_frames: PREVIEW_MAX_FRAMES,
            max_packets: PREVIEW_MAX_PACKETS,
        };
        // One verified decode: the media layer snapshots the source bytes once
        // and hashes exactly what it decodes, so a replacement anywhere in the
        // window yields no persistent identity instead of a mismatched one.
        let (decoded, identity) = rizz_media::decode_file_bounded_verified(
            &key.path,
            limit,
            16_u64 << 20,
            &mut |fraction| {
                progress.store(fraction.to_bits(), Ordering::Relaxed);
                !cancel.load(Ordering::Relaxed)
            },
        )
        .map_err(|e| e.to_string())?;
        if cancel.load(Ordering::Relaxed) {
            return Err("preview cancelled".into());
        }
        let audio = Arc::new(decoded.audio.buffer);
        // Resolution and decode open the path separately. Even a truncated
        // preview without a digest must match the resident recording.
        if let Some(source) = project {
            let native = source.native;
            if audio.sample_rate() != native.sample_rate()
                || audio.num_channels() != native.num_channels()
                || (!decoded.truncated && audio.frames() != native.frames())
                || !native
                    .channels()
                    .iter()
                    .zip(audio.channels())
                    .all(|(full, prefix)| full.starts_with(prefix))
            {
                return Err("Project audio changed · preview cancelled".into());
            }
        }
        let peaks = preview_peaks(identity, &audio, &peak_cache);
        let (playback, trim) = prepare_playback(&audio, rate_hint, &cancel)?;
        progress.store(1f32.to_bits(), Ordering::Relaxed);
        Ok(PreviewData {
            key,
            audio,
            playback,
            trim,
            peaks,
            truncated: decoded.truncated,
            expected_frames: decoded.expected_frames,
            warnings: decoded
                .audio
                .warnings
                .iter()
                .map(ToString::to_string)
                .collect(),
        })
    })();
    let _ = tx.send(outcome);
}

struct ForgePreviewRequest {
    key: PreviewKey,
    preset: &'static str,
    bpm: f64,
    key_note: u8,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    rate_hint: Option<u32>,
    tx: mpsc::Sender<Result<PreviewData, String>>,
}

fn render_forge_preview(request: ForgePreviewRequest) {
    let ForgePreviewRequest {
        key,
        preset,
        bpm,
        key_note,
        cancel,
        progress,
        rate_hint,
        tx,
    } = request;
    let outcome = (|| {
        let factory = super::forge::factory_preset(preset)?;
        let raw = factory.patch_json();
        let mut banks = rizz_engine::forge_patch::RecipeBanks::default();
        let patch = banks.bind(&raw)?;
        let rate = 48_000;
        let tempo = rizz_core::TempoBpm::new(bpm).map_err(|e| e.to_string())?;
        let map = rizz_core::ConstantTempoMap::new(tempo, rate).map_err(|e| e.to_string())?;
        // Two bars gives synced rate patterns enough time to identify themselves
        // while keeping the preview cache small at every project tempo.
        let seconds = (8.0 * 60.0 / bpm).clamp(1.5, 4.0);
        let frames = (seconds * f64::from(rate)).round() as usize;
        let off = (frames as i64 * 3 / 4).max(1);
        let notes = [rizz_engine::forge_score::CompiledNote {
            start: 0,
            off,
            note_tick: 0,
            lane: 0,
            key: key_note,
            velocity: 100,
        }];
        let mut node = rizz_engine::forge_node::ForgeNode::prepare(map, patch, &notes)
            .map_err(|e| format!("prepare Forge preview: {e:?}"))?;
        let mut left = vec![0.0; frames];
        let mut right = vec![0.0; frames];
        let block = 128;
        for (index, (l, r)) in left
            .chunks_mut(block)
            .zip(right.chunks_mut(block))
            .enumerate()
        {
            if cancel.load(Ordering::Relaxed) {
                return Err("preview cancelled".into());
            }
            let at = (index * block) as i64;
            let positions = (at..at + l.len() as i64).collect::<Vec<_>>();
            node.render(&positions, l, r);
            progress.store(
                ((index * block) as f32 / frames.max(1) as f32).to_bits(),
                Ordering::Relaxed,
            );
        }
        let audio = Arc::new(
            DecodedBuffer::new(vec![left, right], rate).ok_or("invalid Forge preview buffer")?,
        );
        let peaks = Arc::new(PeakPyramid::from_buffer(&audio));
        let (playback, trim) = prepare_playback(&audio, rate_hint, &cancel)?;
        progress.store(1f32.to_bits(), Ordering::Relaxed);
        Ok(PreviewData {
            key,
            audio,
            playback,
            trim,
            peaks,
            truncated: false,
            expected_frames: Some(frames as u64),
            warnings: Vec::new(),
        })
    })();
    let _ = tx.send(outcome);
}

struct SharedPlayback {
    position: AtomicU64,
    seek: AtomicU64,
    volume: AtomicU32,
    looping: AtomicBool,
    failed: AtomicBool,
}

struct Cursor {
    audio: Arc<DecodedBuffer>,
    index: usize,
    shared: Arc<SharedPlayback>,
}

impl Cursor {
    fn apply_seek(&mut self) {
        let seek = self.shared.seek.swap(NO_SEEK, Ordering::Relaxed);
        if seek != NO_SEEK {
            self.index = (seek as usize).min(self.audio.frames());
        }
    }

    fn next(&mut self, volume: f32) -> [f32; 2] {
        let frames = self.audio.frames();
        if self.index >= frames {
            if self.shared.looping.load(Ordering::Relaxed) && frames != 0 {
                self.index = 0;
            } else {
                return [0.0, 0.0];
            }
        }
        let left = finite(
            self.audio
                .channel(0)
                .get(self.index)
                .copied()
                .unwrap_or(0.0),
        );
        let right = if self.audio.num_channels() > 1 {
            finite(
                self.audio
                    .channel(1)
                    .get(self.index)
                    .copied()
                    .unwrap_or(0.0),
            )
        } else {
            left
        };
        self.index = self.index.saturating_add(1);
        [left * volume, right * volume]
    }

    fn publish(&self) {
        self.shared
            .position
            .store(self.index as u64, Ordering::Relaxed);
    }
}

fn finite(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

fn render<T: SizedSample + FromSample<f32>>(cursor: &mut Cursor, data: &mut [T], channels: usize) {
    cursor.apply_seek();
    data.fill(T::EQUILIBRIUM);
    let volume = f32::from_bits(cursor.shared.volume.load(Ordering::Relaxed));
    for frame in data.chunks_exact_mut(channels.max(1)) {
        let [left, right] = cursor.next(volume);
        match frame {
            [l, r, ..] => {
                *l = sample(left);
                *r = sample(right);
            }
            // Scale before summing: even with trim bypassed, finite over-range
            // sources should saturate rather than overflow to silence.
            [mono] => *mono = sample(0.5 * left + 0.5 * right),
            [] => {}
        }
    }
    cursor.publish();
}

fn sample<T: SizedSample + FromSample<f32>>(value: f32) -> T {
    let limit = if T::FORMAT.is_float() {
        1.0
    } else {
        1.0f32.next_down()
    };
    T::from_sample_(finite(value).clamp(-1.0, limit))
}

fn build_stream(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    cursor: Cursor,
) -> Result<cpal::Stream, String> {
    match config.sample_format() {
        cpal::SampleFormat::F32 => build_typed::<f32>(device, config, cursor),
        cpal::SampleFormat::F64 => build_typed::<f64>(device, config, cursor),
        cpal::SampleFormat::I16 => build_typed::<i16>(device, config, cursor),
        cpal::SampleFormat::U16 => build_typed::<u16>(device, config, cursor),
        cpal::SampleFormat::I24 => build_typed::<cpal::I24>(device, config, cursor),
        cpal::SampleFormat::I32 => build_typed::<i32>(device, config, cursor),
        other => Err(format!("unsupported audio output format: {other}")),
    }
}

fn build_typed<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &SupportedStreamConfig,
    mut cursor: Cursor,
) -> Result<cpal::Stream, String> {
    let shared = cursor.shared.clone();
    let channels = usize::from(config.channels());
    device
        .build_output_stream(
            config.config(),
            move |data: &mut [T], _| render(&mut cursor, data, channels),
            move |_| shared.failed.store(true, Ordering::Relaxed),
            Some(Duration::from_secs(5)),
        )
        .map_err(|e| e.to_string())
}

fn scale_source_frame(frame: usize, source_frames: usize, output_frames: usize) -> usize {
    if source_frames == 0 {
        return 0;
    }
    ((frame as u128 * output_frames as u128) / source_frames as u128).min(output_frames as u128)
        as usize
}

fn scale_output_frame(frame: usize, output_frames: usize, source_frames: usize) -> usize {
    if output_frames == 0 {
        return 0;
    }
    ((frame as u128 * source_frames as u128) / output_frames as u128).min(source_frames as u128)
        as usize
}

struct Playing {
    _stream: cpal::Stream,
    shared: Arc<SharedPlayback>,
    frames: usize,
    source_frames: usize,
    trim: f32,
    looping: bool,
    drain: Option<Instant>,
}

struct PreviewLevel<'a> {
    original: &'a Arc<DecodedBuffer>,
    trim: f32,
    enabled: bool,
}

/// One independent audition stream through the default output device.
#[derive(Default)]
pub struct Audition {
    playing: Option<Playing>,
    // A conversion hint only. Never used as permission to start a stream.
    last_rate: Option<u32>,
}

impl Audition {
    pub fn play(
        &mut self,
        audio: Arc<DecodedBuffer>,
        looping: bool,
        volume: f32,
        start_frame: usize,
        source_frames: usize,
    ) -> Result<(), String> {
        self.play_inner(audio, looping, volume, start_frame, source_frames, None)
            .map(|_| ())
    }

    fn play_inner(
        &mut self,
        audio: Arc<DecodedBuffer>,
        looping: bool,
        volume: f32,
        start_frame: usize,
        source_frames: usize,
        level: Option<PreviewLevel<'_>>,
    ) -> Result<Option<u32>, String> {
        self.stop();
        if audio.frames() == 0
            || source_frames == 0
            || !(1000..=768_000).contains(&audio.sample_rate())
        {
            return Err("empty preview or unsupported source rate".into());
        }
        let host = audio_host()?;
        let device = host
            .default_output_device()
            .ok_or_else(|| "no default audio output".to_owned())?;
        let config = device.default_output_config().map_err(|e| e.to_string())?;
        if !(8000..=384_000).contains(&config.sample_rate()) || config.channels() == 0 {
            return Err("unsupported output rate or channel count".into());
        }
        let converted = if audio.sample_rate() == config.sample_rate() {
            audio
        } else if let Some(preview) = &level {
            // Browser rate mismatch: no stream and no synchronous resampling.
            // Reopen only after the next healthy snapshot and a completed job.
            if !conversion_fits(preview.original, config.sample_rate()) {
                return Err("preview exceeds output conversion limit".into());
            }
            return Ok(Some(config.sample_rate()));
        } else {
            Arc::new(resample_buffer(&audio, config.sample_rate()).map_err(|e| e.to_string())?)
        };
        let (trim, enabled) = level.map_or((1.0, false), |l| (l.trim, l.enabled));
        let shared = Arc::new(SharedPlayback {
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            volume: AtomicU32::new(preview_gain(volume, enabled, trim).to_bits()),
            looping: AtomicBool::new(looping),
            failed: AtomicBool::new(false),
        });
        let start_frame = scale_source_frame(start_frame, source_frames, converted.frames());
        shared.position.store(start_frame as u64, Ordering::Relaxed);
        let cursor = Cursor {
            audio: converted.clone(),
            index: start_frame,
            shared: shared.clone(),
        };
        let stream = build_stream(&device, &config, cursor)?;
        stream.play().map_err(|e| e.to_string())?;
        self.last_rate = Some(config.sample_rate());
        self.playing = Some(Playing {
            _stream: stream,
            shared,
            frames: converted.frames(),
            source_frames,
            trim,
            looping,
            drain: None,
        });
        Ok(None)
    }

    pub fn stop(&mut self) {
        self.playing = None;
    }

    pub fn poll(&mut self) {
        let Some(playing) = &mut self.playing else {
            return;
        };
        if playing.shared.failed.load(Ordering::Relaxed) {
            self.playing = None;
            return;
        }
        if !playing.looping
            && playing.shared.position.load(Ordering::Relaxed) >= playing.frames as u64
            && playing.drain.get_or_insert_with(Instant::now).elapsed()
                >= Duration::from_millis(150)
        {
            self.playing = None;
        }
    }

    pub fn position(&self) -> Option<usize> {
        let playing = self.playing.as_ref()?;
        let position =
            (playing.shared.position.load(Ordering::Relaxed) as usize).min(playing.frames);
        Some(scale_output_frame(
            position,
            playing.frames,
            playing.source_frames,
        ))
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub fn seek(&mut self, frame: usize) {
        if let Some(playing) = &mut self.playing {
            // Seeking during the output tail starts a fresh drain interval.
            playing.drain = None;
            playing.shared.seek.store(
                scale_source_frame(frame, playing.source_frames, playing.frames) as u64,
                Ordering::Relaxed,
            );
        }
    }

    pub fn set_volume(&mut self, volume: f32) {
        if let Some(playing) = &self.playing {
            playing
                .shared
                .volume
                .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
        }
    }

    pub fn set_looping(&mut self, looping: bool) {
        if let Some(playing) = &mut self.playing {
            playing.looping = looping;
            playing.shared.looping.store(looping, Ordering::Relaxed);
            playing.drain = None;
        }
    }
}

fn audio_host() -> Result<cpal::Host, String> {
    #[cfg(target_os = "linux")]
    return cpal::host_from_id(cpal::HostId::Alsa).map_err(|e| e.to_string());
    #[cfg(windows)]
    return cpal::host_from_id(cpal::HostId::Wasapi).map_err(|e| e.to_string());
    #[cfg(not(any(target_os = "linux", windows)))]
    Ok(cpal::default_host())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn cursor_sanitizes_and_loops() {
        let audio = Arc::new(
            DecodedBuffer::new(
                vec![vec![1.0, f32::NAN, 0.5], vec![-1.0, 0.25, 0.5]],
                48_000,
            )
            .unwrap(),
        );
        let shared = Arc::new(SharedPlayback {
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            volume: AtomicU32::new(0.5f32.to_bits()),
            looping: AtomicBool::new(true),
            failed: AtomicBool::new(false),
        });
        let mut cursor = Cursor {
            audio,
            index: 0,
            shared,
        };
        assert_eq!(cursor.next(0.5), [0.5, -0.5]);
        assert_eq!(cursor.next(0.5), [0.0, 0.125]);
        assert_eq!(cursor.next(0.5), [0.25, 0.25]);
        assert_eq!(cursor.next(0.5), [0.5, -0.5]);
    }

    #[test]
    fn normalized_cursor_keeps_stereo_balance_volume_mute_and_bypass() {
        let audio = Arc::new(DecodedBuffer::new(vec![vec![0.02], vec![-0.01]], 48_000).unwrap());
        let trim = measure(&audio, || false).unwrap();
        let shared = Arc::new(SharedPlayback {
            position: AtomicU64::new(0),
            seek: AtomicU64::new(NO_SEEK),
            volume: AtomicU32::new(preview_gain(0.5, true, trim).to_bits()),
            looping: AtomicBool::new(true),
            failed: AtomicBool::new(false),
        });
        let mut cursor = Cursor {
            audio: audio.clone(),
            index: 0,
            shared: shared.clone(),
        };
        let mut frame = [0.0f32; 2];
        render(&mut cursor, &mut frame, 2);
        assert!((frame[0] - 0.019_952_623).abs() < 1e-7);
        assert_eq!(frame[1], -0.5 * frame[0]);
        for (volume, enabled, expected) in [
            (0.5, false, [0.01, -0.005]),
            (0.0, true, [0.0; 2]),
            (f32::NAN, true, [0.0; 2]),
        ] {
            shared.volume.store(
                preview_gain(volume, enabled, trim).to_bits(),
                Ordering::Relaxed,
            );
            render(&mut cursor, &mut frame, 2);
            assert_eq!(frame, expected);
        }
        assert_eq!(audio.channel(0), &[0.02]);
        assert_eq!(audio.channel(1), &[-0.01]);
    }

    #[test]
    fn clipped_mono_seek_loop_and_bypass_preserve_source() {
        let mut samples = vec![0.0; 2400];
        samples[2399] = -2.0;
        let audio = Arc::new(DecodedBuffer::new(vec![samples], 48_000).unwrap());
        let trim = measure(&audio, || false).unwrap();
        let shared = Arc::new(SharedPlayback {
            position: AtomicU64::new(0),
            seek: AtomicU64::new(2399),
            volume: AtomicU32::new(preview_gain(0.5, true, trim).to_bits()),
            looping: AtomicBool::new(true),
            failed: AtomicBool::new(false),
        });
        let mut cursor = Cursor {
            audio,
            index: 0,
            shared: shared.clone(),
        };
        let mut out = [0.0f32; 4];
        render(&mut cursor, &mut out, 2);
        assert!((out[0] + 0.445_625_45).abs() < 1e-6);
        assert_eq!(out, [out[0], out[0], 0.0, 0.0]);
        assert_eq!(shared.position.load(Ordering::Relaxed), 1);
        shared.seek.store(2399, Ordering::Relaxed);
        shared
            .volume
            .store(preview_gain(0.25, false, trim).to_bits(), Ordering::Relaxed);
        render(&mut cursor, &mut out, 2);
        assert_eq!(out, [-0.5, -0.5, 0.0, 0.0]);
        assert_eq!(cursor.audio.channel(0)[2399], -2.0);

        cursor.audio =
            Arc::new(DecodedBuffer::new(vec![vec![f32::MAX, -f32::MAX]], 48_000).unwrap());
        shared.seek.store(0, Ordering::Relaxed);
        shared.volume.store(1.0f32.to_bits(), Ordering::Relaxed);
        render(&mut cursor, &mut out, 1);
        assert_eq!(out, [1.0, -1.0, 1.0, -1.0]);
    }

    #[test]
    fn cancelled_preparation_and_extreme_expansion_are_bounded() {
        let audio = Arc::new(DecodedBuffer::new(vec![vec![0.1; 100_000]], 1_000).unwrap());
        assert!(!conversion_fits(&audio, 384_000));
        assert!(conversion_fits(&audio, 48_000));
        assert!(prepare_playback(&audio, None, &AtomicBool::new(true)).is_err());
    }

    #[test]
    fn selection_defaults_looping_from_shared_catalogue_semantics() {
        let base = std::env::temp_dir().join(format!(
            "rune-preview-audition-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(base.join("Loops")).unwrap();
        let config = base.join("config");
        fs::create_dir_all(&config).unwrap();
        let mut preview = BrowserPreview::new(&config);
        let pick = |preview: &mut BrowserPreview, path: &Path| {
            preview.select_with_output(path.to_path_buf(), 0, 0, false);
            preview.looping()
        };
        // Loop categorization is path-driven in the shared model.
        assert!(pick(&mut preview, &base.join("Loops/125bpm glass.wav")));
        // One-shots, plain samples and unrecognized files start one-shot even
        // when the previous selection left looping enabled.
        assert!(!pick(&mut preview, &base.join("snare hit.wav")));
        assert!(!pick(&mut preview, &base.join("atmos pad.wav")));
        // A loop word in the file name itself also qualifies.
        assert!(pick(&mut preview, &base.join("guitar loop 90bpm.wav")));
        let _ = fs::remove_dir_all(base);
    }

    fn write_preview_wav(path: &Path, frames: usize) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            let sample = ((i as f32 / 24.0).sin() * 10_000.0) as i16;
            writer.write_sample(sample).unwrap();
            writer.write_sample(sample / 2).unwrap();
        }
        writer.finalize().unwrap();
    }

    fn wait_for_preview(preview: &mut BrowserPreview) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < deadline {
            preview.poll();
            if matches!(
                preview.status(),
                PreviewStatus::Ready | PreviewStatus::Failed(_)
            ) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn replacement_and_missing_identity_publish_no_persistent_peaks() {
        // The adapter exercises the verified decode exactly as the worker does:
        // one call returns the decoded audio plus the identity of the precise
        // bytes decoded. Whatever the filesystem does around the call, only a
        // `Some` identity may reach the persistent cache.
        let base = std::env::temp_dir().join(format!("rune-preview-race-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let source = base.join("source.wav");
        write_preview_wav(&source, 4800);
        let limit = DecodeLimit {
            max_frames: PREVIEW_MAX_FRAMES,
            max_packets: PREVIEW_MAX_PACKETS,
        };
        let (decoded, identity) =
            rizz_media::decode_file_bounded_verified(&source, limit, 16_u64 << 20, &mut |_| true)
                .unwrap();
        assert!(identity.is_some(), "a stable small file earns an identity");
        let audio = Arc::new(decoded.audio.buffer);
        let cache_dir = base.join("peaks");
        let cache = PeakCache::new(&cache_dir);

        // Control: the verified stable file publishes and hits the disk cache.
        let stable = preview_peaks(identity, &audio, &cache);
        assert!(stable.frames() > 0);
        assert!(
            cache_dir.exists() && fs::read_dir(&cache_dir).unwrap().next().is_some(),
            "a verified complete file publishes persistent peaks"
        );

        // No identity - the replacement/truncation/oversize outcome - never
        // publishes, even though the audio itself decoded fine.
        let _ = fs::remove_dir_all(&cache_dir);
        let transient = preview_peaks(None, &audio, &cache);
        assert!(transient.frames() > 0);
        assert!(
            !cache_dir.exists() || fs::read_dir(&cache_dir).unwrap().next().is_none(),
            "missing identity keeps peaks transient in memory"
        );

        // The replacement exercise end-to-end through the real adapter: swap
        // the wav for shorter content and preview it through the worker. The
        // published peaks must describe the replacement, never the original.
        write_preview_wav(&source, 2400);
        let metadata = std::fs::metadata(&source).unwrap();
        let modified = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let mut preview = BrowserPreview::new(base.join("cache"));
        preview.select_with_output(&source, metadata.len(), modified, false);
        wait_for_preview(&mut preview);
        assert_eq!(preview.status(), &PreviewStatus::Ready);
        let data = preview.current().unwrap();
        assert!(
            (data.duration_seconds() - 0.05).abs() < 0.02,
            "the replacement decodes as itself: {:.3}s",
            data.duration_seconds()
        );
        drop(preview);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn clear_discards_queued_project_preview_completion() -> anyhow::Result<()> {
        use crate::controller::Controller;
        let root = std::env::temp_dir().join(format!(
            "rune-preview-clear-{}",
            rizz_core::ProjectId::new()
        ));
        fs::create_dir(&root)?;
        let wav = root.join("take.wav");
        write_preview_wav(&wav, 4800);
        let source = Controller::create(&root.join("Song.rizz"))?;
        let mut ctl = Controller::open(&source, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(&wav, track, 0)?;
        let id = ctl.project().tracks()[0].clips()[0].media();
        let mut preview = BrowserPreview::new(root.join("cache"));
        preview.select_project(
            &wav,
            &source,
            ctl.project().media()[&id].clone(),
            ctl.native_audio(id).unwrap(),
            false,
        );
        // Deliver the result to the channel, but hold off the UI poll until
        // after Clear. Cancellation flags alone cannot undo this send.
        preview
            .task
            .as_mut()
            .unwrap()
            .handle
            .take()
            .unwrap()
            .join()
            .unwrap();
        assert!(preview.is_busy());
        preview.clear();
        assert!(!preview.poll());
        assert_eq!(preview.status(), &PreviewStatus::Idle);
        assert!(!preview.playback_pending());
        assert!(preview.current().is_none());
        assert!(preview.selected_path().is_none());
        drop(ctl);
        fs::remove_dir_all(root)?;
        Ok(())
    }

    #[test]
    fn generated_wav_decodes_to_bounded_waveform_preview() {
        let base =
            std::env::temp_dir().join(format!("rune-browser-preview-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let wav = base.join("preview.wav");
        write_preview_wav(&wav, 4_800);
        let metadata = std::fs::metadata(&wav).unwrap();
        let modified = metadata
            .modified()
            .unwrap()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let mut preview = BrowserPreview::new(base.join("cache"));
        preview.select_with_output(&wav, metadata.len(), modified, false);
        for pending in [false, true, false] {
            preview.toggle_playback(true);
            assert_eq!(preview.playback_pending(), pending);
            assert!(preview.is_busy());
        }
        wait_for_preview(&mut preview);
        assert!(!preview.playback_pending());
        assert_eq!(preview.status(), &PreviewStatus::Ready);
        let data = preview.current().unwrap();
        assert_eq!(data.audio.sample_rate(), 48_000);
        assert_eq!(data.audio.num_channels(), 2);
        assert!((data.duration_seconds() - 0.1).abs() < 0.02);
        assert!(Arc::ptr_eq(&data.audio, &data.playback));
        assert!(!data.truncated);
        assert!(data.peaks.frames() >= data.audio.frames() as u64);
        let original = data.clone();
        assert!(!preview.normalize());
        preview.set_normalize(true);
        preview.set_volume(0.25);
        assert!(preview.normalization_db().unwrap() < 0.0);
        assert!(Arc::ptr_eq(&original, preview.current().unwrap()));
        preview.clear();
        assert!(preview.normalization_db().is_none());
        preview.select_with_output(base.join("superseded.wav"), 0, 0, false);
        let cancelled = preview.task.as_ref().unwrap().cancel.clone();
        preview.select_with_output(&wav, metadata.len(), modified, false);
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(preview.playback_pending());
        preview.toggle_playback(true);
        assert!(!preview.playback_pending());
        assert!(Arc::ptr_eq(&original, preview.current().unwrap()));
        assert!(preview.normalize());
        assert_eq!(preview.volume(), 0.25);
        drop(preview);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn forge_factory_preset_renders_to_bounded_waveform_preview() {
        let base =
            std::env::temp_dir().join(format!("rune-browser-forge-preview-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let preset = &rizz_dsp::forge::presets::ALL[0];
        let mut preview = BrowserPreview::new(base.join("cache"));
        preview.select_forge_preset(preset.name, 120.0, 60, false);
        assert!(preview.wants_play);
        preview.stop();
        let deadline = Instant::now() + Duration::from_secs(15);
        while Instant::now() < deadline
            && !matches!(
                preview.status(),
                PreviewStatus::Ready | PreviewStatus::Failed(_)
            )
        {
            preview.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(preview.status(), &PreviewStatus::Ready);
        assert!(!preview.wants_play);
        assert!(!preview.sync_playback(true));
        let data = preview.current().unwrap();
        assert_eq!(data.audio.sample_rate(), 48_000);
        assert_eq!(data.audio.num_channels(), 2);
        assert!(data.duration_seconds() > 1.4);
        let peak = data.audio.channels()[0]
            .iter()
            .fold(0f32, |peak, x| peak.max(x.abs()));
        assert!(
            peak > 0.01,
            "factory audition should be audible, peak {peak}"
        );
        assert!(Arc::ptr_eq(&data.audio, &data.playback));
        preview.select_forge_preset("Missing reed", 120., 60, false);
        assert!(
            matches!(preview.status(), PreviewStatus::Failed(message) if message.contains("Missing reed"))
        );
        assert!(preview.current().is_none() && !preview.wants_play);
        preview.select_forge_preset(preset.name, 120., 60, false);
        assert_eq!(preview.status(), &PreviewStatus::Ready);
        drop(preview);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn bounded_decode_truncates_prefix_and_reports_expected_length() {
        let base = std::env::temp_dir().join(format!("rune-browser-bound-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let wav = base.join("bounded.wav");
        write_preview_wav(&wav, 4_800);
        let (decoded, identity) = rizz_media::decode_file_bounded_verified(
            &wav,
            DecodeLimit {
                max_frames: 1_000,
                max_packets: 64,
            },
            16_u64 << 20,
            &mut |_| true,
        )
        .unwrap();
        assert!(decoded.truncated);
        assert_eq!(decoded.expected_frames, Some(4_800));
        assert!(decoded.audio.buffer.frames() <= 1_000);
        assert!(
            identity.is_none(),
            "a truncated prefix can never earn a persistent identity"
        );
        let cancelled = rizz_media::decode_file_bounded_verified(
            &wav,
            DecodeLimit {
                max_frames: 4_800,
                max_packets: 64,
            },
            16_u64 << 20,
            &mut |_| false,
        );
        assert!(cancelled.is_err());
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn corrupt_file_becomes_a_preview_error_not_a_worker_failure() {
        let base =
            std::env::temp_dir().join(format!("rune-browser-corrupt-{}", std::process::id()));
        std::fs::create_dir_all(&base).unwrap();
        let wav = base.join("corrupt.wav");
        std::fs::write(&wav, b"definitely not audio").unwrap();
        let mut preview = BrowserPreview::new(base.join("cache"));
        preview.select_with_output(&wav, 20, 1, false);
        wait_for_preview(&mut preview);
        assert!(matches!(preview.status(), PreviewStatus::Failed(_)));
        assert!(preview.current().is_none());
        drop(preview);
        let _ = std::fs::remove_dir_all(base);
    }

    #[test]
    fn cache_bound_evicts() {
        let dir = std::env::temp_dir().join(format!("preview-test-{}", std::process::id()));
        let mut preview = BrowserPreview::new(&dir);
        for i in 0..8 {
            let audio = Arc::new(
                DecodedBuffer::new(vec![vec![0.0; 600_000], vec![0.0; 600_000]], 48_000).unwrap(),
            );
            let peaks = Arc::new(PeakPyramid::from_buffer(&audio));
            preview.insert_cache(Arc::new(PreviewData {
                key: PreviewKey {
                    path: PathBuf::from(format!("{i}.wav")),
                    size: 1,
                    modified_ms: 1,
                },
                playback: audio.clone(),
                trim: 1.0,
                audio,
                peaks,
                truncated: false,
                expected_frames: None,
                warnings: Vec::new(),
            }));
        }
        assert!(preview.cache_bytes <= PREVIEW_CACHE_BYTES);
        assert!(preview.cache.len() < 8);
    }
}
