//! E31 (#176): validate per-channel clipping count at exact full scale vs above
//! threshold across `Engine::process_block` (`EngineStatus::master_clip_count`),
//! `OfflineRenderer::render_measured_block` (`MasterLevels::clipped`), and
//! `rizz_engine::analysis::analyze`.
//!
//! Pins current engine behavior only; does not assert production defects or new
//! public contracts.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_engine::analysis::analyze;
use rizz_engine::{Engine, MasterLevels, OfflineRenderer};

const BLOCK: usize = 128;
const FRAMES: usize = 512;

fn hard_right(t: rizz_core::Track) -> rizz_core::Track {
    t.with_pan(1.0).unwrap()
}

/// Builds a two-track project whose hard-left and hard-right mono clips deliver
/// exact unity gain to master L and master R respectively.
fn stereo_pair_project(left: Vec<f32>, right: Vec<f32>) -> Proj {
    assert_eq!(left.len(), right.len());
    let mut p = Proj::new();
    let ml = p.mono(left);
    let mr = p.mono(right);
    p.add_track(hard_left(track(vec![clip(ml, 0, 2 * BEAT)])));
    p.add_track(hard_right(track(vec![clip(mr, 0, 2 * BEAT)])));
    p
}

/// Deterministic 512-frame stereo matrix (4 blocks of 128 frames) exercising
/// exact full scale (+/-1.0), 1-ULP below (+/-1.0.next_down/up), 1-ULP above
/// (+/-1.0.next_up/down), and large overs across L-only, R-only, and
/// simultaneous L+R frames.
fn per_channel_matrix() -> (Vec<f32>, Vec<f32>) {
    let up = 1.0_f32.next_up();
    let down = (-1.0_f32).next_down();
    let below_pos = 1.0_f32.next_down();
    let below_neg = (-1.0_f32).next_up();

    let mut l = vec![0.0_f32; FRAMES];
    let mut r = vec![0.0_f32; FRAMES];

    // Block 0 (frames 0..128): single-channel 1-ULP overs paired with silence
    // or exact full scale on the opposite channel -> 4 clips (2 L, 2 R).
    l[10] = up;
    r[10] = 0.0;
    l[20] = down;
    r[20] = 1.0;
    l[30] = -1.0;
    r[30] = up;
    l[40] = 1.0;
    r[40] = down;

    // Block 1 (frames 128..256): simultaneous L+R overs -> 8 clips (4 frames x 2).
    l[140] = up;
    r[140] = up;
    l[150] = down;
    r[150] = down;
    l[160] = up;
    r[160] = down;
    l[170] = -1.5;
    r[170] = 2.25;

    // Block 2 (frames 256..384): exact full-scale and sub-full-scale control -> 0 clips.
    l[260] = 1.0;
    r[260] = -1.0;
    l[270] = -1.0;
    r[270] = 1.0;
    l[280] = below_pos;
    r[280] = below_neg;

    // Block 3 (frames 384..512): large single-channel and simultaneous overs -> 4 clips.
    l[400] = 1.25;
    r[400] = 0.5;
    l[410] = -0.5;
    r[410] = -1.75;
    l[420] = 2.5;
    r[420] = -2.5;

    (l, r)
}

