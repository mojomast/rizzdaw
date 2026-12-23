//! E12: paired scheduler-pressure and DSP-cost attribution for engine callbacks.
mod common;

use common::*;
use rizz_core::params::ParamDesc;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, ParamValues};
use rizz_engine::{OfflineRenderer, alloc_guard};
use std::hint::black_box;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

const RATE: u32 = 48_000;
const FRAMES: usize = 64;
const CALLBACKS: usize = 192;
const DEADLINE_NS: u128 = FRAMES as u128 * 1_000_000_000 / RATE as u128;

fn burn_units(units: usize) -> u64 {
    let mut x = black_box(0x9e37_79b9_7f4a_7c15u64);
    for _ in 0..units {
        x = black_box(
            x.rotate_left(7)
                .wrapping_mul(0x9e37_79b1)
                .wrapping_add(0x85eb_ca6b),
        );
    }
    black_box(x)
}

struct BurnProc {
    units: usize,
}

impl Processor for BurnProc {
    fn params(&self) -> &'static [ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {}
    fn reset(&mut self) {}
    fn process(&mut self, _: &mut [f32], _: &mut [f32], _: usize, _: &ParamBlock) {
        burn_units(self.units);
    }
}

#[cfg(target_os = "linux")]
fn thread_cpu_ns() -> Option<u128> {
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
fn thread_cpu_ns() -> Option<u128> {
    None
}

#[derive(Clone, Copy, Default)]
struct OutsideCounters {
    cpu_ns: u128,
    runqueue_ns: u64,
    voluntary: u64,
    involuntary: u64,
    pressure_some_us: u64,
}

#[cfg(target_os = "linux")]
fn read_outside_counters() -> Option<OutsideCounters> {
    let schedstat = std::fs::read_to_string("/proc/thread-self/schedstat").ok()?;
    let mut stat_fields = schedstat.split_whitespace();
    let _sched_cpu_ns: u64 = stat_fields.next()?.parse().ok()?;
    let runqueue_ns = stat_fields.next()?.parse().ok()?;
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
    Some(OutsideCounters {
        cpu_ns: thread_cpu_ns()?,
        runqueue_ns,
        voluntary: voluntary?,
        involuntary: involuntary?,
        pressure_some_us,
    })
}

#[cfg(not(target_os = "linux"))]
fn read_outside_counters() -> Option<OutsideCounters> {
    None
}

fn counter_delta(after: OutsideCounters, before: OutsideCounters) -> OutsideCounters {
    OutsideCounters {
        cpu_ns: after.cpu_ns.saturating_sub(before.cpu_ns),
        runqueue_ns: after.runqueue_ns.saturating_sub(before.runqueue_ns),
        voluntary: after.voluntary.saturating_sub(before.voluntary),
        involuntary: after.involuntary.saturating_sub(before.involuntary),
        pressure_some_us: after
            .pressure_some_us
            .saturating_sub(before.pressure_some_us),
    }
}

#[derive(Clone, Copy)]
struct Sample {
    wall_ns: u128,
    cpu_ns: u128,
    runqueue_ns: u64,
    involuntary: u64,
    pressure_some_us: u64,
    heap_calls: u64,
}

impl Sample {
    fn missed(&self) -> bool {
        self.wall_ns > DEADLINE_NS
    }
    fn attribution(&self) -> &'static str {
        if self.cpu_ns * 4 >= self.wall_ns * 3 {
            "dsp_cpu_correlated"
        } else if self.involuntary != 0 || self.runqueue_ns != 0 || self.pressure_some_us != 0 {
            "scheduler_pressure_correlated"
        } else {
            "unclassified"
        }
    }
}

fn calibrate_units(target_ns: u128) -> usize {
    const BASE: usize = 20_000;
    burn_units(BASE);
    let mut best = u128::MAX;
    for _ in 0..7 {
        let start = Instant::now();
        burn_units(BASE);
        best = best.min(start.elapsed().as_nanos());
    }
    (BASE as u128 * target_ns / best.max(1)).max(1000) as usize
}

fn measure_once(units: usize) -> (Vec<Sample>, u64) {
    let mut p = Proj::new();
    let device = builtin(BuiltinKind::GainPan).with_params(ParamValues::new());
    let factory = TestFactory::default().with(device.id(), move || Box::new(BurnProc { units }));
    let media = p.mono(dc(0.1, 24000));
    let input = hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![Arc::new(device)]);
    p.add_track(input);
    let mut renderer =
        OfflineRenderer::new(Arc::new(p.compile_with(&factory, FRAMES)), FRAMES).unwrap();
    let (mut l, mut r) = (vec![0.; FRAMES], vec![0.; FRAMES]);
    for _ in 0..16 {
        alloc_guard::assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    }
    let mut samples = Vec::with_capacity(CALLBACKS);
    let mut heap_calls = 0;
    for _ in 0..CALLBACKS {
        let before = read_outside_counters().expect("Linux scheduler counters unavailable");
        let start = Instant::now();
        let ((), calls) = alloc_guard::count_allocations(|| renderer.render_into(&mut l, &mut r));
        let wall_ns = start.elapsed().as_nanos();
        let after = read_outside_counters().expect("Linux scheduler counters unavailable");
        let delta = counter_delta(after, before);
        heap_calls += calls;
        samples.push(Sample {
            wall_ns,
            cpu_ns: delta.cpu_ns,
            runqueue_ns: delta.runqueue_ns,
            involuntary: delta.involuntary,
            pressure_some_us: delta.pressure_some_us,
            heap_calls: calls,
        });
        assert!(l.iter().chain(&r).all(|x| x.is_finite()));
    }
    (samples, heap_calls)
}

