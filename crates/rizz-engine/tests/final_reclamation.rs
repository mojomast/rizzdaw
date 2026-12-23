//! E27 (#186): verify final plan reclamation with a saturated retirement ring
//! during stopped transport and teardown; prove zero callback frees.

mod common;

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::params::ParamDesc;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, DeviceId, DeviceSlot};
use rizz_engine::{
    Collector, DspProcessorFactory, Engine, EngineConfig, NoPlugins, ProcessorFactory, RenderPlan,
    alloc_guard, compile, recompile,
};

const BLOCK: usize = 64;

struct DropProbeProc {
    inner: Box<dyn Processor>,
    drops: Arc<AtomicUsize>,
}

impl Drop for DropProbeProc {
    fn drop(&mut self) {
        self.drops.fetch_add(1, Ordering::SeqCst);
    }
}

impl Processor for DropProbeProc {
    fn params(&self) -> &'static [ParamDesc] {
        self.inner.params()
    }

    fn set_sample_rate(&mut self, sr: u32, max_block: usize) {
        self.inner.set_sample_rate(sr, max_block);
    }

    fn reset(&mut self) {
        self.inner.reset();
    }

    fn latency_samples(&self) -> u32 {
        self.inner.latency_samples()
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32], n: usize, p: &ParamBlock) {
        self.inner.process(l, r, n, p);
    }
}

struct CountingDspFactory {
    created: AtomicUsize,
    drops: Arc<AtomicUsize>,
    probe_device: Option<DeviceId>,
}

impl CountingDspFactory {
    fn new(probe_device: Option<DeviceId>) -> Self {
        Self {
            created: AtomicUsize::new(0),
            drops: Arc::new(AtomicUsize::new(0)),
            probe_device,
        }
    }

    fn created(&self) -> usize {
        self.created.load(Ordering::SeqCst)
    }

    fn drops(&self) -> usize {
        self.drops.load(Ordering::SeqCst)
    }
}

impl ProcessorFactory for CountingDspFactory {
    fn create(&self, kind: BuiltinKind, slot: &DeviceSlot) -> Result<Box<dyn Processor>, String> {
        let inner = DspProcessorFactory.create(kind, slot)?;
        if self.probe_device.is_none_or(|id| id == slot.id()) {
            self.created.fetch_add(1, Ordering::SeqCst);
            Ok(Box::new(DropProbeProc {
                inner,
                drops: Arc::clone(&self.drops),
            }))
        } else {
            Ok(inner)
        }
    }
}

fn populated_project() -> (Proj, DeviceId) {
    let mut p = Proj::new();
    let media = p.mono(dc(0.5, 48_000));
    let filter = builtin(BuiltinKind::Filter);
    let comp = builtin(BuiltinKind::Compressor);
    let gain = builtin(BuiltinKind::GainPan);
    let probe_id = filter.id();
    let t = hard_left(track(vec![clip(media, 0, BAR)])).with_devices(vec![
        Arc::new(filter),
        Arc::new(comp),
        Arc::new(gain),
    ]);
    p.add_track(t);
    (p, probe_id)
}

fn compile_populated(p: &Proj, factory: &CountingDspFactory, cfg: EngineConfig) -> Arc<RenderPlan> {
    Arc::new(compile(&p.doc, &p.media, factory, &NoPlugins, cfg).unwrap())
}

fn guarded_block(engine: &mut Engine, l: &mut [f32], r: &mut [f32]) -> (u64, f32) {
    let ((), calls) = alloc_guard::count_allocations(|| {
        let mut out: [&mut [f32]; 2] = [&mut l[..], &mut r[..]];
        engine.process_block(&mut out, BLOCK);
    });
    let peak = l
        .iter()
        .chain(r.iter())
        .fold(0.0f32, |acc, &s| acc.max(s.abs()));
    (calls, peak)
}