#[test]
fn exact_full_scale_per_channel_matrix_reports_zero_clips() {
    assert!(alloc_guard::is_installed());

    let below_pos = 1.0_f32.next_down();
    let below_neg = (-1.0_f32).next_up();
    let pairs: [(usize, f32, f32); 10] = [
        (0, 0.0, 0.0),
        (16, 1.0, 0.0),
        (32, -1.0, 0.0),
        (48, 0.0, 1.0),
        (64, 0.0, -1.0),
        (140, 1.0, 1.0),
        (160, -1.0, -1.0),
        (260, 1.0, -1.0),
        (280, -1.0, 1.0),
        (400, below_pos, below_neg),
    ];

    let mut l_in = vec![0.0_f32; FRAMES];
    let mut r_in = vec![0.0_f32; FRAMES];
    for &(idx, lv, rv) in &pairs {
        l_in[idx] = lv;
        r_in[idx] = rv;
    }

    let p = stereo_pair_project(l_in, r_in);
    // Path 1: OfflineRenderer::render_into -> EngineStatus::master_clip_count.
    let mut r = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), BLOCK).unwrap();
    let mut l_out = vec![0.0_f32; FRAMES];
    let mut r_out = vec![0.0_f32; FRAMES];
    assert_no_alloc(|| r.render_into(&mut l_out, &mut r_out));

    let snap = r.handle_mut().status().snapshot();
    assert_eq!(
        snap.master_clip_count, 0,
        "exact +/-1.0 on L, R, or both must not increment master_clip_count"
    );
    for &(idx, lv, rv) in &pairs {
        assert!(
            approx(l_out[idx], lv, 1e-12),
            "frame {idx} L mismatch: got {}, expected {lv}",
            l_out[idx]
        );
        assert!(
            approx(r_out[idx], rv, 1e-12),
            "frame {idx} R mismatch: got {}, expected {rv}",
            r_out[idx]
        );
    }

    // Path 2: OfflineRenderer::render_measured_block -> MasterLevels.
    let mut r_meas = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), FRAMES).unwrap();
    let mut ml = vec![0.0_f32; FRAMES];
    let mut mr = vec![0.0_f32; FRAMES];
    let mut no_taps: [(rizz_core::TrackId, &mut [[f32; 2]]); 0] = [];
    let levels = assert_no_alloc(|| {
        r_meas
            .render_measured_block(&mut ml, &mut mr, &mut no_taps, 0)
            .unwrap()
    });
    assert_eq!(
        levels,
        MasterLevels {
            peak: 1.0,
            clipped: 0,
        },
        "exact +/-1.0 must report peak=1.0 and clipped=0 in MasterLevels"
    );
    assert_eq!(r_meas.handle_mut().status().snapshot().master_clip_count, 0);
}

#[test]
fn above_threshold_per_channel_counts_independently_and_additively() {
    assert!(alloc_guard::is_installed());

    let (l_in, r_in) = per_channel_matrix();
    let p = stereo_pair_project(l_in, r_in);
    // Block-by-block cumulative count via Engine::process_block (through OfflineRenderer).
    let mut r = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), BLOCK).unwrap();
    let mut l_out = vec![0.0_f32; FRAMES];
    let mut r_out = vec![0.0_f32; FRAMES];
    let expected_cumulative = [4_u64, 12, 12, 16];
    let mut observed_cumulative = [0_u64; 4];

    for (blk, &expected) in expected_cumulative.iter().enumerate() {
        let start = blk * BLOCK;
        let end = start + BLOCK;
        assert_no_alloc(|| r.render_into(&mut l_out[start..end], &mut r_out[start..end]));
        let count = r.handle_mut().status().snapshot().master_clip_count;
        observed_cumulative[blk] = count;
        assert_eq!(
            count, expected,
            "block {blk} cumulative master_clip_count mismatch: got {count}, expected {expected}"
        );
    }

    // Verify exact final device hard-clamp to [-1.0, 1.0] at every probe frame.
    let expected_outputs: [(usize, f32, f32); 14] = [
        (10, 1.0, 0.0),
        (20, -1.0, 1.0),
        (30, -1.0, 1.0),
        (40, 1.0, -1.0),
        (140, 1.0, 1.0),
        (150, -1.0, -1.0),
        (160, 1.0, -1.0),
        (170, -1.0, 1.0),
        (260, 1.0, -1.0),
        (270, -1.0, 1.0),
        (280, 1.0_f32.next_down(), (-1.0_f32).next_up()),
        (400, 1.0, 0.5),
        (410, -0.5, -1.0),
        (420, 1.0, -1.0),
    ];
    for &(idx, exp_l, exp_r) in &expected_outputs {
        assert!(
            approx(l_out[idx], exp_l, 1e-12),
            "frame {idx} clamped L mismatch: got {}, expected {exp_l}",
            l_out[idx]
        );
        assert!(
            approx(r_out[idx], exp_r, 1e-12),
            "frame {idx} clamped R mismatch: got {}, expected {exp_r}",
            r_out[idx]
        );
    }

    // Verify MasterWindow skip boundaries across internal 128-frame chunks.
    let skip_cases: [(usize, f32, u64); 4] =
        [(0, 2.5, 16), (128, 2.5, 12), (256, 2.5, 4), (384, 2.5, 4)];
    for &(skip, expected_peak, expected_clipped) in &skip_cases {
        let mut rm = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), FRAMES).unwrap();
        let mut ml = vec![0.0_f32; FRAMES];
        let mut mr = vec![0.0_f32; FRAMES];
        let mut no_taps: [(rizz_core::TrackId, &mut [[f32; 2]]); 0] = [];
        let levels = assert_no_alloc(|| {
            rm.render_measured_block(&mut ml, &mut mr, &mut no_taps, skip)
                .unwrap()
        });
        assert_eq!(
            levels,
            MasterLevels {
                peak: expected_peak,
                clipped: expected_clipped,
            },
            "MasterLevels mismatch at skip={skip}"
        );
        assert_eq!(
            rm.handle_mut().status().snapshot().master_clip_count,
            16,
            "final device clip counter must still count all 16 channel overs at skip={skip}"
        );
    }

    println!(
        "E31_MATRIX cumulative={observed_cumulative:?} skip_0=16 skip_128=12 skip_256=4 skip_384=4 peak=2.5"
    );
}

