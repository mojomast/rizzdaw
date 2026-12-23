//! Opt-in release workload. From the repository root:
//! cargo test --offline --locked --release --manifest-path experimental/rune/Cargo.toml --lib --features manifold-experimental controller::audio::mixed_callback::studio_mixed_callback -- --exact --ignored --nocapture --test-threads=1
//!
//! Stepped wall time includes the allocation counter boundary, device bridge,
//! Studio renderer and stereo conversion. It excludes fixture work, edits,
//! telemetry drains and reporting. Overruns compare this cost to one device
//! period; the stepped driver cannot measure hardware xruns. Separate Linux
//! probes bracket (never instrument) the timed callback; see rw26-callback.md.
use crate::controller::{
    Controller, MidiNote, forge,
    manifold::{
        self, Source,
        grain_voice::{GrainVoice, print},
        granular::GrainSource,
        score,
    },
    monitor::{self, Input, Voice},
};
use anyhow::{Context, Result, ensure};
use rizz_audio_io::{
    AudioSettings, StreamCallbacks,
    fake::{FakeBackend, FakeDevice},
};
use rizz_core::{BuiltinKind, DeviceId, TrackId, edit::DeviceTarget};
use rizz_engine::{
    alloc_guard,
    automation::{Point, Shape},
};
use std::{collections::BTreeMap, path::Path, sync::Arc, time::Instant};

const RATE: u32 = 48_000;
const WARMUP: usize = 128;
const BLOCKS: usize = 4096;
const REPEATS: usize = 5;

// Preserve the RW25 drain schedule except at 64, where eight callbacks are
// shorter than the 800-frame meter emission interval. Never reuse stale peaks.
fn poll_blocks(frames: usize) -> usize {
    if frames == 64 { 16 } else { 8 }
}

struct Mix {
    forge: TrackId,
    filter: DeviceId,
    strings: TrackId,
    grain: TrackId,
}

// Print the actual native part, then use its verified first pluck as the
// physical crop for a separate, seeded cloud. Both WAVs play as resident
// material; only Forge is a scheduled live instrument in the measured graph.
fn fixture(dir: &Path) -> Result<Mix> {
    let path = Controller::create(&dir.join("Blank.rizz"))?;
    let mut ctl = Controller::open(path, true)?;
    ctl.set_tempo(120.)?;
    assert_eq!(ctl.render_rate(), RATE);
    let blank = ctl.project().clone();
    let grain = blank.tracks()[0].id();
    let strings = ctl.add_manifold_track(&blank)?;
    let snapshot = ctl.project().clone();
    let Source::Native(part) = manifold::inspect(&snapshot, strings, true)? else {
        anyhow::bail!("missing native Strings")
    };
    let notes = [60, 64, 67, 62]
        .into_iter()
        .enumerate()
        .map(|(i, key)| score::Note {
            occurrence: i as i32 + 1,
            channel: 0,
            key,
            velocity: 100,
            start: i as i64 * 960,
            duration: 840,
        })
        .collect();
    ctl.replace_manifold_notes(&snapshot, strings, part.instance(), notes)?;
    let prepared = ctl
        .prepare_manifold_print(strings, part.instance(), 4800)?
        .render_native()?;
    ctl.commit_manifold_print(prepared)?;
    let doc = ctl.project();
    let clip = &doc.track(strings).unwrap().clips()[0];
    let source = GrainSource::new(&doc.media()[&clip.media()], 0..12_000)?;
    let pcm = source.read_stereo(doc, ctl.source(), 8 << 20)?;
    let voice = GrainVoice::prepare(pcm, source.rate(), RATE)?;
    let cloud = print::write(
        voice,
        RATE,
        &[print::Note {
            start: 0,
            end: 96_000,
            pitch: 55,
            velocity: 0.5,
        }],
        ctl.source(),
        doc.meta().id,
    )?;
    ctl.import_audio(cloud.import_path()?, grain, 0)?;

    let forge = ctl.add_forge_track("Gold Finch")?;
    let mut notes = Vec::new();
    for beat in 0..4 {
        for key in [60, 64, 67] {
            notes.push(MidiNote {
                start: 960 * beat,
                duration: 900,
                key,
                velocity: 82,
            });
        }
    }
    ctl.record_midi(forge, 0, notes)?;
    let target = DeviceTarget::Track(forge);
    let filter = ctl.insert_builtin(target, 0, BuiltinKind::Filter)?;
    for (tick, value) in [(0, 500.), (1920, 4500.), (3840, 500.)] {
        ctl.edit_automation(
            target,
            filter,
            "freq_hz",
            None,
            Some(Point {
                tick,
                value,
                shape: Shape::Curved,
            }),
        )?;
    }
    ctl.set_master_volume(-12.)?;
    ctl.set_loop(Some((0, 3840)), true)?;
    ctl.save_as(&dir.join("Mixed.rizz"))?;
    Ok(Mix {
        forge,
        filter,
        strings,
        grain,
    })
}

