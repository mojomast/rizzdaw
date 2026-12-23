//! E20 (#187): transport command queue overflow, refused-seek non-displacement,
//! bounded recovery, and negative control under the RT allocation guard.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::Ticks;
use rizz_core::engine_api::{EngineCommandSink, SinkError, TransportCmd};
use rizz_engine::{Engine, EngineConfig};

const BLOCK: usize = 64;
const DEFAULT_CMD_CAP: usize = 256;
const RAMP_LEN: usize = 120_000;
const RAMP_SCALE: f32 = 131_072.0; // 2^17; exact in f32 for all k < 120_000

const ACCEPTED_TICK: i64 = BEAT; // 960 ticks = 24,000 samples at 48 kHz / 120 BPM
const ACCEPTED_SAMPLES: i64 = 24_000;
const REFUSED_TICK: i64 = 3 * BEAT; // 2,880 ticks = 72,000 samples
const REFUSED_SAMPLES: i64 = 72_000;
const REUSE_TICK: i64 = 2 * BEAT; // 1,920 ticks = 48,000 samples
const REUSE_SAMPLES: i64 = 48_000;
const STOPPED_RECOVERY_TICK: i64 = BAR; // 3,840 ticks = 96,000 samples
const STOPPED_RECOVERY_SAMPLES: i64 = 96_000;

fn ramp(len: usize) -> Vec<f32> {
    (0..len).map(|k| k as f32 / RAMP_SCALE).collect()
}

fn ramp_project() -> Proj {
    let mut p = Proj::new();
    let m = p.mono(ramp(RAMP_LEN));
    p.add_track(hard_left(track(vec![clip(m, 0, 5 * BAR)])));
    p
}

fn guarded_block(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<f32>, u64) {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    let allocs = {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        let ((), n) = common::alloc_guard::count_allocations(|| {
            engine.process_block(&mut out, frames);
        });
        n
    };
    assert_eq!(
        allocs, 0,
        "real-time violation: {allocs} allocator call(s) inside process_block"
    );
    (l, r, allocs)
}

fn assert_ramp_slice(samples: &[f32], start_sample: i64) {
    for (i, &v) in samples.iter().enumerate() {
        let expected = (start_sample as usize + i) as f32 / RAMP_SCALE;
        assert_eq!(
            v.to_bits(),
            expected.to_bits(),
            "sample {i} at timeline offset {start_sample}: got {v}, expected {expected}"
        );
    }
}

