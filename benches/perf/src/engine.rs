//! R-PERF-04: timed engine callbacks under the real paced null driver.

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, ensure};
use rizz_core::engine_api::{EngineCommandSink, EngineStatusSnapshot, TransportCmd};
use rizz_engine::{
    Clock, DspProcessorFactory, Engine, MediaCacheProvider, MonotonicClock, NoPlugins, NullAudioIo,
};

use crate::fixture::{self, BLOCK, CONFIG, FRAMES, RATE};

#[derive(Default)]
struct Totals {
    calls: AtomicU64,
    ns: AtomicU64,
    over: AtomicU64,
}

// T-13 reads the injected clock at entry and exit of each nonempty block.
// Retain the same readings for a whole-run mean (the status field is an EMA).
// One writer; inspect only after joining it. Check pair count vs driver count.
#[derive(Default)]
struct MeterClock {
    clock: MonotonicClock,
    entry: Cell<Option<Duration>>,
    totals: Arc<Totals>,
}

impl Clock for MeterClock {
    fn now(&self) -> Duration {
        let time = self.clock.now();
        if let Some(start) = self.entry.take() {
            let elapsed = time.saturating_sub(start);
            self.totals.ns.fetch_add(elapsed.as_nanos() as u64, Relaxed);
            self.totals.calls.fetch_add(1, Relaxed);
            if elapsed.as_secs_f64() > BLOCK as f64 / f64::from(RATE) {
                self.totals.over.fetch_add(1, Relaxed);
            }
        } else {
            self.entry.set(Some(time));
        }
        time
    }
}

pub fn run(dir: &Path, seconds: u32) -> Result<()> {
    ensure!(seconds > 0, "expected a positive number of seconds");
    let doc = fixture::load(dir)?;
    let plan = fixture::plan(&doc, fixture::import(&doc)?)?;
    let clock = MeterClock::default();
    let totals = clock.totals.clone();
    let mut parts = Engine::with_clock(CONFIG, Box::new(clock))?;
    parts.handle.submit_plan(plan)?;
    parts.handle.transport(TransportCmd::Play)?;
    let target = (u64::from(seconds) * u64::from(RATE)).div_ceil(BLOCK as u64);
    let start = Instant::now();
    let driver = NullAudioIo::start(parts.engine, BLOCK)?;
    let mut signal = false;
    while driver.blocks_processed() < target {
        std::thread::sleep(Duration::from_millis(16));
        while let Some(m) = parts.handle.pop_meter() {
            signal |= m.peak_l > 0.0 && m.peak_r > 0.0;
        }
        while parts.handle.pop_scope().is_some() {}
        ensure!(
            !parts.handle.status().snapshot().fault_reset,
            "engine fault"
        );
        ensure!(
            start.elapsed().as_secs() < 2 * u64::from(seconds) + 10,
            "driver stalled"
        );
    }
    let driver_blocks = driver.blocks_processed();
    let engine = driver.stop().context("null driver failed")?;
    let wall = start.elapsed().as_secs_f64();
    let status = engine.status().snapshot();
    let blocks = totals.calls.load(Relaxed);
    let frames = blocks * BLOCK as u64;
    ensure!(
        blocks >= driver_blocks && blocks <= driver_blocks + 1,
        "unexpected engine clock read count"
    );
    ensure!(
        signal
            && status.playing
            && !status.fault_reset
            && status.position_samples == (frames % FRAMES as u64) as i64,
        "playback failed: {status:?}"
    );
    report(&totals, status, wall);
    Ok(())
}

fn rss_kib() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/self/status").ok()?;
    text.lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

fn percentile(sorted: &[u64], p: usize) -> u64 {
    if sorted.is_empty() {
        return 0;
    }
    sorted[(p * sorted.len()).div_ceil(100) - 1]
}

fn muted_copy(doc: &rizz_core::Document, mute: bool) -> rizz_core::Document {
    let tracks = doc
        .tracks()
        .iter()
        .enumerate()
        .map(|(i, track)| {
            if i == 0 {
                Arc::new((**track).clone().with_mute(mute))
            } else {
                Arc::clone(track)
            }
        })
        .collect();
    doc.clone().with_tracks(tracks)
}

