//! E22 (#186): measure plan retirement with populated MIDI/FX plans versus
//! empty plans under repeated consumer stalls, count generations and retained
//! references exactly, and bound retained references after drain.

mod common;

use std::collections::BTreeSet;
use std::hint::black_box;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Weak};

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::{BuiltinKind, Document, ParamValues, Passthrough, TrackId};
use rizz_engine::automation::{Lane, Lanes, Parameter, Point, Shape};
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rizz_engine::{
    DspProcessorFactory, Engine, EngineConfig, NoPlugins, RenderPlan, alloc_guard, compile,
    recompile,
};
use serde_json::{Value, json};

const BLOCK: usize = 128;
const BATCHES: usize = 12;
const CANDIDATES_PER_BATCH: usize = 3;
const TOTAL_CANDIDATES: usize = 1 + BATCHES * CANDIDATES_PER_BATCH; // 37
const STALL_BATCHES: usize = 5;
const PLAN_QUEUE_CAPACITY: usize = 64;
const MAX_RECOVERY_CALLBACKS: usize = 64;
const PATTERN_KEY: &str = "org.rizzdaw.pattern";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkloadKind {
    EmptyControl,
    PopulatedMidiFxCompile,
    PopulatedMidiFxRecompile,
}

impl WorkloadKind {
    const fn as_str(self) -> &'static str {
        match self {
            Self::EmptyControl => "empty_control",
            Self::PopulatedMidiFxCompile => "populated_midi_fx_compile",
            Self::PopulatedMidiFxRecompile => "populated_midi_fx_recompile",
        }
    }

    const fn is_populated(self) -> bool {
        !matches!(self, Self::EmptyControl)
    }
}

struct PopulatedFixture {
    proj: Proj,
    bass_track: TrackId,
    bass_filter_id: rizz_core::DeviceId,
    bass_gain_id: rizz_core::DeviceId,
}

