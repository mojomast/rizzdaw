//! E34 (#186): bound reclamation with rejected replacement between accepted
//! plans and stopped transport.
//!
//! Verifies that audio-thread rejected replacements (sample-rate mismatch,
//! already-claimed duplicate, and incomplete pre-linked plan failing
//! `can_install`) as well as control-side `SinkError::QueueFull` rejections
//! between accepted plans during stopped transport:
//! - never allocate, reallocate, or deallocate on the audio thread;
//! - keep the previously accepted plan installed and its DSP state intact;
//! - keep stopped-transport output at exact silence with unchanged playhead;
//! - bound retained plans under a saturated retirement ring (`retire_cap` in
//!   the ring + at most 1 in `holding` + 1 active + queued);
//! - install the subsequent accepted plan within bounded consumer pops and
//!   reclaim every rejected and superseded plan off-thread (`Weak::upgrade()`
//!   dead and `DropProbeProc` drop count == created count).

mod common;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Weak};

use common::*;
use rizz_core::engine_api::{EngineCommandSink, SinkError, TransportCmd};
use rizz_core::params::ParamDesc;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, Db, DeviceId, DeviceSlot};
use rizz_engine::{
    Collector, DspProcessorFactory, Engine, EngineConfig, EngineHandle, NoPlugins,
    ProcessorFactory, RenderPlan, alloc_guard, compile, recompile,
};

const BLOCK: usize = 64;
const WRONG_SR: u32 = 44_100;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RejectionKind {
    WrongRate,
    AlreadyClaimed,
    IncompletePrelink,
}

impl RejectionKind {
    const ALL: [Self; 3] = [
        Self::WrongRate,
        Self::AlreadyClaimed,
        Self::IncompletePrelink,
    ];

