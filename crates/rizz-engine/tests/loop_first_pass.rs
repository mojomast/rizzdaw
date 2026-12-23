//! E28 (#119): compare pre-loop vs loop-start first-pass impulse and steady
//! state at 1/64/257 frames; characterize E25 without changing tail policy.
mod common;

use common::alloc_guard::{count_allocations, is_installed};
use common::*;
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

/// Exact block sizes required by E28.
const BLOCKS: [usize; 3] = [1, 64, 257];
/// Pre-loop lead-in: 4 ticks at 120 BPM / 48 kHz = 100 samples.
const LOOP_START_TICKS: i64 = 4;
const LOOP_START: usize = 100;
/// Short loop (E25 regime, D > 2*L): 1 tick = 25 samples -> [100, 125).
const LOOP_END_SHORT_TICKS: i64 = 5;
const LOOP_LEN_SHORT: usize = 25;
/// Long loop contrast (D < L): 4 ticks = 100 samples -> [100, 200).
const LOOP_END_LONG_TICKS: i64 = 8;
const LOOP_LEN_LONG: usize = 100;
/// Post-entry loop frames compared between pre-loop and loop-start runs.
const LOOP_FRAMES: usize = 500;
/// Total frames for continuing pre-loop runs: [0, 100) pre-loop + 500 in-loop.
const TOTAL_FRAMES: usize = LOOP_START + LOOP_FRAMES;

/// Impulse positions and tagged stereo amplitudes for Test 1.
const T_EARLY: usize = 20;
const T_PRE: usize = 90; // k = 10 samples before LOOP_START
const T_IN: usize = LOOP_START; // offset 0 inside loop
const IMP_EARLY: (f32, f32) = (0.30, -0.20);
const IMP_PRE: (f32, f32) = (-0.35, 0.25);
const IMP_IN: (f32, f32) = (0.40, -0.25);

