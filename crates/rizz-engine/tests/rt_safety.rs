//! R-RT-01..04: allocation guard, plan swap and retirement, never-stall
//! fallback, non-finite scrub, load measurement, fault handling (§8).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::{BuiltinKind, FadeShape, Samples, Ticks};
use rizz_engine::{
    Clock, Collector, CompileIssueKind, DspProcessorFactory, Engine, EngineConfig, NoPlugins,
    OfflineRenderer, RenderPlan, compile, recompile,
};

fn run(e: &mut Engine, n: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (vec![1.0; n], vec![1.0; n]);
    {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        assert_no_alloc(|| e.process_block(&mut out, n));
    }
    (l, r)
}

#[test]
fn guard_detects_allocations() {
    assert!(alloc_guard::is_installed());
    let r =
        std::panic::catch_unwind(|| assert_no_alloc(|| std::hint::black_box(vec![1u8; 16]).len()));
    assert!(r.is_err(), "a Vec allocation inside the guard must fail");
}

/// R-RT-03: no plan → output is all zeros and nothing advances.
#[test]
fn no_plan_outputs_silence() {
    let parts = Engine::create(cfg(256)).unwrap();
    let (mut e, mut h) = (parts.engine, parts.handle);
    h.transport(TransportCmd::Play).unwrap();
    for _ in 0..4 {
        let (l, r) = run(&mut e, 256);
        assert!(l.iter().chain(&r).all(|v| *v == 0.0));
    }
    assert_eq!(e.position_samples(), 0);
    assert_eq!(h.status().snapshot().position_samples, 0);
    // Seek before any plan is applied once a plan arrives.
    h.transport(TransportCmd::Seek(Ticks(BEAT))).unwrap();
    run(&mut e, 256);
    h.submit_plan(Arc::new(Proj::new().compile(256))).unwrap();
    run(&mut e, 256);
    assert_eq!(e.position_samples(), 24_000 + 256);
}

/// T-32 RT1: both command and sample seeks can reach the exclusive timeline
/// limit. Repeated chunks beyond it have no sources; a new seek still works.
#[test]
fn extreme_seek_and_frame_counts_do_not_wrap_or_fault() {
    let mut p = Proj::new();
    let m = p.mono(impulse(25));
    p.add_track(hard_left(track(vec![clip(m, 0, 1)])));
    let mut r = OfflineRenderer::new(Arc::new(p.compile(3)), 11).unwrap();
    r.handle_mut()
        .transport(TransportCmd::Seek(Ticks(i64::MAX)))
        .unwrap();
    let mut l = [1.; 11];
    assert_no_alloc(|| r.render_into(&mut l, &mut [1.; 11]));
    assert_eq!(l, [0.; 11]);
    assert_eq!(
        r.handle_mut().status().snapshot().position_samples,
        i64::MAX
    );
    assert!(!r.engine_mut().is_faulted());

    r.start_at(i64::MAX - 1);
    assert_no_alloc(|| r.render_into(&mut l, &mut [1.; 11]));
    assert_eq!(r.engine_mut().position_samples(), i64::MAX);
    assert!(!r.engine_mut().is_faulted());
    r.handle_mut()
        .transport(TransportCmd::Seek(Ticks(i64::MIN)))
        .unwrap();
    let e = r.engine_mut();
    assert_no_alloc(|| e.process_block(&mut [&mut l, &mut [0.; 2]], usize::MAX));
    assert_eq!(l[0], 1.);
    assert_eq!(e.position_samples(), 2);
    assert_no_alloc(|| e.process_block(&mut [], usize::MAX));
    assert_eq!(e.position_samples(), 2);
    assert!(!e.is_faulted());
}