fn pressured<T>(work: impl FnOnce() -> T) -> T {
    let stop = AtomicBool::new(false);
    std::thread::scope(|scope| {
        for _ in 0..16 {
            scope.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    burn_units(256);
                }
            });
        }
        let result = work();
        stop.store(true, Ordering::Relaxed);
        result
    })
}

fn summarize(label: &str, samples: &[Sample]) {
    assert_eq!(samples.len(), CALLBACKS);
    let mut walls: Vec<_> = samples.iter().map(|s| s.wall_ns).collect();
    walls.sort_unstable();
    let percentile = |p: usize| walls[(p * walls.len()).div_ceil(100) - 1];
    let missed: Vec<_> = samples.iter().filter(|s| s.missed()).collect();
    let count_attr = |name| missed.iter().filter(|s| s.attribution() == name).count();
    let cpu_ratios: Vec<f64> = missed
        .iter()
        .map(|s| s.cpu_ns as f64 / s.wall_ns.max(1) as f64)
        .collect();
    let mean_ratio = if cpu_ratios.is_empty() {
        0.
    } else {
        cpu_ratios.iter().sum::<f64>() / cpu_ratios.len() as f64
    };
    let max_ratio = cpu_ratios.iter().copied().fold(0., f64::max);
    let min_ratio = cpu_ratios.iter().copied().fold(0., f64::min);
    let pressure_hits = missed.iter().filter(|s| s.pressure_some_us != 0).count();
    let involuntary_hits = missed.iter().filter(|s| s.involuntary != 0).count();
    let runqueue_hits = missed.iter().filter(|s| s.runqueue_ns != 0).count();
    let heap_calls: u64 = samples.iter().map(|s| s.heap_calls).sum();
    eprintln!(
        "callback_attribution_scenario label={label} n={} frames={FRAMES} deadline_ns={DEADLINE_NS} p50_ns={} p95_ns={} p99_ns={} max_ns={} misses={} miss_cpu_wall_mean={mean_ratio:.3} miss_cpu_wall_min={min_ratio:.3} miss_cpu_wall_max={max_ratio:.3} miss_pressure_some={pressure_hits} miss_involuntary={involuntary_hits} miss_runqueue={runqueue_hits} alloc_realloc_dealloc_calls={heap_calls} attr_dsp={} attr_scheduler={} attr_unclassified={}",
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        walls[walls.len() - 1],
        missed.len(),
        count_attr("dsp_cpu_correlated"),
        count_attr("scheduler_pressure_correlated"),
        count_attr("unclassified"),
    );
    for (i, sample) in missed.iter().take(8).enumerate() {
        eprintln!(
            "callback_attribution_miss label={label} index={i} wall_ns={} cpu_ns={} cpu_wall={:.3} runqueue_ns={} involuntary={} pressure_some_us={} attribution={}",
            sample.wall_ns,
            sample.cpu_ns,
            sample.cpu_ns as f64 / sample.wall_ns.max(1) as f64,
            sample.runqueue_ns,
            sample.involuntary,
            sample.pressure_some_us,
            sample.attribution(),
        );
    }
}

#[test]
fn paired_pressure_and_dsp_runs_separate_scheduler_stalls_from_execution() {
    assert!(alloc_guard::is_installed());
    // Text-format counter resolutions, not proof of kernel accounting accuracy:
    // thread CPU has nanosecond digits, PSI totals have microsecond digits and
    // context switches are integer counts. Scheduler CPU can batch on this VM.
    eprintln!(
        "callback_attribution_resolution wall=instant_ns_api thread_cpu_text_ns=1 psi_total_resolution_ns=1000 context_switch_count=1 schedstat_resolution_ns=1_batching_possible"
    );
    let light_units = calibrate_units(550_000);
    let heavy_units = calibrate_units(2_200_000);
    eprintln!(
        "callback_attribution_calibration light_units={light_units} heavy_units={heavy_units}"
    );

    let (light_unloaded, light_heap) = measure_once(light_units);
    assert_eq!(light_heap, 0);
    summarize("light_unloaded", &light_unloaded);

    let (light_pressured, pressured_heap) = pressured(|| measure_once(light_units));
    assert_eq!(pressured_heap, 0);
    summarize("light_pressured", &light_pressured);

    let (heavy_unloaded, heavy_heap) = measure_once(heavy_units);
    assert_eq!(heavy_heap, 0);
    summarize("heavy_unloaded", &heavy_unloaded);

    let light_misses = light_unloaded.iter().filter(|s| s.missed()).count();
    let pressured_misses = light_pressured.iter().filter(|s| s.missed()).count();
    let heavy_misses = heavy_unloaded.iter().filter(|s| s.missed()).count();
    assert!(heavy_misses > light_misses, "heavy DSP did not add misses");
    assert!(
        pressured_misses > light_misses,
        "deliberate pressure did not add misses"
    );
    assert!(
        heavy_unloaded
            .iter()
            .filter(|s| s.missed() && s.attribution() == "dsp_cpu_correlated")
            .count()
            > 0,
        "no positive DSP-attributed miss"
    );
    assert!(
        light_pressured
            .iter()
            .filter(|s| s.missed() && s.attribution() == "scheduler_pressure_correlated")
            .count()
            > 0,
        "no positive scheduler-pressure-attributed miss"
    );
}