    fn label(self) -> &'static str {
        match self {
            Self::WrongRate => "wrong_rate",
            Self::AlreadyClaimed => "already_claimed",
            Self::IncompletePrelink => "incomplete_prelink",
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

fn project_with_extra_device(base: &Proj) -> Proj {
    let mut extra = Proj {
        doc: base.doc.clone(),
        media: base.media.clone(),
    };
    let mut t = base.doc.tracks()[0].as_ref().clone();
    let mut devs = t.devices().to_vec();
    devs.push(Arc::new(builtin(BuiltinKind::GainPan)));
    t = t.with_devices(devs);
    extra.replace_track(t);
    extra
}

fn project_with_master_db(base: &Proj, db: f32) -> Proj {
    let master = base
        .doc
        .master()
        .as_ref()
        .clone()
        .with_volume_db(Db::new(db).unwrap())
        .unwrap();
    Proj {
        doc: base.doc.clone().with_master(Arc::new(master)),
        media: base.media.clone(),
    }
}

fn build_rejected_plan(
    kind: RejectionKind,
    base: &Proj,
    factory: &CountingDspFactory,
    cfg: EngineConfig,
) -> Arc<RenderPlan> {
    match kind {
        RejectionKind::WrongRate => {
            let mut bad_cfg = cfg;
            bad_cfg.sample_rate = WRONG_SR;
            Arc::new(compile(&base.doc, &base.media, factory, &NoPlugins, bad_cfg).unwrap())
        }
        RejectionKind::AlreadyClaimed => {
            let plan = Arc::new(compile(&base.doc, &base.media, factory, &NoPlugins, cfg).unwrap());
            let mut tmp = Engine::create(cfg).unwrap();
            tmp.handle.submit_plan(Arc::clone(&plan)).unwrap();
            tmp.engine.process_block(&mut [], 0);
            assert_eq!(
                tmp.engine.active_plan().map(|pl| pl.generation()),
                Some(plan.generation())
            );
            drop(tmp);
            assert_eq!(Arc::strong_count(&plan), 1);
            plan
        }
        RejectionKind::IncompletePrelink => {
            let extra_proj = project_with_extra_device(base);
            let wrong_pred =
                compile(&extra_proj.doc, &extra_proj.media, factory, &NoPlugins, cfg).unwrap();
            let incomplete = recompile(
                &extra_proj.doc,
                &extra_proj.media,
                factory,
                &NoPlugins,
                cfg,
                &wrong_pred,
            )
            .unwrap();
            drop(wrong_pred);
            Arc::new(incomplete)
        }
    }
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

fn submit_tracked(
    plan: Arc<RenderPlan>,
    handle: &mut EngineHandle,
    weak: &mut Vec<Weak<RenderPlan>>,
) -> u64 {
    let generation = plan.generation();
    weak.push(Arc::downgrade(&plan));
    handle.submit_plan(plan).unwrap();
    generation
}

fn live_count(weak: &[Weak<RenderPlan>]) -> usize {
    weak.iter().filter(|w| w.upgrade().is_some()).count()
}

fn stop_and_settle(
    engine: &mut Engine,
    handle: &mut EngineHandle,
    l: &mut [f32],
    r: &mut [f32],
) -> (usize, u64) {
    handle.transport(TransportCmd::Stop).unwrap();
    let mut blocks = 0usize;
    let mut heap_calls = 0u64;
    for _ in 0..16 {
        let (calls, _) = guarded_block(engine, l, r);
        blocks += 1;
        heap_calls += calls;
        if !engine.is_playing() {
            break;
        }
    }
    assert!(
        !engine.is_playing(),
        "stop fade must complete within 16 blocks"
    );
    // Render one additional stopped block and verify exact silence.
    let (calls, peak) = guarded_block(engine, l, r);
    blocks += 1;
    heap_calls += calls;
    assert_eq!(peak, 0.0, "stopped transport must render exact silence");
    (blocks, heap_calls)
}

#[test]
fn negative_controls_alloc_dealloc_guard_retained_plan_and_rejection_sensitivity() {
    assert!(
        alloc_guard::is_installed(),
        "CountingAllocator must be installed as #[global_allocator]"
    );

    // 1. Controlled allocation inside guarded section must be counted and panic assert_no_alloc.
    let ((), alloc_calls) = alloc_guard::count_allocations(|| {
        let v: Vec<u64> = std::hint::black_box(Vec::with_capacity(16));
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >= 2 alloc/dealloc calls, got {alloc_calls}"
    );
    let alloc_panicked = catch_unwind(AssertUnwindSafe(|| {
        alloc_guard::assert_no_alloc(|| {
            let v: Vec<u64> = std::hint::black_box(Vec::with_capacity(16));
            drop(v);
        });
    }))
    .is_err();
    assert!(alloc_panicked, "assert_no_alloc must panic on allocation");

    // 2. Controlled deallocation-only inside guarded section must be counted and panic assert_no_alloc.
    let boxed = std::hint::black_box(Box::new([7u64; 8]));
    let ((), dealloc_calls) = alloc_guard::count_allocations(|| {
        drop(boxed);
    });
    assert!(
        dealloc_calls >= 1,
        "expected >= 1 dealloc call, got {dealloc_calls}"
    );
    let boxed2 = std::hint::black_box(Box::new([9u64; 8]));
    let dealloc_panicked = catch_unwind(AssertUnwindSafe(move || {
        alloc_guard::assert_no_alloc(|| {
            drop(boxed2);
        });
    }))
    .is_err();
    assert!(
        dealloc_panicked,
        "assert_no_alloc must panic on deallocation alone"
    );

    // 3. Controlled retained-plan detection: external Arc keeps Weak alive and blocks DropProbeProc drop.
    let cfg = EngineConfig::new(SR, BLOCK);
    let (p, probe_id) = populated_project();
    let factory = CountingDspFactory::new(Some(probe_id));
    let parts = Engine::create(cfg).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);
    let plan = Arc::new(compile(&p.doc, &p.media, &factory, &NoPlugins, cfg).unwrap());
    let leak_clone = Arc::clone(&plan);
    let mut weak = Vec::new();
    let gen0 = submit_tracked(plan, &mut handle, &mut weak);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
    assert_eq!(calls, 0);
    assert_eq!(handle.installed_generation(), Some(gen0));

    // 4. Controlled rejection sensitivity: wrong-rate does NOT advance installed_generation, valid plan DOES.
    let bad = build_rejected_plan(RejectionKind::WrongRate, &p, &factory, cfg);
    let bad_gen = submit_tracked(bad, &mut handle, &mut weak);
    let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
    assert_eq!(calls, 0);
    assert_eq!(handle.installed_generation(), Some(gen0));
    assert_ne!(handle.installed_generation(), Some(bad_gen));

    let good = Arc::new(compile(&p.doc, &p.media, &factory, &NoPlugins, cfg).unwrap());
    let good_gen = submit_tracked(good, &mut handle, &mut weak);
    let (calls, _) = guarded_block(&mut engine, &mut l, &mut r);
    assert_eq!(calls, 0);
    assert_eq!(handle.installed_generation(), Some(good_gen));

    drop(handle);
    drop(engine);
    let drained = retired.drain();
    assert_eq!(drained, 2);
    drop(retired);

    assert_eq!(
        live_count(&weak),
        1,
        "retained external Arc must be detected by Weak::upgrade()"
    );
    assert_eq!(Arc::strong_count(&leak_clone), 1);
    assert_eq!(factory.drops(), factory.created() - 1);

    let ((), release_deallocs) = alloc_guard::count_allocations(|| drop(leak_clone));
    assert!(release_deallocs > 0);
    assert_eq!(live_count(&weak), 0);
    assert_eq!(factory.drops(), factory.created());

    eprintln!(
        "e34_negative_controls alloc_calls={alloc_calls} dealloc_calls={dealloc_calls} retained_live_before_drop=1 retained_live_after_drop=0 release_deallocs={release_deallocs} probe_created={} probe_dropped={}",
        factory.created(),
        factory.drops()
    );
}

#[test]
fn rejected_replacements_between_accepted_plans_during_stopped_transport() {
    assert!(alloc_guard::is_installed());

    let mut config = EngineConfig::new(SR, BLOCK);
    config.plan_queue_capacity = 16;
    config.retire_queue_capacity = 8;
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

    let (p_a, probe_id) = populated_project();
    let p_b = project_with_master_db(&p_a, -6.0);
    let factory = CountingDspFactory::new(Some(probe_id));
    let mut weak = Vec::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut total_callbacks = 0usize;
    let mut total_heap_calls = 0u64;

    // Install Accepted Plan A and play briefly to prove active audio path.
    let plan_a = Arc::new(compile(&p_a.doc, &p_a.media, &factory, &NoPlugins, config).unwrap());
    let gen_a = submit_tracked(Arc::clone(&plan_a), &mut handle, &mut weak);
    handle.transport(TransportCmd::Play).unwrap();
    let mut peak_a = 0.0f32;
    for _ in 0..8 {
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        peak_a = peak_a.max(peak);
    }
    assert!(
        peak_a > 0.1,
        "Plan A must render audible signal, got {peak_a}"
    );
    assert_eq!(handle.installed_generation(), Some(gen_a));
    assert!(engine.is_playing());

    // Stop transport and settle to silence before rejected replacements.
    let (stop_blocks, stop_calls) = stop_and_settle(&mut engine, &mut handle, &mut l, &mut r);
    total_callbacks += stop_blocks;
    total_heap_calls += stop_calls;
    let stopped_pos = engine.position_samples();
    assert_eq!(stopped_pos, 0);

    // Submit all 3 rejection kinds between Accepted Plan A and Accepted Plan B while stopped.
    let mut rejected_gens = Vec::new();
    for kind in RejectionKind::ALL {
        let rej = build_rejected_plan(kind, &p_a, &factory, config);
        let rej_gen = submit_tracked(rej, &mut handle, &mut weak);
        rejected_gens.push(rej_gen);
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        assert_eq!(
            peak,
            0.0,
            "stopped block after {} must stay silent",
            kind.label()
        );
        assert!(!engine.is_playing());
        assert_eq!(engine.position_samples(), stopped_pos);
        assert_eq!(
            engine.active_plan().map(|pl| pl.generation()),
            Some(gen_a),
            "rejected {} must leave Plan A active",
            kind.label()
        );
        assert_eq!(handle.installed_generation(), Some(gen_a));
        assert!(!engine.has_held_plan());
    }
    assert_eq!(retired.len(), 3);
    assert_eq!(
        handle.status().snapshot().missed_plan_count,
        1,
        "only incomplete pre-link increments missed_plan_count when retire ring has space"
    );

    // Submit Accepted Plan B (recompiled from Plan A -> carries over probe processor) while stopped.
    let plan_b =
        Arc::new(recompile(&p_b.doc, &p_b.media, &factory, &NoPlugins, config, &plan_a).unwrap());
    drop(plan_a);
    let gen_b = submit_tracked(plan_b, &mut handle, &mut weak);
    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(
        peak, 0.0,
        "installing Plan B while stopped must stay silent"
    );
    assert!(!engine.is_playing());
    assert_eq!(engine.position_samples(), stopped_pos);
    assert_eq!(engine.active_plan().map(|pl| pl.generation()), Some(gen_b));
    assert_eq!(handle.installed_generation(), Some(gen_b));
    assert_eq!(retired.len(), 4);
    assert!(!engine.has_held_plan());

    // Drain retired queue off-thread: expect exact FIFO [R_rate, R_dup, R_incomplete, P_A], all strong_count == 1.
    let mut expected_fifo = rejected_gens.clone();
    expected_fifo.push(gen_a);
    let mut observed_fifo = Vec::new();
    let mut sole_owner_pops = 0usize;
    let mut drain_deallocs = 0u64;
    while let Some(popped) = retired.pop() {
        observed_fifo.push(popped.generation());
        if Arc::strong_count(&popped) == 1 {
            sole_owner_pops += 1;
        }
        let ((), deallocs) = alloc_guard::count_allocations(|| drop(popped));
        drain_deallocs += deallocs;
    }
    assert_eq!(observed_fifo, expected_fifo);
    assert_eq!(sole_owner_pops, 4);
    assert!(drain_deallocs > 0);
    assert_eq!(live_count(&weak), 1, "only Plan B should remain alive");

    // Resume playback to confirm Plan B's -6 dB master attenuation took effect cleanly.
    handle.transport(TransportCmd::Play).unwrap();
    let mut peak_b = 0.0f32;
    for _ in 0..8 {
        let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
        total_callbacks += 1;
        total_heap_calls += calls;
        peak_b = peak_b.max(peak);
    }
    assert!(
        peak_b > 0.05 && peak_b < peak_a * 0.65,
        "Plan B (-6 dB master) should be attenuated relative to Plan A: peak_a={peak_a}, peak_b={peak_b}"
    );

    // Stop again, then tear down and verify zero live Weak refs and 100% processor drops.
    let (stop_blocks2, stop_calls2) = stop_and_settle(&mut engine, &mut handle, &mut l, &mut r);
    total_callbacks += stop_blocks2;
    total_heap_calls += stop_calls2;
    assert_eq!(total_heap_calls, 0);

    let ((), teardown_deallocs) = alloc_guard::count_allocations(|| {
        drop(handle);
        drop(engine);
        assert_eq!(retired.drain(), 0);
        drop(retired);
    });
    assert!(teardown_deallocs > 0);
    assert_eq!(live_count(&weak), 0);
    assert_eq!(factory.drops(), factory.created());

    eprintln!(
        "e34_unsaturated_stopped total_plans={} total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} sole_owner_pops={sole_owner_pops} missed_plans=1 peak_a={peak_a:.6} peak_b={peak_b:.6} drain_deallocs={drain_deallocs} teardown_deallocs={teardown_deallocs} probe_created={} probe_dropped={}",
        weak.len(),
        factory.created(),
        factory.drops()
    );
}

#[test]
fn bounded_reclamation_under_saturated_ring_with_rejected_replacement_between_accepted_plans() {
    assert!(alloc_guard::is_installed());

    for retire_cap in [1usize, 2usize] {
        for kind in RejectionKind::ALL {
            let mut config = EngineConfig::new(SR, BLOCK);
            config.plan_queue_capacity = 16;
            config.retire_queue_capacity = retire_cap;
            let parts = Engine::create(config).unwrap();
            let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

            let (p_base, probe_id) = populated_project();
            let factory = CountingDspFactory::new(Some(probe_id));
            let mut weak = Vec::new();
            let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
            let mut total_callbacks = 0usize;
            let mut total_heap_calls = 0u64;

            // Phase 1: install P_0 while stopped, then fill retire ring to exact retire_cap
            // using recompiled accepted plans so P_A = P_{retire_cap} is active and retire is full.
            let mut prev = Arc::new(
                compile(&p_base.doc, &p_base.media, &factory, &NoPlugins, config).unwrap(),
            );
            let mut gen_a = submit_tracked(Arc::clone(&prev), &mut handle, &mut weak);
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);

            for _ in 0..retire_cap {
                prev = Arc::new(
                    recompile(
                        &p_base.doc,
                        &p_base.media,
                        &factory,
                        &NoPlugins,
                        config,
                        &prev,
                    )
                    .unwrap(),
                );
                gen_a = submit_tracked(Arc::clone(&prev), &mut handle, &mut weak);
                let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
                total_callbacks += 1;
                total_heap_calls += calls;
                assert_eq!(peak, 0.0);
            }
            assert_eq!(retired.len(), retire_cap);
            assert!(!engine.has_held_plan());
            assert_eq!(handle.installed_generation(), Some(gen_a));
            assert_eq!(handle.status().snapshot().missed_plan_count, 0);

            // Phase 2: submit rejected replacement R while ring is saturated and transport is stopped.
            let rej = build_rejected_plan(kind, &p_base, &factory, config);
            let rej_gen = submit_tracked(rej, &mut handle, &mut weak);
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);
            assert!(!engine.is_playing());
            assert_eq!(retired.len(), retire_cap);
            assert!(
                engine.has_held_plan(),
                "rejected {} must move into holding slot when retire ring is full",
                kind.label()
            );
            assert_eq!(engine.active_plan().map(|pl| pl.generation()), Some(gen_a));
            assert_eq!(handle.installed_generation(), Some(gen_a));
            assert_eq!(handle.status().snapshot().missed_plan_count, 1);

            // Phase 3: submit Accepted Plan B while R is still in holding and ring is full.
            let plan_b = Arc::new(
                recompile(
                    &p_base.doc,
                    &p_base.media,
                    &factory,
                    &NoPlugins,
                    config,
                    &prev,
                )
                .unwrap(),
            );
            drop(prev);
            let gen_b = submit_tracked(plan_b, &mut handle, &mut weak);
            let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
            total_callbacks += 1;
            total_heap_calls += calls;
            assert_eq!(peak, 0.0);
            // Holding is still occupied -> Plan B remains queued, Plan A remains active.
            assert_eq!(retired.len(), retire_cap);
            assert!(engine.has_held_plan());
            assert_eq!(engine.active_plan().map(|pl| pl.generation()), Some(gen_a));
            assert_eq!(handle.installed_generation(), Some(gen_a));
            assert_eq!(handle.status().snapshot().missed_plan_count, 1);

            let expected_total_plans = retire_cap + 3;
            assert_eq!(weak.len(), expected_total_plans);
            assert_eq!(live_count(&weak), expected_total_plans);

            // Phase 4: bounded recovery (1 consumer pop per callback while stopped).
            // Callback 1 after pop 1: R moves holding -> retire, Plan B installs, Plan A moves -> holding.
            // Callback 2 after pop 2: Plan A moves holding -> retire, holding becomes empty.
            let mut popped = 0usize;
            let mut sole_owner_pops = 0usize;
            let mut install_step = None;
            let mut holding_clear_step = None;
            let mut saw_rejected_pop = false;
            let mut saw_plan_a_pop = false;
            let mut max_retire_len = retired.len();

            for step in 1..=(expected_total_plans + 1) {
                if let Some(p) = retired.pop() {
                    if p.generation() == rej_gen {
                        saw_rejected_pop = true;
                    }
                    if p.generation() == gen_a {
                        saw_plan_a_pop = true;
                    }
                    if Arc::strong_count(&p) == 1 {
                        sole_owner_pops += 1;
                    }
                    drop(p);
                    popped += 1;
                }
                let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
                total_callbacks += 1;
                total_heap_calls += calls;
                assert_eq!(peak, 0.0);
                max_retire_len = max_retire_len.max(retired.len());

                if install_step.is_none() && handle.installed_generation() == Some(gen_b) {
                    install_step = Some(step);
                }
                if holding_clear_step.is_none() && install_step.is_some() && !engine.has_held_plan()
                {
                    holding_clear_step = Some(step);
                }
                if retired.is_empty()
                    && !engine.has_held_plan()
                    && handle.installed_generation() == Some(gen_b)
                {
                    break;
                }
            }

            assert_eq!(total_heap_calls, 0);
            assert_eq!(max_retire_len, retire_cap);
            assert_eq!(
                install_step,
                Some(1),
                "Plan B must install on callback 1 after first consumer pop"
            );
            assert_eq!(
                holding_clear_step,
                Some(2),
                "holding slot must clear on callback 2 after second consumer pop"
            );
            assert_eq!(popped, expected_total_plans - 1);
            assert_eq!(sole_owner_pops, expected_total_plans - 1);
            assert!(saw_rejected_pop);
            assert!(saw_plan_a_pop);
            assert_eq!(handle.status().snapshot().missed_plan_count, 2);
            assert_eq!(live_count(&weak), 1);

            let ((), teardown_deallocs) = alloc_guard::count_allocations(|| {
                drop(handle);
                drop(engine);
                assert_eq!(retired.drain(), 0);
                drop(retired);
            });
            assert!(teardown_deallocs > 0);
            assert_eq!(live_count(&weak), 0);
            assert_eq!(factory.drops(), factory.created());

            eprintln!(
                "e34_saturated retire_cap={retire_cap} kind={} total_plans={expected_total_plans} total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} max_retire_len={max_retire_len} install_step=1 holding_clear_step=2 popped={popped} sole_owner_pops={sole_owner_pops} missed_plans=2 live_after_teardown=0 teardown_deallocs={teardown_deallocs} probe_created={} probe_dropped={}",
                kind.label(),
                factory.created(),
                factory.drops()
            );
        }
    }
}

#[test]
fn same_boundary_rejected_queue_full_and_saturated_stopped_collector_teardown() {
    assert!(alloc_guard::is_installed());

    const RETIRE_CAP: usize = 1;
    const PLAN_CAP: usize = 3;
    let mut config = EngineConfig::new(SR, BLOCK);
    config.plan_queue_capacity = PLAN_CAP;
    config.retire_queue_capacity = RETIRE_CAP;
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle, retired) = (parts.engine, parts.handle, parts.retired);