/// At 48 kHz / 120 BPM there are 25 samples per tick and exactly seven
/// representable frames in the last partial tick. Split repeatedly there.
#[test]
fn extreme_clip_and_loop_end_split_at_the_last_representable_frame() {
    let last = i64::MAX / 25;
    let mut p = Proj::new();
    let m = p.mono(impulse(25));
    p.add_track(hard_left(track(vec![clip(m, last, 1)])));
    p.set_loop(last, i64::MAX);
    let mut r = OfflineRenderer::new(Arc::new(p.compile(17)), 31).unwrap();
    r.start_at(i64::MAX - 2);
    let mut l = [0.; 31];
    assert_no_alloc(|| r.render_into(&mut l, &mut [0.; 31]));
    assert_eq!(nonzero(&l), [2, 9, 16, 23, 30]);
    assert_eq!(r.engine_mut().position_samples(), i64::MAX - 6);
    // A loop whose endpoints both saturate is empty, not a zero-length spin.
    r.handle_mut()
        .transport(TransportCmd::SetLoop(
            Some((Ticks(last + 1), Ticks(i64::MAX))),
            true,
        ))
        .unwrap();
    assert_no_alloc(|| r.render_into(&mut l, &mut [0.; 31]));
    assert_eq!(l, [0.; 31]);
    assert_eq!(r.engine_mut().position_samples(), i64::MAX);
    assert!(!r.engine_mut().is_faulted());
}

#[test]
fn overflowing_clip_tick_end_is_rejected_before_scheduling() {
    let mut p = Proj::new();
    let m = p.mono(impulse(25));
    let c = clip(m, 1, i64::MAX)
        .with_fades(Ticks(i64::MAX), Ticks::ZERO, FadeShape::Linear)
        .unwrap();
    p.add_track(track(vec![c]));
    let err = compile(&p.doc, &p.media, &DspProcessorFactory, &NoPlugins, cfg(8)).unwrap_err();
    assert!(
        err.errors
            .iter()
            .any(|i| i.kind == CompileIssueKind::Validation)
    );
}

#[test]
fn saturated_source_ranges_clamp_to_available_media() {
    let mut p = Proj::new();
    let m = p.add_media_native(vec![vec![0., 0., 0.5, 0.25]], 24_000, 2);
    let a = clip(m, 0, i64::MAX).with_source_offset(Samples(1)).unwrap();
    let b = clip(m, 0, 1).with_source_offset(Samples(i64::MAX)).unwrap();
    p.add_track(hard_left(track(vec![a, b])));
    let plan = p.compile(2);
    assert_eq!(
        plan.report()
            .warnings
            .iter()
            .filter(|w| w.kind == CompileIssueKind::SourceClamped)
            .count(),
        2
    );
    assert_eq!(render(plan, 3, 4).0, [0.5, 0.25, 0., 0.]);
}

/// R-RT-03: a NaN-emitting device → master output has no NaN and the
/// device's non-finite counter increments.
#[test]
fn nan_device_is_scrubbed_and_counted() {
    let mut p = Proj::new();
    let m = p.mono(dc(0.5, 10_000));
    let d = builtin(BuiltinKind::GainPan);
    let did = d.id();
    let f = TestFactory::default().with(did, || Box::new(NanProc));
    p.add_track(track(vec![clip(m, 0, BEAT)]).with_devices(vec![Arc::new(d)]));
    let other = p.mono(dc(0.25, 10_000));
    p.add_track(hard_left(track(vec![clip(other, 0, BEAT)])));
    let plan = Arc::new(p.compile_with(&f, 512));
    let mut r = OfflineRenderer::new(Arc::clone(&plan), 512).unwrap();
    let (mut l, mut rr) = (vec![0.0; 2048], vec![0.0; 2048]);
    assert_no_alloc(|| r.render_into(&mut l, &mut rr));
    assert!(l.iter().chain(&rr).all(|v| v.is_finite()));
    assert!(l.iter().all(|v| *v == 0.25), "other track unaffected");
    assert_eq!(plan.device_nonfinite_count(did), Some(2 * 2048));
}

fn three_plans(p: &Proj) -> Vec<Arc<RenderPlan>> {
    (0..4).map(|_| Arc::new(p.compile(256))).collect()
}