fn device(ctl: &mut Controller, frames: usize) -> Result<(FakeBackend, StreamCallbacks)> {
    let backend = FakeBackend::new();
    backend.add_device(FakeDevice::new("mixed", "Studio mixed callback"));
    backend.set_default(Some("mixed"));
    ctl.replace_output(
        Some(AudioSettings {
            sample_rate: Some(RATE),
            buffer_size: Some(frames as u32),
            ..Default::default()
        }),
        Box::new(backend.clone()),
    )?;
    let (_, format, playing) = backend.active_stream().context("missing stream")?;
    assert!(playing);
    assert_eq!(
        (format.sample_rate, format.channels, format.buffer_size),
        (RATE, 2, frames as u32)
    );
    let cb = backend.callbacks().context("missing stepped callback")?;
    Ok((backend, cb))
}

// Eight control edges per 256 blocks. Installation replaces the previous
// voice on later passes. Mute/unmute submit replacement plans. Each change
// is prepared outside the timer; its consumption is part of the callback.
fn transition(ctl: &mut Controller, mix: &Mix, step: usize) -> Result<Option<&'static str>> {
    let label = match step {
        0 => {
            ctl.seek(960)?;
            "seek"
        }
        32 => {
            let track = ctl.project().track(mix.forge).unwrap().clone();
            let voice = Voice::prepare_following(&track, RATE, monitor::BLOCK, 120.)?;
            ctl.install_track_monitor(voice, RATE, &track)?;
            ctl.monitor_input(Input::NoteOn {
                sample: 0,
                channel: 0,
                pitch: 76,
                note_id: 77,
                velocity: 0.6,
            })?;
            "monitor_attack"
        }
        64 => {
            ctl.panic_monitor();
            "monitor_panic"
        }
        96 | 112 => {
            ctl.set_mute(mix.grain, step == 96)?;
            if step == 96 { "mute" } else { "unmute" }
        }
        144 => {
            ctl.seek(3839)?; // wrap 25 frames into this callback
            "seek_wrap"
        }
        192 => {
            ctl.stop()?;
            "stop"
        }
        196 => {
            assert!(!ctl.audio.handle.status().snapshot().playing);
            ctl.seek(0)?;
            ctl.play()?;
            "restart"
        }
        _ => return Ok(None),
    };
    Ok(Some(label))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sched {
    cpu: u64,
    wait: u64,
    slices: u64,
}

impl Sched {
    // Same safe source as engine/scheduler/paced.rs. Counters can lag or
    // be disabled. A zero delta is not proof of zero work or zero preemption.
    fn read(enabled: bool) -> Option<Self> {
        if !enabled || !cfg!(target_os = "linux") {
            return None;
        }
        let text = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
        let mut fields = text.split_whitespace();
        Some(Self {
            cpu: fields.next()?.parse().ok()?,
            wait: fields.next()?.parse().ok()?,
            slices: fields.next()?.parse().ok()?,
        })
    }

    fn since(self, before: Self) -> Option<Self> {
        Some(Self {
            cpu: self.cpu.checked_sub(before.cpu)?,
            wait: self.wait.checked_sub(before.wait)?,
            slices: self.slices.checked_sub(before.slices)?,
        })
    }
}