fn return_bus() -> Track {
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

/// Renders `[0, total)` in exact `block`-sized `render_into` chunks (with final
/// remainder when `total % block != 0`), asserting zero allocations per call.
fn render_chunked(
    renderer: &mut OfflineRenderer,
    total: usize,
    block: usize,
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut l = vec![0.0f32; total];
    let mut r = vec![0.0f32; total];
    let mut pos = 0;
    let mut calls = 0;
    while pos < total {
        let n = block.min(total - pos);
        assert_no_alloc(|| renderer.render_into(&mut l[pos..pos + n], &mut r[pos..pos + n]));
        pos += n;
        calls += 1;
    }
    (l, r, calls)
}

#[derive(Debug, Clone, Copy)]
struct WindowComparison {
    /// First sample index in `[0, len)` where `(a_l, a_r)` is bit-exact with
    /// `(ref_l, ref_r)` and stays bit-exact through `len - 1`.
    first_valid_sample: Option<usize>,
    /// Total frames in `[0, len)` that differ bit-wise on L or R.
    mismatch_count: usize,
    max_abs_err_l: f32,
    max_abs_err_r: f32,
}

fn compare_windows(a_l: &[f32], a_r: &[f32], ref_l: &[f32], ref_r: &[f32]) -> WindowComparison {
    let len = a_l.len();
    assert_eq!(a_r.len(), len);
    assert_eq!(ref_l.len(), len);
    assert_eq!(ref_r.len(), len);

    let mut mismatch_count = 0usize;
    let mut last_mismatch: Option<usize> = None;
    let mut max_abs_err_l = 0.0f32;
    let mut max_abs_err_r = 0.0f32;

    for i in 0..len {
        let dl = (a_l[i] - ref_l[i]).abs();
        let dr = (a_r[i] - ref_r[i]).abs();
        if dl > max_abs_err_l {
            max_abs_err_l = dl;
        }
        if dr > max_abs_err_r {
            max_abs_err_r = dr;
        }
        if a_l[i].to_bits() != ref_l[i].to_bits() || a_r[i].to_bits() != ref_r[i].to_bits() {
            mismatch_count += 1;
            last_mismatch = Some(i);
        }
    }

    let first_valid_sample = match last_mismatch {
        None => Some(0),
        Some(last) if last + 1 < len => Some(last + 1),
        Some(_) => None,
    };

    WindowComparison {
        first_valid_sample,
        mismatch_count,
        max_abs_err_l,
        max_abs_err_r,
    }
}

#[derive(Debug, Clone, Copy)]
enum Topology {
    /// E25 topology 1: Source LatencyProc(37) + PostFader 0 dB send to Return
    /// LatencyProc(21). Total latency D = 58, combined gain = 2 * CENTRE.
    DryPlusReturn58,
    /// E25 topology 2: Source (0 latency) -> Dry (PDC 61) + Return A
    /// LatencyProc(61) + Return B LatencyProc(19) (PDC 42).
    /// Total latency D = 61, combined gain = 3 * CENTRE.
    UnequalParallelReturns61,
}

impl Topology {
    fn label(self) -> &'static str {
        match self {
            Self::DryPlusReturn58 => "dry_plus_return_58",
            Self::UnequalParallelReturns61 => "unequal_parallel_returns_61",
        }
    }

    fn latency(self) -> usize {
        match self {
            Self::DryPlusReturn58 => 58,
            Self::UnequalParallelReturns61 => 61,
        }
    }

    fn combined_gain(self) -> f32 {
        match self {
            Self::DryPlusReturn58 => 2.0 * CENTRE,
            Self::UnequalParallelReturns61 => 3.0 * CENTRE,
        }
    }

    fn build(
        self,
        src_l: Vec<f32>,
        src_r: Vec<f32>,
        loop_ticks: (i64, i64),
    ) -> (Proj, TestFactory) {
        let mut p = Proj::new();
        let media = p.add_media(vec![src_l, src_r]);
        let factory = match self {
            Self::DryPlusReturn58 => {
                let d_src = builtin(BuiltinKind::GainPan);
                let d_ret = builtin(BuiltinKind::GainPan);
                let factory = TestFactory::default()
                    .with(d_src.id(), || Box::new(LatencyProc::new(37)))
                    .with(d_ret.id(), || Box::new(LatencyProc::new(21)));
                let ret = p.add_track(return_bus().with_devices(vec![Arc::new(d_ret)]));
                let send_patch = Patch {
                    sends: vec![Send {
                        target: ret,
                        db: 0.0,
                        tap: Tap::PostFader,
                    }],
                    ..Default::default()
                };
                p.add_track(
                    send_patch
                        .apply(
                            &track(vec![clip(media, 0, BEAT)]).with_devices(vec![Arc::new(d_src)]),
                        )
                        .unwrap(),
                );
                factory
            }
            Self::UnequalParallelReturns61 => {
                let d_ret_a = builtin(BuiltinKind::GainPan);
                let d_ret_b = builtin(BuiltinKind::GainPan);
                let factory = TestFactory::default()
                    .with(d_ret_a.id(), || Box::new(LatencyProc::new(61)))
                    .with(d_ret_b.id(), || Box::new(LatencyProc::new(19)));
                let ret_a = p.add_track(return_bus().with_devices(vec![Arc::new(d_ret_a)]));
                let ret_b = p.add_track(return_bus().with_devices(vec![Arc::new(d_ret_b)]));
                let send_patch = Patch {
                    sends: vec![
                        Send {
                            target: ret_a,
                            db: 0.0,
                            tap: Tap::PostFader,
                        },
                        Send {
                            target: ret_b,
                            db: 0.0,
                            tap: Tap::PostFader,
                        },
                    ],
                    ..Default::default()
                };
                p.add_track(
                    send_patch
                        .apply(&track(vec![clip(media, 0, BEAT)]))
                        .unwrap(),
                );
                factory
            }
        };
        p.set_loop(loop_ticks.0, loop_ticks.1);
        (p, factory)
    }
}

/// Three-impulse stereo fixture:
/// - `T_EARLY = 20`: exits before loop entry (`20 + D < 100`).
/// - `T_PRE = 90`: `k = 10` samples before `LOOP_START = 100`; spills into
///   `[0, D)` at `u = D - 10` in pre-loop runs only.
/// - `T_IN = 100`: offset 0 inside loop; first-pass impulse arrives at `u = D`
///   in both pre-loop and loop-start runs, then repeats every `L` frames.
fn tagged_impulse_stereo(frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0f32; frames];
    let mut r = vec![0.0f32; frames];
    l[T_EARLY] = IMP_EARLY.0;
    r[T_EARLY] = IMP_EARLY.1;
    l[T_PRE] = IMP_PRE.0;
    r[T_PRE] = IMP_PRE.1;
    l[T_IN] = IMP_IN.0;
    r[T_IN] = IMP_IN.1;
    (l, r)
}