/// R-RT-02 Example A: P1, P2, P3 submitted within one block → P3 installed;
/// P1, P2 and the old P0 arrive in the RetireQueue.
#[test]
fn newest_plan_wins_and_others_retire() {
    let parts = Engine::create(cfg(256)).unwrap();
    let (mut e, mut h, mut retired) = (parts.engine, parts.handle, parts.retired);
    let p = Proj::new();
    let plans = three_plans(&p);
    let gens: Vec<u64> = plans.iter().map(|p| p.generation()).collect();
    h.submit_plan(Arc::clone(&plans[0])).unwrap();
    run(&mut e, 256);
    assert_eq!(e.active_plan().unwrap().generation(), gens[0]);
    for pl in &plans[1..] {
        h.submit_plan(Arc::clone(pl)).unwrap();
    }
    run(&mut e, 256);
    assert_eq!(e.active_plan().unwrap().generation(), gens[3]);
    let mut got: Vec<u64> = std::iter::from_fn(|| retired.pop())
        .map(|p| p.generation())
        .collect();
    got.sort_unstable();
    assert_eq!(got, vec![gens[0], gens[1], gens[2]]);
    assert_eq!(h.status().snapshot().missed_plan_count, 0);
}

/// R-RT-02 failure path: full RetireQueue → holding slot + missed_plan_count;
/// no installs while the slot is occupied; nothing dropped on the audio
/// thread (allocation guard covers deallocation too).
#[test]
fn full_retire_queue_uses_holding_slot() {
    let mut c = EngineConfig::new(SR, 256);
    c.retire_queue_capacity = 1;
    let parts = Engine::create(c).unwrap();
    let (mut e, mut h, mut retired) = (parts.engine, parts.handle, parts.retired);
    let p = Proj::new();
    let plans: Vec<Arc<RenderPlan>> = (0..5).map(|_| Arc::new(p.compile(256))).collect();
    let g = |i: usize| plans[i].generation();
    // Keep only the engine's references, so a drop on the audio thread would
    // deallocate and trip the guard.
    let submit =
        |i: usize, h: &mut rizz_engine::EngineHandle| h.submit_plan(Arc::clone(&plans[i])).unwrap();
    submit(0, &mut h);
    run(&mut e, 256);
    submit(1, &mut h);
    run(&mut e, 256); // P0 → queue (now full)
    submit(2, &mut h);
    run(&mut e, 256); // P1 → holding
    assert!(e.has_held_plan());
    assert_eq!(e.active_plan().unwrap().generation(), g(2));
    assert_eq!(h.status().snapshot().missed_plan_count, 1);
    submit(3, &mut h);
    run(&mut e, 256);
    assert_eq!(
        e.active_plan().unwrap().generation(),
        g(2),
        "not installed while holding"
    );
    assert_eq!(retired.pop().unwrap().generation(), g(0));
    run(&mut e, 256); // holding P1 → queue, then P3 installs, P2 → holding
    assert_eq!(e.active_plan().unwrap().generation(), g(3));
    assert!(e.has_held_plan());
    assert_eq!(h.status().snapshot().missed_plan_count, 2);
    assert_eq!(retired.pop().unwrap().generation(), g(1));
    run(&mut e, 256);
    assert!(!e.has_held_plan());
    assert_eq!(retired.pop().unwrap().generation(), g(2));
}