/// R-PERF regression churn: repeated control-side recompilation and plan
/// replacement against the sustained 32-track fixture. Rendering remains the
/// real engine callback path, stepped manually so every replacement and drain
/// is deterministic. RSS is process resident memory, not a leak proof.
pub fn churn(dir: &Path, iterations: usize) -> Result<()> {
    ensure!(iterations > 0, "expected at least one churn iteration");
    let doc = fixture::load(dir)?;
    let cache = fixture::import(&doc)?;
    let processors = DspProcessorFactory::new();
    let plugins = NoPlugins;
    let first = rizz_engine::compile(
        &doc,
        &MediaCacheProvider::new(cache.clone()),
        &processors,
        &plugins,
        CONFIG,
    )?;
    let mut current = Arc::new(first);
    let rizz_engine::EngineParts {
        mut engine,
        mut handle,
        mut retired,
    } = Engine::with_clock(CONFIG, Box::new(MonotonicClock::new()))?;
    handle.submit_plan(Arc::clone(&current))?;
    handle.transport(TransportCmd::Play)?;

    let mut left = vec![0.0; BLOCK];
    let mut right = vec![0.0; BLOCK];
    let mut compile_ns = Vec::with_capacity(iterations);
    let mut render_ns = Vec::with_capacity(iterations * 2);
    let mut rss = Vec::with_capacity(iterations + 2);
    let mut queue_highwater = 0usize;
    rss.push(rss_kib().unwrap_or(0));
    let start = Instant::now();
    for iteration in 0..iterations {
        let replacement_doc = muted_copy(&doc, iteration % 2 == 1);
        let compile_start = Instant::now();
        let next = rizz_engine::recompile(
            &replacement_doc,
            &MediaCacheProvider::new(cache.clone()),
            &processors,
            &plugins,
            CONFIG,
            &current,
        )?;
        compile_ns.push(compile_start.elapsed().as_nanos() as u64);
        current = Arc::new(next);
        handle.submit_plan(Arc::clone(&current))?;
        for _ in 0..2 {
            let render_start = Instant::now();
            engine.process_block(&mut [&mut left, &mut right], BLOCK);
            render_ns.push(render_start.elapsed().as_nanos() as u64);
        }
        queue_highwater = queue_highwater.max(retired.len());
        // Keep the replacement queue deliberately shallow, but measure every
        // drain batch rather than hiding reclamation inside a helper thread.
        if retired.len() >= 8 {
            retired.drain();
        }
        rss.push(rss_kib().unwrap_or(0));
    }

    compile_ns.sort_unstable();
    render_ns.sort_unstable();
    let drain_start = Instant::now();
    let final_drained = retired.drain();
    let final_drain_ns = drain_start.elapsed().as_nanos();
    let after_drain_rss = rss_kib().unwrap_or(0);
    // Drop the compile-side reference first so the engine owns the final
    // active-plan reference and its drop measures real graph destruction.
    drop(current);
    let handle_shutdown_start = Instant::now();
    drop(handle);
    let handle_drop_ns = handle_shutdown_start.elapsed().as_nanos();
    let engine_shutdown_start = Instant::now();
    drop(engine);
    let engine_drop_ns = engine_shutdown_start.elapsed().as_nanos();
    let first_rss = rss.first().copied().unwrap_or(0);
    let end_rss = rss.last().copied().unwrap_or(0);
    let max_rss = rss.iter().copied().max().unwrap_or(0);
    println!(
        "R-PERF-CHURN iterations={iterations} wall_s={:.3} compile_p50_us={} compile_p95_us={} compile_max_us={} render_p50_us={} render_p95_us={} render_max_us={} rss_start_kib={first_rss} rss_end_kib={end_rss} rss_max_kib={max_rss} rss_delta_kib={} rss_after_final_drain_kib={after_drain_rss} queue_highwater={queue_highwater} final_drained={final_drained} final_drain_ns={final_drain_ns} handle_drop_ns={handle_drop_ns} engine_drop_ns={engine_drop_ns}",
        start.elapsed().as_secs_f64(),
        percentile(&compile_ns, 50) / 1000,
        percentile(&compile_ns, 95) / 1000,
        percentile(&compile_ns, 100) / 1000,
        percentile(&render_ns, 50) / 1000,
        percentile(&render_ns, 95) / 1000,
        percentile(&render_ns, 100) / 1000,
        end_rss as i64 - first_rss as i64,
    );
    ensure!(
        retired.is_empty(),
        "retire queue retained plans after final drain"
    );
    Ok(())
}

fn report(totals: &Totals, status: EngineStatusSnapshot, wall: f64) {
    let calls = totals.calls.load(Relaxed);
    let audio = (calls * BLOCK as u64) as f64 / f64::from(RATE);
    let mean = Duration::from_nanos(totals.ns.load(Relaxed)).as_secs_f64() / audio * 100.0;
    println!(
        "R-PERF-04 null calls={calls} wall_s={wall:.3} audio_s={audio:.3} xruns={} over_budget={} mean_load_pct={mean:.3} final_ema_pct={:.3}",
        status.xrun_count,
        totals.over.load(Relaxed),
        status.callback_load_pct_avg
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_engine::alloc_guard::{CountingAllocator, assert_no_alloc, is_installed};

    #[global_allocator]
    static ALLOC: CountingAllocator = CountingAllocator;

    #[test]
    fn guard_timed_render_and_loop() -> Result<()> {
        assert!(is_installed());
        let dir = std::env::current_dir()?.join("target");
        std::fs::create_dir_all(&dir)?;
        let dir = dir.join(format!("timing-{}", rizz_core::ProjectId::new()));
        fixture::generate(&dir)?;
        let doc = fixture::load(&dir)?;
        let plan = fixture::plan(&doc, fixture::import(&doc)?)?;
        std::fs::remove_dir_all(dir)?;
        let clock = MeterClock::default();
        let totals = clock.totals.clone();
        let mut parts = Engine::with_clock(CONFIG, Box::new(clock))?;
        parts.handle.submit_plan(plan)?;
        parts.handle.transport(TransportCmd::Play)?;
        parts.engine.set_position_samples(768_000 - 128);
        let (mut l, mut r) = ([0.0; 256], [0.0; 256]);
        for _ in 0..4 {
            assert_no_alloc(|| parts.engine.process_block(&mut [&mut l, &mut r], 256));
        }
        let s = parts.handle.status().snapshot();
        assert_eq!((s.sample_rate, s.block_size), (48_000, 256));
        assert!(s.playing && !s.fault_reset);
        assert_eq!(s.position_samples, 896);
        assert!(l.iter().chain(&r).all(|x| x.is_finite()));
        assert!(l.iter().zip(r).any(|(a, b)| *a != b));
        assert_eq!(totals.calls.load(Relaxed), 4);
        assert_eq!(totals.over.load(Relaxed), s.xrun_count);
        Ok(())
    }
}