    let (p_base, probe_id) = populated_project();
    let factory = CountingDspFactory::new(Some(probe_id));
    let mut weak = Vec::new();
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);
    let mut total_callbacks = 0usize;
    let mut total_heap_calls = 0u64;

    // Install P_0 and P_1 while stopped -> retire ring full (len = 1), P_1 active.
    let p0 = Arc::new(compile(&p_base.doc, &p_base.media, &factory, &NoPlugins, config).unwrap());
    submit_tracked(Arc::clone(&p0), &mut handle, &mut weak);
    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(peak, 0.0);

    let p1 = Arc::new(
        recompile(
            &p_base.doc,
            &p_base.media,
            &factory,
            &NoPlugins,
            config,
            &p0,
        )
        .unwrap(),
    );
    drop(p0);
    let gen_p1 = submit_tracked(Arc::clone(&p1), &mut handle, &mut weak);
    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(peak, 0.0);
    assert_eq!(retired.len(), RETIRE_CAP);
    assert!(!engine.has_held_plan());

    // Same-boundary burst while saturated and stopped: [R_rate, R_incomplete, P_B] fills PLAN_CAP (3),
    // and a 4th submission (R_overflow) is rejected on the control thread with SinkError::QueueFull.
    let r_rate = build_rejected_plan(RejectionKind::WrongRate, &p_base, &factory, config);
    let r_incomplete =
        build_rejected_plan(RejectionKind::IncompletePrelink, &p_base, &factory, config);
    let p_b = Arc::new(
        recompile(
            &p_base.doc,
            &p_base.media,
            &factory,
            &NoPlugins,
            config,
            &p1,
        )
        .unwrap(),
    );
    drop(p1);

    submit_tracked(r_rate, &mut handle, &mut weak);
    submit_tracked(r_incomplete, &mut handle, &mut weak);
    submit_tracked(p_b, &mut handle, &mut weak);

    // Control-side QueueFull rejection: plan must be dropped immediately on caller thread.
    let r_overflow =
        Arc::new(compile(&p_base.doc, &p_base.media, &factory, &NoPlugins, config).unwrap());
    let overflow_weak = Arc::downgrade(&r_overflow);
    let err = handle.submit_plan(r_overflow);
    assert_eq!(err, Err(SinkError::QueueFull));
    assert!(
        overflow_weak.upgrade().is_none(),
        "QueueFull-rejected plan must be dropped immediately on control thread"
    );

    // Single callback while saturated: R_rate enters holding; R_incomplete & P_B stay queued; P_1 stays active.
    let (calls, peak) = guarded_block(&mut engine, &mut l, &mut r);
    total_callbacks += 1;
    total_heap_calls += calls;
    assert_eq!(peak, 0.0);
    assert_eq!(total_heap_calls, 0);
    assert!(engine.has_held_plan());
    assert_eq!(retired.len(), RETIRE_CAP);
    assert_eq!(handle.installed_generation(), Some(gen_p1));
    assert_eq!(handle.status().snapshot().missed_plan_count, 1);
    assert_eq!(live_count(&weak), 5);

    // Tear down while still saturated and stopped, using background Collector to drain retired queue.
    let collector = Collector::spawn(retired).unwrap();
    drop(handle);
    drop(engine);
    let mut returned_queue = collector.stop().unwrap();
    assert!(returned_queue.is_empty());
    assert_eq!(returned_queue.drain(), 0);
    assert_eq!(live_count(&weak), 0);
    assert_eq!(factory.drops(), factory.created());

    eprintln!(
        "e34_same_boundary_collector_teardown retire_cap={RETIRE_CAP} plan_cap={PLAN_CAP} tracked_plans={} queue_full_dropped_immediately=true total_callbacks={total_callbacks} callback_heap_calls={total_heap_calls} live_before_teardown=5 live_after_teardown=0 probe_created={} probe_dropped={}",
        weak.len(),
        factory.created(),
        factory.drops()
    );
}