/// Quantified R-RT-02 saturation recovery. Control references are dropped
/// before measurement so any callback destruction/deallocation trips the
/// allocation guard; every popped plan must be solely owned by the consumer.
#[test]
fn full_retire_queue_saturation_recovers_with_offthread_frees() {
    let mut c = EngineConfig::new(SR, 256);
    c.retire_queue_capacity = 1;
    let parts = Engine::create(c).unwrap();
    let (mut e, mut h, mut retired) = (parts.engine, parts.handle, parts.retired);
    let p = Proj::new();
    let plans: Vec<Arc<RenderPlan>> = (0..4).map(|_| Arc::new(p.compile(256))).collect();
    let g: Vec<u64> = plans.iter().map(|p| p.generation()).collect();
    for plan in &plans {
        h.submit_plan(Arc::clone(plan)).unwrap();
        // Only the newest queued plan wins. Stage through one callback each so
        // every displaced generation exercises retirement rather than queue replacement.
        run(&mut e, 256);
    }
    drop(plans);

    assert_eq!(e.active_plan().unwrap().generation(), g[2]);
    assert!(e.has_held_plan());
    assert_eq!(retired.len(), 1);
    assert_eq!(h.status().snapshot().missed_plan_count, 2);
    let retained_peak = retired.len() + usize::from(e.has_held_plan());

    let first = retired.pop().unwrap();
    assert_eq!(first.generation(), g[0]);
    assert_eq!(
        Arc::strong_count(&first),
        1,
        "consumer received sole ownership"
    );
    drop(first);

    let mut recovery_blocks = 0;
    run(&mut e, 256); // P1 leaves the holding slot; newest P3 installs; P2 becomes held.
    recovery_blocks += 1;
    assert_eq!(e.active_plan().unwrap().generation(), g[3]);
    assert!(e.has_held_plan());
    let second = retired.pop().unwrap();
    assert_eq!(second.generation(), g[1]);
    assert_eq!(Arc::strong_count(&second), 1);
    drop(second);

    run(&mut e, 256); // P2 drains on the next callback; no plan is dropped there.
    recovery_blocks += 1;
    assert!(!e.has_held_plan());
    let third = retired.pop().unwrap();
    assert_eq!(third.generation(), g[2]);
    assert_eq!(Arc::strong_count(&third), 1);
    drop(third);
    assert!(retired.is_empty());
    assert_eq!(e.active_plan().unwrap().generation(), g[3]);
    eprintln!(
        "retire_saturation capacity=1 retained_peak_plans={retained_peak} missed_plan_count={} recovery_blocks_after_consumer={recovery_blocks} newest_generation={} sole_owner_pops=3",
        h.status().snapshot().missed_plan_count,
        g[3],
    );
}

/// A long render with many plan swaps, all under the allocation guard
/// (R-RT-01 including swaps).
#[test]
fn plan_swaps_under_allocation_guard() {
    let mut p = Proj::new();
    let m = p.mono(dc(0.2, 400_000));
    p.add_track(track(vec![clip(m, 0, 2 * BAR)]).with_devices(vec![
        Arc::new(builtin(BuiltinKind::Filter)),
        Arc::new(plugin_slot("test.latency16")),
    ]));
    let parts = Engine::create(cfg(512)).unwrap();
    let (mut e, mut h, retired) = (parts.engine, parts.handle, parts.retired);
    let collector = Collector::spawn(retired).unwrap();
    let mut prev = Arc::new(p.compile(512));
    h.submit_plan(Arc::clone(&prev)).unwrap();
    h.transport(TransportCmd::Play).unwrap();
    for i in 0..40 {
        if i % 3 == 0 {
            let next = recompile(
                &p.doc,
                &p.media,
                &TestFactory::default(),
                &TestPlugins::default(),
                cfg(512),
                &prev,
            )
            .unwrap();
            prev = Arc::new(next);
            h.submit_plan(Arc::clone(&prev)).unwrap();
        }
        let (l, _) = run(&mut e, 512);
        assert!(l.iter().all(|v| v.is_finite()));
    }
    drop(prev);
    std::thread::sleep(Collector::POLL * 4);
    assert!(collector.collected() >= 13, "{}", collector.collected());
    let q = collector.stop().unwrap();
    assert!(q.is_empty());
}