fn live_count(weak: &[(u64, Weak<RenderPlan>)]) -> usize {
    weak.iter().filter(|(_, w)| w.strong_count() > 0).count()
}

fn submit_tracked(
    plan: Arc<RenderPlan>,
    handle: &mut rizz_engine::EngineHandle,
    weak: &mut Vec<(u64, Weak<RenderPlan>)>,
) -> u64 {
    let generation = plan.generation();
    weak.push((generation, Arc::downgrade(&plan)));
    handle.submit_plan(plan).unwrap();
    generation
}

#[test]
fn negative_control_alloc_guard_detects_dealloc_and_plan_drop() {
    assert!(alloc_guard::is_installed());

    // 1. Pure deallocation of a Box allocated outside the guard.
    let boxed = Box::new(0x1234_5678_9abc_def0u64);
    let ((), box_dealloc_calls) = alloc_guard::count_allocations(|| {
        drop(std::hint::black_box(boxed));
    });
    assert_eq!(
        box_dealloc_calls, 1,
        "pure Box deallocation must trigger exactly 1 allocator call"
    );
    let boxed_panic = Box::new(42u64);
    assert!(
        catch_unwind(|| alloc_guard::assert_no_alloc(|| drop(std::hint::black_box(boxed_panic))))
            .is_err(),
        "assert_no_alloc must panic on pure Box deallocation"
    );

    // 2. Final drop of a populated Arc<RenderPlan> allocated outside the guard.
    let (p, probe_id) = populated_project();
    let factory = CountingDspFactory::new(Some(probe_id));
    let plan_cfg = EngineConfig::new(SR, BLOCK);
    let plan1 = compile_populated(&p, &factory, plan_cfg);
    let weak1 = Arc::downgrade(&plan1);
    assert_eq!(weak1.strong_count(), 1);
    let ((), plan_drop_calls) = alloc_guard::count_allocations(|| {
        drop(std::hint::black_box(plan1));
    });
    assert!(
        plan_drop_calls > 0,
        "final Arc<RenderPlan> drop must trigger nonzero deallocation calls"
    );
    assert_eq!(weak1.strong_count(), 0);
    assert_eq!(factory.drops(), 1);

    let plan2 = compile_populated(&p, &factory, plan_cfg);
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            alloc_guard::assert_no_alloc(|| drop(std::hint::black_box(plan2)));
        }))
        .is_err(),
        "assert_no_alloc must panic on final Arc<RenderPlan> drop"
    );
    assert_eq!(factory.drops(), 2);

    // 3. Allocation + reallocation inside the guard.
    let ((), alloc_realloc_calls) = alloc_guard::count_allocations(|| {
        let mut v = Vec::<u64>::with_capacity(8);
        v.push(1);
        v.reserve(64);
        std::hint::black_box(&v);
        drop(v);
    });
    assert!(
        alloc_realloc_calls >= 3,
        "alloc + realloc + dealloc must be counted (got {alloc_realloc_calls})"
    );

    eprintln!(
        "e27_negative_control alloc_guard_installed=true box_dealloc_calls={box_dealloc_calls} plan_drop_calls={plan_drop_calls} alloc_realloc_dealloc_calls={alloc_realloc_calls} panic_on_box_drop=true panic_on_plan_drop=true"
    );
}

