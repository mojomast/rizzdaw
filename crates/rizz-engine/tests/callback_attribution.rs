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
    cpu_ns: Option<u128>,
    runqueue_ns: Option<u64>,
    voluntary: Option<u64>,
    involuntary: Option<u64>,
    pressure_some_us: Option<u64>,
}

#[cfg(target_os = "linux")]
fn read_outside_counters() -> OutsideCounters {
    let schedstat = std::fs::read_to_string("/proc/thread-self/schedstat").ok();
    let sched_fields = schedstat.as_deref().map(|text| {
        let mut fields = text.split_whitespace();
        let cpu = fields.next().and_then(|v| v.parse::<u64>().ok());
        let runqueue = fields.next().and_then(|v| v.parse::<u64>().ok());
        (cpu, runqueue)
    });
    let status = std::fs::read_to_string("/proc/thread-self/status").ok();
    let status_value = |prefix: &str| {
        status.as_deref().and_then(|text| {
            text.lines().find_map(|line| {
                line.strip_prefix(prefix)
                    .and_then(|value| value.split_whitespace().next())
                    .and_then(|value| value.parse::<u64>().ok())
            })
        })
    };
    let pressure = std::fs::read_to_string("/proc/pressure/cpu").ok();
    let pressure_some_us = pressure.as_deref().and_then(|text| {
        text.lines()
            .find(|line| line.starts_with("some "))
            .and_then(|line| {
                line.split_whitespace()
                    .find_map(|part| part.strip_prefix("total="))
            })
            .and_then(|value| value.parse::<u64>().ok())
    });
    OutsideCounters {
        cpu_ns: thread_cpu_ns(),
        runqueue_ns: sched_fields.and_then(|(_, runqueue)| runqueue),
        voluntary: status_value("voluntary_ctxt_switches:"),
        involuntary: status_value("nonvoluntary_ctxt_switches:"),
        pressure_some_us,
    }
}

#[cfg(not(target_os = "linux"))]
fn read_outside_counters() -> OutsideCounters {
    OutsideCounters::default()
}

fn counter_delta(after: OutsideCounters, before: OutsideCounters) -> OutsideCounters {
    fn delta_u128(after: Option<u128>, before: Option<u128>) -> Option<u128> {
        after.zip(before).map(|(a, b)| a.saturating_sub(b))
    }
    fn delta_u64(after: Option<u64>, before: Option<u64>) -> Option<u64> {
        after.zip(before).map(|(a, b)| a.saturating_sub(b))
    }
    OutsideCounters {
        cpu_ns: delta_u128(after.cpu_ns, before.cpu_ns),
        runqueue_ns: delta_u64(after.runqueue_ns, before.runqueue_ns),
        voluntary: delta_u64(after.voluntary, before.voluntary),
        involuntary: delta_u64(after.involuntary, before.involuntary),
        pressure_some_us: delta_u64(after.pressure_some_us, before.pressure_some_us),
    }
}

#[derive(Clone, Copy)]
struct Sample {
    wall_ns: u128,
    cpu_ns: Option<u128>,
    runqueue_ns: Option<u64>,
    involuntary: Option<u64>,
    pressure_some_us: Option<u64>,
    heap_calls: u64,
}