#[test]
fn overflow_refused_seek_cannot_displace_accepted_position_and_recovers() {
    assert!(
        common::alloc_guard::is_installed(),
        "CountingAllocator must be active for RT allocation guard"
    );

    let config = EngineConfig::new(SR, BLOCK);
    assert_eq!(config.command_queue_capacity, DEFAULT_CMD_CAP);
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle) = (parts.engine, parts.handle);

    let project = ramp_project();
    let plan = Arc::new(project.compile(BLOCK));
    let gen1 = plan.generation();
    handle.submit_plan(plan).unwrap();

    let mut total_allocs = 0u64;
    let (l0, _, a0) = guarded_block(&mut engine, BLOCK);
    total_allocs += a0;
    assert!(l0.iter().all(|&s| s == 0.0), "stopped before playback");
    assert_eq!(handle.installed_generation(), Some(gen1));
    assert_eq!(engine.position_samples(), 0);

    engine.start_without_fade();
    let (l1, _, a1) = guarded_block(&mut engine, BLOCK);
    total_allocs += a1;
    assert_eq!(engine.position_samples(), BLOCK as i64);
    assert_eq!(handle.status().snapshot().position_samples, BLOCK as i64);
    assert_ramp_slice(&l1, 0);

    // Phase 1: saturate the transport command queue to exact capacity (256).
    let mut accepted = 0usize;
    for i in 1..DEFAULT_CMD_CAP {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_TICK)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    // Phase 2: overflow with 64 refused seeks targeting a far-away position.
    const OVERFLOW_ATTEMPTS: usize = 64;
    let mut rejected = 0usize;
    for k in 0..OVERFLOW_ATTEMPTS {
        let res = handle.transport(TransportCmd::Seek(Ticks(REFUSED_TICK + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }
    assert_eq!(rejected, OVERFLOW_ATTEMPTS);
    assert_eq!(
        engine.position_samples(),
        BLOCK as i64,
        "queued commands must not mutate position before callback"
    );

    // Phase 3: drain in 1 guarded callback; accepted seek wins, refused seeks do not displace it.
    let (l_after_overflow, _, a2) = guarded_block(&mut engine, BLOCK);
    total_allocs += a2;
    assert_eq!(engine.position_samples(), ACCEPTED_SAMPLES + BLOCK as i64);
    assert_eq!(
        handle.status().snapshot().position_samples,
        ACCEPTED_SAMPLES + BLOCK as i64
    );
    assert!(handle.status().snapshot().playing);
    assert_ramp_slice(&l_after_overflow, ACCEPTED_SAMPLES);
    assert_eq!(handle.installed_generation(), Some(gen1));
    assert!(!engine.is_faulted());

    // Phase 4: bounded recovery — 1 callback freed queue space; next seek is accepted immediately
    // and takes effect on the very next callback.
    handle
        .transport(TransportCmd::Seek(Ticks(REFUSED_TICK)))
        .unwrap();
    let (l_recovered, _, a3) = guarded_block(&mut engine, BLOCK);
    total_allocs += a3;
    assert_eq!(engine.position_samples(), REFUSED_SAMPLES + BLOCK as i64);
    assert_eq!(
        handle.status().snapshot().position_samples,
        REFUSED_SAMPLES + BLOCK as i64
    );
    assert_ramp_slice(&l_recovered, REFUSED_SAMPLES);
    assert!(!engine.is_faulted());

    // Phase 5: verify full ring capacity is reusable with no leaked slots.
    let mut reuse_accepted = 0usize;
    for i in 1..DEFAULT_CMD_CAP {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        reuse_accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(REUSE_TICK)))
        .unwrap();
    reuse_accepted += 1;
    assert_eq!(reuse_accepted, DEFAULT_CMD_CAP);
    assert_eq!(
        handle.transport(TransportCmd::Seek(Ticks(STOPPED_RECOVERY_TICK))),
        Err(SinkError::QueueFull)
    );
    let (l_reuse, _, a4) = guarded_block(&mut engine, BLOCK);
    total_allocs += a4;
    assert_eq!(engine.position_samples(), REUSE_SAMPLES + BLOCK as i64);
    assert_ramp_slice(&l_reuse, REUSE_SAMPLES);
    assert_eq!(total_allocs, 0);

    println!(
        "E20_PLAYING: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected={rejected} \
         pos_after_overflow={} pos_after_recovery={} reuse_accepted={reuse_accepted} \
         pos_after_reuse={} allocs={total_allocs}",
        ACCEPTED_SAMPLES + BLOCK as i64,
        REFUSED_SAMPLES + BLOCK as i64,
        REUSE_SAMPLES + BLOCK as i64,
    );
}

#[test]
fn stopped_overflow_preserves_accepted_seek_and_recovers() {
    assert!(common::alloc_guard::is_installed());

    let config = EngineConfig::new(SR, BLOCK);
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle) = (parts.engine, parts.handle);

    let project = ramp_project();
    handle
        .submit_plan(Arc::new(project.compile(BLOCK)))
        .unwrap();
    let (_, _, a0) = guarded_block(&mut engine, BLOCK);

    let mut accepted = 0usize;
    for i in 1..DEFAULT_CMD_CAP {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_TICK)))
        .unwrap();
    accepted += 1;

    const OVERFLOW_ATTEMPTS: usize = 16;
    let mut rejected = 0usize;
    for k in 0..OVERFLOW_ATTEMPTS {
        let res = handle.transport(TransportCmd::Seek(Ticks(STOPPED_RECOVERY_TICK + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }

    let (l_stopped, _, a1) = guarded_block(&mut engine, BLOCK);
    assert!(l_stopped.iter().all(|&s| s == 0.0), "stopped output silent");
    assert_eq!(engine.position_samples(), ACCEPTED_SAMPLES);
    assert_eq!(
        handle.status().snapshot().position_samples,
        ACCEPTED_SAMPLES
    );
    assert!(!handle.status().snapshot().playing);

    handle
        .transport(TransportCmd::Seek(Ticks(STOPPED_RECOVERY_TICK)))
        .unwrap();
    let (l_recovered, _, a2) = guarded_block(&mut engine, BLOCK);
    assert!(l_recovered.iter().all(|&s| s == 0.0), "still stopped");
    assert_eq!(engine.position_samples(), STOPPED_RECOVERY_SAMPLES);
    assert_eq!(
        handle.status().snapshot().position_samples,
        STOPPED_RECOVERY_SAMPLES
    );
    assert!(!engine.is_faulted());
    let total_allocs = a0 + a1 + a2;
    assert_eq!(total_allocs, 0);

    println!(
        "E20_STOPPED: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected={rejected} \
         pos_after_overflow={ACCEPTED_SAMPLES} pos_after_recovery={STOPPED_RECOVERY_SAMPLES} \
         allocs={total_allocs}"
    );
}

#[test]
fn overflow_before_plan_install_preserves_accepted_pending_seek() {
    assert!(common::alloc_guard::is_installed());

    const SMALL_CAP: usize = 8;
    let mut config = EngineConfig::new(SR, BLOCK);
    config.command_queue_capacity = SMALL_CAP;
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle) = (parts.engine, parts.handle);

    let mut accepted = 0usize;
    for i in 1..SMALL_CAP {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_TICK)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, SMALL_CAP);

    let mut rejected = 0usize;
    for k in 0..SMALL_CAP {
        let res = handle.transport(TransportCmd::Seek(Ticks(REFUSED_TICK + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }

    // Drain while no plan is installed: pending_seek records the accepted seek only.
    let (l_no_plan, _, a0) = guarded_block(&mut engine, BLOCK);
    assert!(l_no_plan.iter().all(|&s| s == 0.0));
    assert_eq!(engine.position_samples(), 0);
    assert_eq!(handle.installed_generation(), None);

    // Install plan: pending_seek resolves to ACCEPTED_SAMPLES, not REFUSED_SAMPLES.
    let project = ramp_project();
    handle
        .submit_plan(Arc::new(project.compile(BLOCK)))
        .unwrap();
    let (_, _, a1) = guarded_block(&mut engine, BLOCK);
    assert_eq!(engine.position_samples(), ACCEPTED_SAMPLES);

    // Bounded recovery after queue space is available.
    handle
        .transport(TransportCmd::Seek(Ticks(REFUSED_TICK)))
        .unwrap();
    let (_, _, a2) = guarded_block(&mut engine, BLOCK);
    assert_eq!(engine.position_samples(), REFUSED_SAMPLES);
    let total_allocs = a0 + a1 + a2;
    assert_eq!(total_allocs, 0);

    println!(
        "E20_PENDING_PLAN: cap={SMALL_CAP} accepted={accepted} rejected={rejected} \
         pos_after_install={ACCEPTED_SAMPLES} pos_after_recovery={REFUSED_SAMPLES} \
         allocs={total_allocs}"
    );
}

#[test]
fn negative_control_accepted_later_seek_displaces_earlier_seek() {
    assert!(common::alloc_guard::is_installed());

    // Verify the allocation guard itself catches real allocations (negative control on guard).
    let (_, probe_allocs) = common::alloc_guard::count_allocations(|| {
        let b = std::hint::black_box(Box::new(42u64));
        drop(b);
    });
    assert!(
        probe_allocs >= 2,
        "allocation guard must count alloc+dealloc; got {probe_allocs}"
    );

    let config = EngineConfig::new(SR, BLOCK);
    let parts = Engine::create(config).unwrap();
    let (mut engine, mut handle) = (parts.engine, parts.handle);

    let project = ramp_project();
    handle
        .submit_plan(Arc::new(project.compile(BLOCK)))
        .unwrap();
    let (_, _, a0) = guarded_block(&mut engine, BLOCK);

    engine.start_without_fade();
    let (_, _, a1) = guarded_block(&mut engine, BLOCK);
    assert_eq!(engine.position_samples(), BLOCK as i64);

    // Leave 1 slot free after ACCEPTED_TICK so REFUSED_TICK is accepted as command #256.
    let mut accepted = 0usize;
    for i in 1..(DEFAULT_CMD_CAP - 1) {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_TICK)))
        .unwrap();
    accepted += 1;
    handle
        .transport(TransportCmd::Seek(Ticks(REFUSED_TICK)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    // Because REFUSED_TICK was accepted, it DOES displace ACCEPTED_TICK.
    let (l_displaced, _, a2) = guarded_block(&mut engine, BLOCK);
    assert_eq!(engine.position_samples(), REFUSED_SAMPLES + BLOCK as i64);
    assert_eq!(
        handle.status().snapshot().position_samples,
        REFUSED_SAMPLES + BLOCK as i64
    );
    assert_ramp_slice(&l_displaced, REFUSED_SAMPLES);
    assert_ne!(engine.position_samples(), ACCEPTED_SAMPLES + BLOCK as i64);
    let total_allocs = a0 + a1 + a2;
    assert_eq!(total_allocs, 0);

    println!(
        "E20_NEG_CONTROL: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected=0 \
         pos_displaced={} guard_probe_allocs={probe_allocs} callback_allocs={total_allocs}",
        REFUSED_SAMPLES + BLOCK as i64,
    );
}
