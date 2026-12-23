//! Headless adapter for the desktop capture modules. Keep the contracts below
//! in sync with apps/rizzdaw/src/capture.rs. Device supervision, audio callbacks,
//! queue ownership, loss handling and WAV verification live in the shared files.
use super::{
    Delivery, Failure, Input, InputDevice, Length, MAX_BARS, MAX_PASSES, Pass, Progress, Settings,
    check_pass_sizes,
};
use cpal::traits::{DeviceTrait, HostTrait};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::thread::{self, JoinHandle};

#[path = "../../../../../apps/rizzdaw/src/capture/device.rs"]
mod device;
#[path = "../../../../../apps/rizzdaw/src/capture/guide.rs"]
mod guide;
#[path = "../../../../../apps/rizzdaw/src/capture/input.rs"]
mod input;
#[path = "../../../../../apps/rizzdaw/src/capture/metronome.rs"]
mod metronome;
#[path = "../../../../../apps/rizzdaw/src/capture/progress.rs"]
mod progress;
#[path = "../../../../../apps/rizzdaw/src/capture/worker.rs"]
mod worker;

type Frame = [f32; 2];

#[derive(Default)]
struct Preferences {
    device: Option<String>,
    channel: u16,
    stereo: bool,
    strict: bool,
    offset_ms: i32,
    bars: u16,
    extra_passes: u16,
    punch: Option<(i64, i64)>,
    backing: Option<guide::Backing>,
    click: metronome::Settings,
    monitor: bool,
}

#[derive(PartialEq, Eq)]
enum TakeStatus {
    Saved,
    Short,
    Partial,
}

#[derive(Default, serde::Serialize)]
struct Part {
    offset: u64,
    capture_ns: Option<u64>,
    silence: Vec<(u32, u32)>,
}

struct Saved {
    path: PathBuf,
    ticks: i64,
    frames: u32,
    spec: hound::WavSpec,
    pass: usize,
    passes: usize,
    status: TakeStatus,
    part: Part,
}

struct Batch {
    files: Vec<Saved>,
    fault: Option<String>,
}

impl Batch {
    fn delivery(self) -> Delivery {
        let count = self.files.len();
        // Validate before consuming the vector: a bad final part must not hide
        // any earlier WAVs, even when the worker also reported a stream fault.
        let incomplete = self.files.iter().enumerate().any(|(i, saved)| {
            saved.passes != count
                || saved.pass != i + 1
                || saved.status != TakeStatus::Saved
                || saved.part.offset != 0
                || saved.part.capture_ns.is_some()
                || !saved.part.silence.is_empty()
        });
        if self.fault.is_some() || incomplete || count == 0 {
            return Err(Failure {
                reason: self.fault.unwrap_or_else(|| {
                    if count == 0 {
                        "No frames recorded".into()
                    } else {
                        "Incomplete or split recording · WAVs kept in project folder".into()
                    }
                }),
                paths: self.files.into_iter().map(|saved| saved.path).collect(),
            });
        }
        Ok(self
            .files
            .into_iter()
            .map(|saved| Pass {
                path: saved.path,
                tick: saved.ticks,
                spec: saved.spec,
                frames: saved.frames,
            })
            .collect())
    }
}

const WAITING: u8 = 0;
const TAKING: u8 = 1;
const CANCELLED: u8 = 2;

#[derive(Default)]
struct Live {
    armed: AtomicBool,
    phase: AtomicU8,
    received: AtomicU64,
    packet: AtomicU64,
    beats_left: AtomicU8,
    first_capture_ns: AtomicU64,
    discontinuity: AtomicBool,
    input_xruns: Arc<AtomicU64>,
    count_loss: AtomicBool,
    first_loss: AtomicU64,
    split: AtomicBool,
    strict: AtomicBool,
    riff_limit: AtomicU64,
    stop: AtomicBool,
    failed: Arc<AtomicBool>,
    overflow: AtomicBool,
    monitor_muted: AtomicBool,
    rate_mismatch: AtomicBool,
    output_xruns: Arc<AtomicU64>,
    output_error: std::sync::OnceLock<String>,
    monitor_overruns: AtomicU64,
    monitor_underruns: AtomicU64,
    peaks: [AtomicU32; 2],
    frames: AtomicU64,
    rate: AtomicU32,
}

// Same atomic handshake as the desktop: cancellation and the first take sample
// compete for WAITING. The input callback must never allocate or take a lock.
impl Live {
    fn mute_output(&self, error: String) {
        self.monitor_muted.store(true, Relaxed);
        let _ = self.output_error.set(error);
    }

    fn begin_take(&self) -> bool {
        !self.failed.load(Relaxed)
            && self
                .phase
                .compare_exchange(
                    WAITING,
                    TAKING,
                    std::sync::atomic::Ordering::Release,
                    Relaxed,
                )
                .is_ok()
    }