impl Sample {
    fn missed(&self) -> bool {
        self.wall_ns > DEADLINE_NS
    }
    fn attribution(&self) -> &'static str {
        let (Some(cpu_ns), Some(runqueue_ns), Some(involuntary), Some(pressure_some_us)) = (
            self.cpu_ns,
            self.runqueue_ns,
            self.involuntary,
            self.pressure_some_us,
        ) else {
            return "unsupported_counters";
        };
        if cpu_ns * 4 >= self.wall_ns * 3 {
            "dsp_cpu_correlated"
        } else if involuntary != 0 || runqueue_ns != 0 || pressure_some_us != 0 {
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

fn measure_once(units: usize, use_counters: bool) -> (Vec<Sample>, u64) {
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
        let before = use_counters.then(read_outside_counters).unwrap_or_default();
        let start = Instant::now();
        let ((), calls) = alloc_guard::count_allocations(|| renderer.render_into(&mut l, &mut r));
        let wall_ns = start.elapsed().as_nanos();
        let after = use_counters.then(read_outside_counters).unwrap_or_default();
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
    let count_sample_attr = |name| samples.iter().filter(|s| s.attribution() == name).count();
    let cpu_ratios: Vec<f64> = missed
        .iter()
        .filter_map(|s| s.cpu_ns.map(|cpu| (cpu, s.wall_ns)))
        .map(|(cpu_ns, wall_ns)| cpu_ns as f64 / wall_ns.max(1) as f64)
        .collect();
    let mean_ratio = if cpu_ratios.is_empty() {
        0.
    } else {
        cpu_ratios.iter().sum::<f64>() / cpu_ratios.len() as f64
    };
    let max_ratio = cpu_ratios.iter().copied().fold(0., f64::max);
    let min_ratio = cpu_ratios.iter().copied().fold(0., f64::min);
    let pressure_hits = missed
        .iter()
        .filter(|s| s.pressure_some_us.is_some_and(|v| v != 0))
        .count();
    let involuntary_hits = missed
        .iter()
        .filter(|s| s.involuntary.is_some_and(|v| v != 0))
        .count();
    let runqueue_hits = missed
        .iter()
        .filter(|s| s.runqueue_ns.is_some_and(|v| v != 0))
        .count();
    let heap_calls: u64 = samples.iter().map(|s| s.heap_calls).sum();
    eprintln!(
        "callback_attribution_scenario label={label} n={} frames={FRAMES} deadline_ns={DEADLINE_NS} p50_ns={} p95_ns={} p99_ns={} max_ns={} misses={} miss_cpu_wall_mean={mean_ratio:.3} miss_cpu_wall_min={min_ratio:.3} miss_cpu_wall_max={max_ratio:.3} miss_pressure_some={pressure_hits} miss_involuntary={involuntary_hits} miss_runqueue={runqueue_hits} alloc_realloc_dealloc_calls={heap_calls} attr_dsp={} attr_scheduler={} attr_unclassified={} attr_unsupported={} sample_attr_dsp={} sample_attr_scheduler={} sample_attr_unclassified={} sample_attr_unsupported={}",
        samples.len(),
        percentile(50),
        percentile(95),
        percentile(99),
        walls[walls.len() - 1],
        missed.len(),
        count_attr("dsp_cpu_correlated"),
        count_attr("scheduler_pressure_correlated"),
        count_attr("unclassified"),
        count_attr("unsupported_counters"),
        count_sample_attr("dsp_cpu_correlated"),
        count_sample_attr("scheduler_pressure_correlated"),
        count_sample_attr("unclassified"),
        count_sample_attr("unsupported_counters"),
    );
    for (i, sample) in missed.iter().take(8).enumerate() {
        eprintln!(
            "callback_attribution_miss label={label} index={i} wall_ns={} cpu_ns={:?} cpu_wall={:.3} runqueue_ns={:?} involuntary={:?} pressure_some_us={:?} attribution={}",
            sample.wall_ns,
            sample.cpu_ns,
            sample
                .cpu_ns
                .map_or(0., |cpu| cpu as f64 / sample.wall_ns.max(1) as f64),
            sample.runqueue_ns,
            sample.involuntary,
            sample.pressure_some_us,
            sample.attribution(),
        );
    }
}

#[test]
fn counter_missing_classification_is_deterministic_without_pressure() {
    assert!(alloc_guard::is_installed());
    let synthetic = Sample {
        wall_ns: DEADLINE_NS + 1,
        cpu_ns: None,
        runqueue_ns: None,
        involuntary: None,
        pressure_some_us: None,
        heap_calls: 0,
    };
    assert_eq!(synthetic.attribution(), "unsupported_counters");

    let (samples, heap) = measure_once(1000, false);
    assert_eq!(heap, 0);
    assert_eq!(samples.len(), CALLBACKS);
    assert!(
        samples
            .iter()
            .all(|s| s.attribution() == "unsupported_counters"),
        "counter-missing samples did not classify deterministically"
    );
    summarize("unsupported_unpressured", &samples);
}

#[test]
#[ignore = "spawns CPU pressure threads; requires RIZZDAW_RE2_PRESSURE=1"]
fn paired_pressure_and_dsp_runs_separate_scheduler_stalls_from_execution() {
    assert!(
        std::env::var_os("RIZZDAW_RE2_PRESSURE").is_some(),
        "explicit opt-in required: RIZZDAW_RE2_PRESSURE=1 cargo test -p rizz-engine --test callback_attribution -- --ignored"
    );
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

    let (light_unloaded, light_heap) = measure_once(light_units, true);
    assert_eq!(light_heap, 0);
    summarize("light_unloaded", &light_unloaded);

    let (light_pressured, pressured_heap) = pressured(|| measure_once(light_units, true));
    assert_eq!(pressured_heap, 0);
    summarize("light_pressured", &light_pressured);

    let (heavy_unloaded, heavy_heap) = measure_once(heavy_units, true);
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