#[test]
fn stopped_transport_saturated_ring_bounded_drain_and_final_reclamation() {
    assert!(alloc_guard::is_installed());

    for retire_cap in [1usize, 4usize] {
        let mut config = EngineConfig::new(SR, BLOCK);
        config.plan_queue_capacity = 16;
        config.retire_queue_capacity = retire_cap;
        let parts = Engine::create(config).unwrap();
        let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

        let (p, probe_id) = populated_project();
        let factory = CountingDspFactory::new(Some(probe_id));
        let mut weak = Vec::new();
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        let mut total_callbacks = 0usize;
        let mut total_heap_calls = 0u64;

        // Phase 1: install initial plan, play, then stop and finish stop fade.
        let g0 = submit_tracked(
            compile_populated(&p, &factory, config),
            &mut handle,
            &mut weak,
        );
        handle.transport(TransportCmd::Play).unwrap();
        let mut play_peak = 0.0f32;
        for _ in 0..4 {
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            play_peak = play_peak.max(peak);
        }
        assert!(engine.is_playing());
        assert!(play_peak > 0.01, "expected audible playback before stop");
        assert_eq!(engine.active_plan().map(|pl| pl.generation()), Some(g0));

        handle.transport(TransportCmd::Stop).unwrap();
        let mut stopped_peak = 1.0f32;
        for _ in 0..6 {
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            stopped_peak = peak;
        }
        assert!(!engine.is_playing(), "transport must be stopped after fade");
        assert_eq!(stopped_peak, 0.0, "stopped transport must emit silence");

        // Phase 2: saturate the retirement ring during stopped transport.
        // First fill the retire ring to exact capacity (retire_cap plans).
        let mut active_before_burst = g0;
        for _ in 0..retire_cap {
            let g = submit_tracked(
                compile_populated(&p, &factory, config),
                &mut handle,
                &mut weak,
            );
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);
            active_before_burst = g;
        }
        assert_eq!(retired.len(), retire_cap);
        assert!(!engine.has_held_plan());
        assert_eq!(handle.status().snapshot().missed_plan_count, 0);

        // Submit a burst of 4 plans in one batch while stopped and saturated:
        //   slot 1 -> staged, slot 2 -> displaces slot 1 into holding (retire full!),
        //   slots 3..4 -> remain queued in plan_queue.
        let mut last_gen = active_before_burst;
        for _ in 0..4 {
            last_gen = submit_tracked(
                compile_populated(&p, &factory, config),
                &mut handle,
                &mut weak,
            );
        }
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        assert_eq!(peak, 0.0);

        let total_plans = weak.len();
        assert_eq!(total_plans, 1 + retire_cap + 4);
        assert_eq!(retired.len(), retire_cap);
        assert!(engine.has_held_plan());
        assert_eq!(
            engine.active_plan().map(|pl| pl.generation()),
            Some(active_before_burst)
        );
        assert_eq!(handle.status().snapshot().missed_plan_count, 1);
        assert_eq!(live_count(&weak), total_plans);
        assert_eq!(factory.drops(), 0);

        // Run 4 additional stopped callbacks while saturated: zero frees, state preserved.
        for _ in 0..4 {
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);
            assert!(!engine.is_playing());
        }
        assert_eq!(total_heap_calls, 0);
        assert_eq!(live_count(&weak), total_plans);
        assert_eq!(factory.drops(), 0);
        assert_eq!(retired.len(), retire_cap);
        assert!(engine.has_held_plan());

        // Phase 3: bounded one-per-step drain during stopped transport.
        let mut popped_gens = Vec::new();
        let mut drain_steps = 0usize;
        let max_steps = total_plans + 2;
        while drain_steps < max_steps {
            if let Some(plan) = retired.pop() {
                popped_gens.push(plan.generation());
                drop(plan);
            }
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);
            drain_steps += 1;
            if retired.is_empty()
                && !engine.has_held_plan()
                && engine.active_plan().map(|pl| pl.generation()) == Some(last_gen)
            {
                break;
            }
        }
        assert!(
            drain_steps <= total_plans,
            "drain exceeded bounded steps: {drain_steps} > {total_plans}"
        );
        assert_eq!(popped_gens.len(), total_plans - 1);
        assert_eq!(
            popped_gens.iter().copied().collect::<BTreeSet<_>>().len(),
            total_plans - 1,
            "each superseded generation must retire exactly once"
        );
        assert_eq!(
            engine.active_plan().map(|pl| pl.generation()),
            Some(last_gen)
        );
        assert_eq!(handle.installed_generation(), Some(last_gen));
        assert_eq!(retired.len(), 0);
        assert!(!engine.has_held_plan());
        assert_eq!(live_count(&weak), 1);
        assert_eq!(factory.drops(), total_plans - 1);
        assert_eq!(total_heap_calls, 0);

        let measured_missed = handle.status().snapshot().missed_plan_count;
        assert_eq!(
            measured_missed, 4,
            "expected 4 retirement holding stalls across burst + drain"
        );

        // Phase 4: teardown reclaims the final active plan off-RT.
        let ((), teardown_dealloc_calls) = alloc_guard::count_allocations(|| {
            drop(handle);
            drop(engine);
            assert_eq!(retired.drain(), 0);
            drop(retired);
        });
        assert!(
            teardown_dealloc_calls > 0,
            "teardown must perform off-RT deallocation for final plan"
        );
        assert_eq!(live_count(&weak), 0);
        assert_eq!(factory.drops(), factory.created());
        assert_eq!(factory.created(), total_plans);

        eprintln!(
            "e27_stopped_bounded_drain retire_cap={retire_cap} total_plans={total_plans} total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} drain_steps={drain_steps} popped={} missed_plans={measured_missed} live_before_teardown=1 live_after_teardown=0 teardown_dealloc_calls={teardown_dealloc_calls} probe_created={} probe_dropped={}",
            popped_gens.len(),
            factory.created(),
            factory.drops(),
        );
    }
}