#[test]
fn summation_crossing_full_scale_per_channel_and_mono_output_parity() {
    assert!(alloc_guard::is_installed());

    // Two hard-left tracks and two hard-right tracks whose sums land on exact
    // +/-1.0 vs above threshold independently and simultaneously.
    let mut l1 = vec![0.0_f32; BLOCK];
    let mut l2 = vec![0.0_f32; BLOCK];
    let mut r1 = vec![0.0_f32; BLOCK];
    let mut r2 = vec![0.0_f32; BLOCK];

    // Frame 10: L = 0.6 + 0.4 = 1.0 (exact), R = -0.5 + -0.5 = -1.0 (exact) -> 0 clips.
    l1[10] = 0.6;
    l2[10] = 0.4;
    r1[10] = -0.5;
    r2[10] = -0.5;

    // Frame 20: L = 0.6 + 0.5 = 1.1 (+1 clip), R = 0.5 + 0.5 = 1.0 (exact) -> +1 clip.
    l1[20] = 0.6;
    l2[20] = 0.5;
    r1[20] = 0.5;
    r2[20] = 0.5;

    // Frame 30: L = -0.5 + -0.5 = -1.0 (exact), R = -0.5 + -0.6 = -1.1 (+1 clip) -> +1 clip.
    l1[30] = -0.5;
    l2[30] = -0.5;
    r1[30] = -0.5;
    r2[30] = -0.6;

    // Frame 40: L = 0.6 + 0.5 = 1.1 (+1 clip), R = -0.5 + -0.6 = -1.1 (+1 clip) -> +2 clips.
    l1[40] = 0.6;
    l2[40] = 0.5;
    r1[40] = -0.5;
    r2[40] = -0.6;

    let mut p = Proj::new();
    let ml1 = p.mono(l1);
    let ml2 = p.mono(l2);
    let mr1 = p.mono(r1);
    let mr2 = p.mono(r2);
    p.add_track(hard_left(track(vec![clip(ml1, 0, BEAT)])));
    p.add_track(hard_left(track(vec![clip(ml2, 0, BEAT)])));
    p.add_track(hard_right(track(vec![clip(mr1, 0, BEAT)])));
    p.add_track(hard_right(track(vec![clip(mr2, 0, BEAT)])));

    // Stereo offline render.
    let mut r = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), BLOCK).unwrap();
    let mut lo = vec![0.0_f32; BLOCK];
    let mut ro = vec![0.0_f32; BLOCK];
    assert_no_alloc(|| r.render_into(&mut lo, &mut ro));
    assert_eq!(r.handle_mut().status().snapshot().master_clip_count, 4);
    assert_eq!(lo[10], 1.0);
    assert_eq!(ro[10], -1.0);
    assert_eq!(lo[20], 1.0);
    assert_eq!(ro[20], 1.0);
    assert_eq!(lo[30], -1.0);
    assert_eq!(ro[30], -1.0);
    assert_eq!(lo[40], 1.0);
    assert_eq!(ro[40], -1.0);

    // Direct Engine::process_block with 1-channel (mono) device output:
    // final_sample still runs per-channel on (ml, mr) before 0.5 * (l + r).
    let mono_plan = Arc::new(p.compile(BLOCK));
    let parts = Engine::create(mono_plan.config()).unwrap();
    let (mut engine, mut handle) = (parts.engine, parts.handle);
    handle.submit_plan(mono_plan).unwrap();
    engine.start_without_fade();
    let mut mono = vec![0.0_f32; BLOCK];
    assert_no_alloc(|| {
        let mut out: [&mut [f32]; 1] = [mono.as_mut_slice()];
        engine.process_block(&mut out, BLOCK);
    });
    assert_eq!(
        handle.status().snapshot().master_clip_count,
        4,
        "mono device output must still count both stereo master channels"
    );
    // At frame 40, clamped L = +1.0 and clamped R = -1.0 -> 0.5 * (1.0 + -1.0) = 0.0.
    assert_eq!(mono[40], 0.0);
    // At frame 20, clamped L = +1.0 and R = +1.0 -> 0.5 * (1.0 + 1.0) = 1.0.
    assert_eq!(mono[20], 1.0);
}

