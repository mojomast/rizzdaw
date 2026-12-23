//! E33 (#187): verify `Stop -> Seek -> Play` command ordering at a saturated
//! transport queue boundary, truncation/recovery cut points, pre-install
//! deferral, and order/displacement/allocation negative controls under the RT
//! allocation guard.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::Ticks;
use rizz_core::engine_api::{EngineCommandSink, SinkError, TransportCmd};
use rizz_engine::{Engine, EngineConfig};

const BLOCK: usize = 64;
const DEFAULT_CMD_CAP: usize = 256;
const SMALL_CMD_CAP: usize = 8;
const FADE_LEN: usize = 240; // 5 ms at 48 kHz
const RAMP_LEN: usize = 120_000;
const RAMP_SCALE: f32 = 131_072.0; // 2^17; exact in f32 for all k < 120_000

const SEEK_A_TICK: i64 = BEAT; // 960 ticks = 24,000 samples at 48 kHz / 120 BPM
const SEEK_A_SAMPLES: i64 = 24_000;
const SEEK_B_TICK: i64 = 2 * BEAT; // 1,920 ticks = 48,000 samples
const SEEK_B_SAMPLES: i64 = 48_000;
const FILLER_END_TICK: i64 = BEAT / 2; // 480 ticks = 12,000 samples
const FILLER_END_SAMPLES: i64 = 12_000;
const DISPLACE_TICK: i64 = 3 * BEAT; // 2,880 ticks = 72,000 samples
const DISPLACE_SAMPLES: i64 = 72_000;

fn ramp(len: usize) -> Vec<f32> {
    (0..len).map(|k| k as f32 / RAMP_SCALE).collect()
}

fn ramp_project() -> Proj {
    let mut p = Proj::new();
    let m = p.mono(ramp(RAMP_LEN));
    p.add_track(hard_left(track(vec![clip(m, 0, 5 * BAR)])));
    p
}

fn ramp_value(sample: i64) -> f32 {
    sample as f32 / RAMP_SCALE
}

fn guarded_block(engine: &mut Engine, frames: usize) -> (Vec<f32>, Vec<f32>, Vec<i64>, u64) {
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    let mut positions = vec![-2i64; frames];
    let allocs = {
        let mut out: [&mut [f32]; 2] = [&mut l, &mut r];
        let ((), n) = common::alloc_guard::count_allocations(|| {
            engine.process_block_with_positions(&mut out, frames, &mut positions);
        });
        n
    };
    assert_eq!(
        allocs, 0,
        "real-time violation: {allocs} allocator call(s) inside process_block_with_positions"
    );
    (l, r, positions, allocs)
}

fn assert_ramp_exact(samples: &[f32], positions: &[i64], start_sample: i64) {
    for (i, (&v, &pos)) in samples.iter().zip(positions.iter()).enumerate() {
        let expected_pos = start_sample + i as i64;
        assert_eq!(
            pos, expected_pos,
            "position[{i}] at start {start_sample}: got {pos}, expected {expected_pos}"
        );
        let expected = ramp_value(expected_pos);
        assert_eq!(
            v.to_bits(),
            expected.to_bits(),
            "sample[{i}] at timeline {expected_pos}: got {v}, expected {expected}"
        );
    }
}

fn assert_ramp_scaled(
    samples: &[f32],
    positions: &[i64],
    start_sample: i64,
    gain_at: impl Fn(usize) -> f32,
) {
    for (i, (&v, &pos)) in samples.iter().zip(positions.iter()).enumerate() {
        let expected_pos = start_sample + i as i64;
        assert_eq!(
            pos, expected_pos,
            "position[{i}] at start {start_sample}: got {pos}, expected {expected_pos}"
        );
        let expected = ramp_value(expected_pos) * gain_at(i);
        assert!(
            approx(v, expected, 1e-6),
            "scaled sample[{i}] at timeline {expected_pos}: got {v}, expected {expected}"
        );
    }
}

fn setup_playing_engine() -> (Engine, rizz_engine::EngineHandle, u64) {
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

    let (l0, _, pos0, a0) = guarded_block(&mut engine, BLOCK);
    assert!(l0.iter().all(|&s| s == 0.0));
    assert!(pos0.iter().all(|&p| p == -1));
    assert_eq!(handle.installed_generation(), Some(gen1));
    assert_eq!(engine.position_samples(), 0);

    engine.start_without_fade();
    let (l1, _, pos1, a1) = guarded_block(&mut engine, BLOCK);
    assert_eq!(engine.position_samples(), BLOCK as i64);
    assert_eq!(handle.status().snapshot().position_samples, BLOCK as i64);
    assert!(engine.is_playing());
    assert_ramp_exact(&l1, &pos1, 0);

    (engine, handle, a0 + a1)
}

