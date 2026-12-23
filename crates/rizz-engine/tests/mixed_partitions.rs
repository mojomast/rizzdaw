//! E21 (#186): paired real mixed-workload 128/256/512 callback partitions with
//! and without plan swaps, separating CPU/wall correlation from off-CPU stalls
//! and an explicit inconclusive bucket.
//!
//! Default tests are deterministic and have no machine-specific timing
//! thresholds. The full measurement is opt-in (`#[ignore]`):
//! `cargo test --offline --locked --release -j1 -p rizz-engine --test mixed_partitions opt_in_e21_mixed_partitions_128_256_512_paired_swaps -- --exact --ignored --nocapture --test-threads=1`

mod common;

use std::f32::consts::TAU;
use std::hint::black_box;
use std::sync::{Arc, Weak};
use std::time::Instant;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::{BuiltinKind, ParamValues, Passthrough, Track, TrackId};
use rizz_engine::automation::{Lane, Lanes, Parameter, Point, Shape};
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rizz_engine::{
    DspProcessorFactory, Engine, EngineConfig, MonotonicClock, NoPlugins, RenderPlan, alloc_guard,
    compile, recompile,
};
use serde_json::{Value, json};

const RATE: u32 = 48_000;
const PARTITIONS: [usize; 3] = [128, 256, 512];
const WARMUP_CALLBACKS: usize = 64;
const MEASURED_CALLBACKS: usize = 1024;
const SWAP_INTERVAL: usize = 32;
const PATTERN_KEY: &str = "org.rizzdaw.pattern";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SwapMode {
    NoSwap,
    WithSwap,
}