/// R-RT-02 Example B: a stateful device on track A is mid-release while a
/// clip moves on track B → after the swap the output is continuous (max
/// delta across the swap ≤ max delta in the surrounding 1 ms) and equal to
/// a render without the swap. Checked for `compile` (handover on install)
/// and `recompile` (pre-linked, no new instance).
#[test]
fn device_state_carries_over_across_swap() {
    let mut p = Proj::new();
    let dc_m = p.mono(dc(0.8, 400_000));
    let imp = p.mono(impulse(400_000));
    let dev = builtin(BuiltinKind::Filter); // OnePole 50 ms
    let dev_id = dev.id();
    // DC for 0.5 s, then silence → release tail.
    p.add_track(hard_left(track(vec![clip(dc_m, 0, BEAT)])).with_devices(vec![Arc::new(dev)]));
    let tb = p.add_track(hard_left(track(vec![clip(imp, 4 * BAR, BEAT)])));
    let total = 48_000;
    let swap_at = 28_800; // 0.6 s, mid-release

    // Reference without a swap.
    let (reference, _) = render(p.compile(256), 256, total);

    for use_recompile in [false, true] {
        let factory = TestFactory::default();
        let first = Arc::new(p.compile_with(&factory, 256));
        let created_before = factory.created.get();
        let mut r = OfflineRenderer::new(Arc::clone(&first), 256).unwrap();
        let (mut l, mut rr) = (vec![0.0; total], vec![0.0; total]);
        assert_no_alloc(|| r.render_into(&mut l[..swap_at], &mut rr[..swap_at]));
        // Move B's clip (structural edit → new plan).
        let moved = p
            .track(tb)
            .with_clips(vec![Arc::new(clip(imp, 6 * BAR, BEAT))]);
        let mut q = Proj {
            doc: p.doc.clone(),
            media: p.media.clone(),
        };
        q.replace_track(moved);
        let second = if use_recompile {
            recompile(&q.doc, &q.media, &factory, &NoPlugins, cfg(256), &first).unwrap()
        } else {
            compile(&q.doc, &q.media, &factory, &NoPlugins, cfg(256)).unwrap()
        };
        if use_recompile {
            assert_eq!(
                factory.created.get(),
                created_before,
                "carried device: no new instance"
            );
            assert!(Arc::ptr_eq(
                first.device_params(dev_id).unwrap(),
                second.device_params(dev_id).unwrap()
            ));
        }
        r.handle_mut().submit_plan(Arc::new(second)).unwrap();
        drop(first);
        assert_no_alloc(|| r.render_into(&mut l[swap_at..], &mut rr[swap_at..]));
        assert_eq!(r.retired().len(), 1, "old plan retired");

        let delta = |i: usize| (l[i] - l[i - 1]).abs();
        let across = delta(swap_at);
        let around = (swap_at - 48..swap_at + 48)
            .filter(|&i| i != swap_at)
            .map(delta)
            .fold(0.0, f32::max);
        assert!(l[swap_at] > 0.01, "still releasing");
        assert!(
            across <= around,
            "recompile={use_recompile}: {across} > {around}"
        );
        assert_eq!(
            l, reference,
            "recompile={use_recompile}: identical to no-swap render"
        );
    }
}

/// Injectable clock: each `now()` advances by `step` ns, so the measured
/// callback time equals `step`.
struct FakeClock {
    t: AtomicU64,
    step: Arc<AtomicU64>,
}

impl Clock for FakeClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(
            self.t
                .fetch_add(self.step.load(Ordering::Relaxed), Ordering::Relaxed),
        )
    }
}

/// R-RT-04: load vs the block deadline, ~1 s EMA, 2 s max, xrun above 100%.
#[test]
fn load_measurement_with_fake_clock() {
    let step = Arc::new(AtomicU64::new(5_000_000)); // 5 ms per 10 ms block = 50%
    let clock = FakeClock {
        t: AtomicU64::new(0),
        step: Arc::clone(&step),
    };
    let parts = Engine::with_clock(cfg(480), Box::new(clock)).unwrap();
    let (mut e, h) = (parts.engine, parts.handle);
    for _ in 0..100 {
        run(&mut e, 480);
    }
    let s = h.status().snapshot();
    // 1 s of a 50% step: EMA reaches 1 - 1/e ≈ 63.2% of it.
    assert!(
        approx(s.callback_load_pct_avg, 50.0 * 0.632, 0.5),
        "{}",
        s.callback_load_pct_avg
    );
    assert!(approx(s.callback_load_pct_max_recent, 50.0, 1e-3));
    for _ in 0..400 {
        run(&mut e, 480);
    }
    assert!(approx(
        h.status().snapshot().callback_load_pct_avg,
        50.0,
        0.5
    ));
    assert_eq!(h.status().snapshot().xrun_count, 0);
    step.store(12_000_000, Ordering::Relaxed); // 120% → xrun
    run(&mut e, 480);
    let s = h.status().snapshot();
    assert_eq!(s.xrun_count, 1);
    assert!(approx(s.callback_load_pct_max_recent, 120.0, 1e-3));
    step.store(1_000_000, Ordering::Relaxed);
    for _ in 0..195 {
        run(&mut e, 480);
    }
    assert!(
        approx(
            h.status().snapshot().callback_load_pct_max_recent,
            120.0,
            1e-3
        ),
        "kept for 2 s"
    );
    for _ in 0..40 {
        run(&mut e, 480);
    }
    let s = h.status().snapshot();
    assert!(
        approx(s.callback_load_pct_max_recent, 10.0, 1e-3),
        "{}",
        s.callback_load_pct_max_recent
    );
    assert_eq!(s.xrun_count, 1);
    assert_eq!((s.sample_rate, s.block_size), (SR, 480));
}