fn midi_pattern(chords: &[[u8; 3]], preset: &str, velocity: u8) -> Value {
    let mut notes = Vec::new();
    for (beat, chord) in chords.iter().enumerate() {
        for &key in chord {
            notes.push(json!({
                "start": beat as i64 * BEAT,
                "duration": 840,
                "key": key,
                "velocity": velocity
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
                    "preset": preset,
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

fn build_populated_midi_fx_fixture() -> PopulatedFixture {
    let mut proj = Proj::new();
    let bar_frames = 96_000usize; // 1 bar at 120 BPM / 48 kHz

    // Return bus with Reverb (100% wet).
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

    // Track 1: Polyphonic Inspire synth MIDI chord clip + automated Filter + Compressor + Send.
    let chord_backing = proj.mono(dc(0.0, bar_frames));
    let chord_clip = clip(chord_backing, 0, BAR).with_passthrough(Passthrough::from_json(
        midi_pattern(
            &[[60, 64, 67], [62, 65, 69], [59, 62, 67], [60, 64, 72]],
            "Mosaic",
            96,
        )
        .to_string(),
    ));
    let synth_filter =
        builtin(BuiltinKind::Filter).with_params(ParamValues::new().with("freq_hz", 500.0));
    let synth_comp = builtin(BuiltinKind::Compressor);
    let synth_track_base = track(vec![chord_clip])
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

    // Track 2: Secondary MIDI synth bass/pad clip + Filter + GainPan + Send.
    // Edited across plan candidates (parameter mutation + optional extra insert churn).
    let bass_backing = proj.mono(dc(0.0, bar_frames));
    let bass_clip = clip(bass_backing, 0, BAR).with_passthrough(Passthrough::from_json(
        midi_pattern(
            &[[36, 43, 48], [38, 45, 50], [43, 50, 55], [36, 43, 48]],
            "Mosaic",
            88,
        )
        .to_string(),
    ));
    let bass_filter =
        builtin(BuiltinKind::Filter).with_params(ParamValues::new().with("freq_hz", 1200.0));
    let bass_gain =
        builtin(BuiltinKind::GainPan).with_params(ParamValues::new().with("gain_db", -3.0));
    let bass_filter_id = bass_filter.id();
    let bass_gain_id = bass_gain.id();
    let bass_track_obj = Patch {
        sends: vec![Send {
            target: return_bus,
            db: -6.0,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    }
    .apply(&track(vec![bass_clip]).with_devices(vec![Arc::new(bass_filter), Arc::new(bass_gain)]))
    .unwrap();
    let bass_track = proj.add_track(bass_track_obj);

    // Master bus: Compressor + GainPan (-6 dB).
    let master = proj.doc.master().as_ref().clone().with_devices(vec![
        Arc::new(builtin(BuiltinKind::Compressor)),
        Arc::new(
            builtin(BuiltinKind::GainPan).with_params(ParamValues::new().with("gain_db", -6.0)),
        ),
    ]);
    proj.doc = proj.doc.clone().with_master(Arc::new(master));
    proj.set_loop(0, BAR);

    PopulatedFixture {
        proj,
        bass_track,
        bass_filter_id,
        bass_gain_id,
    }
}

fn mutated_populated_doc(fixture: &PopulatedFixture, candidate_idx: usize) -> Document {
    let base = fixture.proj.track(fixture.bass_track);
    let freq_hz = 1200.0 + ((candidate_idx % 7) as f32) * 250.0;
    let mut devices = Vec::with_capacity(3);
    for dev in base.devices() {
        if dev.id() == fixture.bass_filter_id {
            let updated = dev
                .as_ref()
                .clone()
                .with_params(ParamValues::new().with("freq_hz", freq_hz));
            devices.push(Arc::new(updated));
        } else if dev.id() == fixture.bass_gain_id {
            devices.push(Arc::clone(dev));
        }
    }
    // On odd candidates, insert a fresh transient GainPan slot (new DeviceId)
    // so recompile exercises both persistent DSP handover and retired-device drops.
    if candidate_idx % 2 == 1 {
        let trim =
            builtin(BuiltinKind::GainPan).with_params(ParamValues::new().with("gain_db", -1.5));
        devices.push(Arc::new(trim));
    }
    let updated_track = base.with_devices(devices);
    let tracks = fixture
        .proj
        .doc
        .tracks()
        .iter()
        .map(|t| {
            if t.id() == fixture.bass_track {
                Arc::new(updated_track.clone())
            } else {
                Arc::clone(t)
            }
        })
        .collect();
    fixture.proj.doc.clone().with_tracks(tracks)
}

#[derive(Clone, Debug)]
struct BatchRow {
    batch: usize,
    submitted_total: usize,
    active_idx: Option<usize>,
    installed_idx: Option<usize>,
    retired_len: usize,
    held: bool,
    missed: u64,
    live: usize,
    freed: usize,
    popped_total: usize,
    peak_amp: f32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct PostDrainAudit {
    live_generations: usize,
    stale_retained: usize,
    active_strong_count: usize,
    retired_len: usize,
    has_held_plan: bool,
}

fn audit_post_drain(
    weak: &[(u64, Weak<RenderPlan>)],
    engine: &Engine,
    retired: &rizz_engine::RetireQueue,
) -> Result<PostDrainAudit, PostDrainAudit> {
    let live_generations = weak.iter().filter(|(_, w)| w.strong_count() > 0).count();
    let stale_retained = weak
        .iter()
        .take(weak.len().saturating_sub(1))
        .filter(|(_, w)| w.strong_count() > 0)
        .count();
    let active_strong_count = weak.last().map_or(0, |(_, w)| w.strong_count());
    let audit = PostDrainAudit {
        live_generations,
        stale_retained,
        active_strong_count,
        retired_len: retired.len(),
        has_held_plan: engine.has_held_plan(),
    };
    if audit.live_generations <= 1
        && audit.stale_retained == 0
        && audit.active_strong_count == 1
        && audit.retired_len == 0
        && !audit.has_held_plan
    {
        Ok(audit)
    } else {
        Err(audit)
    }
}

struct ScenarioResult {
    kind: WorkloadKind,
    capacity: usize,
    rows: Vec<BatchRow>,
    callback_heap_calls: u64,
    control_drop_dealloc_calls: u64,
    popped_generations: Vec<u64>,
    recovery_callbacks: usize,
    post_drain_audit: PostDrainAudit,
    post_drain_peak_amp: f32,
    non_finite_samples: usize,
    final_live_after_drop: usize,
    total_candidates: usize,
    final_active_idx: Option<usize>,
    final_installed_idx: Option<usize>,
}

fn guarded_block(engine: &mut Engine, l: &mut [f32], r: &mut [f32]) -> (u64, f32, usize) {
    let ((), calls) = alloc_guard::count_allocations(|| {
        let mut out: [&mut [f32]; 2] = [&mut l[..], &mut r[..]];
        engine.process_block(&mut out, BLOCK);
    });
    let mut peak = 0.0f32;
    let mut non_finite = 0usize;
    for &s in l.iter().chain(r.iter()) {
        if !s.is_finite() {
            non_finite += 1;
        } else {
            peak = peak.max(s.abs());
        }
    }
    (calls, peak, non_finite)
}

fn gen_to_idx(weak: &[(u64, Weak<RenderPlan>)], gen_id: Option<u64>) -> Option<usize> {
    let target = gen_id?;
    weak.iter().position(|(g, _)| *g == target)
}

fn compile_candidate(
    kind: WorkloadKind,
    empty_proj: &Proj,
    populated: &PopulatedFixture,
    factory: &DspProcessorFactory,
    cfg: EngineConfig,
    candidate_idx: usize,
    previous: Option<&RenderPlan>,
) -> RenderPlan {
    match kind {
        WorkloadKind::EmptyControl => {
            compile(&empty_proj.doc, &empty_proj.media, factory, &NoPlugins, cfg).unwrap()
        }
        WorkloadKind::PopulatedMidiFxCompile => {
            let doc = mutated_populated_doc(populated, candidate_idx);
            compile(&doc, &populated.proj.media, factory, &NoPlugins, cfg).unwrap()
        }
        WorkloadKind::PopulatedMidiFxRecompile => {
            let doc = mutated_populated_doc(populated, candidate_idx);
            match previous {
                Some(prev) => {
                    recompile(&doc, &populated.proj.media, factory, &NoPlugins, cfg, prev).unwrap()
                }
                None => compile(&doc, &populated.proj.media, factory, &NoPlugins, cfg).unwrap(),
            }
        }
    }
}

fn run_scenario(kind: WorkloadKind, capacity: usize) -> ScenarioResult {
    let mut config = EngineConfig::new(SR, BLOCK);
    config.plan_queue_capacity = PLAN_QUEUE_CAPACITY;
    config.retire_queue_capacity = capacity;

    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);

    let empty_proj = Proj::new();
    let populated = build_populated_midi_fx_fixture();
    let factory = DspProcessorFactory::new();

    let mut weak: Vec<(u64, Weak<RenderPlan>)> = Vec::with_capacity(TOTAL_CANDIDATES);
    let mut last_submitted: Option<Arc<RenderPlan>> = None;
    let mut rows = Vec::with_capacity(BATCHES);
    let mut callback_heap_calls = 0u64;
    let mut control_drop_dealloc_calls = 0u64;
    let mut popped_generations = Vec::with_capacity(TOTAL_CANDIDATES);
    let mut non_finite_samples = 0usize;
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);

    let submit_candidate =
        |candidate_idx: usize,
         handle: &mut rizz_engine::EngineHandle,
         weak: &mut Vec<(u64, Weak<RenderPlan>)>,
         last_submitted: &mut Option<Arc<RenderPlan>>| {
            let prev_ref = match kind {
                WorkloadKind::PopulatedMidiFxRecompile => last_submitted.as_deref(),
                WorkloadKind::EmptyControl | WorkloadKind::PopulatedMidiFxCompile => None,
            };
            let plan = Arc::new(compile_candidate(
                kind,
                &empty_proj,
                &populated,
                &factory,
                config,
                candidate_idx,
                prev_ref,
            ));
            weak.push((plan.generation(), Arc::downgrade(&plan)));
            if matches!(kind, WorkloadKind::PopulatedMidiFxRecompile) {
                *last_submitted = Some(Arc::clone(&plan));
            }
            handle.submit_plan(plan).unwrap();
        };

    // Initial plan + start playback.
    let mut next_idx = 0usize;
    submit_candidate(next_idx, &mut handle, &mut weak, &mut last_submitted);
    next_idx += 1;
    handle.transport(TransportCmd::Play).unwrap();
    let (calls, _, nf) = guarded_block(&mut engine, &mut l, &mut r);
    callback_heap_calls += calls;
    non_finite_samples += nf;
    assert!(
        engine.active_plan().is_some(),
        "initial plan did not install"
    );

    // Repeated consumer-stall batches.
    for batch in 0..BATCHES {
        for _ in 0..CANDIDATES_PER_BATCH {
            submit_candidate(next_idx, &mut handle, &mut weak, &mut last_submitted);
            next_idx += 1;
        }
        let (calls, peak_amp, nf) = guarded_block(&mut engine, &mut l, &mut r);
        callback_heap_calls += calls;
        non_finite_samples += nf;

        // Stall consumer completely for STALL_BATCHES, then allow only 1 pop per batch.
        if batch >= STALL_BATCHES
            && let Some(plan) = retired.pop()
        {
            popped_generations.push(plan.generation());
            let ((), drop_calls) = alloc_guard::count_allocations(|| drop(plan));
            control_drop_dealloc_calls += drop_calls;
        }

        let live = weak.iter().filter(|(_, w)| w.strong_count() > 0).count();
        let freed = weak.len() - live;
        assert_eq!(live + freed, weak.len());
        rows.push(BatchRow {
            batch,
            submitted_total: weak.len(),
            active_idx: gen_to_idx(&weak, engine.active_plan().map(|p| p.generation())),
            installed_idx: gen_to_idx(&weak, handle.installed_generation()),
            retired_len: retired.len(),
            held: engine.has_held_plan(),
            missed: handle.status().snapshot().missed_plan_count,
            live,
            freed,
            popped_total: popped_generations.len(),
            peak_amp,
        });
    }

    // Release control-side recompile reference before controlled drain & recovery.
    drop(last_submitted);

    let last_gen = weak.last().unwrap().0;
    let mut recovery_callbacks = 0usize;
    loop {
        while let Some(plan) = retired.pop() {
            popped_generations.push(plan.generation());
            let ((), drop_calls) = alloc_guard::count_allocations(|| drop(plan));
            control_drop_dealloc_calls += drop_calls;
        }
        let settled = engine.active_plan().map(|p| p.generation()) == Some(last_gen)
            && handle.installed_generation() == Some(last_gen)
            && !engine.has_held_plan()
            && retired.is_empty();
        if settled {
            break;
        }
        assert!(
            recovery_callbacks < MAX_RECOVERY_CALLBACKS,
            "scenario {}/cap={capacity} did not settle within {MAX_RECOVERY_CALLBACKS} recovery callbacks",
            kind.as_str()
        );
        let (calls, _, nf) = guarded_block(&mut engine, &mut l, &mut r);
        callback_heap_calls += calls;
        non_finite_samples += nf;
        recovery_callbacks += 1;
    }

    // Post-drain audit while engine is still alive and playing.
    let post_drain_audit = audit_post_drain(&weak, &engine, &retired)
        .expect("post-drain retained reference bound violated");

    // Verify one more audio block after drain renders cleanly on the final plan.
    let (calls, post_drain_peak_amp, nf) = guarded_block(&mut engine, &mut l, &mut r);
    callback_heap_calls += calls;
    non_finite_samples += nf;

    let final_active_idx = gen_to_idx(&weak, engine.active_plan().map(|p| p.generation()));
    let final_installed_idx = gen_to_idx(&weak, handle.installed_generation());

    // Final teardown: drop handle and engine, verify zero retained references.
    drop(handle);
    drop(engine);
    let final_live_after_drop = weak.iter().filter(|(_, w)| w.strong_count() > 0).count();

    ScenarioResult {
        kind,
        capacity,
        rows,
        callback_heap_calls,
        control_drop_dealloc_calls,
        popped_generations,
        recovery_callbacks,
        post_drain_audit,
        post_drain_peak_amp,
        non_finite_samples,
        final_live_after_drop,
        total_candidates: weak.len(),
        final_active_idx,
        final_installed_idx,
    }
}

fn print_result(res: &ScenarioResult) {
    let max_retired = res.rows.iter().map(|r| r.retired_len).max().unwrap();
    let max_live = res.rows.iter().map(|r| r.live).max().unwrap();
    let held_rows = res.rows.iter().filter(|r| r.held).count();
    let first_held_batch = res.rows.iter().find(|r| r.held).map(|r| r.batch);
    let final_batch = res.rows.last().unwrap();
    let max_batch_peak = res.rows.iter().map(|r| r.peak_amp).fold(0.0f32, f32::max);
    let unique_popped = res
        .popped_generations
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .len();

    eprintln!(
        "e22_summary workload={} capacity={} candidates={} max_retired_len={} held_rows={}/{} first_held_batch={:?} pre_drain_active_idx={:?} pre_drain_missed={} peak_live={} pre_drain_live={} pre_drain_freed={} recovery_callbacks={} post_drain_active_idx={:?} post_drain_installed_idx={:?} post_drain_live={} post_drain_stale={} post_drain_active_strong={} post_drain_retired_len={} post_drain_held={} popped_total={} unique_popped={} callback_heap_calls={} control_drop_dealloc_calls={} max_batch_peak={:.6} post_drain_peak={:.6} non_finite={} final_live_after_drop={}",
        res.kind.as_str(),
        res.capacity,
        res.total_candidates,
        max_retired,
        held_rows,
        res.rows.len(),
        first_held_batch,
        final_batch.active_idx,
        final_batch.missed,
        max_live,
        final_batch.live,
        final_batch.freed,
        res.recovery_callbacks,
        res.final_active_idx,
        res.final_installed_idx,
        res.post_drain_audit.live_generations,
        res.post_drain_audit.stale_retained,
        res.post_drain_audit.active_strong_count,
        res.post_drain_audit.retired_len,
        res.post_drain_audit.has_held_plan,
        res.popped_generations.len(),
        unique_popped,
        res.callback_heap_calls,
        res.control_drop_dealloc_calls,
        max_batch_peak,
        res.post_drain_peak_amp,
        res.non_finite_samples,
        res.final_live_after_drop,
    );
    for row in &res.rows {
        eprintln!(
            "e22_row workload={} capacity={} batch={} submitted={} active_idx={:?} installed_idx={:?} retired_len={} held={} missed={} live={} freed={} popped={} peak={:.6}",
            res.kind.as_str(),
            res.capacity,
            row.batch,
            row.submitted_total,
            row.active_idx,
            row.installed_idx,
            row.retired_len,
            row.held,
            row.missed,
            row.live,
            row.freed,
            row.popped_total,
            row.peak_amp,
        );
    }
}

fn assert_common_invariants(res: &ScenarioResult) {
    assert_eq!(res.total_candidates, TOTAL_CANDIDATES);
    assert_eq!(res.rows.len(), BATCHES);
    assert_eq!(
        res.callback_heap_calls,
        0,
        "{}/cap={} had callback allocations or frees",
        res.kind.as_str(),
        res.capacity
    );
    assert_eq!(res.non_finite_samples, 0);
    assert!(
        res.rows.iter().all(|r| r.retired_len <= res.capacity),
        "retire ring exceeded configured capacity"
    );
    assert_eq!(res.final_active_idx, Some(TOTAL_CANDIDATES - 1));
    assert_eq!(res.final_installed_idx, Some(TOTAL_CANDIDATES - 1));
    assert_eq!(res.post_drain_audit.live_generations, 1);
    assert_eq!(res.post_drain_audit.stale_retained, 0);
    assert_eq!(res.post_drain_audit.active_strong_count, 1);
    assert_eq!(res.post_drain_audit.retired_len, 0);
    assert!(!res.post_drain_audit.has_held_plan);
    assert_eq!(res.popped_generations.len(), TOTAL_CANDIDATES - 1);
    let unique_popped = res
        .popped_generations
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .len();
    assert_eq!(unique_popped, TOTAL_CANDIDATES - 1);
    assert_eq!(res.final_live_after_drop, 0);

    let max_batch_peak = res.rows.iter().map(|r| r.peak_amp).fold(0.0f32, f32::max);
    if res.kind.is_populated() {
        assert!(
            max_batch_peak > 0.01,
            "{}/cap={} expected nonzero MIDI/FX audio during stalled batches, got {max_batch_peak}",
            res.kind.as_str(),
            res.capacity
        );
        assert!(
            res.post_drain_peak_amp > 0.01,
            "{}/cap={} expected nonzero MIDI/FX audio after drain, got {}",
            res.kind.as_str(),
            res.capacity,
            res.post_drain_peak_amp
        );
    } else {
        assert_eq!(max_batch_peak, 0.0);
        assert_eq!(res.post_drain_peak_amp, 0.0);
    }
}

#[test]
fn populated_midi_fx_vs_empty_retirement_under_consumer_stalls_bounds_retained_refs() {
    assert!(alloc_guard::is_installed());

    let workloads = [
        WorkloadKind::EmptyControl,
        WorkloadKind::PopulatedMidiFxCompile,
        WorkloadKind::PopulatedMidiFxRecompile,
    ];

    for capacity in [2usize, 8usize] {
        let mut results = Vec::new();
        for kind in workloads {
            let res = run_scenario(kind, capacity);
            print_result(&res);
            assert_common_invariants(&res);
            results.push(res);
        }

        // Exact numerical equivalence of queue/generation bounds between empty
        // control and both populated MIDI/FX workloads.
        let empty = &results[0];
        let pop_compile = &results[1];
        let pop_recompile = &results[2];

        for (lhs, rhs) in [(empty, pop_compile), (empty, pop_recompile)] {
            assert_eq!(lhs.rows.len(), rhs.rows.len());
            for (a, b) in lhs.rows.iter().zip(rhs.rows.iter()) {
                assert_eq!(a.active_idx, b.active_idx);
                assert_eq!(a.installed_idx, b.installed_idx);
                assert_eq!(a.retired_len, b.retired_len);
                assert_eq!(a.held, b.held);
                assert_eq!(a.missed, b.missed);
                assert_eq!(a.live, b.live);
                assert_eq!(a.freed, b.freed);
                assert_eq!(a.popped_total, b.popped_total);
            }
            assert_eq!(lhs.recovery_callbacks, rhs.recovery_callbacks);
        }

        // Expected exact queue numbers for this deterministic schedule.
        let expected_first_held = if capacity == 2 { 0 } else { 2 };
        let expected_held_rows = if capacity == 2 { 12 } else { 10 };
        let expected_pre_drain_active = if capacity == 2 { 3 } else { 9 };
        let expected_pre_drain_retired = capacity - 1;
        for res in &results {
            let first_held = res.rows.iter().find(|r| r.held).unwrap().batch;
            let held_rows = res.rows.iter().filter(|r| r.held).count();
            let last_batch = res.rows.last().unwrap();
            assert_eq!(first_held, expected_first_held);
            assert_eq!(held_rows, expected_held_rows);
            assert_eq!(last_batch.active_idx, Some(expected_pre_drain_active));
            assert_eq!(last_batch.retired_len, expected_pre_drain_retired);
            assert_eq!(last_batch.missed, 7);
            assert_eq!(last_batch.live, 30);
            assert_eq!(last_batch.freed, 7);
        }

        // Populated MIDI/FX plans must own substantially more heap-freed state
        // on the control thread than the empty control.
        assert!(
            pop_compile.control_drop_dealloc_calls > empty.control_drop_dealloc_calls * 5,
            "expected populated compile control-thread drop deallocs ({}) >> empty ({})",
            pop_compile.control_drop_dealloc_calls,
            empty.control_drop_dealloc_calls
        );
        assert!(
            pop_recompile.control_drop_dealloc_calls > empty.control_drop_dealloc_calls * 5,
            "expected populated recompile control-thread drop deallocs ({}) >> empty ({})",
            pop_recompile.control_drop_dealloc_calls,
            empty.control_drop_dealloc_calls
        );
    }
}

#[test]
fn negative_controls_prove_retained_ref_accounting_and_alloc_guard_sensitivity() {
    assert!(alloc_guard::is_installed());

    // Negative control 1: allocation guard catches controlled heap allocation
    // and panics under assert_no_alloc.
    let ((), alloc_calls) = alloc_guard::count_allocations(|| {
        let mut v: Vec<u64> = Vec::with_capacity(64);
        v.push(black_box(42));
        black_box(&v);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >=2 alloc/dealloc calls, got {alloc_calls}"
    );
    let alloc_panicked = catch_unwind(AssertUnwindSafe(|| {
        alloc_guard::assert_no_alloc(|| {
            let v: Vec<u64> = Vec::with_capacity(32);
            black_box(v);
        });
    }))
    .is_err();
    assert!(
        alloc_panicked,
        "assert_no_alloc did not panic on Vec allocation"
    );

    // Negative control 2: deallocation-only sensitivity on final Arc<RenderPlan>
    // drop (empty vs populated MIDI/FX). Proves an accidental audio-thread drop
    // of either plan would trip the allocation guard.
    let empty_proj = Proj::new();
    let populated = build_populated_midi_fx_fixture();
    let factory = DspProcessorFactory::new();
    let config = EngineConfig::new(SR, BLOCK);

    let empty_plan = Arc::new(
        compile(
            &empty_proj.doc,
            &empty_proj.media,
            &factory,
            &NoPlugins,
            config,
        )
        .unwrap(),
    );
    let pop_plan = Arc::new(
        compile(
            &populated.proj.doc,
            &populated.proj.media,
            &factory,
            &NoPlugins,
            config,
        )
        .unwrap(),
    );
    let ((), empty_drop_calls) = alloc_guard::count_allocations(|| drop(empty_plan));
    let ((), pop_drop_calls) = alloc_guard::count_allocations(|| drop(pop_plan));
    assert!(
        empty_drop_calls > 0,
        "final drop of empty RenderPlan was not detected by alloc_guard"
    );
    assert!(
        pop_drop_calls > empty_drop_calls * 5,
        "expected populated RenderPlan drop deallocs ({pop_drop_calls}) >> empty ({empty_drop_calls})"
    );

    let pop_plan_for_panic = Arc::new(
        compile(
            &populated.proj.doc,
            &populated.proj.media,
            &factory,
            &NoPlugins,
            config,
        )
        .unwrap(),
    );
    let drop_panicked = catch_unwind(AssertUnwindSafe(|| {
        alloc_guard::assert_no_alloc(|| {
            drop(pop_plan_for_panic);
        });
    }))
    .is_err();
    assert!(
        drop_panicked,
        "assert_no_alloc did not panic on final populated RenderPlan drop"
    );

    // Negative control 3: retained-reference accounting sensitivity.
    // (a) Undrained stall must fail the post-drain audit.
    // (b) Holding one external Arc clone of a retired populated plan across
    //     drain must fail the post-drain audit with live=2, stale=1; dropping
    //     that clone must restore live=1, stale=0.
    let mut stall_cfg = EngineConfig::new(SR, BLOCK);
    stall_cfg.plan_queue_capacity = PLAN_QUEUE_CAPACITY;
    stall_cfg.retire_queue_capacity = 2;
    let parts = Engine::create(stall_cfg).unwrap();
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);
    let (mut l, mut r) = (vec![0.0f32; BLOCK], vec![0.0f32; BLOCK]);

    let mut weak = Vec::new();
    let mut leaked_clone: Option<Arc<RenderPlan>> = None;
    for i in 0..4usize {
        let doc = mutated_populated_doc(&populated, i);
        let plan = Arc::new(
            compile(&doc, &populated.proj.media, &factory, &NoPlugins, stall_cfg).unwrap(),
        );
        weak.push((plan.generation(), Arc::downgrade(&plan)));
        if i == 1 {
            leaked_clone = Some(Arc::clone(&plan));
        }
        handle.submit_plan(plan).unwrap();
        if i == 0 {
            let (calls, _, _) = guarded_block(&mut engine, &mut l, &mut r);
            assert_eq!(calls, 0);
        }
    }
    // One block with 3 candidates fills retire(2) + holding(1).
    let (calls, _, _) = guarded_block(&mut engine, &mut l, &mut r);
    assert_eq!(calls, 0);

    let undrained = audit_post_drain(&weak, &engine, &retired)
        .expect_err("undrained stall must fail post-drain audit");
    assert_eq!(undrained.live_generations, 4);
    assert_eq!(undrained.stale_retained, 3);
    assert_eq!(undrained.retired_len, 2);
    assert!(undrained.has_held_plan);

    // Now drain completely while still holding `leaked_clone`.
    loop {
        retired.drain();
        if !engine.has_held_plan() && retired.is_empty() {
            break;
        }
        let (calls, _, _) = guarded_block(&mut engine, &mut l, &mut r);
        assert_eq!(calls, 0);
    }

    let with_leak = audit_post_drain(&weak, &engine, &retired)
        .expect_err("external retained Arc clone must fail post-drain audit");
    assert_eq!(with_leak.live_generations, 2);
    assert_eq!(with_leak.stale_retained, 1);
    assert_eq!(with_leak.retired_len, 0);
    assert!(!with_leak.has_held_plan);

    // Drop the leaked clone and verify audit passes immediately.
    drop(leaked_clone);
    let after_release = audit_post_drain(&weak, &engine, &retired)
        .expect("post-drain audit must pass after releasing external clone");
    assert_eq!(after_release.live_generations, 1);
    assert_eq!(after_release.stale_retained, 0);
    assert_eq!(after_release.active_strong_count, 1);

    eprintln!(
        "e22_negative_control alloc_guard_installed=true vec_alloc_calls={alloc_calls} alloc_panicked={alloc_panicked} empty_plan_drop_deallocs={empty_drop_calls} populated_plan_drop_deallocs={pop_drop_calls} drop_panicked={drop_panicked} undrained_live={} undrained_stale={} undrained_retired_len={} undrained_held={} leaked_live={} leaked_stale={} after_release_live={} after_release_stale={}",
        undrained.live_generations,
        undrained.stale_retained,
        undrained.retired_len,
        undrained.has_held_plan,
        with_leak.live_generations,
        with_leak.stale_retained,
        after_release.live_generations,
        after_release.stale_retained,
    );
}