/// Dense opposite-polarity stereo fixture:
/// - Pre-loop `[0, 100)`: strictly negative L, strictly positive R.
/// - In-loop `[100, 100 + loop_len)`: strictly positive L, strictly negative R.
fn dense_two_band_stereo(frames: usize, loop_len: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = Vec::with_capacity(frames);
    let mut r = Vec::with_capacity(frames);
    for t in 0..frames {
        if t < LOOP_START {
            let tf = t as f32;
            l.push(-(0.10 + 0.002 * tf));
            r.push(0.08 + 0.0015 * tf);
        } else {
            let phase = ((t - LOOP_START) % loop_len) as f32;
            let step = 0.20 / loop_len as f32;
            l.push(0.15 + step * phase);
            r.push(-(0.12 + 0.75 * step * phase));
        }
    }
    (l, r)
}

fn nonzero_stereo(l: &[f32], r: &[f32]) -> Vec<usize> {
    (0..l.len())
        .filter(|&i| l[i] != 0.0 || r[i] != 0.0)
        .collect()
}

#[test]
fn pre_loop_vs_loop_start_first_pass_impulse_and_steady_state() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = tagged_impulse_stereo(24_000);

    let cases = [
        (
            Topology::DryPlusReturn58,
            LOOP_END_SHORT_TICKS,
            LOOP_LEN_SHORT,
            "e25_short_L25",
        ),
        (
            Topology::UnequalParallelReturns61,
            LOOP_END_SHORT_TICKS,
            LOOP_LEN_SHORT,
            "e25_short_L25",
        ),
        (
            Topology::DryPlusReturn58,
            LOOP_END_LONG_TICKS,
            LOOP_LEN_LONG,
            "contrast_long_L100",
        ),
    ];

    for (topo, end_ticks, loop_len, regime) in cases {
        let lat = topo.latency();
        let gain = topo.combined_gain();
        let label = topo.label();
        let expected_pre_u = lat - (LOOP_START - T_PRE);

        let mut expected_loop_start_nz = Vec::new();
        let mut u = lat;
        while u < LOOP_FRAMES {
            expected_loop_start_nz.push(u);
            u += loop_len;
        }
        let mut expected_pre_loop_nz = Vec::with_capacity(expected_loop_start_nz.len() + 1);
        expected_pre_loop_nz.push(expected_pre_u);
        expected_pre_loop_nz.extend_from_slice(&expected_loop_start_nz);

        let mut baseline_pre: Option<(Vec<f32>, Vec<f32>)> = None;
        let mut baseline_start: Option<(Vec<f32>, Vec<f32>)> = None;

        for block in BLOCKS {
            let (p, factory) =
                topo.build(src_l.clone(), src_r.clone(), (LOOP_START_TICKS, end_ticks));
            let plan = Arc::new(p.compile_with(&factory, block));
            assert_eq!(plan.output_latency(), lat, "{label}/{regime} block {block}");

            // Pre-loop entry: start at 0, run through [0, 100) into loop [100, 600).
            let mut r_pre = OfflineRenderer::new(Arc::clone(&plan), block).unwrap();
            let (pre_full_l, pre_full_r, pre_calls) =
                render_chunked(&mut r_pre, TOTAL_FRAMES, block);

            // Loop-start entry: fresh renderer started directly at LOOP_START = 100.
            let plan_fresh = Arc::new(p.compile_with(&factory, block));
            let mut r_start = OfflineRenderer::new(plan_fresh, block).unwrap();
            r_start.start_at(LOOP_START as i64);
            let (start_l, start_r, start_calls) = render_chunked(&mut r_start, LOOP_FRAMES, block);

            // 1. Pre-loop lead-in [0, 100): T_EARLY exits cleanly at T_EARLY + D < 100.
            let lead_nz = nonzero_stereo(&pre_full_l[..LOOP_START], &pre_full_r[..LOOP_START]);
            assert_eq!(
                lead_nz,
                vec![T_EARLY + lat],
                "{label}/{regime} block {block} pre-loop lead-in"
            );
            assert!(
                approx(pre_full_l[T_EARLY + lat], gain * IMP_EARLY.0, 1e-6)
                    && approx(pre_full_r[T_EARLY + lat], gain * IMP_EARLY.1, 1e-6),
                "{label}/{regime} block {block} early impulse amplitude"
            );

            // Slice pre-loop run from loop entry u = t - LOOP_START in [0, 500).
            let pre_l = &pre_full_l[LOOP_START..];
            let pre_r = &pre_full_r[LOOP_START..];

            // 2. Exact impulse positions inside [0, 500):
            //    - loop-start: ONLY u = D + m*L (pure priming silence on [0, D)).
            //    - pre-loop: single non-repeating pre-loop tail at u = D - 10,
            //      then identical first-pass impulse at u = D and steady state u = D + m*L.
            let got_start_nz = nonzero_stereo(&start_l, &start_r);
            let got_pre_nz = nonzero_stereo(pre_l, pre_r);
            assert_eq!(
                got_start_nz, expected_loop_start_nz,
                "{label}/{regime} block {block} loop-start impulse offsets"
            );
            assert_eq!(
                got_pre_nz, expected_pre_loop_nz,
                "{label}/{regime} block {block} pre-loop impulse offsets"
            );

            // 3. Exact pre-loop spillover impulse amplitude at u = D - 10 (sample-locked).
            let spill_err_l = (pre_l[expected_pre_u] - gain * IMP_PRE.0).abs();
            let spill_err_r = (pre_r[expected_pre_u] - gain * IMP_PRE.1).abs();
            assert!(
                spill_err_l <= 1e-6 && spill_err_r <= 1e-6,
                "{label}/{regime} block {block} spill impulse at u={expected_pre_u}: got ({}, {})",
                pre_l[expected_pre_u],
                pre_r[expected_pre_u]
            );
            assert_eq!(start_l[expected_pre_u], 0.0);
            assert_eq!(start_r[expected_pre_u], 0.0);

            // 4. First-pass impulse at u = D and steady-state impulse train u = D + m*L.
            let mut steady_imp_max_err_l = 0.0f32;
            let mut steady_imp_max_err_r = 0.0f32;
            for (idx, &pos) in expected_loop_start_nz.iter().enumerate() {
                if idx > 0 {
                    assert_eq!(pos - expected_loop_start_nz[idx - 1], loop_len);
                }
                let exp_l = gain * IMP_IN.0;
                let exp_r = gain * IMP_IN.1;
                steady_imp_max_err_l = steady_imp_max_err_l
                    .max((pre_l[pos] - exp_l).abs())
                    .max((start_l[pos] - exp_l).abs());
                steady_imp_max_err_r = steady_imp_max_err_r
                    .max((pre_r[pos] - exp_r).abs())
                    .max((start_r[pos] - exp_r).abs());
                assert!(
                    approx(pre_l[pos], exp_l, 1e-6) && approx(pre_r[pos], exp_r, 1e-6),
                    "{label}/{regime} block {block} pre-loop impulse at u={pos}"
                );
                assert_eq!(
                    pre_l[pos].to_bits(),
                    start_l[pos].to_bits(),
                    "{label}/{regime} block {block} impulse L bit-exact at u={pos}"
                );
                assert_eq!(
                    pre_r[pos].to_bits(),
                    start_r[pos].to_bits(),
                    "{label}/{regime} block {block} impulse R bit-exact at u={pos}"
                );
            }

            // 5. Window comparison: only the single pre-loop spillover sample at
            //    u = D - 10 differs; from u = D onward pre-loop and loop-start are bit-exact.
            let cmp_all = compare_windows(pre_l, pre_r, &start_l, &start_r);
            assert_eq!(cmp_all.mismatch_count, 1);
            assert_eq!(cmp_all.first_valid_sample, Some(expected_pre_u + 1));

            let cmp_steady = compare_windows(
                &pre_l[lat..],
                &pre_r[lat..],
                &start_l[lat..],
                &start_r[lat..],
            );
            assert_eq!(cmp_steady.mismatch_count, 0);
            assert_eq!(cmp_steady.first_valid_sample, Some(0));

            // 6. Block-size invariance across 1 / 64 / 257 frames.
            if let Some((base_pre_l, base_pre_r)) = &baseline_pre {
                let b_cmp = compare_windows(pre_l, pre_r, base_pre_l, base_pre_r);
                assert_eq!(
                    b_cmp.mismatch_count, 0,
                    "{label}/{regime} block {block} pre-loop invariance"
                );
            } else {
                baseline_pre = Some((pre_l.to_vec(), pre_r.to_vec()));
            }
            if let Some((base_s_l, base_s_r)) = &baseline_start {
                let b_cmp = compare_windows(&start_l, &start_r, base_s_l, base_s_r);
                assert_eq!(
                    b_cmp.mismatch_count, 0,
                    "{label}/{regime} block {block} loop-start invariance"
                );
            } else {
                baseline_start = Some((start_l.clone(), start_r.clone()));
            }

            println!(
                "E28_IMPULSE topo={label} regime={regime} L={loop_len} D={lat} block={block} \
                 pre_calls={pre_calls} start_calls={start_calls} spill_u={expected_pre_u} \
                 first_pass_u={lat} steady_impulses={} spill_err=({spill_err_l:.8},{spill_err_r:.8}) \
                 steady_imp_err=({steady_imp_max_err_l:.8},{steady_imp_max_err_r:.8}) \
                 steady_mismatches={} first_pass_amp=({:.6},{:.6})",
                expected_loop_start_nz.len(),
                cmp_steady.mismatch_count,
                pre_l[lat],
                pre_r[lat],
            );
        }
    }
}