/// SPEC §8: a panic in host code switches to silence-and-reset; a new plan
/// recovers.
#[test]
fn panic_in_device_faults_to_silence() {
    let mut p = Proj::new();
    let m = p.mono(dc(0.5, 10_000));
    let d = builtin(BuiltinKind::GainPan);
    let f = TestFactory::default().with(d.id(), || Box::new(PanicProc));
    p.add_track(track(vec![clip(m, 0, BEAT)]).with_devices(vec![Arc::new(d)]));
    let parts = Engine::create(cfg(256)).unwrap();
    let (mut e, mut h) = (parts.engine, parts.handle);
    h.submit_plan(Arc::new(p.compile_with(&f, 256))).unwrap();
    let (mut l, mut r) = (vec![1.0; 256], vec![1.0; 256]);
    {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        e.process_block(&mut out, 256); // panics inside; not guarded (panic machinery allocates)
    }
    assert!(l.iter().chain(&r).all(|v| *v == 0.0));
    assert!(e.is_faulted() && h.status().snapshot().fault_reset);
    let (l, _) = run(&mut e, 256);
    assert!(l.iter().all(|v| *v == 0.0));
    let q = Proj::new();
    h.submit_plan(Arc::new(q.compile(256))).unwrap();
    run(&mut e, 256);
    assert!(!e.is_faulted());
}

/// A plan compiled for another sample rate is retired, not installed.
#[test]
fn wrong_rate_plan_is_rejected() {
    let parts = Engine::create(cfg(256)).unwrap();
    let (mut e, mut h, retired) = (parts.engine, parts.handle, parts.retired);
    let p = Proj::new();
    let plan = compile(
        &p.doc,
        &p.media,
        &TestFactory::default(),
        &NoPlugins,
        EngineConfig::new(44_100, 256),
    )
    .unwrap();
    h.submit_plan(Arc::new(plan)).unwrap();
    run(&mut e, 256);
    assert!(e.active_plan().is_none());
    assert_eq!(retired.len(), 1);
}

#[test]
fn invalid_config_is_a_compile_error() {
    let p = Proj::new();
    for config in [
        EngineConfig::new(0, 256),
        EngineConfig::new(1, 256),
        EngineConfig::new(2, 256),
        EngineConfig::new(u32::MAX, 256),
        cfg(0),
        cfg(usize::MAX),
        EngineConfig {
            command_queue_capacity: usize::MAX,
            ..cfg(1)
        },
    ] {
        assert!(!config.is_valid());
        let err = compile(&p.doc, &p.media, &DspProcessorFactory, &NoPlugins, config).unwrap_err();
        assert_eq!(err.errors[0].kind, CompileIssueKind::InvalidConfig);
        assert!(Engine::create(config).is_err());
    }
}