// Per-thread scheduler execution time, read only outside the timed render in
// probe mode. `/proc/thread-self/schedstat` is retained as a control because it
// includes runqueue wait. The detailed sched file exposes the same execution
// counter in milliseconds with six fractional digits (nanosecond precision in
// the text format); scheduler accounting can still batch, so it is correlation
// evidence rather than a cycle-accurate callback clock.
#[cfg(target_os = "linux")]
fn thread_cpu_time_ns(enabled: bool) -> Option<u128> {
    if !enabled {
        return None;
    }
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
fn thread_cpu_time_ns(enabled: bool) -> Option<u128> {
    let _ = enabled;
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThreadCtx {
    voluntary: u64,
    involuntary: u64,
}

impl ThreadCtx {
    // Read outside the timed render in probe mode. These are exact counts,
    // unlike the time-accounting counters that can batch on this kernel.
    fn read(enabled: bool) -> Option<Self> {
        if !enabled || !cfg!(target_os = "linux") {
            return None;
        }
        let text = std::fs::read_to_string("/proc/thread-self/status").ok()?;
        let mut voluntary = None;
        let mut involuntary = None;
        for line in text.lines() {
            if let Some(value) = line.strip_prefix("voluntary_ctxt_switches:") {
                voluntary = value.split_whitespace().next()?.parse().ok();
            } else if let Some(value) = line.strip_prefix("nonvoluntary_ctxt_switches:") {
                involuntary = value.split_whitespace().next()?.parse().ok();
            }
        }
        Some(Self {
            voluntary: voluntary?,
            involuntary: involuntary?,
        })
    }

    fn since(self, before: Self) -> Option<Self> {
        Some(Self {
            voluntary: self.voluntary.checked_sub(before.voluntary)?,
            involuntary: self.involuntary.checked_sub(before.involuntary)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct MachineCpu {
    steal_ticks: u64,
}

impl MachineCpu {
    // Aggregate guest-reported host steal. It is low-resolution and machine-wide,
    // so a positive delta is correlation evidence, never sole attribution.
    fn read(enabled: bool) -> Option<Self> {
        if !enabled || !cfg!(target_os = "linux") {
            return None;
        }
        let text = std::fs::read_to_string("/proc/stat").ok()?;
        let line = text.lines().find(|line| line.starts_with("cpu "))?;
        let steal_ticks = line.split_whitespace().nth(8)?.parse().ok()?;
        Some(Self { steal_ticks })
    }

    fn since(self, before: Self) -> Option<Self> {
        Some(Self {
            steal_ticks: self.steal_ticks.checked_sub(before.steal_ticks)?,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CpuPressure {
    some_us: u64,
    full_us: u64,
}

impl CpuPressure {
    // Kernel pressure-stall totals are microsecond resolution. They describe
    // CPU stalls inside the guest; host steal remains the separate low-resolution
    // MachineCpu signal. Correlation does not identify which task stalled.
    fn read(enabled: bool) -> Option<Self> {
        if !enabled || !cfg!(target_os = "linux") {
            return None;
        }
        let text = std::fs::read_to_string("/proc/pressure/cpu").ok()?;
        let mut some_us = None;
        let mut full_us = None;
        for line in text.lines() {
            let total = line
                .split_whitespace()
                .find_map(|part| part.strip_prefix("total="))?
                .parse()
                .ok()?;
            if line.starts_with("some ") {
                some_us = Some(total);
            } else if line.starts_with("full ") {
                full_us = Some(total);
            }
        }
        Some(Self {
            some_us: some_us?,
            full_us: full_us?,
        })
    }

    fn since(self, before: Self) -> Option<Self> {
        Some(Self {
            some_us: self.some_us.checked_sub(before.some_us)?,
            full_us: self.full_us.checked_sub(before.full_us)?,
        })
    }
}

#[derive(Clone, Copy)]
struct Trial {
    frames: usize,
    repeat: usize,
    probe: bool,
}

#[derive(Clone, Copy)]
struct Sample {
    block: usize,
    ns: u128,
    heap_calls: u64,
    last_edge: &'static str,
    since_edge: usize,
    sched: Option<Sched>,
    thread_cpu: Option<u128>,
    ctx: Option<ThreadCtx>,
    machine: Option<MachineCpu>,
    pressure: Option<CpuPressure>,
}

fn missed(ns: u128, frames: usize) -> bool {
    ns * u128::from(RATE) > frames as u128 * 1_000_000_000
}

fn attribution(sample: &Sample) -> &'static str {
    if sample.ctx.is_some_and(|ctx| ctx.involuntary != 0)
        || sample.sched.is_some_and(|sched| sched.wait != 0)
    {
        return "scheduler_or_runqueue_correlated";
    }
    if sample
        .machine
        .is_some_and(|machine| machine.steal_ticks != 0)
    {
        return "host_steal_correlated";
    }
    let cpu = sample
        .thread_cpu
        .or_else(|| sample.sched.map(|sched| u128::from(sched.cpu)));
    if cpu.is_some_and(|cpu| cpu > sample.ns) {
        return "counter_inflated_unresolved";
    }
    if cpu.is_some_and(|cpu| cpu * 2 >= sample.ns) {
        return "cpu_execution_correlated_unproven";
    }
    if sample.thread_cpu.is_some() {
        return "off_cpu_gap_unattributed";
    }
    "unresolved_or_counter_batching"
}

// Print one record per missed deadline, only from the complete, unsorted
// phase. Last edge is temporal context, not attribution to that command.
fn diagnostics(phase: &str, trial: Trial, samples: &[Sample]) {
    let Trial {
        frames,
        repeat,
        probe,
    } = trial;
    for sample in samples.iter().filter(|s| missed(s.ns, frames)) {
        let edge = if sample.since_edge == 0 {
            sample.last_edge
        } else {
            "none"
        };
        let counters = match sample.sched {
            Some(d) => format!(
                "cpu_delta_ns={} runqueue_delta_ns={} slices_delta={}",
                d.cpu, d.wait, d.slices
            ),
            None if probe => "schedstat=unavailable".to_owned(),
            None => "schedstat=off".to_owned(),
        };
        let ctx = sample.ctx.map_or_else(
            || if probe { "ctx=unavailable" } else { "ctx=off" }.to_owned(),
            |ctx| {
                format!(
                    "voluntary_ctx_delta={} involuntary_ctx_delta={}",
                    ctx.voluntary, ctx.involuntary
                )
            },
        );
        let machine = sample.machine.map_or_else(
            || {
                if probe {
                    "machine=unavailable"
                } else {
                    "machine=off"
                }
                .to_owned()
            },
            |machine| format!("steal_tick_delta={}", machine.steal_ticks),
        );
        let pressure = sample.pressure.map_or_else(
            || {
                if probe {
                    "pressure=unavailable".to_owned()
                } else {
                    "pressure=off".to_owned()
                }
            },
            |pressure| {
                format!(
                    "cpu_pressure_some_us_delta={} cpu_pressure_full_us_delta={}",
                    pressure.some_us, pressure.full_us
                )
            },
        );
        let thread_cpu = sample.thread_cpu.map_or_else(
            || {
                if probe {
                    "thread_cpu_delta_ns=unavailable".to_owned()
                } else {
                    "thread_cpu_delta_ns=off".to_owned()
                }
            },
            |cpu| {
                format!(
                    "thread_cpu_delta_ns={cpu} thread_cpu_wall_pct={:.1}",
                    cpu as f64 * 100. / sample.ns.max(1) as f64
                )
            },
        );
        eprintln!(
            "studio_mixed_miss phase={phase} frames={frames} repeat={repeat} probe={probe} block={} step={} edge={edge} last_edge={} blocks_since_edge={} wall_ns={} deadline_ns={:.2} heap_calls={} attribution={} {thread_cpu} {counters} {ctx} {machine} {pressure}",
            sample.block,
            sample.block % 256,
            sample.last_edge,
            sample.since_edge,
            sample.ns,
            frames as f64 * 1e9 / f64::from(RATE),
            sample.heap_calls,
            attribution(sample),
        );
    }
}

fn report(label: &str, trial: Trial, samples: &mut [Sample]) -> u64 {
    let Trial {
        frames,
        repeat,
        probe,
    } = trial;
    samples.sort_unstable_by_key(|s| (s.ns, s.block));
    let n = samples.len();
    let percentile = |p: usize| samples[(p * n).div_ceil(100) - 1].ns;
    let period = frames as u128 * 1_000_000_000;
    let deadline = period as f64 / f64::from(RATE);
    let mean = samples.iter().map(|s| s.ns).sum::<u128>() as f64 / n as f64;
    let max = samples[n - 1];
    let overruns = samples.iter().filter(|s| missed(s.ns, frames)).count();
    let observed = samples.iter().filter(|s| s.sched.is_some()).count();
    let cpu_advanced = samples
        .iter()
        .filter(|s| s.sched.is_some_and(|d| d.cpu > 0))
        .count();
    let cpu_misses = samples
        .iter()
        .filter(|s| {
            missed(s.ns, frames) && s.sched.is_some_and(|d| missed(u128::from(d.cpu), frames))
        })
        .count();
    let thread_cpu_pairs = samples.iter().filter(|s| s.thread_cpu.is_some()).count();
    let thread_cpu_misses = samples
        .iter()
        .filter(|s| {
            missed(s.ns, frames)
                && s.thread_cpu
                    .is_some_and(|cpu| cpu * u128::from(RATE) > frames as u128 * 1_000_000_000)
        })
        .count();
    let thread_cpu_majority_misses = samples
        .iter()
        .filter(|s| missed(s.ns, frames) && s.thread_cpu.is_some_and(|cpu| cpu * 2 >= s.ns))
        .count();
    let thread_cpu_over_wall_misses = samples
        .iter()
        .filter(|s| missed(s.ns, frames) && s.thread_cpu.is_some_and(|cpu| cpu > s.ns))
        .count();
    let wait_misses = samples
        .iter()
        .filter(|s| missed(s.ns, frames) && s.sched.is_some_and(|d| d.wait > 0))
        .count();
    let ctx_pairs = samples.iter().filter(|s| s.ctx.is_some()).count();
    let involuntary_callbacks = samples
        .iter()
        .filter(|s| s.ctx.is_some_and(|ctx| ctx.involuntary != 0))
        .count();
    let involuntary_misses = samples
        .iter()
        .filter(|s| missed(s.ns, frames) && s.ctx.is_some_and(|ctx| ctx.involuntary != 0))
        .count();
    let steal_ticks: u64 = samples
        .iter()
        .filter_map(|s| s.machine.map(|machine| machine.steal_ticks))
        .sum();
    let steal_tick_misses: u64 = samples
        .iter()
        .filter(|s| missed(s.ns, frames))
        .filter_map(|s| s.machine.map(|machine| machine.steal_ticks))
        .sum();
    let pressure_some_us: u64 = samples
        .iter()
        .filter_map(|s| s.pressure.map(|pressure| pressure.some_us))
        .sum();
    let pressure_some_misses = samples
        .iter()
        .filter(|s| {
            missed(s.ns, frames) && s.pressure.is_some_and(|pressure| pressure.some_us != 0)
        })
        .count();
    let pressure_full_us: u64 = samples
        .iter()
        .filter_map(|s| s.pressure.map(|pressure| pressure.full_us))
        .sum();
    let pressure_full_misses = samples
        .iter()
        .filter(|s| {
            missed(s.ns, frames) && s.pressure.is_some_and(|pressure| pressure.full_us != 0)
        })
        .count();
    let mut scheduler_attributed = 0;
    let mut steal_attributed = 0;
    let mut cpu_attributed = 0;
    let mut unresolved_attributed = 0;
    for sample in samples.iter().filter(|s| missed(s.ns, frames)) {
        match attribution(sample) {
            "scheduler_or_runqueue_correlated" => scheduler_attributed += 1,
            "host_steal_correlated" => steal_attributed += 1,
            "cpu_execution_correlated_unproven" => cpu_attributed += 1,
            _ => unresolved_attributed += 1,
        }
    }
    // The existing thread-local allocator counts alloc, alloc_zeroed,
    // realloc and dealloc together. Zero rules out every kind of call.
    let calls: u64 = samples.iter().map(|s| s.heap_calls).sum();
    eprintln!(
        "studio_mixed phase={label} rate={RATE} frames={frames} n={n} p50_ns={} p95_ns={} p99_ns={} max_ns={} deadline_ns={deadline:.2} overruns={overruns} alloc_realloc_dealloc_calls={calls} mean_load_pct={:.3} p99_load_pct={:.3} max_block={} repeat={repeat} probe={probe} sched_pairs={observed} cpu_advanced={cpu_advanced} misses_with_runqueue_delta={wait_misses} misses_with_cpu_delta_over_period={cpu_misses} thread_cpu_pairs={thread_cpu_pairs} thread_cpu_misses_over_period={thread_cpu_misses} thread_cpu_majority_misses={thread_cpu_majority_misses} thread_cpu_over_wall_misses={thread_cpu_over_wall_misses} ctx_pairs={ctx_pairs} involuntary_ctx_callbacks={involuntary_callbacks} involuntary_ctx_misses={involuntary_misses} steal_ticks={steal_ticks} steal_tick_misses={steal_tick_misses} cpu_pressure_some_us={pressure_some_us} cpu_pressure_some_misses={pressure_some_misses} cpu_pressure_full_us={pressure_full_us} cpu_pressure_full_misses={pressure_full_misses} miss_attr_scheduler={scheduler_attributed} miss_attr_steal={steal_attributed} miss_attr_cpu={cpu_attributed} miss_attr_unresolved={unresolved_attributed}",
        percentile(50),
        percentile(95),
        percentile(99),
        max.ns,
        mean * 100. / deadline,
        percentile(99) as f64 * 100. / deadline,
        max.block
    );
    calls
}

fn run(path: &Path, mix: &Mix, trial: Trial) -> Result<u64> {
    let Trial {
        frames,
        repeat,
        probe,
    } = trial;
    let poll = poll_blocks(frames);
    assert!(BLOCKS.is_multiple_of(poll) && poll * frames >= 800);
    let mut ctl = Controller::open(path, true)?;
    let track = ctl.project().track(mix.forge).unwrap();
    assert!(forge::live_midi(track));
    assert_eq!(Controller::midi_grid(&track.clips()[0])?.notes.len(), 12);
    let lane = ctl.automation_lane(DeviceTarget::Track(mix.forge), mix.filter, "freq_hz")?;
    assert_eq!(lane.at(0), Some(500.));
    assert_eq!(lane.at(1920), Some(4500.));
    let Source::Native(part) = manifold::inspect(ctl.project(), mix.strings, true)? else {
        anyhow::bail!("lost native Strings on reopen")
    };
    assert!(part.backing_current(ctl.project(), RATE));
    let (backend, cb) = device(&mut ctl, frames)?;
    let mut out = vec![0f32; 2 * frames];
    ctl.seek(0)?;
    ctl.play()?;
    for _ in 0..WARMUP {
        alloc_guard::assert_no_alloc(|| cb.render(&mut out, 2));
    }
    let initial = ctl.telemetry();
    assert_eq!(initial.status.position_samples, (WARMUP * frames) as i64);
    let mut serial = initial.meter_serial;
    let mut status = initial.status;
    let mut replaced = Vec::new();
    let mut calls = 0;
    for scripted in [false, true] {
        let phase = if scripted { "scripted" } else { "loop" };
        let baseline = status;
        let collected = ctl.audio._collector.collected();
        let mut samples = Vec::with_capacity(BLOCKS);
        let mut edges = Vec::with_capacity(BLOCKS / 32);
        let mut by_edge = BTreeMap::<_, Vec<Sample>>::new();
        let mut fresh_windows = 0;
        let mut mixed = Vec::with_capacity(BLOCKS);
        let mut peak = 0f32;
        let mut last_edge = "none";
        let mut edge_block = 0;
        let mut mixed_cycles = [false; BLOCKS / 256];
        for i in 0..BLOCKS {
            let step = i % 256;
            let swap = scripted && matches!(step, 96 | 112);
            if swap {
                let plan = &ctl.audio.plan;
                assert_eq!(
                    ctl.audio.handle.installed_generation(),
                    Some(plan.generation())
                );
                replaced.push(Arc::downgrade(plan));
            }
            let edge = if scripted {
                transition(&mut ctl, mix, step)?
            } else {
                None
            };
            if swap {
                assert_ne!(
                    ctl.audio.handle.installed_generation(),
                    Some(ctl.audio.plan.generation())
                );
            }
            out.fill(f32::NAN);
            let before = Sched::read(probe);
            let before_ctx = ThreadCtx::read(probe);
            let before_machine = MachineCpu::read(probe);
            let before_thread_cpu = thread_cpu_time_ns(probe);
            let before_pressure = CpuPressure::read(probe);
            let start = Instant::now();
            let ((), heap_calls) = alloc_guard::count_allocations(|| cb.render(&mut out, 2));
            let ns = start.elapsed().as_nanos();
            let sched = before.and_then(|b| Sched::read(probe)?.since(b));
            let ctx = before_ctx.and_then(|b| ThreadCtx::read(probe)?.since(b));
            let machine = before_machine.and_then(|b| MachineCpu::read(probe)?.since(b));
            let thread_cpu =
                before_thread_cpu.and_then(|b| thread_cpu_time_ns(probe)?.checked_sub(b));
            let pressure = before_pressure.and_then(|b| CpuPressure::read(probe)?.since(b));
            if let Some(label) = edge {
                last_edge = label;
                edge_block = i;
            }
            let sample = Sample {
                block: i,
                ns,
                heap_calls,
                last_edge,
                since_edge: i - edge_block,
                sched,
                thread_cpu,
                ctx,
                machine,
                pressure,
            };
            samples.push(sample);
            if swap {
                assert_eq!(
                    ctl.audio.handle.installed_generation(),
                    Some(ctl.audio.plan.generation())
                );
                assert_eq!(ctl.track_gate_open(mix.grain), Some(step == 112));
            }
            if let Some(label) = edge {
                edges.push(sample);
                by_edge.entry(label).or_default().push(sample);
            }
            for &x in &out {
                assert!(x.is_finite());
                peak = peak.max(x.abs());
            }
            if !scripted || edge.is_some() || (192..196).contains(&step) {
                let status = ctl.audio.handle.status().snapshot();
                if !scripted {
                    assert!(status.playing);
                    assert_eq!(
                        status.position_samples,
                        (((WARMUP + i + 1) * frames) % 96_000) as i64
                    );
                } else if step == 0 {
                    assert!(status.playing);
                    assert_eq!(status.position_samples, 24_000 + frames as i64);
                } else if step == 144 {
                    assert_eq!(status.position_samples, frames as i64 - 25);
                } else if (192..196).contains(&step) {
                    // At 64 the 5 ms fade needs all four callbacks before restart.
                    assert_eq!(status.playing, (step - 191) * frames < 240);
                } else if step == 196 {
                    assert!(status.playing);
                    assert_eq!(status.position_samples, frames as i64);
                }
            }
            if (i + 1).is_multiple_of(poll) {
                let t = ctl.telemetry();
                assert!(!t.null_audio && !t.device_lost && !t.status.fault_reset);
                assert_eq!(t.status.missed_plan_count, 0);
                status = t.status;
                if t.meter_serial != serial {
                    fresh_windows += 1;
                    if [mix.forge, mix.strings, mix.grain].iter().all(|id| {
                        t.tracks
                            .get(id)
                            .is_some_and(|m| m.peak_l.max(m.peak_r) > 1e-6)
                    }) {
                        // A meter drain describes a window, not individual callbacks.
                        mixed.extend_from_slice(&samples[i + 1 - poll..]);
                        mixed_cycles[i / 256] = true;
                    }
                }
                serial = t.meter_serial;
            }
        }
        diagnostics(phase, trial, &samples);
        eprintln!(
            "studio_mixed phase={phase} frames={frames} mixed_meter_windows={} device_peak={peak} fresh_windows={fresh_windows} polls={} status_xruns={} master_clips={} swaps={} collector_drops={} repeat={repeat} probe={probe} poll_blocks={poll} mixed_cycles={}",
            mixed.len() / poll,
            BLOCKS / poll,
            status.xrun_count - baseline.xrun_count,
            status.master_clip_count - baseline.master_clip_count,
            replaced.len(),
            ctl.audio._collector.collected() - collected,
            mixed_cycles.iter().filter(|v| **v).count(),
        );
        ensure!(
            fresh_windows == BLOCKS / poll,
            "lost meter coverage: {phase} {frames}"
        );
        ensure!(!mixed.is_empty() && peak > 1e-5, "missing mixed signal");
        if scripted {
            ensure!(
                mixed_cycles.iter().all(|v| *v),
                "lost scripted mixed cycle at {frames}: {mixed_cycles:?}"
            );
        }
        calls += report(phase, trial, &mut samples);
        // These overlapping subsets must not contribute to the heap-call total.
        report(&format!("{phase}_mixed_windows"), trial, &mut mixed);
        if scripted {
            assert_eq!(edges.len(), 128);
            assert_eq!(by_edge.len(), 8);
            assert_eq!(replaced.len(), 32);
            report("scripted_edges", trial, &mut edges);
            let mut steady: Vec<_> = samples
                .iter()
                .copied()
                .filter(|s| s.since_edge != 0)
                .collect();
            assert_eq!(steady.len(), BLOCKS - edges.len());
            report("scripted_non_edges", trial, &mut steady);
            for (label, mut group) in by_edge {
                assert_eq!(group.len(), 16);
                report(&format!("edge_{label}"), trial, &mut group);
            }
        }
    }
    // Collector polling races the stepped driver. Check final ownership only
    // after its shutdown drain, without sleeping or pinning a retired plan.
    let before_drop = replaced.iter().filter(|p| p.strong_count() != 0).count();
    let shutdown_start = Instant::now();
    drop((cb, backend, ctl));
    let shutdown_ns = shutdown_start.elapsed().as_nanos();
    let retained = replaced.iter().filter(|p| p.strong_count() != 0).count();
    eprintln!(
        "studio_mixed frames={frames} retained_after_shutdown={retained} repeat={repeat} probe={probe} retained_before_drop={before_drop} fixture_drop_ns={shutdown_ns}"
    );
    assert_eq!(retained, 0);
    Ok(calls)
}

fn measure(sizes: &[usize], repeats: usize, probe: bool) -> Result<()> {
    assert!(alloc_guard::is_installed());
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mix = fixture(dir.path())?;
    let mut calls = 0;
    let path = dir.path().join("Mixed.rizz");
    for repeat in 1..=repeats {
        for &frames in sizes {
            let trial = Trial {
                frames,
                repeat,
                probe,
            };
            calls += run(&path, &mix, trial)?;
        }
    }
    assert_eq!(calls, 0, "allocator activity in guarded device callbacks");
    Ok(())
}

#[test]
#[ignore = "opt-in serialized release measurement of Studio device callbacks"]
fn studio_mixed_callback() -> Result<()> {
    measure(&[64, 128, 256, 512], 1, false)
}

#[test]
#[ignore = "opt-in matched 256-frame repeat; no scheduler probes"]
fn studio_mixed_callback_256_repeat() -> Result<()> {
    measure(&[256], REPEATS, false)
}

#[test]
#[ignore = "opt-in separate 256-frame diagnostics with scheduler reads outside guard"]
fn studio_mixed_callback_256_sched() -> Result<()> {
    measure(&[256], REPEATS, true)
}

#[test]
#[ignore = "one serialized release lifecycle check; not a timing comparison"]
fn mixed_stream_generation_and_retirement_receipts() -> Result<()> {
    // Use the existing driver probe only in this separate sentinel. Busy-slot
    // silence is not an engine xrun. Don't instrument the matched trials.
    const FRAMES: usize = 256;
    const STEPS: usize = 256;
    assert!(alloc_guard::is_installed());
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mix = fixture(dir.path())?;
    let mut ctl = Controller::open(dir.path().join("Mixed.rizz"), true)?;
    let (backend, cb) = device(&mut ctl, FRAMES)?;
    ctl.seek(0)?;
    ctl.play()?;
    let mut out = [0.; FRAMES * 2];
    for _ in 0..WARMUP {
        alloc_guard::assert_no_alloc(|| cb.render(&mut out, 2));
    }
    let probe = Arc::new(rizz_audio_io::CallbackTiming::default());
    assert!(ctl.audio.io.as_ref().unwrap().try_measure(probe.clone()));
    let mut retired = Vec::new();
    let mut max_live = 0;
    for step in 0..STEPS {
        let old = Arc::downgrade(&ctl.audio.plan);
        let edge = transition(&mut ctl, &mix, step)?;
        if matches!(edge, Some("mute" | "unmute")) {
            assert!(!old.ptr_eq(&Arc::downgrade(&ctl.audio.plan)));
            retired.push(old);
        }
        alloc_guard::assert_no_alloc(|| cb.render(&mut out, 2));
        assert_eq!(
            ctl.audio.handle.installed_generation(),
            Some(ctl.audio.plan.generation()),
            "step {step}"
        );
        // Weak owners observed on the control side, not ring occupancy.
        let live = retired.iter().filter(|p| p.strong_count() != 0).count();
        max_live = max_live.max(live);
    }
    assert_eq!(retired.len(), 2);
    let status = ctl.telemetry().status;
    assert_eq!(status.missed_plan_count, 0);
    assert!(!status.fault_reset);
    drop((cb, backend, ctl));
    let summary = probe.summary();
    eprintln!(
        "mixed_stream rate={} callbacks={} skipped={} interrupted={} observed_live_max={max_live}",
        summary.rate, summary.callbacks, summary.skipped, summary.interrupted
    );
    assert_eq!(summary.rate, RATE);
    assert!(!summary.null);
    assert_eq!(summary.skipped, 0);
    assert_eq!(summary.fixed_size(), Some(FRAMES as u64));
    assert_eq!(summary.callbacks, STEPS as u64);
    assert!(retired.iter().all(|p| p.strong_count() == 0));
    Ok(())
}

#[test]
fn deadline_and_scheduler_counter_boundaries() {
    for (frames, floor) in [
        (64, 1_333_333),
        (128, 2_666_666),
        (256, 5_333_333),
        (512, 10_666_666),
    ] {
        assert!(!missed(floor, frames));
        assert!(missed(floor + 1, frames));
    }
    assert!(!missed(1_000_000, 48));
    let a = Sched {
        cpu: 120,
        wait: 60,
        slices: 7,
    };
    let b = Sched {
        cpu: 132,
        wait: 80,
        slices: 8,
    };
    assert_eq!(
        b.since(a),
        Some(Sched {
            cpu: 12,
            wait: 20,
            slices: 1
        })
    );
    assert_eq!(a.since(b), None);
}