#[derive(Clone, Copy, Debug)]
enum TeardownOrder {
    EngineThenDrainThenHandle,
    HandleThenEngineThenDrain,
    CollectorThenEngineThenHandle,
}

#[test]
fn stop_command_during_saturated_retirement_and_immediate_teardown_drop_orders() {
    assert!(alloc_guard::is_installed());

    const RETIRE_CAP: usize = 2;
    const BURST_AFTER_FILL: usize = 4; // 1 held, 1 staged, 2 queued in plan_queue

    for order in [
        TeardownOrder::EngineThenDrainThenHandle,
        TeardownOrder::HandleThenEngineThenDrain,
        TeardownOrder::CollectorThenEngineThenHandle,
    ] {
        let mut config = EngineConfig::new(SR, BLOCK);
        config.plan_queue_capacity = 16;
        config.retire_queue_capacity = RETIRE_CAP;
        let parts = Engine::create(config).unwrap();
        let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

        let (p, probe_id) = populated_project();
        let factory = CountingDspFactory::new(Some(probe_id));
        let mut weak = Vec::new();
        let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
        let mut total_callbacks = 0usize;
        let mut total_heap_calls = 0u64;

        // Install P0 and start playing.
        submit_tracked(
            compile_populated(&p, &factory, config),
            &mut handle,
            &mut weak,
        );
        handle.transport(TransportCmd::Play).unwrap();
        for _ in 0..4 {
            let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
        }
        assert!(engine.is_playing());

        // Fill retire ring to capacity while playing.
        for _ in 0..RETIRE_CAP {
            submit_tracked(
                compile_populated(&p, &factory, config),
                &mut handle,
                &mut weak,
            );
            let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
        }
        assert_eq!(retired.len(), RETIRE_CAP);
        assert!(!engine.has_held_plan());

        // Submit burst to occupy holding, staged, and plan_queue while playing.
        for _ in 0..BURST_AFTER_FILL {
            submit_tracked(
                compile_populated(&p, &factory, config),
                &mut handle,
                &mut weak,
            );
        }
        let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        assert!(engine.has_held_plan());
        assert_eq!(retired.len(), RETIRE_CAP);

        // Issue Stop while saturated; verify stop fade still completes with zero frees.
        handle.transport(TransportCmd::Stop).unwrap();
        let mut final_peak = 1.0f32;
        for _ in 0..6 {
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            final_peak = peak;
        }
        assert!(
            !engine.is_playing(),
            "Stop must complete even when saturated"
        );
        assert_eq!(final_peak, 0.0);

        let total_plans = weak.len();
        let queued_in_plan_ring = BURST_AFTER_FILL - 2; // 2 plans left unconsumed in plan_queue
        assert_eq!(total_plans, 1 + RETIRE_CAP + BURST_AFTER_FILL);
        assert_eq!(total_heap_calls, 0);
        assert_eq!(live_count(&weak), total_plans);
        assert_eq!(factory.drops(), 0);

        // Immediate teardown WITHOUT draining while saturated.
        let (step1_live, step2_live, step3_live, teardown_dealloc_calls) = match order {
            TeardownOrder::EngineThenDrainThenHandle => {
                let ((), c1) = alloc_guard::count_allocations(|| drop(engine));
                let l1 = live_count(&weak);
                assert_eq!(
                    l1,
                    RETIRE_CAP + queued_in_plan_ring,
                    "dropping engine must reclaim active + staged + holding (3 plans)"
                );
                let (drained, c2) = alloc_guard::count_allocations(|| retired.drain());
                assert_eq!(drained, RETIRE_CAP);
                let l2 = live_count(&weak);
                assert_eq!(l2, queued_in_plan_ring);
                let ((), c3) = alloc_guard::count_allocations(|| {
                    drop(handle);
                    drop(retired);
                });
                let l3 = live_count(&weak);
                (l1, l2, l3, c1 + c2 + c3)
            }
            TeardownOrder::HandleThenEngineThenDrain => {
                let ((), c1) = alloc_guard::count_allocations(|| drop(handle));
                let l1 = live_count(&weak);
                assert_eq!(
                    l1, total_plans,
                    "dropping handle alone keeps queued plans until engine consumer drops"
                );
                let ((), c2) = alloc_guard::count_allocations(|| drop(engine));
                let l2 = live_count(&weak);
                assert_eq!(
                    l2, RETIRE_CAP,
                    "dropping engine after handle must reclaim active + staged + holding + queued"
                );
                let (drained, c3) = alloc_guard::count_allocations(|| {
                    let n = retired.drain();
                    drop(retired);
                    n
                });
                assert_eq!(drained, RETIRE_CAP);
                let l3 = live_count(&weak);
                (l1, l2, l3, c1 + c2 + c3)
            }
            TeardownOrder::CollectorThenEngineThenHandle => {
                let collector = Collector::spawn(retired).unwrap();
                let returned = collector.stop().expect("collector thread join");
                assert!(returned.is_empty());
                let l1 = live_count(&weak);
                assert_eq!(
                    l1,
                    total_plans - RETIRE_CAP,
                    "collector stop must drain all saturated retire-ring plans"
                );
                let ((), c1) = alloc_guard::count_allocations(|| drop(engine));
                let l2 = live_count(&weak);
                assert_eq!(l2, queued_in_plan_ring);
                let ((), c2) = alloc_guard::count_allocations(|| {
                    drop(handle);
                    drop(returned);
                });
                let l3 = live_count(&weak);
                (l1, l2, l3, c1 + c2)
            }
        };

        assert_eq!(step3_live, 0);
        assert!(teardown_dealloc_calls > 0);
        assert_eq!(factory.drops(), factory.created());
        assert_eq!(factory.created(), total_plans);

        eprintln!(
            "e27_saturated_teardown order={order:?} retire_cap={RETIRE_CAP} total_plans={total_plans} total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} step_live=[{step1_live},{step2_live},{step3_live}] teardown_dealloc_calls={teardown_dealloc_calls} probe_created={} probe_dropped={}",
            factory.created(),
            factory.drops(),
        );
    }
}