#[test]
fn impossible_latency_fails_before_allocating_a_delay_or_summing() {
    use rizz_core::params::ParamDesc;
    use rizz_core::processor::{ParamBlock, Processor};
    struct BadLatency;
    impl Processor for BadLatency {
        fn params(&self) -> &'static [ParamDesc] {
            &[]
        }
        fn set_sample_rate(&mut self, _: u32, _: usize) {}
        fn reset(&mut self) {}
        fn latency_samples(&self) -> u32 {
            u32::MAX
        }
        fn process(&mut self, _: &mut [f32], _: &mut [f32], _: usize, _: &ParamBlock) {}
    }
    let mut p = Proj::new();
    let d = builtin(BuiltinKind::GainPan);
    let f = TestFactory::default().with(d.id(), || Box::new(BadLatency));
    let m = p.mono(dc(0.5, 25));
    let original = builtin(BuiltinKind::GainPan);
    let t = hard_left(track(vec![clip(m, 0, 1)]));
    p.add_track(t.clone().with_devices(vec![Arc::new(original.clone())]));
    let live = compile(&p.doc, &p.media, &DspProcessorFactory, &NoPlugins, cfg(4)).unwrap();
    let inverted = original.with_params(rizz_core::ParamValues::new().with("phase_invert_l", 1.));
    p.replace_track(
        t.with_devices(vec![Arc::new(inverted)])
            .with_pan(1.)
            .unwrap(),
    );
    p.add_track(track(vec![]).with_devices(vec![
        Arc::new(d),
        Arc::new(builtin(BuiltinKind::Compressor)),
    ]));
    let err = recompile(&p.doc, &p.media, &f, &NoPlugins, cfg(4), &live).unwrap_err();
    assert_eq!(err.errors[0].kind, CompileIssueKind::Validation);
    assert_eq!(f.created.get(), 1);
    assert_eq!(
        render(live, 4, 4).0,
        [0.5 * CENTRE; 4],
        "failed draft changed live parameters"
    );
}

#[test]
fn lowest_accepted_rate_filter_and_subsample_loop_make_progress() {
    let mut p = Proj::new();
    let m = p.mono(impulse(3));
    p.add_track(
        track(vec![clip(m, 0, BEAT * 2)])
            .with_devices(vec![Arc::new(builtin(BuiltinKind::Filter))]),
    );
    p.set_loop(0, 1);
    let plan = compile(
        &p.doc,
        &p.media,
        &DspProcessorFactory,
        &NoPlugins,
        EngineConfig::new(3, 4),
    )
    .unwrap();
    let mut r = OfflineRenderer::new(Arc::new(plan), 11).unwrap();
    let mut l = [0.; 11];
    assert_no_alloc(|| r.render_into(&mut l, &mut [0.; 11]));
    assert!(l[0] > 0. && l.iter().all(|s| s.is_finite()));
    assert_eq!(r.engine_mut().position_samples(), 11);
    assert!(!r.engine_mut().is_faulted());
}

/// R-ENG-07: tracks are nodes without dependencies; master depends on all.
#[test]
fn plan_graph_has_explicit_deps() {
    let mut p = Proj::new();
    let a = p.add_track(track(vec![]));
    let b = p.add_track(track(vec![]));
    let plan = p.compile(256);
    let nodes = plan.nodes();
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0].kind, rizz_engine::NodeKind::Track(a));
    assert_eq!(nodes[1].kind, rizz_engine::NodeKind::Track(b));
    assert!(nodes[0].deps.is_empty() && nodes[1].deps.is_empty());
    assert_eq!(nodes[2].kind, rizz_engine::NodeKind::Master);
    assert_eq!(nodes[2].deps, vec![0, 1]);
}

/// Unavailable plugins pass audio through with a warning.
#[test]
fn missing_plugin_passes_through() {
    let mut p = Proj::new();
    let m = p.mono(dc(0.5, 10_000));
    let d = plugin_slot("com.example.missing");
    let did = d.id();
    p.add_track(hard_left(track(vec![clip(m, 0, BEAT)])).with_devices(vec![Arc::new(d)]));
    let plan = p.compile(256);
    assert_eq!(plan.device_available(did), Some(false));
    assert!(!plan.report().warnings.is_empty());
    let (l, _) = render(plan, 256, 512);
    assert_eq!(l[100], 0.5);
}