#[test]
fn playing_stop_then_seek_then_play_at_saturated_boundary() {
    let (mut engine, mut handle, mut total_allocs) = setup_playing_engine();

    // Saturate the 256-slot queue so the final 3 accepted slots are
    // #254 Stop, #255 Seek(Ticks(960)), #256 Play.
    let mut accepted = 0usize;
    for i in 1..=(DEFAULT_CMD_CAP - 3) {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle.transport(TransportCmd::Stop).unwrap();
    accepted += 1;
    handle
        .transport(TransportCmd::Seek(Ticks(SEEK_A_TICK)))
        .unwrap();
    accepted += 1;
    handle.transport(TransportCmd::Play).unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    // Overflow with 32 refused commands attempting to stop or displace.
    const OVERFLOW: usize = 32;
    let mut rejected = 0usize;
    for k in 0..OVERFLOW {
        let cmd = match k % 3 {
            0 => TransportCmd::Stop,
            1 => TransportCmd::Seek(Ticks(DISPLACE_TICK + k as i64)),
            _ => TransportCmd::Play,
        };
        assert_eq!(handle.transport(cmd), Err(SinkError::QueueFull));
        rejected += 1;
    }
    assert_eq!(rejected, OVERFLOW);
    assert_eq!(engine.position_samples(), BLOCK as i64);

    // Drain callback: Stop -> stopping=true, Seek(960) -> pos=24,000 &
    // play_start=24,000, Play -> stopping=false with fade_pos intact (240).
    let (l, r, pos, a) = guarded_block(&mut engine, BLOCK);
    total_allocs += a;
    assert!(engine.is_playing());
    assert!(handle.status().snapshot().playing);
    assert_eq!(engine.position_samples(), SEEK_A_SAMPLES + BLOCK as i64);
    assert_eq!(
        handle.status().snapshot().position_samples,
        SEEK_A_SAMPLES + BLOCK as i64
    );
    assert!(r.iter().all(|&s| s == 0.0));
    assert_ramp_exact(&l, &pos, SEEK_A_SAMPLES);

    // Confirm Seek during Stop->Seek->Play updated play_start to 24,000:
    // a subsequent Stop fades out over 240 samples (4 blocks of 64) and halts
    // at 24,000 rather than the original play_start (0).
    handle.transport(TransportCmd::Stop).unwrap();
    let fade_start = SEEK_A_SAMPLES + BLOCK as i64;
    for blk in 0..4usize {
        let (fl, _, fpos, fa) = guarded_block(&mut engine, BLOCK);
        total_allocs += fa;
        let offset = blk * BLOCK;
        if blk < 3 {
            assert_ramp_scaled(&fl, &fpos, fade_start + offset as i64, |i| {
                (FADE_LEN - 1 - (offset + i)) as f32 / FADE_LEN as f32
            });
            assert!(engine.is_playing());
        } else {
            let active = FADE_LEN - offset; // 48 frames
            assert_ramp_scaled(
                &fl[..active],
                &fpos[..active],
                fade_start + offset as i64,
                |i| (FADE_LEN - 1 - (offset + i)) as f32 / FADE_LEN as f32,
            );
            assert!(fl[active..].iter().all(|&s| s == 0.0));
            assert!(fpos[active..].iter().all(|&p| p == -1));
        }
    }
    assert!(!engine.is_playing());
    assert!(!handle.status().snapshot().playing);
    assert_eq!(engine.position_samples(), SEEK_A_SAMPLES);
    assert_eq!(handle.status().snapshot().position_samples, SEEK_A_SAMPLES);
    assert_eq!(total_allocs, 0);

    eprintln!(
        "E33[playing_stop_seek_play_full]: cap={DEFAULT_CMD_CAP} accepted={accepted} \
         rejected={rejected} drain_pos={} return_after_stop={} allocs={total_allocs}",
        SEEK_A_SAMPLES + BLOCK as i64,
        engine.position_samples(),
    );
}

#[test]
fn saturated_truncation_refuses_play_after_stop_seek_and_recovers() {
    let (mut engine, mut handle, mut total_allocs) = setup_playing_engine();

    // Saturate with #255 Stop and #256 Seek(Ticks(960)); Play is refused (#257).
    let mut accepted = 0usize;
    for i in 1..=(DEFAULT_CMD_CAP - 2) {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle.transport(TransportCmd::Stop).unwrap();
    accepted += 1;
    handle
        .transport(TransportCmd::Seek(Ticks(SEEK_A_TICK)))
        .unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    assert_eq!(
        handle.transport(TransportCmd::Play),
        Err(SinkError::QueueFull)
    );
    let mut rejected = 1usize;
    for k in 0..15 {
        assert_eq!(
            handle.transport(TransportCmd::Seek(Ticks(DISPLACE_TICK + k))),
            Err(SinkError::QueueFull)
        );
        rejected += 1;
    }
    assert_eq!(rejected, 16);

    // Callback 1: Stop + Seek(960) apply; Play was refused, so stop fade runs
    // from 24,000 for 240 samples across 4 blocks and halts at play_start=24,000.
    for blk in 0..4usize {
        let (fl, _, fpos, fa) = guarded_block(&mut engine, BLOCK);
        total_allocs += fa;
        let offset = blk * BLOCK;
        if blk < 3 {
            assert_ramp_scaled(&fl, &fpos, SEEK_A_SAMPLES + offset as i64, |i| {
                (FADE_LEN - 1 - (offset + i)) as f32 / FADE_LEN as f32
            });
            assert!(engine.is_playing());
        } else {
            let active = FADE_LEN - offset; // 48 frames
            assert_ramp_scaled(
                &fl[..active],
                &fpos[..active],
                SEEK_A_SAMPLES + offset as i64,
                |i| (FADE_LEN - 1 - (offset + i)) as f32 / FADE_LEN as f32,
            );
            assert!(fl[active..].iter().all(|&s| s == 0.0));
            assert!(fpos[active..].iter().all(|&p| p == -1));
        }
    }
    assert!(!engine.is_playing());
    assert_eq!(engine.position_samples(), SEEK_A_SAMPLES);

    // Bounded recovery: retried Play succeeds on the very next callback with
    // fresh 240-sample fade-in from 24,000.
    handle.transport(TransportCmd::Play).unwrap();
    let (rl, _, rpos, ra) = guarded_block(&mut engine, BLOCK);
    total_allocs += ra;
    assert!(engine.is_playing());
    assert_eq!(engine.position_samples(), SEEK_A_SAMPLES + BLOCK as i64);
    assert_ramp_scaled(&rl, &rpos, SEEK_A_SAMPLES, |i| {
        (i + 1) as f32 / FADE_LEN as f32
    });
    assert_eq!(total_allocs, 0);

    eprintln!(
        "E33[truncation_play_refused]: cap={DEFAULT_CMD_CAP} accepted={accepted} \
         rejected={rejected} halted_pos={SEEK_A_SAMPLES} recovery_pos={} allocs={total_allocs}",
        engine.position_samples(),
    );
}

#[test]
fn saturated_truncation_refuses_seek_and_play_after_stop_and_recovers() {
    let (mut engine, mut handle, mut total_allocs) = setup_playing_engine();

    // Saturate with #255 Seek(480) (12,000 samples) and #256 Stop.
    // Both Seek(1920) (#257) and Play (#258) are refused with QueueFull.
    let mut accepted = 0usize;
    for i in 1..=(DEFAULT_CMD_CAP - 2) {
        handle
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted += 1;
    }
    handle
        .transport(TransportCmd::Seek(Ticks(FILLER_END_TICK)))
        .unwrap();
    accepted += 1;
    handle.transport(TransportCmd::Stop).unwrap();
    accepted += 1;
    assert_eq!(accepted, DEFAULT_CMD_CAP);

    assert_eq!(
        handle.transport(TransportCmd::Seek(Ticks(SEEK_B_TICK))),
        Err(SinkError::QueueFull)
    );
    assert_eq!(
        handle.transport(TransportCmd::Play),
        Err(SinkError::QueueFull)
    );
    let rejected = 2usize;

    // Callback 1: Stop fades out from 12,000 (fade_pos: 240 -> 176), not 48,000.
    let (fl, _, fpos, fa) = guarded_block(&mut engine, BLOCK);
    total_allocs += fa;
    assert!(engine.is_playing());
    assert_eq!(engine.position_samples(), FILLER_END_SAMPLES + BLOCK as i64);
    assert_ramp_scaled(&fl, &fpos, FILLER_END_SAMPLES, |i| {
        (FADE_LEN - 1 - i) as f32 / FADE_LEN as f32
    });

    // Bounded recovery on the next callback: retry Seek(1920) then Play.
    // Play cancels the in-progress stop fade, ramping fade_pos 176 -> 240.
    handle
        .transport(TransportCmd::Seek(Ticks(SEEK_B_TICK)))
        .unwrap();
    handle.transport(TransportCmd::Play).unwrap();
    let (rl, _, rpos, ra) = guarded_block(&mut engine, BLOCK);
    total_allocs += ra;
    assert!(engine.is_playing());
    assert_eq!(engine.position_samples(), SEEK_B_SAMPLES + BLOCK as i64);
    let resumed_fade_start = FADE_LEN - BLOCK; // 176
    assert_ramp_scaled(&rl, &rpos, SEEK_B_SAMPLES, |i| {
        (resumed_fade_start + i + 1) as f32 / FADE_LEN as f32
    });
    assert_eq!(total_allocs, 0);

    eprintln!(
        "E33[truncation_seek_play_refused]: cap={DEFAULT_CMD_CAP} accepted={accepted} \
         rejected={rejected} fade_pos_after_stop={} recovery_pos={} allocs={total_allocs}",
        FILLER_END_SAMPLES + BLOCK as i64,
        engine.position_samples(),
    );
}

#[test]
fn pre_install_stop_then_seek_then_play_at_saturated_boundary() {
    assert!(
        common::alloc_guard::is_installed(),
        "CountingAllocator must be active for RT allocation guard"
    );

    // Part A: pre-install Stop -> Seek(960) -> Play fits in cap=8; overflow refused.
    let mut cfg_a = EngineConfig::new(SR, BLOCK);
    cfg_a.command_queue_capacity = SMALL_CMD_CAP;
    let parts_a = Engine::create(cfg_a).unwrap();
    let (mut engine_a, mut handle_a) = (parts_a.engine, parts_a.handle);

    let mut accepted_a = 0usize;
    for i in 1..=(SMALL_CMD_CAP - 3) {
        handle_a
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
        accepted_a += 1;
    }
    handle_a.transport(TransportCmd::Stop).unwrap();
    accepted_a += 1;
    handle_a
        .transport(TransportCmd::Seek(Ticks(SEEK_A_TICK)))
        .unwrap();
    accepted_a += 1;
    handle_a.transport(TransportCmd::Play).unwrap();
    accepted_a += 1;
    assert_eq!(accepted_a, SMALL_CMD_CAP);

    let mut rejected_a = 0usize;
    for k in 0..8 {
        let cmd = if k % 2 == 0 {
            TransportCmd::Stop
        } else {
            TransportCmd::Seek(Ticks(DISPLACE_TICK + k))
        };
        assert_eq!(handle_a.transport(cmd), Err(SinkError::QueueFull));
        rejected_a += 1;
    }

    // Callback 1 (no plan): drains pending_seek=960, pending_play=true, stays silent.
    let (l0, _, pos0, mut total_allocs) = guarded_block(&mut engine_a, BLOCK);
    assert!(l0.iter().all(|&s| s == 0.0));
    assert!(pos0.iter().all(|&p| p == -1));
    assert!(!engine_a.is_playing());
    assert_eq!(engine_a.position_samples(), 0);

    // Submit plan and run Callback 2: resume_pending applies Seek(960) then Play.
    let proj_a = ramp_project();
    handle_a
        .submit_plan(Arc::new(proj_a.compile(BLOCK)))
        .unwrap();
    let (l1, _, pos1, a1) = guarded_block(&mut engine_a, BLOCK);
    total_allocs += a1;
    assert!(engine_a.is_playing());
    assert_eq!(engine_a.position_samples(), SEEK_A_SAMPLES + BLOCK as i64);
    assert_ramp_scaled(&l1, &pos1, SEEK_A_SAMPLES, |i| {
        (i + 1) as f32 / FADE_LEN as f32
    });

    // Part B: pre-install Stop (#7) + Seek(1920) (#8); Play (#9) refused.
    let mut cfg_b = EngineConfig::new(SR, BLOCK);
    cfg_b.command_queue_capacity = SMALL_CMD_CAP;
    let parts_b = Engine::create(cfg_b).unwrap();
    let (mut engine_b, mut handle_b) = (parts_b.engine, parts_b.handle);

    for i in 1..=(SMALL_CMD_CAP - 2) {
        handle_b
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
    }
    handle_b.transport(TransportCmd::Stop).unwrap();
    handle_b
        .transport(TransportCmd::Seek(Ticks(SEEK_B_TICK)))
        .unwrap();
    assert_eq!(
        handle_b.transport(TransportCmd::Play),
        Err(SinkError::QueueFull)
    );

    let (_, _, _, ab0) = guarded_block(&mut engine_b, BLOCK);
    total_allocs += ab0;
    let proj_b = ramp_project();
    handle_b
        .submit_plan(Arc::new(proj_b.compile(BLOCK)))
        .unwrap();
    let (lb1, _, posb1, ab1) = guarded_block(&mut engine_b, BLOCK);
    total_allocs += ab1;
    assert!(!engine_b.is_playing());
    assert_eq!(engine_b.position_samples(), SEEK_B_SAMPLES);
    assert!(lb1.iter().all(|&s| s == 0.0));
    assert!(posb1.iter().all(|&p| p == -1));
    assert_eq!(total_allocs, 0);

    eprintln!(
        "E33[pre_install_saturated]: cap={SMALL_CMD_CAP} partA_accepted={accepted_a} \
         partA_rejected={rejected_a} partA_pos={} partB_pos={} partB_playing={} \
         allocs={total_allocs}",
        engine_a.position_samples(),
        engine_b.position_samples(),
        engine_b.is_playing(),
    );
}

#[test]
fn negative_controls_order_permutation_displacement_and_alloc_guard() {
    // Control 1: Order permutation — Seek(960) -> Play -> Stop at the exact
    // same saturated boundary must fade out and halt, proving the comparator
    // distinguishes Stop->Seek->Play from Seek->Play->Stop.
    let (mut eng_ord, mut h_ord, mut total_allocs) = setup_playing_engine();
    for i in 1..=(DEFAULT_CMD_CAP - 3) {
        h_ord
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
    }
    h_ord
        .transport(TransportCmd::Seek(Ticks(SEEK_A_TICK)))
        .unwrap();
    h_ord.transport(TransportCmd::Play).unwrap();
    h_ord.transport(TransportCmd::Stop).unwrap();
    assert_eq!(
        h_ord.transport(TransportCmd::Play),
        Err(SinkError::QueueFull)
    );

    let (l_ord, _, pos_ord, a_ord) = guarded_block(&mut eng_ord, BLOCK);
    total_allocs += a_ord;
    assert_ramp_scaled(&l_ord, &pos_ord, SEEK_A_SAMPLES, |i| {
        (FADE_LEN - 1 - i) as f32 / FADE_LEN as f32
    });
    assert!(
        l_ord[BLOCK - 1] < ramp_value(SEEK_A_SAMPLES + BLOCK as i64 - 1),
        "permuted Seek->Play->Stop must attenuate output below full ramp"
    );
    for _ in 0..3 {
        let (_, _, _, a) = guarded_block(&mut eng_ord, BLOCK);
        total_allocs += a;
    }
    assert!(!eng_ord.is_playing());
    assert_eq!(eng_ord.position_samples(), SEEK_A_SAMPLES);

    // Control 2: Displacement with 1 free slot — leaving slot #256 free after
    // Stop -> Seek(960) -> Play allows Seek(2880) to be accepted and displace
    // 24,000 to 72,064.
    let (mut eng_disp, mut h_disp, a_init) = setup_playing_engine();
    total_allocs += a_init;
    for i in 1..=(DEFAULT_CMD_CAP - 4) {
        h_disp
            .transport(TransportCmd::Seek(Ticks(i as i64)))
            .unwrap();
    }
    h_disp.transport(TransportCmd::Stop).unwrap();
    h_disp
        .transport(TransportCmd::Seek(Ticks(SEEK_A_TICK)))
        .unwrap();
    h_disp.transport(TransportCmd::Play).unwrap();
    h_disp
        .transport(TransportCmd::Seek(Ticks(DISPLACE_TICK)))
        .unwrap();

    let (l_disp, _, pos_disp, a_disp) = guarded_block(&mut eng_disp, BLOCK);
    total_allocs += a_disp;
    assert!(eng_disp.is_playing());
    assert_eq!(eng_disp.position_samples(), DISPLACE_SAMPLES + BLOCK as i64);
    assert_ramp_exact(&l_disp, &pos_disp, DISPLACE_SAMPLES);
    assert_eq!(total_allocs, 0);

    // Control 3: Allocation guard sensitivity — intentional heap allocation
    // inside count_allocations must report nonzero allocator calls.
    let ((), probe_allocs) = common::alloc_guard::count_allocations(|| {
        let boxed = Box::new(42u64);
        std::hint::black_box(&boxed);
    });
    assert!(
        probe_allocs >= 2,
        "allocation guard must detect alloc+dealloc; observed {probe_allocs}"
    );

    eprintln!(
        "E33[negative_controls]: permuted_halted_pos={} permuted_playing={} \
         displaced_pos={} callback_allocs={total_allocs} probe_allocs={probe_allocs}",
        eng_ord.position_samples(),
        eng_ord.is_playing(),
        eng_disp.position_samples(),
    );
}