#[test]
fn recompiled_carryover_plan_reclamation_under_saturated_stopped_teardown() {
    assert!(alloc_guard::is_installed());

    const RETIRE_CAP: usize = 2;
    let mut config = EngineConfig::new(SR, BLOCK);
    config.plan_queue_capacity = 16;
    config.retire_queue_capacity = RETIRE_CAP;
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

    let (p, probe_id) = populated_project();
    let factory = CountingDspFactory::new(Some(probe_id));
    let mut weak = Vec::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut total_callbacks = 0usize;
    let mut total_heap_calls = 0u64;

    // Compile P0 and install while stopped.
    let mut prev = compile_populated(&p, &factory, config);
    submit_tracked(Arc::clone(&prev), &mut handle, &mut weak);
    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(peak, 0.0);
    assert!(!engine.is_playing());
    assert_eq!(factory.created(), 1);

    // Fill retire ring via recompile (carries over the single probe processor).
    for _ in 0..RETIRE_CAP {
        prev = Arc::new(recompile(&p.doc, &p.media, &factory, &NoPlugins, config, &prev).unwrap());
        submit_tracked(Arc::clone(&prev), &mut handle, &mut weak);
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        assert_eq!(peak, 0.0);
    }
    assert_eq!(retired.len(), RETIRE_CAP);
    assert!(!engine.has_held_plan());

    // Submit 4 more recompiled generations while saturated and stopped.
    let mut last_gen = prev.generation();
    for _ in 0..4 {
        prev = Arc::new(recompile(&p.doc, &p.media, &factory, &NoPlugins, config, &prev).unwrap());
        last_gen = prev.generation();
        submit_tracked(Arc::clone(&prev), &mut handle, &mut weak);
    }
    // Drop the local Arc reference to prev on the control thread so only engine/queues hold plans.
    drop(prev);

    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(peak, 0.0);

    let total_plans = weak.len();
    assert_eq!(total_plans, 7);
    assert_eq!(
        factory.created(),
        1,
        "recompile must carry over the single probe processor"
    );
    assert_eq!(factory.drops(), 0);
    assert_eq!(retired.len(), RETIRE_CAP);
    assert!(engine.has_held_plan());
    assert_eq!(live_count(&weak), total_plans);

    // Bounded drain while stopped until final recompiled generation installs.
    let mut popped = 0usize;
    let mut steps = 0usize;
    while steps <= total_plans {
        if let Some(plan) = retired.pop() {
            drop(plan);
            popped += 1;
        }
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        assert_eq!(peak, 0.0);
        steps += 1;
        if retired.is_empty()
            && !engine.has_held_plan()
            && engine.active_plan().map(|pl| pl.generation()) == Some(last_gen)
        {
            break;
        }
    }
    assert_eq!(total_heap_calls, 0);
    assert_eq!(popped, total_plans - 1);
    assert_eq!(
        engine.active_plan().map(|pl| pl.generation()),
        Some(last_gen)
    );
    assert_eq!(handle.installed_generation(), Some(last_gen));
    assert_eq!(live_count(&weak), 1);
    assert_eq!(
        factory.drops(),
        0,
        "carried-over processor must stay alive inside the final active plan until teardown"
    );

    let measured_missed = handle.status().snapshot().missed_plan_count;
    assert_eq!(measured_missed, 4);

    // Final teardown drops the last active plan and its carried-over processor.
    let ((), teardown_dealloc_calls) = alloc_guard::count_allocations(|| {
        drop(handle);
        drop(engine);
        assert_eq!(retired.drain(), 0);
        drop(retired);
    });
    assert!(teardown_dealloc_calls > 0);
    assert_eq!(live_count(&weak), 0);
    assert_eq!(factory.drops(), 1);

    eprintln!(
        "e27_recompiled_carryover retire_cap={RETIRE_CAP} total_plans={total_plans} total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} drain_steps={steps} popped={popped} missed_plans={measured_missed} live_after_teardown=0 teardown_dealloc_calls={teardown_dealloc_calls} probe_created={} probe_dropped={}",
        factory.created(),
        factory.drops(),
    );
}