    fn cancel_pending(&self) -> bool {
        self.phase
            .compare_exchange(WAITING, CANCELLED, Relaxed, Relaxed)
            .is_ok()
    }

    fn loss(&self, at: u64, unknown: bool) -> bool {
        let _ = self
            .first_loss
            .compare_exchange(0, at.saturating_add(1), Relaxed, Relaxed);
        if unknown {
            self.split.store(true, Relaxed);
        }
        if self.strict.load(Relaxed) {
            self.discontinuity.store(true, Relaxed);
            self.stop.store(true, Relaxed);
            return false;
        }
        true
    }
}

struct Recorder {
    live: Arc<Live>,
    trace: progress::Trace,
    worker: Option<JoinHandle<Result<Batch, String>>>,
}

pub(super) fn devices() -> Result<Vec<InputDevice>, String> {
    let host = device::host()?;
    let devices = host.input_devices().map_err(|e| e.to_string())?;
    Ok(devices
        .filter_map(|device| {
            let id = device.id().ok()?.to_string();
            let name = device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_else(|_| id.clone());
            Some(InputDevice { id, name })
        })
        .collect())
}

pub(super) fn open(
    folder: PathBuf,
    bpm: f64,
    tick: i64,
    settings: Settings,
    punch: Option<(i64, i64)>,
) -> anyhow::Result<Box<dyn Input>> {
    let mut prefs = Preferences {
        device: settings.device,
        channel: settings.channel,
        stereo: settings.stereo,
        bars: match settings.length {
            Length::Bars(n) => n,
            _ => 0,
        },
        punch,
        extra_passes: settings.passes - 1,
        click: metronome::Settings {
            count_bars: settings.count_bars,
            through_take: settings.through_take,
            volume: settings.volume,
        },
        strict: true,
        offset_ms: settings.offset_ms,
        ..Default::default()
    };
    let trace = progress::Trace::new(&prefs, bpm, tick);
    let live = Arc::new(Live::default());
    let shared = live.clone();
    let worker = thread::Builder::new()
        .name("take-writer".into())
        .spawn(move || {
            // Device discovery may block. Use the writer's actual route selection
            // and exact pass grid here before opening any stream or creating WAVs.
            let window = metronome::Window::new(&prefs)?;
            if window.length > 0 {
                let (device, config) = worker::input(&prefs)?;
                let map = rizz_core::TempoBpm::new(bpm)
                    .and_then(|tempo| rizz_core::ConstantTempoMap::new(tempo, config.sample_rate()))
                    .map_err(|e| e.to_string())?;
                check_pass_sizes(
                    prefs.stereo,
                    (1..=window.passes).map(|i| window.endpoint(map, i)),
                )?;
                // Pin the probed default for the worker's second lookup. A driver
                // can still reconfigure; the post-close file limit is authoritative.
                if prefs.device.is_none() {
                    prefs.device = Some(device.id().map_err(|e| e.to_string())?.to_string());
                }
            }
            if shared.stop.load(Relaxed) {
                return Err("Recording cancelled".into());
            }
            worker::record(folder, prefs, shared, bpm, tick)
        })?;
    Ok(Box::new(Recorder {
        live,
        trace,
        worker: Some(worker),
    }))
}

impl Recorder {
    fn active(&self) -> bool {
        self.worker.is_some()
    }

    fn recording(&self) -> bool {
        self.active()
            && self.live.phase.load(std::sync::atomic::Ordering::Acquire) == TAKING
            && !self.live.failed.load(Relaxed)
            && !self.live.stop.load(Relaxed)
    }
}

impl Input for Recorder {
    fn pass(&self) -> u16 {
        self.trace.pass + 1
    }

    fn beats_left(&self) -> u8 {
        self.live.beats_left.load(Relaxed)
    }

    fn click_error(&self) -> Option<&str> {
        self.live.output_error.get().map(String::as_str)
    }

    fn stop(&mut self) {
        self.live.cancel_pending();
        self.live.stop.store(true, Relaxed);
    }

    fn poll(&mut self) -> Option<Delivery> {
        if !self.worker.as_ref()?.is_finished() {
            self.trace.sample(&self.live);
            // As in the desktop panel, reset peak holds between observations.
            for peak in &self.live.peaks {
                peak.store(0, Relaxed);
            }
            return None;
        }
        let result =
            self.worker.take()?.join().unwrap_or_else(|_| {
                Err("Recording worker failed; inspect the project folder".into())
            });
        Some(result.map_err(Failure::from).and_then(Batch::delivery))
    }

    fn progress(&self, bpm: f64) -> Option<Progress> {
        Recorder::progress(self, bpm)
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