#[test]
fn pre_loop_vs_loop_start_dense_first_pass_and_steady_state() {
    assert!(is_installed(), "CountingAllocator must be installed");

    let cases = [
        (
            Topology::DryPlusReturn58,
            LOOP_END_SHORT_TICKS,
            LOOP_LEN_SHORT,
            "e25_short_L25",
        ),
        (
            Topology::UnequalParallelReturns61,
            LOOP_END_SHORT_TICKS,
            LOOP_LEN_SHORT,
            "e25_short_L25",
        ),
        (
            Topology::DryPlusReturn58,
            LOOP_END_LONG_TICKS,
            LOOP_LEN_LONG,
            "contrast_long_L100",
        ),
    ];

    for (topo, end_ticks, loop_len, regime) in cases {
        let lat = topo.latency();
        let gain = topo.combined_gain();
        let label = topo.label();
        let (src_l, src_r) = dense_two_band_stereo(24_000, loop_len);

        let mut baseline_pre: Option<(Vec<f32>, Vec<f32>)> = None;
        let mut baseline_start: Option<(Vec<f32>, Vec<f32>)> = None;

        for block in BLOCKS {
            let (p, factory) =
                topo.build(src_l.clone(), src_r.clone(), (LOOP_START_TICKS, end_ticks));
            let plan = Arc::new(p.compile_with(&factory, block));
            assert_eq!(plan.output_latency(), lat, "{label}/{regime} block {block}");

            let mut r_pre = OfflineRenderer::new(Arc::clone(&plan), block).unwrap();
            let (pre_full_l, pre_full_r, pre_calls) =
                render_chunked(&mut r_pre, TOTAL_FRAMES, block);
            let pre_l = &pre_full_l[LOOP_START..];
            let pre_r = &pre_full_r[LOOP_START..];

            let plan_fresh = Arc::new(p.compile_with(&factory, block));
            let mut r_start = OfflineRenderer::new(plan_fresh, block).unwrap();
            r_start.start_at(LOOP_START as i64);
            let (start_l, start_r, start_calls) = render_chunked(&mut r_start, LOOP_FRAMES, block);

            // 1. Exact D-frame divergence window [0, D) and first_valid_sample = D.
            let cmp = compare_windows(pre_l, pre_r, &start_l, &start_r);
            assert_eq!(
                cmp.mismatch_count, lat,
                "{label}/{regime} block {block} total divergence"
            );
            assert_eq!(
                cmp.first_valid_sample,
                Some(lat),
                "{label}/{regime} block {block} first_valid_sample"
            );

            // 2. Loop-start [0, D): exact priming silence.
            let start_silence = (0..lat)
                .filter(|&u| start_l[u] == 0.0 && start_r[u] == 0.0)
                .count();
            assert_eq!(
                start_silence, lat,
                "{label}/{regime} block {block} priming silence"
            );

            // 3. Pre-loop [0, D): exact causal pre-loop carryover G * src[LOOP_START - D + u].
            let mut carry_err_l = 0.0f32;
            let mut carry_err_r = 0.0f32;
            for u in 0..lat {
                let src_idx = LOOP_START - lat + u;
                let exp_l = gain * src_l[src_idx];
                let exp_r = gain * src_r[src_idx];
                carry_err_l = carry_err_l.max((pre_l[u] - exp_l).abs());
                carry_err_r = carry_err_r.max((pre_r[u] - exp_r).abs());
                assert!(
                    pre_l[u] < 0.0 && pre_r[u] > 0.0,
                    "{label}/{regime} block {block} u={u} expected pre-loop polarity"
                );
                assert!(
                    approx(pre_l[u], exp_l, 1e-6) && approx(pre_r[u], exp_r, 1e-6),
                    "{label}/{regime} block {block} u={u} carryover mismatch"
                );
            }

            // 4. First-pass [0, L) breakdown.
            let first_pass_cmp = compare_windows(
                &pre_l[..loop_len],
                &pre_r[..loop_len],
                &start_l[..loop_len],
                &start_r[..loop_len],
            );
            let expected_first_pass_mismatches = lat.min(loop_len);
            assert_eq!(
                first_pass_cmp.mismatch_count, expected_first_pass_mismatches,
                "{label}/{regime} block {block} first-pass mismatches"
            );

            // 5. Steady state [D, 500): bit-exact between pre-loop and loop-start,
            //    matches analytical periodic in-loop reference within 1e-6.
            let mut steady_err_l = 0.0f32;
            let mut steady_err_r = 0.0f32;
            for u in lat..LOOP_FRAMES {
                let phase = (u - lat) % loop_len;
                let exp_l = gain * src_l[LOOP_START + phase];
                let exp_r = gain * src_r[LOOP_START + phase];
                steady_err_l = steady_err_l.max((pre_l[u] - exp_l).abs());
                steady_err_r = steady_err_r.max((pre_r[u] - exp_r).abs());
                assert!(
                    pre_l[u] > 0.0 && pre_r[u] < 0.0,
                    "{label}/{regime} block {block} u={u} expected in-loop polarity"
                );
                assert!(
                    approx(pre_l[u], exp_l, 1e-6) && approx(pre_r[u], exp_r, 1e-6),
                    "{label}/{regime} block {block} u={u} steady-state ref mismatch"
                );
                assert_eq!(pre_l[u].to_bits(), start_l[u].to_bits());
                assert_eq!(pre_r[u].to_bits(), start_r[u].to_bits());
            }

            // 6. Wrap-to-wrap bit-exact periodicity for all primed wraps.
            let first_primed_wrap = lat.div_ceil(loop_len);
            let total_wraps = LOOP_FRAMES / loop_len;
            for w in first_primed_wrap..(total_wraps - 1) {
                for j in 0..loop_len {
                    let a = w * loop_len + j;
                    let b = (w + 1) * loop_len + j;
                    assert_eq!(pre_l[a].to_bits(), pre_l[b].to_bits());
                    assert_eq!(pre_r[a].to_bits(), pre_r[b].to_bits());
                }
            }

            // 7. Block-size invariance across 1 / 64 / 257 frames.
            if let Some((base_pre_l, base_pre_r)) = &baseline_pre {
                let b_cmp = compare_windows(pre_l, pre_r, base_pre_l, base_pre_r);
                assert_eq!(
                    b_cmp.mismatch_count, 0,
                    "{label}/{regime} block {block} pre-loop invariance"
                );
            } else {
                baseline_pre = Some((pre_l.to_vec(), pre_r.to_vec()));
            }
            if let Some((base_s_l, base_s_r)) = &baseline_start {
                let b_cmp = compare_windows(&start_l, &start_r, base_s_l, base_s_r);
                assert_eq!(
                    b_cmp.mismatch_count, 0,
                    "{label}/{regime} block {block} loop-start invariance"
                );
            } else {
                baseline_start = Some((start_l.clone(), start_r.clone()));
            }

            println!(
                "E28_DENSE topo={label} regime={regime} L={loop_len} D={lat} block={block} \
                 pre_calls={pre_calls} start_calls={start_calls} diverge={} first_valid={:?} \
                 first_pass_mismatches={} start_silence={start_silence} \
                 carry_err=({carry_err_l:.8},{carry_err_r:.8}) \
                 steady_err=({steady_err_l:.8},{steady_err_r:.8}) \
                 peak_diff=({:.6},{:.6})",
                cmp.mismatch_count,
                cmp.first_valid_sample,
                first_pass_cmp.mismatch_count,
                cmp.max_abs_err_l,
                cmp.max_abs_err_r,
            );
        }
    }
}