#[test]
fn offline_analysis_inclusive_rail_semantics_vs_engine_strict_threshold() {
    assert!(alloc_guard::is_installed());

    // 5 stereo frames:
    //   frame 0: (1.0.next_down(), (-1.0).next_up()) -> 0 engine clips, 0 analysis clips
    //   frame 1: (+1.0, 0.0)                         -> 0 engine clips, 1 analysis clip
    //   frame 2: (0.0, -1.0)                         -> 0 engine clips, 1 analysis clip
    //   frame 3: (+1.0, -1.0)                        -> 0 engine clips, 2 analysis clips
    //   frame 4: (1.0.next_up(), 0.0)                -> 1 engine clip,  1 analysis clip
    // Total: engine strict (>1.0) = 1; analysis float inclusive (>=1.0 / <=-1.0) = 5.
    let up = 1.0_f32.next_up();
    let l = vec![1.0_f32.next_down(), 1.0, 0.0, 1.0, up];
    let r = vec![(-1.0_f32).next_up(), 0.0, -1.0, -1.0, 0.0];

    let p = stereo_pair_project(l.clone(), r.clone());
    let plan = Arc::new(p.compile(BLOCK));
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();
    let mut lo = vec![0.0_f32; 5];
    let mut ro = vec![0.0_f32; 5];
    let mut no_taps: [(rizz_core::TrackId, &mut [[f32; 2]]); 0] = [];
    let levels = assert_no_alloc(|| {
        renderer
            .render_measured_block(&mut lo, &mut ro, &mut no_taps, 0)
            .unwrap()
    });
    assert_eq!(levels.clipped, 1);
    assert_eq!(
        renderer.handle_mut().status().snapshot().master_clip_count,
        1
    );

    // Offline float analysis (not called on the audio thread): inclusive rail count.
    let interleaved_f32: Vec<f32> = l.iter().zip(&r).flat_map(|(&a, &b)| [a, b]).collect();
    let float_analysis = analyze(
        SR,
        2,
        None,
        interleaved_f32.into_iter().map(Ok::<f32, &str>),
    )
    .unwrap();
    assert_eq!(
        float_analysis.clipped_samples, 5,
        "float analysis must count exact +/-1.0 and above-threshold per channel"
    );
    assert_eq!(
        float_analysis.first_clip_seconds,
        Some(1.0 / f64::from(SR)),
        "float analysis first clip must land on frame 1 (exact +1.0)"
    );

    // 16-bit integer PCM rail check: -32768 and +32767 count; -32767 and +32766 do not.
    let pcm16: [i16; 8] = [
        -32767, 32766, // frame 0: inside rails -> 0
        -32768, 0, // frame 1: L at negative rail -> +1
        0, 32767, // frame 2: R at positive rail -> +1
        -32768, 32767, // frame 3: both rails -> +2
    ];
    let pcm_analysis = analyze(SR, 2, Some(16), pcm16.into_iter().map(Ok::<i16, &str>)).unwrap();
    assert_eq!(pcm_analysis.clipped_samples, 4);
    assert_eq!(pcm_analysis.first_clip_seconds, Some(1.0 / f64::from(SR)));

    println!(
        "E31_SEMANTICS engine_strict=1 analysis_float_inclusive={} analysis_pcm16_rails={}",
        float_analysis.clipped_samples, pcm_analysis.clipped_samples
    );
}