impl SwapMode {
    const fn as_str(self) -> &'static str {
        match self {
            Self::NoSwap => "no_swap",
            Self::WithSwap => "with_swap",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum InconclusiveReason {
    CountersUnavailable,
    CpuOverWall,
    AmbiguousMixed,
    UnexplainedGap,
}

impl InconclusiveReason {
    const fn as_str(self) -> &'static str {
        match self {
            Self::CountersUnavailable => "inconclusive_counters_unavailable",
            Self::CpuOverWall => "inconclusive_cpu_over_wall",
            Self::AmbiguousMixed => "inconclusive_ambiguous_mixed",
            Self::UnexplainedGap => "inconclusive_unexplained_gap",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Attribution {
    CpuWallCorrelated,
    WallOffCpuCorrelated,
    Inconclusive(InconclusiveReason),
}

impl Attribution {
    const fn as_str(self) -> &'static str {
        match self {
            Self::CpuWallCorrelated => "cpu_wall_correlated",
            Self::WallOffCpuCorrelated => "wall_off_cpu_correlated",
            Self::Inconclusive(reason) => reason.as_str(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct OutsideCounters {
    cpu_ns: u128,
    runqueue_ns: u64,
    voluntary: u64,
    involuntary: u64,
    pressure_some_us: u64,
    pressure_full_us: u64,
    steal_ticks: u64,
}

impl OutsideCounters {
    fn since(self, before: Self) -> Option<Self> {
        Some(Self {
            cpu_ns: self.cpu_ns.checked_sub(before.cpu_ns)?,
            runqueue_ns: self.runqueue_ns.checked_sub(before.runqueue_ns)?,
            voluntary: self.voluntary.checked_sub(before.voluntary)?,
            involuntary: self.involuntary.checked_sub(before.involuntary)?,
            pressure_some_us: self.pressure_some_us.checked_sub(before.pressure_some_us)?,
            pressure_full_us: self.pressure_full_us.checked_sub(before.pressure_full_us)?,
            steal_ticks: self.steal_ticks.checked_sub(before.steal_ticks)?,
        })
    }
}

#[cfg(target_os = "linux")]
fn read_thread_cpu_ns() -> Option<u128> {
    let text = std::fs::read_to_string("/proc/thread-self/sched").ok()?;
    let line = text
        .lines()
        .find(|line| line.starts_with("se.sum_exec_runtime"))?;
    let value = line.split(':').nth(1)?.trim();
    let (whole, fraction) = value.split_once('.')?;
    let milliseconds: u128 = whole.parse().ok()?;
    let mut nanos_text = fraction.to_owned();
    while nanos_text.len() < 6 {
        nanos_text.push('0');
    }
    let nanos: u128 = nanos_text.get(..6)?.parse().ok()?;
    Some(milliseconds * 1_000_000 + nanos)
}

#[cfg(not(target_os = "linux"))]
fn read_thread_cpu_ns() -> Option<u128> {
    None
}

#[cfg(target_os = "linux")]
fn read_outside_counters() -> Option<OutsideCounters> {
    let cpu_ns = read_thread_cpu_ns()?;

    let schedstat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut stat_fields = schedstat.split_whitespace();
    let _sched_cpu_ns: u64 = stat_fields.next()?.parse().ok()?;
    let runqueue_ns: u64 = stat_fields.next()?.parse().ok()?;

    let status = std::fs::read_to_string("/proc/thread-self/status").ok()?;
    let mut voluntary = None;
    let mut involuntary = None;
    for line in status.lines() {
        if let Some(value) = line.strip_prefix("voluntary_ctxt_switches:") {
            voluntary = value.split_whitespace().next()?.parse().ok();
        } else if let Some(value) = line.strip_prefix("nonvoluntary_ctxt_switches:") {
            involuntary = value.split_whitespace().next()?.parse().ok();
        }
    }

    let pressure = std::fs::read_to_string("/proc/pressure/cpu").ok()?;
    let pressure_some_us = pressure
        .lines()
        .find(|line| line.starts_with("some "))?
        .split_whitespace()
        .find_map(|part| part.strip_prefix("total="))?
        .parse()
        .ok()?;
    let pressure_full_us = pressure
        .lines()
        .find(|line| line.starts_with("full "))?
        .split_whitespace()
        .find_map(|part| part.strip_prefix("total="))?
        .parse()
        .ok()?;

    let stat = std::fs::read_to_string("/proc/stat").ok()?;
    let cpu_line = stat.lines().find(|line| line.starts_with("cpu "))?;
    let steal_ticks = cpu_line.split_whitespace().nth(8)?.parse().ok()?;

    Some(OutsideCounters {
        cpu_ns,
        runqueue_ns,
        voluntary: voluntary?,
        involuntary: involuntary?,
        pressure_some_us,
        pressure_full_us,
        steal_ticks,
    })
}

#[cfg(not(target_os = "linux"))]
fn read_outside_counters() -> Option<OutsideCounters> {
    None
}

fn is_miss(wall_ns: u128, frames: usize) -> bool {
    wall_ns * u128::from(RATE) > frames as u128 * 1_000_000_000
}

fn deadline_ns_f64(frames: usize) -> f64 {
    frames as f64 * 1e9 / f64::from(RATE)
}

fn classify(wall_ns: u128, counters: Option<OutsideCounters>) -> Attribution {
    let Some(delta) = counters else {
        return Attribution::Inconclusive(InconclusiveReason::CountersUnavailable);
    };
    if delta.cpu_ns > wall_ns {
        return Attribution::Inconclusive(InconclusiveReason::CpuOverWall);
    }
    let cpu_dominant = wall_ns > 0 && delta.cpu_ns * 4 >= wall_ns * 3;
    let external_stall = delta.involuntary != 0
        || delta.runqueue_ns != 0
        || delta.pressure_some_us != 0
        || delta.pressure_full_us != 0
        || delta.steal_ticks != 0;
    match (cpu_dominant, external_stall) {
        (true, false) => Attribution::CpuWallCorrelated,
        (true, true) => Attribution::Inconclusive(InconclusiveReason::AmbiguousMixed),
        (false, true) => Attribution::WallOffCpuCorrelated,
        (false, false) => Attribution::Inconclusive(InconclusiveReason::UnexplainedGap),
    }
}

#[derive(Clone, Copy, Debug)]
struct Sample {
    block: usize,
    swap_edge: bool,
    wall_ns: u128,
    counters: Option<OutsideCounters>,
    heap_calls: u64,
}

impl Sample {
    fn missed(&self, frames: usize) -> bool {
        is_miss(self.wall_ns, frames)
    }

    fn attribution(&self) -> Attribution {
        classify(self.wall_ns, self.counters)
    }
}

struct MixedFixture {
    proj: Proj,
    swap_track: TrackId,
}

fn harmonic_stem(frames: usize, base_hz: f32, detune: f32) -> Vec<Vec<f32>> {
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let sr = RATE as f32;
    for i in 0..frames {
        let t = i as f32 / sr;
        let beat_phase = (i % 24_000) as f32 / 24_000.0;
        let env = (-beat_phase * 4.5).exp();
        let l = env
            * (0.28 * (TAU * base_hz * t).sin()
                + 0.14 * (TAU * base_hz * 2.0 * t).sin()
                + 0.07 * (TAU * base_hz * 3.0 * t).sin());
        let r = env
            * (0.28 * (TAU * (base_hz + detune) * t).sin()
                + 0.14 * (TAU * (base_hz + detune) * 2.0 * t).sin()
                + 0.07 * (TAU * (base_hz + detune) * 3.0 * t).sin());
        left.push(l);
        right.push(r);
    }
    vec![left, right]
}

fn modulated_bed(frames: usize) -> Vec<Vec<f32>> {
    let mut left = Vec::with_capacity(frames);
    let mut right = Vec::with_capacity(frames);
    let sr = RATE as f32;
    for i in 0..frames {
        let t = i as f32 / sr;
        let lfo = 0.65 + 0.35 * (TAU * 1.5 * t).sin();
        let l = lfo * (0.20 * (TAU * 110.0 * t).sin() + 0.12 * (TAU * 165.0 * t).sin());
        let r = lfo * (0.20 * (TAU * 110.4 * t).sin() + 0.12 * (TAU * 220.2 * t).sin());
        left.push(l);
        right.push(r);
    }
    vec![left, right]
}

fn chord_pattern() -> Value {
    let mut notes = Vec::new();
    let chords = [[60, 64, 67], [62, 65, 69], [59, 62, 67], [60, 64, 72]];
    for (beat, chord) in chords.iter().enumerate() {
        for &key in chord {
            notes.push(json!({
                "start": beat as i64 * BEAT,
                "duration": 840,
                "key": key,
                "velocity": 92
            }));
        }
    }
    json!({
        (PATTERN_KEY): {
            "version": 1,
            "instrument": "synth",
            "midi": {
                "version": 1,
                "tone": {
                    "preset": "Mosaic",
                    "patch": {
                        "noise": 31,
                        "drive": 72,
                        "unison": 5,
                        "chorus": 43
                    }
                },
                "bars": 1,
                "step": 240,
                "root": 0,
                "scale": "Chromatic",
                "notes": notes
            }
        }
    })
}

fn build_mixed_fixture() -> MixedFixture {
    let mut proj = Proj::new();
    let bar_frames = 96_000usize; // 1 bar at 120 BPM / 48 kHz

    // Return bus with real Reverb.
    let reverb =
        Arc::new(builtin(BuiltinKind::Reverb).with_params(ParamValues::new().with("mix", 100.0)));
    let return_bus = proj.add_track(
        Patch {
            role: Role::Return,
            ..Default::default()
        }
        .apply(&track(vec![]).with_devices(vec![reverb]))
        .unwrap(),
    );

    // Track 1: Polyphonic Inspire synth pattern + automated Filter + Compressor + send.
    let synth_backing = proj.mono(dc(0.0, bar_frames));
    let synth_clip = clip(synth_backing, 0, BAR)
        .with_passthrough(Passthrough::from_json(chord_pattern().to_string()));
    let synth_filter =
        builtin(BuiltinKind::Filter).with_params(ParamValues::new().with("freq_hz", 500.0));
    let synth_comp = builtin(BuiltinKind::Compressor);
    let synth_track_base = track(vec![synth_clip])
        .with_devices(vec![Arc::new(synth_filter.clone()), Arc::new(synth_comp)]);
    let mut synth_lanes = Lanes::default();
    synth_lanes.lanes.push(Lane {
        device: synth_filter.id(),
        parameter: Parameter::Builtin {
            kind: BuiltinKind::Filter,
            key: "freq_hz".into(),
        },
        points: vec![
            Point {
                tick: 0,
                value: 500.0,
                shape: Shape::Curved,
            },
            Point {
                tick: 2 * BEAT,
                value: 4500.0,
                shape: Shape::Curved,
            },
            Point {
                tick: BAR,
                value: 500.0,
                shape: Shape::Curved,
            },
        ],
    });
    let synth_with_auto = synth_track_base
        .clone()
        .with_passthrough(synth_lanes.apply(&synth_track_base).unwrap());
    let synth_track = Patch {
        sends: vec![Send {
            target: return_bus,
            db: -9.0,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    }
    .apply(&synth_with_auto)
    .unwrap();
    proj.add_track(synth_track);

    // Track 2: Resident stereo plucked harmonic stem + Filter + GainPan + send.
    let pluck_media = proj.add_media(harmonic_stem(bar_frames, 220.0, 0.7));
    let pluck_track = Patch {
        sends: vec![Send {
            target: return_bus,
            db: -6.0,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    }
    .apply(&track(vec![clip(pluck_media, 0, BAR)]).with_devices(vec![
        Arc::new(
            builtin(BuiltinKind::Filter).with_params(ParamValues::new().with("freq_hz", 2200.0)),
        ),
        Arc::new(builtin(BuiltinKind::GainPan)),
    ]))
    .unwrap();
    proj.add_track(pluck_track);

    // Track 3: Resident stereo modulated bed + Compressor + GainPan + send (toggled on swaps).
    let bed_media = proj.add_media(modulated_bed(bar_frames));
    let bed_track = Patch {
        sends: vec![Send {
            target: return_bus,
            db: -12.0,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    }
    .apply(&track(vec![clip(bed_media, 0, BAR)]).with_devices(vec![
        Arc::new(builtin(BuiltinKind::Compressor)),
        Arc::new(builtin(BuiltinKind::GainPan)),
    ]))
    .unwrap();
    let swap_track = proj.add_track(bed_track);

    // Master bus: real Compressor + GainPan (-6 dB).
    let master = proj.doc.master().as_ref().clone().with_devices(vec![
        Arc::new(builtin(BuiltinKind::Compressor)),
        Arc::new(
            builtin(BuiltinKind::GainPan).with_params(ParamValues::new().with("gain_db", -6.0)),
        ),
    ]);
    proj.doc = proj.doc.clone().with_master(Arc::new(master));
    proj.set_loop(0, BAR);

    MixedFixture { proj, swap_track }
}

fn toggled_doc(fixture: &MixedFixture, muted: bool) -> rizz_core::Document {
    let tracks: Vec<Arc<Track>> = fixture
        .proj
        .doc
        .tracks()
        .iter()
        .map(|track| {
            if track.id() == fixture.swap_track {
                Arc::new((**track).clone().with_mute(muted))
            } else {
                Arc::clone(track)
            }
        })
        .collect();
    fixture.proj.doc.clone().with_tracks(tracks)
}

#[derive(Debug)]
struct ScenarioReport {
    frames: usize,
    mode: SwapMode,
    samples: Vec<Sample>,
    peak: f32,
    swaps_submitted: usize,
    swaps_installed: usize,
    retired_drained: usize,
    final_retired_len: usize,
    live_weak_after_teardown: usize,
}

fn run_scenario(
    fixture: &MixedFixture,
    frames: usize,
    mode: SwapMode,
    warmup: usize,
    measured: usize,
) -> ScenarioReport {
    let dsp = DspProcessorFactory::new();
    let config = EngineConfig::new(RATE, frames);
    let initial_plan = Arc::new(
        compile(
            &fixture.proj.doc,
            &fixture.proj.media,
            &dsp,
            &NoPlugins,
            config,
        )
        .expect("compile mixed fixture"),
    );
    let mut weak_plans: Vec<Weak<RenderPlan>> = vec![Arc::downgrade(&initial_plan)];
    let mut current_plan = Arc::clone(&initial_plan);

    let mut parts =
        Engine::with_clock(config, Box::new(MonotonicClock::new())).expect("create engine");
    parts
        .handle
        .submit_plan(Arc::clone(&current_plan))
        .expect("submit initial plan");
    parts
        .handle
        .transport(TransportCmd::Play)
        .expect("start playback");

    let mut left = vec![0.0f32; frames];
    let mut right = vec![0.0f32; frames];

    // Warmup outside timing, still allocation-guarded.
    for _ in 0..warmup {
        let mut out: [&mut [f32]; 2] = [&mut left, &mut right];
        alloc_guard::assert_no_alloc(|| parts.engine.process_block(&mut out, frames));
        assert!(left.iter().chain(&right).all(|s| s.is_finite()));
    }
    let mut retired_drained = parts.retired.drain();
    let mut last_gen = parts
        .engine
        .active_plan()
        .expect("active plan after warmup")
        .generation();

    let mut samples = Vec::with_capacity(measured);
    let mut peak = 0.0f32;
    let mut swaps_submitted = 0usize;
    let mut swaps_installed = 0usize;
    let mut mute_state = false;

    for block in 0..measured {
        let swap_edge = mode == SwapMode::WithSwap && block % SWAP_INTERVAL == 0;
        if swap_edge {
            mute_state = !mute_state;
            let next_doc = toggled_doc(fixture, mute_state);
            let next_plan = Arc::new(
                recompile(
                    &next_doc,
                    &fixture.proj.media,
                    &dsp,
                    &NoPlugins,
                    config,
                    &current_plan,
                )
                .expect("recompile mixed fixture"),
            );
            weak_plans.push(Arc::downgrade(&next_plan));
            parts
                .handle
                .submit_plan(Arc::clone(&next_plan))
                .expect("submit replacement plan");
            current_plan = next_plan;
            swaps_submitted += 1;
        }

        let before = read_outside_counters();
        let start = Instant::now();
        let ((), heap_calls) = alloc_guard::count_allocations(|| {
            let mut out: [&mut [f32]; 2] = [&mut left, &mut right];
            parts.engine.process_block(&mut out, frames);
        });
        let wall_ns = start.elapsed().as_nanos();
        let after = read_outside_counters();
        let counters = before.and_then(|b| after?.since(b));

        for &s in left.iter().chain(&right) {
            assert!(
                s.is_finite(),
                "non-finite sample at frames={frames} block={block}"
            );
            peak = peak.max(s.abs());
        }

        let current_gen = parts
            .engine
            .active_plan()
            .expect("active plan")
            .generation();
        if current_gen != last_gen {
            swaps_installed += 1;
            last_gen = current_gen;
        }

        if parts.retired.len() >= 4 {
            retired_drained += parts.retired.drain();
        }

        samples.push(Sample {
            block,
            swap_edge,
            wall_ns,
            counters,
            heap_calls,
        });
    }

    retired_drained += parts.retired.drain();
    let final_retired_len = parts.retired.len();
    drop(initial_plan);
    drop(current_plan);
    drop(parts.handle);
    drop(parts.engine);
    retired_drained += parts.retired.drain();
    drop(parts.retired);

    let live_weak_after_teardown = weak_plans.iter().filter(|w| w.strong_count() > 0).count();

    ScenarioReport {
        frames,
        mode,
        samples,
        peak,
        swaps_submitted,
        swaps_installed,
        retired_drained,
        final_retired_len,
        live_weak_after_teardown,
    }
}

fn percentile_u128(sorted: &[u128], p: usize) -> u128 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[(p * sorted.len()).div_ceil(100) - 1]
}

#[derive(Default)]
struct BucketCounts {
    cpu_wall: usize,
    wall_off_cpu: usize,
    inc_unavailable: usize,
    inc_cpu_over_wall: usize,
    inc_ambiguous: usize,
    inc_unexplained: usize,
}

impl BucketCounts {
    fn record(&mut self, attr: Attribution) {
        match attr {
            Attribution::CpuWallCorrelated => self.cpu_wall += 1,
            Attribution::WallOffCpuCorrelated => self.wall_off_cpu += 1,
            Attribution::Inconclusive(InconclusiveReason::CountersUnavailable) => {
                self.inc_unavailable += 1;
            }
            Attribution::Inconclusive(InconclusiveReason::CpuOverWall) => {
                self.inc_cpu_over_wall += 1;
            }
            Attribution::Inconclusive(InconclusiveReason::AmbiguousMixed) => {
                self.inc_ambiguous += 1;
            }
            Attribution::Inconclusive(InconclusiveReason::UnexplainedGap) => {
                self.inc_unexplained += 1;
            }
        }
    }

    fn inconclusive(&self) -> usize {
        self.inc_unavailable + self.inc_cpu_over_wall + self.inc_ambiguous + self.inc_unexplained
    }

    fn total(&self) -> usize {
        self.cpu_wall + self.wall_off_cpu + self.inconclusive()
    }
}

fn print_and_verify_report(report: &ScenarioReport) -> (u128, u128, usize, BucketCounts) {
    let frames = report.frames;
    let n = report.samples.len();
    let heap_calls: u64 = report.samples.iter().map(|s| s.heap_calls).sum();
    assert_eq!(
        heap_calls,
        0,
        "callback allocation/deallocation detected for frames={frames} mode={}",
        report.mode.as_str()
    );
    assert!(
        report.peak > 1e-4,
        "mixed workload output was silent for frames={frames} mode={}",
        report.mode.as_str()
    );
    assert_eq!(report.swaps_installed, report.swaps_submitted);
    assert_eq!(report.final_retired_len, 0);
    assert_eq!(report.live_weak_after_teardown, 0);

    let mut walls: Vec<u128> = report.samples.iter().map(|s| s.wall_ns).collect();
    walls.sort_unstable();
    let p50_ns = percentile_u128(&walls, 50);
    let p95_ns = percentile_u128(&walls, 95);
    let p99_ns = percentile_u128(&walls, 99);
    let max_ns = *walls.last().unwrap_or(&0);

    let mut valid_cpus: Vec<u128> = report
        .samples
        .iter()
        .filter_map(|s| {
            let c = s.counters?;
            (c.cpu_ns <= s.wall_ns).then_some(c.cpu_ns)
        })
        .collect();
    valid_cpus.sort_unstable();
    let cpu_p50_ns = percentile_u128(&valid_cpus, 50);
    let cpu_p99_ns = percentile_u128(&valid_cpus, 99);
    let cpu_max_ns = *valid_cpus.last().unwrap_or(&0);
    let counters_available = report
        .samples
        .iter()
        .filter(|s| s.counters.is_some())
        .count();
    let cpu_zero_all = report
        .samples
        .iter()
        .filter(|s| s.counters.is_some_and(|c| c.cpu_ns == 0))
        .count();
    let cpu_over_wall_all = report
        .samples
        .iter()
        .filter(|s| s.counters.is_some_and(|c| c.cpu_ns > s.wall_ns))
        .count();
    let total_wall_ns: u128 = report.samples.iter().map(|s| s.wall_ns).sum();
    let total_cpu_ns: u128 = report
        .samples
        .iter()
        .filter_map(|s| s.counters.map(|c| c.cpu_ns))
        .sum();

    let mut all_buckets = BucketCounts::default();
    let mut miss_buckets = BucketCounts::default();
    let mut swap_edge_misses = 0usize;
    let mut non_swap_misses = 0usize;
    let mut miss_involuntary = 0usize;
    let mut miss_runqueue = 0usize;
    let mut miss_psi_some = 0usize;
    let mut miss_psi_full = 0usize;
    let mut miss_steal = 0usize;

    for s in &report.samples {
        let attr = s.attribution();
        all_buckets.record(attr);
        if s.missed(frames) {
            miss_buckets.record(attr);
            if s.swap_edge {
                swap_edge_misses += 1;
            } else {
                non_swap_misses += 1;
            }
            if let Some(c) = s.counters {
                if c.involuntary > 0 {
                    miss_involuntary += 1;
                }
                if c.runqueue_ns > 0 {
                    miss_runqueue += 1;
                }
                if c.pressure_some_us > 0 {
                    miss_psi_some += 1;
                }
                if c.pressure_full_us > 0 {
                    miss_psi_full += 1;
                }
                if c.steal_ticks > 0 {
                    miss_steal += 1;
                }
            }
        }
    }

    assert_eq!(all_buckets.total(), n);
    let misses = miss_buckets.total();
    assert_eq!(swap_edge_misses + non_swap_misses, misses);

    eprintln!(
        "e21_partition_summary frames={frames} mode={} n={n} deadline_ns={:.2} wall_p50_ns={p50_ns} wall_p95_ns={p95_ns} wall_p99_ns={p99_ns} wall_max_ns={max_ns} total_wall_ns={total_wall_ns} total_cpu_ns={total_cpu_ns} total_cpu_wall_ratio={:.3} cpu_valid_n={} cpu_p50_ns={cpu_p50_ns} cpu_p99_ns={cpu_p99_ns} cpu_max_ns={cpu_max_ns} counters_available={counters_available} cpu_zero_all={cpu_zero_all} cpu_over_wall_all={cpu_over_wall_all} misses={misses} swap_edge_misses={swap_edge_misses} non_swap_misses={non_swap_misses} miss_cpu_wall={} miss_wall_off_cpu={} miss_inconclusive={} miss_inc_unavailable={} miss_inc_cpu_over_wall={} miss_inc_ambiguous={} miss_inc_unexplained={} all_cpu_wall={} all_wall_off_cpu={} all_inconclusive={} all_inc_unavailable={} all_inc_cpu_over_wall={} all_inc_ambiguous={} all_inc_unexplained={} miss_involuntary={miss_involuntary} miss_runqueue={miss_runqueue} miss_psi_some={miss_psi_some} miss_psi_full={miss_psi_full} miss_steal={miss_steal} swaps_submitted={} swaps_installed={} retired_drained={} peak={:.4} alloc_realloc_dealloc_calls={heap_calls}",
        report.mode.as_str(),
        deadline_ns_f64(frames),
        total_cpu_ns as f64 / total_wall_ns.max(1) as f64,
        valid_cpus.len(),
        miss_buckets.cpu_wall,
        miss_buckets.wall_off_cpu,
        miss_buckets.inconclusive(),
        miss_buckets.inc_unavailable,
        miss_buckets.inc_cpu_over_wall,
        miss_buckets.inc_ambiguous,
        miss_buckets.inc_unexplained,
        all_buckets.cpu_wall,
        all_buckets.wall_off_cpu,
        all_buckets.inconclusive(),
        all_buckets.inc_unavailable,
        all_buckets.inc_cpu_over_wall,
        all_buckets.inc_ambiguous,
        all_buckets.inc_unexplained,
        report.swaps_submitted,
        report.swaps_installed,
        report.retired_drained,
        report.peak,
    );

    // Preserve every missed callback row in original execution order.
    for s in report.samples.iter().filter(|s| s.missed(frames)) {
        match s.counters {
            Some(c) => {
                eprintln!(
                    "e21_partition_miss frames={frames} mode={} block={} swap_edge={} wall_ns={} cpu_ns={} cpu_wall_ratio={:.3} runqueue_ns={} involuntary={} psi_some_us={} psi_full_us={} steal_ticks={} attribution={}",
                    report.mode.as_str(),
                    s.block,
                    s.swap_edge,
                    s.wall_ns,
                    c.cpu_ns,
                    c.cpu_ns as f64 / s.wall_ns.max(1) as f64,
                    c.runqueue_ns,
                    c.involuntary,
                    c.pressure_some_us,
                    c.pressure_full_us,
                    c.steal_ticks,
                    s.attribution().as_str(),
                );
            }
            None => {
                eprintln!(
                    "e21_partition_miss frames={frames} mode={} block={} swap_edge={} wall_ns={} counters=unavailable attribution={}",
                    report.mode.as_str(),
                    s.block,
                    s.swap_edge,
                    s.wall_ns,
                    s.attribution().as_str(),
                );
            }
        }
    }

    (p50_ns, p99_ns, misses, miss_buckets)
}

#[test]
fn mixed_workload_renders_without_allocation_across_128_256_512_paired_swaps() {
    assert!(alloc_guard::is_installed());
    let fixture = build_mixed_fixture();
    for frames in PARTITIONS {
        for mode in [SwapMode::NoSwap, SwapMode::WithSwap] {
            let report = run_scenario(&fixture, frames, mode, 4, 16);
            let heap_calls: u64 = report.samples.iter().map(|s| s.heap_calls).sum();
            assert_eq!(heap_calls, 0);
            assert!(report.peak > 1e-4);
            let expected_swaps = match mode {
                SwapMode::NoSwap => 0,
                SwapMode::WithSwap => 1,
            };
            assert_eq!(report.swaps_submitted, expected_swaps);
            assert_eq!(report.swaps_installed, expected_swaps);
            assert_eq!(report.final_retired_len, 0);
            assert_eq!(report.live_weak_after_teardown, 0);
        }
    }
}

#[test]
fn attribution_separates_cpu_wall_off_cpu_and_inconclusive_buckets() {
    // Exact rational deadline checks at 48 kHz for 128/256/512 frames.
    assert!(!is_miss(2_666_666, 128));
    assert!(is_miss(2_666_667, 128));
    assert!(!is_miss(5_333_333, 256));
    assert!(is_miss(5_333_334, 256));
    assert!(!is_miss(10_666_666, 512));
    assert!(is_miss(10_666_667, 512));

    // CPU/wall execution-correlated (cpu >= 75% of wall, cpu <= wall, no external stall).
    assert_eq!(
        classify(
            1_000_000,
            Some(OutsideCounters {
                cpu_ns: 900_000,
                ..Default::default()
            })
        ),
        Attribution::CpuWallCorrelated
    );

    // Wall / off-CPU correlated (cpu < 75% of wall, external stall counter nonzero).
    assert_eq!(
        classify(
            4_000_000,
            Some(OutsideCounters {
                cpu_ns: 400_000,
                involuntary: 1,
                ..Default::default()
            })
        ),
        Attribution::WallOffCpuCorrelated
    );
    assert_eq!(
        classify(
            4_000_000,
            Some(OutsideCounters {
                cpu_ns: 400_000,
                steal_ticks: 2,
                ..Default::default()
            })
        ),
        Attribution::WallOffCpuCorrelated
    );

    // Inconclusive: counters unavailable.
    assert_eq!(
        classify(4_000_000, None),
        Attribution::Inconclusive(InconclusiveReason::CountersUnavailable)
    );

    // Inconclusive: batched/inflated kernel CPU > wall.
    assert_eq!(
        classify(
            4_000_000,
            Some(OutsideCounters {
                cpu_ns: 4_100_000,
                ..Default::default()
            })
        ),
        Attribution::Inconclusive(InconclusiveReason::CpuOverWall)
    );

    // Inconclusive: both CPU-dominant and external stall counters fired simultaneously.
    assert_eq!(
        classify(
            4_000_000,
            Some(OutsideCounters {
                cpu_ns: 3_500_000,
                pressure_some_us: 250,
                ..Default::default()
            })
        ),
        Attribution::Inconclusive(InconclusiveReason::AmbiguousMixed)
    );

    // Inconclusive: low CPU/wall ratio with zero external stall counters.
    assert_eq!(
        classify(
            4_000_000,
            Some(OutsideCounters {
                cpu_ns: 400_000,
                ..Default::default()
            })
        ),
        Attribution::Inconclusive(InconclusiveReason::UnexplainedGap)
    );
}

#[test]
fn negative_controls_detect_alloc_dealloc_and_preserve_inconclusive_overruns() {
    assert!(alloc_guard::is_installed());

    // Negative control 1: allocation inside guarded scope is detected.
    let ((), alloc_calls) = alloc_guard::count_allocations(|| {
        let v = black_box(vec![1u8; 64]);
        black_box(v.len());
    });
    assert!(
        alloc_calls > 0,
        "expected allocation guard to count Vec alloc/dealloc"
    );
    let panicked = std::panic::catch_unwind(|| {
        alloc_guard::assert_no_alloc(|| {
            let v = black_box(vec![2u8; 32]);
            black_box(v.len());
        });
    });
    assert!(
        panicked.is_err(),
        "expected assert_no_alloc to panic on allocation"
    );

    // Negative control 2: deallocation alone inside guarded scope is detected
    // (mirrors an accidental final Arc<RenderPlan> drop on the audio thread).
    let preallocated = Box::new([0u64; 16]);
    let ((), dealloc_calls) = alloc_guard::count_allocations(|| {
        drop(black_box(preallocated));
    });
    assert!(
        dealloc_calls > 0,
        "expected allocation guard to count deallocation"
    );

    // Negative control 3: forced overruns with unavailable or inflated counters
    // remain counted as misses and land in the explicit inconclusive bucket.
    let synthetic = [
        Sample {
            block: 0,
            swap_edge: false,
            wall_ns: 6_000_000,
            counters: None,
            heap_calls: 0,
        },
        Sample {
            block: 1,
            swap_edge: true,
            wall_ns: 6_000_000,
            counters: Some(OutsideCounters {
                cpu_ns: 6_500_000,
                ..Default::default()
            }),
            heap_calls: 0,
        },
    ];
    let mut buckets = BucketCounts::default();
    for s in &synthetic {
        assert!(s.missed(256));
        buckets.record(s.attribution());
    }
    assert_eq!(buckets.cpu_wall, 0);
    assert_eq!(buckets.wall_off_cpu, 0);
    assert_eq!(buckets.inc_unavailable, 1);
    assert_eq!(buckets.inc_cpu_over_wall, 1);
    assert_eq!(buckets.inconclusive(), 2);
}

#[test]
#[ignore = "opt-in E21 mixed-workload 128/256/512 paired partition measurement"]
fn opt_in_e21_mixed_partitions_128_256_512_paired_swaps() {
    assert!(alloc_guard::is_installed());

    // Pre-run negative control verifying both alloc and dealloc are observed.
    let preallocated = Box::new([0u64; 8]);
    let ((), neg_alloc) = alloc_guard::count_allocations(|| {
        let v = black_box(vec![3u8; 32]);
        black_box(v.len());
    });
    let ((), neg_dealloc) = alloc_guard::count_allocations(|| {
        drop(black_box(preallocated));
    });
    assert!(neg_alloc > 0 && neg_dealloc > 0);
    eprintln!(
        "e21_negative_control alloc_guard_installed=true alloc_calls={neg_alloc} dealloc_calls={neg_dealloc}"
    );

    let probe_available = read_outside_counters().is_some();
    eprintln!(
        "e21_counter_disclosure os={} probe_available={probe_available} wall=instant_ns_api thread_cpu=/proc/thread-self/sched:se.sum_exec_runtime_ns_text_may_batch schedstat=/proc/thread-self/schedstat:ns_text ctx=/proc/thread-self/status:integer_counts psi=/proc/pressure/cpu:us_totals steal=/proc/stat:aggregate_jiffies",
        std::env::consts::OS
    );

    let fixture = build_mixed_fixture();
    for frames in PARTITIONS {
        let no_swap = run_scenario(
            &fixture,
            frames,
            SwapMode::NoSwap,
            WARMUP_CALLBACKS,
            MEASURED_CALLBACKS,
        );
        let (no_p50, no_p99, no_misses, _no_buckets) = print_and_verify_report(&no_swap);

        let with_swap = run_scenario(
            &fixture,
            frames,
            SwapMode::WithSwap,
            WARMUP_CALLBACKS,
            MEASURED_CALLBACKS,
        );
        let (sw_p50, sw_p99, sw_misses, _sw_buckets) = print_and_verify_report(&with_swap);

        eprintln!(
            "e21_partition_pair frames={frames} no_swap_p50_ns={no_p50} with_swap_p50_ns={sw_p50} delta_p50_ns={} no_swap_p99_ns={no_p99} with_swap_p99_ns={sw_p99} delta_p99_ns={} no_swap_misses={no_misses} with_swap_misses={sw_misses} delta_misses={}",
            sw_p50 as i128 - no_p50 as i128,
            sw_p99 as i128 - no_p99 as i128,
            sw_misses as isize - no_misses as isize,
        );
    }
}