#[test]
fn pre_loop_vs_loop_start_delayed_automation_first_pass_and_steady_state() {
    assert!(is_installed(), "CountingAllocator must be installed");

    let mut baseline_pre: Option<(Vec<f32>, Vec<f32>)> = None;
    let mut baseline_start: Option<(Vec<f32>, Vec<f32>)> = None;

    for block in BLOCKS {
        let mut p = Proj::new();
        let d_src = builtin(BuiltinKind::GainPan);
        let d_grp = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(d_src.id(), || Box::new(LatencyProc::new(37)))
            .with(d_grp.id(), || Box::new(LatencyProc::new(21)));

        let group_patch = rizz_engine::mix::Patch {
            role: rizz_engine::mix::Role::Group,
            volume: vec![
                Point {
                    tick: LOOP_START_TICKS,
                    value: 0.0,
                },
                Point {
                    tick: LOOP_END_SHORT_TICKS,
                    value: -20.0,
                },
            ],
            ..Default::default()
        };
        let bus_track = hard_left(track(vec![])).with_devices(vec![Arc::new(d_grp)]);
        let grp_id = p.add_track(group_patch.apply(&bus_track).unwrap());

        let media = p.mono(dc(0.5, 24_000));
        let src_track =
            hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![Arc::new(d_src)]);
        let route_patch = rizz_engine::mix::Patch {
            output: Some(grp_id),
            ..Default::default()
        };
        p.add_track(route_patch.apply(&src_track).unwrap());
        p.set_loop(LOOP_START_TICKS, LOOP_END_SHORT_TICKS);

        let plan = Arc::new(p.compile_with(&factory, block));
        assert_eq!(plan.output_latency(), 58, "automation block {block}");

        let mut r_pre = OfflineRenderer::new(Arc::clone(&plan), block).unwrap();
        let (pre_full_l, pre_full_r, pre_calls) = render_chunked(&mut r_pre, TOTAL_FRAMES, block);
        let pre_l = &pre_full_l[LOOP_START..];
        let pre_r = &pre_full_r[LOOP_START..];

        let plan_fresh = Arc::new(p.compile_with(&factory, block));
        let mut r_start = OfflineRenderer::new(plan_fresh, block).unwrap();
        r_start.start_at(LOOP_START as i64);
        let (start_l, start_r, start_calls) = render_chunked(&mut r_start, LOOP_FRAMES, block);

        // 1. Divergence window is exact [0, 58): pre-loop carries 0 dB DC (0.5),
        //    loop-start emits exact priming silence (0.0).
        let cmp = compare_windows(pre_l, pre_r, &start_l, &start_r);
        assert_eq!(cmp.mismatch_count, 58);
        assert_eq!(cmp.first_valid_sample, Some(58));

        let mut pre_carry_err = 0.0f32;
        for u in 0..58 {
            assert_eq!(start_l[u], 0.0);
            assert_eq!(start_r[u], 0.0);
            pre_carry_err = pre_carry_err.max((pre_l[u] - 0.5).abs());
            assert!(approx(pre_l[u], 0.5, 1e-6), "block {block} u={u}");
            assert_eq!(pre_r[u], 0.0);
        }

        // 2. Steady state [58, 500): bit-exact between pre-loop and loop-start,
        //    matches analytical 0 dB -> -20 dB ramp across wraps.
        let mut steady_err = 0.0f32;
        for u in 58..LOOP_FRAMES {
            let phase = ((u - 58) % LOOP_LEN_SHORT) as f32 / LOOP_LEN_SHORT as f32;
            let expected = 0.5 * 10.0f32.powf(-phase);
            steady_err = steady_err.max((pre_l[u] - expected).abs());
            assert!(approx(pre_l[u], expected, 1e-6), "block {block} u={u}");
            assert_eq!(pre_l[u].to_bits(), start_l[u].to_bits());
            assert_eq!(pre_r[u].to_bits(), start_r[u].to_bits());
        }

        if let Some((base_pre_l, base_pre_r)) = &baseline_pre {
            assert_eq!(
                compare_windows(pre_l, pre_r, base_pre_l, base_pre_r).mismatch_count,
                0
            );
        } else {
            baseline_pre = Some((pre_l.to_vec(), pre_r.to_vec()));
        }
        if let Some((base_s_l, base_s_r)) = &baseline_start {
            assert_eq!(
                compare_windows(&start_l, &start_r, base_s_l, base_s_r).mismatch_count,
                0
            );
        } else {
            baseline_start = Some((start_l.clone(), start_r.clone()));
        }

        println!(
            "E28_AUTOMATION D=58 L=25 block={block} pre_calls={pre_calls} start_calls={start_calls} \
             diverge={} first_valid={:?} pre_carry_err={pre_carry_err:.8} steady_err={steady_err:.8}",
            cmp.mismatch_count, cmp.first_valid_sample,
        );
    }
}