#[test]
fn negative_controls_threshold_channel_separation_and_alloc_guard() {
    assert!(alloc_guard::is_installed());

    // Negative control 1: 1-ULP threshold sensitivity on L, R, and L+R independently.
    let up = 1.0_f32.next_up();
    let down = (-1.0_f32).next_down();
    let cases: [(f32, f32, u64); 8] = [
        (1.0, 0.0, 0),
        (-1.0, 0.0, 0),
        (0.0, 1.0, 0),
        (0.0, -1.0, 0),
        (up, 0.0, 1),
        (0.0, down, 1),
        (up, down, 2),
        (down, up, 2),
    ];
    for &(lv, rv, expected) in &cases {
        let mut l = vec![0.0_f32; 32];
        let mut r = vec![0.0_f32; 32];
        l[16] = lv;
        r[16] = rv;
        let p = stereo_pair_project(l, r);
        let mut renderer = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), BLOCK).unwrap();
        let mut lo = vec![0.0_f32; 32];
        let mut ro = vec![0.0_f32; 32];
        assert_no_alloc(|| renderer.render_into(&mut lo, &mut ro));
        let observed = renderer.handle_mut().status().snapshot().master_clip_count;
        assert_eq!(
            observed, expected,
            "negative control failed for (L={lv:?}, R={rv:?}): got {observed}, expected {expected}"
        );
    }

    // Negative control 2: prove naive frame-level counting diverges from per-channel
    // counting on simultaneous stereo overs (11 frames vs 16 channel samples).
    let (l_mat, r_mat) = per_channel_matrix();
    let naive_frame_clips: u64 = l_mat
        .iter()
        .zip(&r_mat)
        .filter(|(a, b)| a.abs() > 1.0 || b.abs() > 1.0)
        .count() as u64;
    let exact_channel_clips: u64 = l_mat
        .iter()
        .zip(&r_mat)
        .map(|(a, b)| u64::from(a.abs() > 1.0) + u64::from(b.abs() > 1.0))
        .sum();
    assert_eq!(naive_frame_clips, 11);
    assert_eq!(exact_channel_clips, 16);
    assert_ne!(
        naive_frame_clips, exact_channel_clips,
        "matrix must separate frame-level from per-channel clip counting"
    );

    // Negative control 3: allocation guard sensitivity (observes alloc + dealloc).
    let (_, calls) = alloc_guard::count_allocations(|| {
        let mut v = Vec::with_capacity(8);
        v.push(1_u64);
        drop(v);
    });
    assert!(
        calls >= 2,
        "allocation guard must observe allocation and deallocation, saw {calls}"
    );
}
