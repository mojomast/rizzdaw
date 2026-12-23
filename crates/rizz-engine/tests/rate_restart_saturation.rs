//! E23 (#187): saturate transport commands at an old engine/sample rate,
//! restart through the fresh-rate replacement boundary, and prove neither
//! stale position nor stale generation is acknowledged, with bounded recovery,
//! RT allocation/deallocation guard, and negative controls.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::Ticks;
use rizz_core::engine_api::{EngineCommandSink, SinkError, TransportCmd};
use rizz_engine::{Engine, EngineConfig, EngineHandle, RenderPlan, compile};

const BLOCK: usize = 64;
const DEFAULT_CMD_CAP: usize = 256;
const OLD_SR: u32 = 48_000;
const FRESH_SR_DOWN: u32 = 44_100;
const FRESH_SR_UP: u32 = 96_000;

// 120 BPM, 960 ticks/beat:
//   48,000 Hz -> 24,000 samples/beat
//   44,100 Hz -> 22,050 samples/beat
//   96,000 Hz -> 48,000 samples/beat
const ACCEPTED_BEAT_1: i64 = BEAT; // 960 ticks
const ACCEPTED_BEAT_2: i64 = 2 * BEAT; // 1,920 ticks
const REFUSED_BEAT_3: i64 = 3 * BEAT; // 2,880 ticks
const REFUSED_BEAT_4: i64 = BAR; // 3,840 ticks

const OLD_48K_BEAT_1_SAMPLES: i64 = 24_000;
const FRESH_44K1_BEAT_1_SAMPLES: i64 = 22_050;
const FRESH_44K1_BEAT_3_SAMPLES: i64 = 66_150;
const OLD_48K_BEAT_2_SAMPLES: i64 = 48_000;
const FRESH_96K_BEAT_2_SAMPLES: i64 = 96_000;

const MEDIA_LEN: usize = 250_000;

fn tone_project(sample_rate: u32) -> Proj {
    let mut p = Proj::new();
    let media = p.add_media_native(vec![dc(0.5, MEDIA_LEN)], sample_rate, MEDIA_LEN as u64);
    p.add_track(hard_left(track(vec![clip(media, 0, 6 * BAR)])));
    p
}

fn compile_for_rate(proj: &Proj, sample_rate: u32) -> Arc<RenderPlan> {
    Arc::new(
        compile(
            &proj.doc,
            &proj.media,
            &TestFactory::default(),
            &TestPlugins::default(),
            EngineConfig::new(sample_rate, BLOCK),
        )
        .unwrap(),
    )
}

fn guarded_block(engine: &mut Engine) -> (Vec<f32>, Vec<f32>, Vec<i64>, u64) {
    let (mut l, mut r) = (vec![1.0; BLOCK], vec![1.0; BLOCK]);
    let mut positions = vec![-2i64; BLOCK];
    let allocs = {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        let ((), n) = common::alloc_guard::count_allocations(|| {
            engine.process_block_with_positions(&mut out, BLOCK, &mut positions);
        });
        n
    };
    assert_eq!(
        allocs, 0,
        "real-time violation: {allocs} allocator call(s) inside process_block_with_positions"
    );
    (l, r, positions, allocs)
}

fn assert_contiguous_positions(positions: &[i64], start: i64) {
    for (i, &pos) in positions.iter().enumerate() {
        let expected = start + i as i64;
        assert_eq!(
            pos, expected,
            "frame {i} timeline sample mismatch: got {pos}, expected {expected}"
        );
    }
}

fn submit_plan(handle: &mut EngineHandle, plan: Arc<RenderPlan>) -> u64 {
    let generation = plan.generation();
    handle.submit_plan(plan).unwrap();
    generation
}