#[test]
fn negative_control_alloc_guard_zero_latency_and_sensitivity() {
    // 1. Allocation guard sensitivity: intentional allocation + drop must count >= 2.
    assert!(is_installed(), "CountingAllocator must be installed");
    let (_, alloc_count) = count_allocations(|| {
        let v = vec![1u8; 128];
        std::hint::black_box(&v);
    });
    assert!(
        alloc_count >= 2,
        "expected >= 2 allocator calls (alloc + dealloc), got {alloc_count}"
    );

    // 2. Zero-latency control (D = 0) on both impulse and dense fixtures at 1/64/257:
    //    zero spillover, first-pass impulse at u = 0, zero divergence.
    let (imp_l, imp_r) = tagged_impulse_stereo(24_000);
    let (dense_l, dense_r) = dense_two_band_stereo(24_000, LOOP_LEN_SHORT);

    for block in BLOCKS {
        // Impulse D = 0
        let mut p_imp = Proj::new();
        let m_imp = p_imp.add_media(vec![imp_l.clone(), imp_r.clone()]);
        p_imp.add_track(track(vec![clip(m_imp, 0, BEAT)]));
        p_imp.set_loop(LOOP_START_TICKS, LOOP_END_SHORT_TICKS);
        let plan_imp = Arc::new(p_imp.compile(block));
        assert_eq!(plan_imp.output_latency(), 0);

        let mut r_pre = OfflineRenderer::new(Arc::new(p_imp.compile(block)), block).unwrap();
        let (pre_full_l, pre_full_r, _) = render_chunked(&mut r_pre, TOTAL_FRAMES, block);
        let mut r_start = OfflineRenderer::new(Arc::new(p_imp.compile(block)), block).unwrap();
        r_start.start_at(LOOP_START as i64);
        let (start_l, start_r, _) = render_chunked(&mut r_start, LOOP_FRAMES, block);

        let imp_cmp = compare_windows(
            &pre_full_l[LOOP_START..],
            &pre_full_r[LOOP_START..],
            &start_l,
            &start_r,
        );
        assert_eq!(imp_cmp.mismatch_count, 0);
        assert_eq!(imp_cmp.first_valid_sample, Some(0));
        let start_nz = nonzero_stereo(&start_l, &start_r);
        assert_eq!(start_nz[0], 0, "D=0 first-pass impulse must land at u=0");
        assert_eq!(start_nz.len(), LOOP_FRAMES / LOOP_LEN_SHORT);

        // Dense D = 0
        let mut p_dense = Proj::new();
        let m_dense = p_dense.add_media(vec![dense_l.clone(), dense_r.clone()]);
        p_dense.add_track(track(vec![clip(m_dense, 0, BEAT)]));
        p_dense.set_loop(LOOP_START_TICKS, LOOP_END_SHORT_TICKS);
        let plan_dense = Arc::new(p_dense.compile(block));
        assert_eq!(plan_dense.output_latency(), 0);

        let mut rd_pre = OfflineRenderer::new(Arc::new(p_dense.compile(block)), block).unwrap();
        let (dp_l, dp_r, _) = render_chunked(&mut rd_pre, TOTAL_FRAMES, block);
        let mut rd_start = OfflineRenderer::new(Arc::new(p_dense.compile(block)), block).unwrap();
        rd_start.start_at(LOOP_START as i64);
        let (ds_l, ds_r, _) = render_chunked(&mut rd_start, LOOP_FRAMES, block);

        let dense_cmp = compare_windows(&dp_l[LOOP_START..], &dp_r[LOOP_START..], &ds_l, &ds_r);
        assert_eq!(dense_cmp.mismatch_count, 0);
        assert_eq!(dense_cmp.first_valid_sample, Some(0));

        if block == 64 {
            // 3. Single-sample perturbation sensitivity in steady state.
            let mut perturbed_r = ds_r.clone();
            let glitch_u = 68;
            perturbed_r[glitch_u] += 1e-4;
            let glitch_cmp = compare_windows(&dp_l[LOOP_START..], &perturbed_r, &ds_l, &ds_r);
            assert_eq!(glitch_cmp.mismatch_count, 1);
            assert_eq!(glitch_cmp.first_valid_sample, Some(glitch_u + 1));
            assert_eq!(glitch_cmp.max_abs_err_l, 0.0);
            assert!(approx(glitch_cmp.max_abs_err_r, 1e-4, 1e-6));

            // 4. One-sample phase-slip sensitivity.
            let slip_cmp = compare_windows(
                &dp_l[LOOP_START + 1..],
                &dp_r[LOOP_START + 1..],
                &ds_l[..LOOP_FRAMES - 1],
                &ds_r[..LOOP_FRAMES - 1],
            );
            assert_eq!(slip_cmp.mismatch_count, LOOP_FRAMES - 1);
            assert_eq!(slip_cmp.first_valid_sample, None);

            println!(
                "E28_NEG_CONTROL alloc_calls={alloc_count} d0_imp_mismatches={} d0_dense_mismatches={} \
                 glitch_mismatches={} glitch_first_valid={:?} glitch_err=({:.6},{:.6}) \
                 slip_mismatches={} slip_first_valid={:?}",
                imp_cmp.mismatch_count,
                dense_cmp.mismatch_count,
                glitch_cmp.mismatch_count,
                glitch_cmp.first_valid_sample,
                glitch_cmp.max_abs_err_l,
                glitch_cmp.max_abs_err_r,
                slip_cmp.mismatch_count,
                slip_cmp.first_valid_sample,
            );
        }
    }
}