#[test]
fn saturated_playing_commands_restart_at_fresh_rate_without_stale_ack() {
    assert!(
        common::alloc_guard::is_installed(),
        "CountingAllocator must be active for RT allocation guard"
    );

    let mut total_allocs = 0u64;
    let old_proj = tone_project(OLD_SR);
    let fresh_proj = tone_project(FRESH_SR_DOWN);

    let old_cfg = EngineConfig::new(OLD_SR, BLOCK);
    assert_eq!(old_cfg.command_queue_capacity, DEFAULT_CMD_CAP);
    let old_parts = Engine::create(old_cfg).unwrap();
    let (mut old_engine, mut old_handle) = (old_parts.engine, old_parts.handle);

    // Install active plan at 48 kHz and advance 1 playing block.
    let old_active_gen = submit_plan(&mut old_handle, compile_for_rate(&old_proj, OLD_SR));
    assert_eq!(
        old_handle.installed_generation(),
        None,
        "submission alone must not acknowledge"
    );
    old_handle.transport(TransportCmd::Play).unwrap();
    let (l_old, _, pos_old, a0) = guarded_block(&mut old_engine);
    total_allocs += a0;
    assert_eq!(old_handle.installed_generation(), Some(old_active_gen));
    assert_eq!(old_engine.position_samples(), BLOCK as i64);
    assert_eq!(old_handle.status().snapshot().sample_rate, OLD_SR);
    assert_contiguous_positions(&pos_old, 0);
    assert!(l_old.iter().any(|&s| s != 0.0));

    // Queue an in-flight old-rate plan without consuming it.
    let old_inflight_plan = compile_for_rate(&old_proj, OLD_SR);
    let old_inflight_gen = submit_plan(&mut old_handle, Arc::clone(&old_inflight_plan));
    assert!(old_inflight_gen > old_active_gen);
    assert_eq!(old_handle.installed_generation(), Some(old_active_gen));

    // Saturate old-engine transport command queue to exact capacity (256), ending on ACCEPTED_BEAT_1.
    let mut accepted = 0usize;
    for i in 1..DEFAULT_CMD_CAP {
        old_handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    old_handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_BEAT_1)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    // Overflow with 64 refused seeks targeting REFUSED_BEAT_3 + k.
    const OVERFLOW_ATTEMPTS: usize = 64;
    let mut rejected = 0usize;
    for k in 0..OVERFLOW_ATTEMPTS {
        let res = old_handle.transport(TransportCmd::Seek(Ticks(REFUSED_BEAT_3 + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }
    assert_eq!(rejected, OVERFLOW_ATTEMPTS);
    assert_eq!(old_engine.position_samples(), BLOCK as i64);

    // Fresh-rate replacement boundary: 48,000 Hz -> 44,100 Hz.
    let fresh_parts = Engine::create(EngineConfig::new(FRESH_SR_DOWN, BLOCK)).unwrap();
    let (mut fresh_engine, mut fresh_handle) = (fresh_parts.engine, fresh_parts.handle);
    let (cursor, resume) = old_engine.into_rate_change_transport(&mut fresh_engine);
    assert_eq!(cursor, Ticks(ACCEPTED_BEAT_1));
    assert!(resume);

    // Stale old handle must fail closed: no stale generation acknowledged, no further commands accepted.
    assert_eq!(old_handle.installed_generation(), None);
    assert_eq!(
        old_handle.transport(TransportCmd::Play),
        Err(SinkError::Disconnected)
    );
    assert_eq!(
        old_handle.submit_plan(compile_for_rate(&old_proj, OLD_SR)),
        Err(SinkError::Disconnected)
    );

    // Fresh handle must not acknowledge any stale generation or stale position before plan install.
    assert_eq!(fresh_handle.installed_generation(), None);
    assert_eq!(fresh_engine.position_samples(), 0);
    assert_eq!(fresh_handle.status().snapshot().position_samples, 0);

    // Re-queue transferred musical cursor and resume intent before fresh plan arrives.
    fresh_handle.transport(TransportCmd::Seek(cursor)).unwrap();
    fresh_handle.transport(TransportCmd::Play).unwrap();
    let (l_pre, r_pre, pos_pre, a1) = guarded_block(&mut fresh_engine);
    total_allocs += a1;
    assert_eq!(fresh_handle.installed_generation(), None);
    assert_eq!(fresh_engine.position_samples(), 0);
    assert_eq!(fresh_handle.status().snapshot().position_samples, 0);
    assert_eq!(fresh_handle.status().snapshot().sample_rate, FRESH_SR_DOWN);
    assert!(l_pre.iter().chain(&r_pre).all(|&s| s == 0.0));
    assert!(pos_pre.iter().all(|&p| p == -1));

    // Compile and submit fresh-rate plan: still unacknowledged until callback completes.
    let fresh_plan = compile_for_rate(&fresh_proj, FRESH_SR_DOWN);
    let fresh_gen = submit_plan(&mut fresh_handle, Arc::clone(&fresh_plan));
    assert!(fresh_gen > old_inflight_gen);
    assert_eq!(fresh_handle.installed_generation(), None);

    // 1 guarded callback installs fresh_gen and resolves cursor at 44.1 kHz (22,050, not 48 kHz's 24,000).
    let (l_fresh, _, pos_fresh, a2) = guarded_block(&mut fresh_engine);
    total_allocs += a2;
    assert_eq!(fresh_handle.installed_generation(), Some(fresh_gen));
    assert_ne!(fresh_handle.installed_generation(), Some(old_active_gen));
    assert_ne!(fresh_handle.installed_generation(), Some(old_inflight_gen));
    let fresh_pos = fresh_engine.position_samples();
    assert_eq!(fresh_pos, FRESH_44K1_BEAT_1_SAMPLES + BLOCK as i64);
    assert_ne!(fresh_pos, OLD_48K_BEAT_1_SAMPLES + BLOCK as i64);
    assert_eq!(
        fresh_handle.status().snapshot().position_samples,
        FRESH_44K1_BEAT_1_SAMPLES + BLOCK as i64
    );
    assert!(fresh_handle.status().snapshot().playing);
    assert_contiguous_positions(&pos_fresh, FRESH_44K1_BEAT_1_SAMPLES);
    assert!(l_fresh.iter().any(|&s| s != 0.0));
    assert!(!fresh_engine.is_faulted());

    // Bounded recovery: next seek on fresh engine takes effect in 1 callback at 44.1 kHz.
    fresh_handle
        .transport(TransportCmd::Seek(Ticks(REFUSED_BEAT_3)))
        .unwrap();
    let (l_rec, _, pos_rec, a3) = guarded_block(&mut fresh_engine);
    total_allocs += a3;
    assert_eq!(fresh_handle.installed_generation(), Some(fresh_gen));
    assert_eq!(
        fresh_engine.position_samples(),
        FRESH_44K1_BEAT_3_SAMPLES + BLOCK as i64
    );
    assert_eq!(
        fresh_handle.status().snapshot().position_samples,
        FRESH_44K1_BEAT_3_SAMPLES + BLOCK as i64
    );
    assert_contiguous_positions(&pos_rec, FRESH_44K1_BEAT_3_SAMPLES);
    assert!(l_rec.iter().any(|&s| s != 0.0));
    assert_eq!(total_allocs, 0);

    println!(
        "E23_PLAYING_48K_TO_44K1: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected={rejected} \
         old_active_gen={old_active_gen} old_inflight_gen={old_inflight_gen} fresh_gen={fresh_gen} \
         cursor_ticks={} fresh_pos={fresh_pos} recovery_pos={} allocs={total_allocs}",
        cursor.0,
        fresh_engine.position_samples(),
    );
}

#[test]
fn saturated_stopped_commands_restart_at_96k_without_stale_ack_or_spurious_resume() {
    assert!(common::alloc_guard::is_installed());

    let mut total_allocs = 0u64;
    let old_proj = tone_project(OLD_SR);
    let fresh_proj = tone_project(FRESH_SR_UP);

    let old_parts = Engine::create(EngineConfig::new(OLD_SR, BLOCK)).unwrap();
    let (mut old_engine, mut old_handle) = (old_parts.engine, old_parts.handle);

    let old_active_gen = submit_plan(&mut old_handle, compile_for_rate(&old_proj, OLD_SR));
    old_handle.transport(TransportCmd::Play).unwrap();
    let (_, _, _, a0) = guarded_block(&mut old_engine);
    total_allocs += a0;
    assert_eq!(old_handle.installed_generation(), Some(old_active_gen));
    assert_eq!(old_engine.position_samples(), BLOCK as i64);

    // Saturate old queue: 254 seeks + Seek(ACCEPTED_BEAT_2) + Stop = 256 accepted.
    let mut accepted = 0usize;
    for i in 1..(DEFAULT_CMD_CAP - 1) {
        old_handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    old_handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_BEAT_2)))
        .unwrap();
    accepted += 1;
    old_handle.transport(TransportCmd::Stop).unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    // Overflow with refused Play + 31 refused Seeks targeting REFUSED_BEAT_4 + k.
    let mut rejected = 0usize;
    assert_eq!(
        old_handle.transport(TransportCmd::Play),
        Err(SinkError::QueueFull)
    );
    rejected += 1;
    for k in 0..31usize {
        let res = old_handle.transport(TransportCmd::Seek(Ticks(REFUSED_BEAT_4 + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }
    assert_eq!(rejected, 32);

    // Fresh-rate replacement boundary: 48,000 Hz -> 96,000 Hz.
    let fresh_parts = Engine::create(EngineConfig::new(FRESH_SR_UP, BLOCK)).unwrap();
    let (mut fresh_engine, mut fresh_handle) = (fresh_parts.engine, fresh_parts.handle);
    let (cursor, resume) = old_engine.into_rate_change_transport(&mut fresh_engine);
    assert_eq!(cursor, Ticks(ACCEPTED_BEAT_2));
    assert!(
        !resume,
        "refused Play must not override accepted Stop in saturated queue"
    );
    assert_eq!(old_handle.installed_generation(), None);
    assert_eq!(fresh_handle.installed_generation(), None);

    // Restore cursor stopped, submit 96 kHz plan, verify 1-callback install at 96,000 samples (not 48 kHz's 48,000).
    fresh_handle.transport(TransportCmd::Seek(cursor)).unwrap();
    fresh_handle.transport(TransportCmd::Stop).unwrap();
    let fresh_gen = submit_plan(
        &mut fresh_handle,
        compile_for_rate(&fresh_proj, FRESH_SR_UP),
    );
    assert!(fresh_gen > old_active_gen);
    assert_eq!(fresh_handle.installed_generation(), None);

    let (l_stopped, r_stopped, pos_stopped, a1) = guarded_block(&mut fresh_engine);
    total_allocs += a1;
    assert_eq!(fresh_handle.installed_generation(), Some(fresh_gen));
    assert_eq!(fresh_engine.position_samples(), FRESH_96K_BEAT_2_SAMPLES);
    assert_ne!(fresh_engine.position_samples(), OLD_48K_BEAT_2_SAMPLES);
    assert_eq!(
        fresh_handle.status().snapshot().position_samples,
        FRESH_96K_BEAT_2_SAMPLES
    );
    assert_eq!(fresh_handle.status().snapshot().sample_rate, FRESH_SR_UP);
    assert!(!fresh_engine.is_playing());
    assert!(l_stopped.iter().chain(&r_stopped).all(|&s| s == 0.0));
    assert!(pos_stopped.iter().all(|&p| p == -1));

    // Deliberate Play restarts in 1 callback at 96,000..96,064.
    fresh_handle.transport(TransportCmd::Play).unwrap();
    let (l_play, _, pos_play, a2) = guarded_block(&mut fresh_engine);
    total_allocs += a2;
    assert!(fresh_engine.is_playing());
    assert_eq!(
        fresh_engine.position_samples(),
        FRESH_96K_BEAT_2_SAMPLES + BLOCK as i64
    );
    assert_contiguous_positions(&pos_play, FRESH_96K_BEAT_2_SAMPLES);
    assert!(l_play.iter().any(|&s| s != 0.0));
    assert_eq!(total_allocs, 0);

    println!(
        "E23_STOPPED_48K_TO_96K: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected={rejected} \
         old_active_gen={old_active_gen} fresh_gen={fresh_gen} cursor_ticks={} \
         stopped_pos={FRESH_96K_BEAT_2_SAMPLES} restart_pos={} allocs={total_allocs}",
        cursor.0,
        fresh_engine.position_samples(),
    );
}

#[test]
fn saturated_pre_install_commands_restart_at_fresh_rate_small_cap() {
    assert!(common::alloc_guard::is_installed());

    const SMALL_CAP: usize = 8;
    let mut total_allocs = 0u64;
    let old_proj = tone_project(OLD_SR);
    let fresh_proj = tone_project(FRESH_SR_DOWN);

    let mut old_cfg = EngineConfig::new(OLD_SR, BLOCK);
    old_cfg.command_queue_capacity = SMALL_CAP;
    let old_parts = Engine::create(old_cfg).unwrap();
    let (old_engine, mut old_handle) = (old_parts.engine, old_parts.handle);

    // Submit a plan to old engine without ever running a callback on it.
    let old_uninstalled_gen = submit_plan(&mut old_handle, compile_for_rate(&old_proj, OLD_SR));
    assert_eq!(old_handle.installed_generation(), None);

    // Saturate small queue: 6 seeks + Seek(ACCEPTED_BEAT_1) + Play = 8 accepted.
    let mut accepted = 0usize;
    for i in 1..(SMALL_CAP - 1) {
        old_handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    old_handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_BEAT_1)))
        .unwrap();
    accepted += 1;
    old_handle.transport(TransportCmd::Play).unwrap();
    accepted += 1;
    assert_eq!(accepted, SMALL_CAP);

    const OVERFLOW_ATTEMPTS: usize = 16;
    let mut rejected = 0usize;
    for k in 0..OVERFLOW_ATTEMPTS {
        let res = old_handle.transport(TransportCmd::Seek(Ticks(REFUSED_BEAT_3 + k as i64)));
        assert_eq!(res, Err(SinkError::QueueFull));
        rejected += 1;
    }
    assert_eq!(rejected, OVERFLOW_ATTEMPTS);

    // Restart into fresh 44.1 kHz engine.
    let fresh_parts = Engine::create(EngineConfig::new(FRESH_SR_DOWN, BLOCK)).unwrap();
    let (mut fresh_engine, mut fresh_handle) = (fresh_parts.engine, fresh_parts.handle);
    let (cursor, resume) = old_engine.into_rate_change_transport(&mut fresh_engine);
    assert_eq!(cursor, Ticks(ACCEPTED_BEAT_1));
    assert!(resume);
    assert_eq!(old_handle.installed_generation(), None);
    assert_eq!(fresh_handle.installed_generation(), None);

    // Install fresh 44.1 kHz plan + cursor + Play -> recovers in 1 callback.
    fresh_handle.transport(TransportCmd::Seek(cursor)).unwrap();
    fresh_handle.transport(TransportCmd::Play).unwrap();
    let fresh_gen = submit_plan(
        &mut fresh_handle,
        compile_for_rate(&fresh_proj, FRESH_SR_DOWN),
    );
    assert!(fresh_gen > old_uninstalled_gen);
    assert_eq!(fresh_handle.installed_generation(), None);

    let (l_fresh, _, pos_fresh, a0) = guarded_block(&mut fresh_engine);
    total_allocs += a0;
    assert_eq!(fresh_handle.installed_generation(), Some(fresh_gen));
    assert_ne!(
        fresh_handle.installed_generation(),
        Some(old_uninstalled_gen)
    );
    assert_eq!(
        fresh_engine.position_samples(),
        FRESH_44K1_BEAT_1_SAMPLES + BLOCK as i64
    );
    assert_contiguous_positions(&pos_fresh, FRESH_44K1_BEAT_1_SAMPLES);
    assert!(l_fresh.iter().any(|&s| s != 0.0));
    assert_eq!(total_allocs, 0);

    println!(
        "E23_PRE_INSTALL_SMALL_CAP: cap={SMALL_CAP} accepted={accepted} rejected={rejected} \
         old_uninstalled_gen={old_uninstalled_gen} fresh_gen={fresh_gen} cursor_ticks={} \
         fresh_pos={} allocs={total_allocs}",
        cursor.0,
        fresh_engine.position_samples(),
    );
}

#[test]
fn negative_control_accepted_seek_displaces_across_rate_restart_and_alloc_guard_probes() {
    assert!(common::alloc_guard::is_installed());

    // Negative control 1: verify CountingAllocator counts real heap alloc + dealloc.
    let (_, probe_allocs) = common::alloc_guard::count_allocations(|| {
        let boxed = std::hint::black_box(Box::new(42u64));
        drop(boxed);
    });
    assert!(
        probe_allocs >= 2,
        "allocation guard must count alloc+dealloc; got {probe_allocs}"
    );

    let mut total_allocs = 0u64;
    let old_proj = tone_project(OLD_SR);
    let fresh_proj = tone_project(FRESH_SR_DOWN);

    let old_parts = Engine::create(EngineConfig::new(OLD_SR, BLOCK)).unwrap();
    let (mut old_engine, mut old_handle) = (old_parts.engine, old_parts.handle);

    let old_active_gen = submit_plan(&mut old_handle, compile_for_rate(&old_proj, OLD_SR));
    old_handle.transport(TransportCmd::Play).unwrap();
    let (_, _, _, a0) = guarded_block(&mut old_engine);
    total_allocs += a0;

    // Negative control 2: while old_engine is alive, old_handle DOES acknowledge old_active_gen.
    assert_eq!(old_handle.installed_generation(), Some(old_active_gen));

    // Negative control 3: leave 1 slot free after ACCEPTED_BEAT_1 so REFUSED_BEAT_3 IS accepted (#256).
    let mut accepted = 0usize;
    for i in 1..(DEFAULT_CMD_CAP - 1) {
        old_handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    old_handle
        .transport(TransportCmd::Seek(Ticks(ACCEPTED_BEAT_1)))
        .unwrap();
    accepted += 1;
    old_handle
        .transport(TransportCmd::Seek(Ticks(REFUSED_BEAT_3)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    let fresh_parts = Engine::create(EngineConfig::new(FRESH_SR_DOWN, BLOCK)).unwrap();
    let (mut fresh_engine, mut fresh_handle) = (fresh_parts.engine, fresh_parts.handle);
    let (cursor, resume) = old_engine.into_rate_change_transport(&mut fresh_engine);
    assert_eq!(cursor, Ticks(REFUSED_BEAT_3));
    assert!(resume);
    assert_eq!(old_handle.installed_generation(), None);

    fresh_handle.transport(TransportCmd::Seek(cursor)).unwrap();
    fresh_handle.transport(TransportCmd::Play).unwrap();
    let fresh_gen = submit_plan(
        &mut fresh_handle,
        compile_for_rate(&fresh_proj, FRESH_SR_DOWN),
    );
    let (_, _, pos_displaced, a1) = guarded_block(&mut fresh_engine);
    total_allocs += a1;

    assert_eq!(fresh_handle.installed_generation(), Some(fresh_gen));
    assert_eq!(
        fresh_engine.position_samples(),
        FRESH_44K1_BEAT_3_SAMPLES + BLOCK as i64
    );
    assert_ne!(
        fresh_engine.position_samples(),
        FRESH_44K1_BEAT_1_SAMPLES + BLOCK as i64
    );
    assert_contiguous_positions(&pos_displaced, FRESH_44K1_BEAT_3_SAMPLES);
    assert_eq!(total_allocs, 0);

    println!(
        "E23_NEG_CONTROL: cap={DEFAULT_CMD_CAP} accepted={accepted} rejected=0 \
         old_active_gen={old_active_gen} fresh_gen={fresh_gen} cursor_ticks={} \
         displaced_pos={} guard_probe_allocs={probe_allocs} callback_allocs={total_allocs}",
        cursor.0,
        fresh_engine.position_samples(),
    );
}
