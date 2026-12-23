//! E25 (#119): compare latency-compensated repeated short loops where
//! device/return delay exceeds loop length; measure exact alignment and
//! identify pre-wrap contamination against fresh numerical references across
//! repeated wraps and irregular block partitions.
mod common;

use common::alloc_guard::{count_allocations, is_installed};
use common::*;
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

/// Short loop length: 1 tick at 120 BPM / 48 kHz = 25 samples.
const LOOP_LEN: usize = 25;
/// Pre-loop lead-in for entry tests: 4 ticks = 100 samples.
const LOOP_START_TICKS: i64 = 4;
const LOOP_END_TICKS: i64 = 5;
const LOOP_START: usize = 100;
/// Total frames rendered in continuing runs (600 frames = 24 wraps from 0,
/// or 100 pre-loop frames + 20 wraps from LOOP_START).
const FRAMES: usize = 600;
/// Wrap boundary used when slicing a continuing loop starting at 0 (wrap 10).
const SLICE_WRAP_OFFSET: usize = 10 * LOOP_LEN;
const BLOCKS: [usize; 5] = [1, 13, 31, 97, 313];
const PARTS: [usize; 7] = [31, 17, 128, 3, 97, 64, 251];

fn bus() -> Track {
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

/// Uniquely tagged stereo fixture for `[0, 25)` loop tests:
/// strictly nonzero at every sample, opposite channel polarities, and
/// distinct per-sample magnitudes so any phase slip or contamination is
/// uniquely identifiable. Peak amplitude stays well below 1.0 even at 3*CENTRE.
fn short_loop_stereo(frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = Vec::with_capacity(frames);
    let mut r = Vec::with_capacity(frames);
    for t in 0..frames {
        let phase = (t % LOOP_LEN) as f32;
        l.push(0.15 + 0.008 * phase);
        r.push(-(0.12 + 0.006 * phase));
    }
    (l, r)
}

/// Two-band stereo fixture for pre-loop entry into `[100, 125)`:
/// - Pre-loop `[0, 100)`: strictly negative L, strictly positive R.
/// - In-loop `[100, 125)`: strictly positive L, strictly negative R.
///
/// Polarity inversion makes every pre-loop sample that bleeds across loop
/// wraps algebraically separable from in-loop samples.
fn pre_loop_and_loop_stereo(frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = Vec::with_capacity(frames);
    let mut r = Vec::with_capacity(frames);
    for t in 0..frames {
        if t < LOOP_START {
            let tf = t as f32;
            l.push(-(0.10 + 0.002 * tf));
            r.push(0.08 + 0.0015 * tf);
        } else {
            let phase = ((t - LOOP_START) % LOOP_LEN) as f32;
            l.push(0.15 + 0.008 * phase);
            r.push(-(0.12 + 0.006 * phase));
        }
    }
    (l, r)
}

fn render_irregular(
    renderer: &mut OfflineRenderer,
    l: &mut [f32],
    r: &mut [f32],
    start: usize,
    end: usize,
    pattern_index: &mut usize,
) -> usize {
    let mut pos = start;
    let mut calls = 0;
    while pos < end {
        let n = PARTS[*pattern_index % PARTS.len()].min(end - pos);
        assert_no_alloc(|| renderer.render_into(&mut l[pos..pos + n], &mut r[pos..pos + n]));
        *pattern_index += 1;
        pos += n;
        calls += 1;
    }
    calls
}

#[derive(Debug, Clone, Copy)]
struct WindowComparison {
    /// First sample index in `[0, len)` where `(a_l, a_r)` is bit-exact with
    /// `(ref_l, ref_r)` and stays bit-exact through `len - 1`.
    first_valid_sample: Option<usize>,
    /// Total frames in `[0, len)` that differ bit-wise on L or R.
    mismatch_count: usize,
    /// Peak absolute error on L and R across `[0, len)`.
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
    /// Source LatencyProc(37) + PostFader 0 dB send to Return LatencyProc(21).
    /// Total graph latency = 58 (> 2 * LOOP_LEN = 50), combined gain = 2 * CENTRE.
    DryPlusReturn58,
    /// Source (0 latency) -> Dry (host PDC 61) + Return A LatencyProc(61) +
    /// Return B LatencyProc(19) (host PDC 42).
    /// Total graph latency = 61 (> 2 * LOOP_LEN = 50), combined gain = 3 * CENTRE.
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
                let ret = p.add_track(bus().with_devices(vec![Arc::new(d_ret)]));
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
                let ret_a = p.add_track(bus().with_devices(vec![Arc::new(d_ret_a)]));
                let ret_b = p.add_track(bus().with_devices(vec![Arc::new(d_ret_b)]));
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

#[test]
fn short_loop_repeated_wraps_exact_alignment_and_pre_wrap_carryover() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = short_loop_stereo(24_000);

    for topo in [
        Topology::DryPlusReturn58,
        Topology::UnequalParallelReturns61,
    ] {
        let lat = topo.latency();
        let gain = topo.combined_gain();
        let label = topo.label();
        let mut baseline: Option<(Vec<f32>, Vec<f32>)> = None;

        for block in BLOCKS {
            let (p, factory) = topo.build(src_l.clone(), src_r.clone(), (0, 1));
            let plan = Arc::new(p.compile_with(&factory, block));
            assert_eq!(plan.output_latency(), lat, "{label} block {block}");

            let mut renderer = OfflineRenderer::new(plan, block).unwrap();
            let (mut l, mut r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
            let mut part = 0;
            let callbacks = render_irregular(&mut renderer, &mut l, &mut r, 0, FRAMES, &mut part);

            // 1. Positive exact alignment: initial priming silence [0, lat).
            let premature_nonzero = (0..lat).filter(|&i| l[i] != 0.0 || r[i] != 0.0).count();
            assert_eq!(
                premature_nonzero, 0,
                "{label} block {block} priming silence"
            );

            // 2. Positive exact alignment: steady-state periodic reference [lat, FRAMES).
            let mut steady_max_err_l = 0.0f32;
            let mut steady_max_err_r = 0.0f32;
            for t in lat..FRAMES {
                let phase = (t - lat) % LOOP_LEN;
                let exp_l = gain * src_l[phase];
                let exp_r = gain * src_r[phase];
                steady_max_err_l = steady_max_err_l.max((l[t] - exp_l).abs());
                steady_max_err_r = steady_max_err_r.max((r[t] - exp_r).abs());
                assert!(
                    approx(l[t], exp_l, 1e-6) && approx(r[t], exp_r, 1e-6),
                    "{label} block {block} frame {t}: got ({}, {}) expected ({exp_l}, {exp_r})",
                    l[t],
                    r[t]
                );
            }

            // 3. Wrap-to-wrap bit-exact periodicity once primed (wraps 3..23).
            let first_full_primed_wrap = lat.div_ceil(LOOP_LEN);
            let total_wraps = FRAMES / LOOP_LEN;
            for w in first_full_primed_wrap..(total_wraps - 1) {
                for j in 0..LOOP_LEN {
                    let a = w * LOOP_LEN + j;
                    let b = (w + 1) * LOOP_LEN + j;
                    assert_eq!(
                        l[a].to_bits(),
                        l[b].to_bits(),
                        "{label} block {block} wrap {w}->{next} j={j} L",
                        next = w + 1
                    );
                    assert_eq!(
                        r[a].to_bits(),
                        r[b].to_bits(),
                        "{label} block {block} wrap {w}->{next} j={j} R",
                        next = w + 1
                    );
                }
            }

            // 4. Bit-exact invariance across all configured block sizes.
            if let Some((ref base_l, ref base_r)) = baseline {
                let cmp = compare_windows(&l, &r, base_l, base_r);
                assert_eq!(
                    cmp.mismatch_count, 0,
                    "{label} block {block} differed from block {}",
                    BLOCKS[0]
                );
            } else {
                baseline = Some((l.clone(), r.clone()));
            }

            // 5. Pre-wrap carryover at wrap boundary W = 10 * LOOP_LEN (250) vs
            //    a fresh numerical renderer started at 0.
            let win_len = FRAMES - SLICE_WRAP_OFFSET;
            let mut fresh =
                OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
            let (mut fl, mut fr) = (vec![0.0; win_len], vec![0.0; win_len]);
            let mut fpart = 0;
            render_irregular(&mut fresh, &mut fl, &mut fr, 0, win_len, &mut fpart);

            let cont_l = &l[SLICE_WRAP_OFFSET..];
            let cont_r = &r[SLICE_WRAP_OFFSET..];
            let cmp_fresh = compare_windows(cont_l, cont_r, &fl, &fr);
            assert_eq!(
                cmp_fresh.first_valid_sample,
                Some(lat),
                "{label} block {block} wrap-slice vs fresh"
            );
            assert_eq!(
                cmp_fresh.mismatch_count, lat,
                "{label} block {block} pre-wrap carryover count"
            );
            // Every frame in [0, lat) of the fresh renderer is exact silence,
            // while continuing emits pre-wrap samples from wraps 8 and 9.
            for i in 0..lat {
                assert_eq!(fl[i], 0.0);
                assert_eq!(fr[i], 0.0);
                let phase = (SLICE_WRAP_OFFSET + i - lat) % LOOP_LEN;
                assert!(approx(cont_l[i], gain * src_l[phase], 1e-6));
                assert!(approx(cont_r[i], gain * src_r[phase], 1e-6));
            }

            eprintln!(
                "e25_repeated_wraps topo={label} block={block} loop_len={LOOP_LEN} \
                 delay={lat} wraps={total_wraps} priming_nonzero={premature_nonzero} \
                 steady_max_err_l={steady_max_err_l:.8} steady_max_err_r={steady_max_err_r:.8} \
                 pre_wrap_carry_frames={} fresh_converge_offset={} \
                 callbacks={callbacks} alloc_free=1",
                cmp_fresh.mismatch_count,
                cmp_fresh.first_valid_sample.unwrap(),
            );
        }
    }
}

#[test]
fn pre_loop_entry_into_short_loop_measures_pre_wrap_contamination() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = pre_loop_and_loop_stereo(24_000);
    let loop_win = FRAMES - LOOP_START;

    for topo in [
        Topology::DryPlusReturn58,
        Topology::UnequalParallelReturns61,
    ] {
        let lat = topo.latency();
        let gain = topo.combined_gain();
        let label = topo.label();
        let mut baseline: Option<(Vec<f32>, Vec<f32>)> = None;

        for block in BLOCKS {
            let (p, factory) = topo.build(
                src_l.clone(),
                src_r.clone(),
                (LOOP_START_TICKS, LOOP_END_TICKS),
            );
            let plan = Arc::new(p.compile_with(&factory, block));
            assert_eq!(plan.output_latency(), lat, "{label} block {block}");

            // Continuing render from sample 0: plays pre-loop [0, 100), enters
            // loop [100, 125) at t = 100, then wraps 20 times through t = 600.
            let mut continuing = OfflineRenderer::new(plan, block).unwrap();
            let (mut cl, mut cr) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
            let mut cpart = 0;
            let callbacks =
                render_irregular(&mut continuing, &mut cl, &mut cr, 0, FRAMES, &mut cpart);

            // Fresh numerical reference started directly at LOOP_START (100).
            let mut fresh =
                OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
            fresh.start_at(LOOP_START as i64);
            let (mut fl, mut fr) = (vec![0.0; loop_win], vec![0.0; loop_win]);
            let mut fpart = 0;
            render_irregular(&mut fresh, &mut fl, &mut fr, 0, loop_win, &mut fpart);

            // Bit-exact invariance across configured block sizes.
            if let Some((ref base_l, ref base_r)) = baseline {
                let cmp = compare_windows(&cl, &cr, base_l, base_r);
                assert_eq!(
                    cmp.mismatch_count, 0,
                    "{label} block {block} block-invariance"
                );
            } else {
                baseline = Some((cl.clone(), cr.clone()));
            }

            let in_loop_l = &cl[LOOP_START..];
            let in_loop_r = &cr[LOOP_START..];
            let cmp = compare_windows(in_loop_l, in_loop_r, &fl, &fr);

            // Exact pre-loop contamination spans [0, lat) inside the loop:
            // Wrap 0 [0, 25): 25/25 frames contaminated
            // Wrap 1 [25, 50): 25/25 frames contaminated (after 1st wrap!)
            // Wrap 2 [50, 75): lat - 50 frames contaminated (after 2nd wrap!)
            // Wraps 3..20: 0 frames contaminated, bit-exact with fresh.
            assert_eq!(cmp.first_valid_sample, Some(lat), "{label} block {block}");
            assert_eq!(cmp.mismatch_count, lat, "{label} block {block}");

            let mut wrap0_contam = 0usize;
            let mut wrap1_contam = 0usize;
            let mut wrap2_contam = 0usize;
            let mut post_wrap2_contam = 0usize;
            let mut contam_max_err_l = 0.0f32;
            let mut contam_max_err_r = 0.0f32;

            for u in 0..loop_win {
                let is_pre_loop_polarity = in_loop_l[u] < 0.0 && in_loop_r[u] > 0.0;
                let is_in_loop_polarity = in_loop_l[u] > 0.0 && in_loop_r[u] < 0.0;
                if u < lat {
                    assert!(
                        is_pre_loop_polarity,
                        "{label} block {block} u={u}: expected pre-loop polarity, got ({}, {})",
                        in_loop_l[u], in_loop_r[u]
                    );
                    assert_eq!(fl[u], 0.0);
                    assert_eq!(fr[u], 0.0);
                    let src_idx = LOOP_START + u - lat;
                    let exp_l = gain * src_l[src_idx];
                    let exp_r = gain * src_r[src_idx];
                    contam_max_err_l = contam_max_err_l.max((in_loop_l[u] - exp_l).abs());
                    contam_max_err_r = contam_max_err_r.max((in_loop_r[u] - exp_r).abs());
                    assert!(approx(in_loop_l[u], exp_l, 1e-6));
                    assert!(approx(in_loop_r[u], exp_r, 1e-6));
                    match u / LOOP_LEN {
                        0 => wrap0_contam += 1,
                        1 => wrap1_contam += 1,
                        2 => wrap2_contam += 1,
                        _ => post_wrap2_contam += 1,
                    }
                } else {
                    assert!(
                        is_in_loop_polarity,
                        "{label} block {block} u={u}: expected pure in-loop polarity, got ({}, {})",
                        in_loop_l[u], in_loop_r[u]
                    );
                    if is_pre_loop_polarity {
                        post_wrap2_contam += 1;
                    }
                    let src_idx = LOOP_START + ((u - lat) % LOOP_LEN);
                    assert!(approx(in_loop_l[u], gain * src_l[src_idx], 1e-6));
                    assert!(approx(in_loop_r[u], gain * src_r[src_idx], 1e-6));
                }
            }

            assert_eq!(wrap0_contam, LOOP_LEN);
            assert_eq!(wrap1_contam, LOOP_LEN);
            assert_eq!(wrap2_contam, lat - 2 * LOOP_LEN);
            assert_eq!(post_wrap2_contam, 0);

            eprintln!(
                "e25_pre_loop_entry topo={label} block={block} delay={lat} \
                 contam_total={} wrap0={wrap0_contam} wrap1={wrap1_contam} \
                 wrap2={wrap2_contam} post_wrap2={post_wrap2_contam} \
                 first_clean_u={} contam_ref_err_l={contam_max_err_l:.8} \
                 contam_ref_err_r={contam_max_err_r:.8} \
                 peak_diff_l={:.6} peak_diff_r={:.6} callbacks={callbacks} alloc_free=1",
                cmp.mismatch_count,
                cmp.first_valid_sample.unwrap(),
                cmp.max_abs_err_l,
                cmp.max_abs_err_r,
            );
        }
    }
}

#[test]
fn short_loop_delayed_automation_follows_wraps_without_pre_wrap_drift() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let lat = 58usize;
    let loop_win = FRAMES - LOOP_START;

    // Automation ramps from 0 dB at tick 4 (sample 100) to -20 dB at tick 5
    // (sample 125). Pre-loop samples [0, 100) clamp to 0 dB.
    let ramp = vec![
        Point {
            tick: LOOP_START_TICKS,
            value: 0.0,
        },
        Point {
            tick: LOOP_END_TICKS,
            value: -20.0,
        },
    ];

    for block in BLOCKS {
        let mut p = Proj::new();
        let d_src = builtin(BuiltinKind::GainPan);
        let d_grp = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(d_src.id(), || Box::new(LatencyProc::new(37)))
            .with(d_grp.id(), || Box::new(LatencyProc::new(21)));
        let group_patch = Patch {
            role: Role::Group,
            volume: ramp.clone(),
            ..Default::default()
        };
        let grp = p.add_track(
            group_patch
                .apply(&hard_left(track(vec![])).with_devices(vec![Arc::new(d_grp)]))
                .unwrap(),
        );
        let media = p.mono(dc(0.5, 24_000));
        let src_patch = Patch {
            output: Some(grp),
            ..Default::default()
        };
        p.add_track(
            src_patch
                .apply(
                    &hard_left(track(vec![clip(media, 0, BEAT)]))
                        .with_devices(vec![Arc::new(d_src)]),
                )
                .unwrap(),
        );
        p.set_loop(LOOP_START_TICKS, LOOP_END_TICKS);

        let plan = Arc::new(p.compile_with(&factory, block));
        assert_eq!(plan.output_latency(), lat);

        let mut continuing = OfflineRenderer::new(plan, block).unwrap();
        let (mut cl, mut cr) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut cpart = 0;
        let callbacks = render_irregular(&mut continuing, &mut cl, &mut cr, 0, FRAMES, &mut cpart);

        let mut fresh =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
        fresh.start_at(LOOP_START as i64);
        let (mut fl, mut fr) = (vec![0.0; loop_win], vec![0.0; loop_win]);
        let mut fpart = 0;
        render_irregular(&mut fresh, &mut fl, &mut fr, 0, loop_win, &mut fpart);

        let in_loop_l = &cl[LOOP_START..];
        let in_loop_r = &cr[LOOP_START..];
        let cmp = compare_windows(in_loop_l, in_loop_r, &fl, &fr);
        assert_eq!(cmp.first_valid_sample, Some(lat), "block {block}");
        assert_eq!(cmp.mismatch_count, lat, "block {block}");

        // [0, 58) inside loop carries pre-loop 0 dB (0.5 on L, 0.0 on R).
        for u in 0..lat {
            assert!(approx(in_loop_l[u], 0.5, 1e-6), "block {block} u={u}");
            assert_eq!(in_loop_r[u], 0.0);
            assert_eq!(fl[u], 0.0);
        }

        // [58, loop_win) follows exact periodic loop ramp, matching analytical
        // expectation and bit-exact with fresh renderer started at LOOP_START.
        let mut max_err = 0.0f32;
        for u in lat..loop_win {
            let phase = ((u - lat) % LOOP_LEN) as f32 / LOOP_LEN as f32;
            let exp = 0.5 * 10f32.powf(-phase);
            max_err = max_err.max((in_loop_l[u] - exp).abs());
            assert!(
                approx(in_loop_l[u], exp, 1e-6),
                "block {block} u={u}: got {} expected {exp}",
                in_loop_l[u]
            );
            assert_eq!(in_loop_r[u], 0.0);
        }

        eprintln!(
            "e25_delayed_auto block={block} delay={lat} pre_loop_carry_frames={} \
             first_clean_u={} steady_max_err={max_err:.8} callbacks={callbacks} alloc_free=1",
            cmp.mismatch_count,
            cmp.first_valid_sample.unwrap(),
        );
    }
}

#[test]
fn negative_control_alloc_guard_and_contamination_sensitivity() {
    // 1. Allocation guard negative control: CountingAllocator is installed and
    //    catches real heap allocation + deallocation.
    assert!(is_installed(), "CountingAllocator must be installed");
    let (_, alloc_calls) = count_allocations(|| {
        let v = std::hint::black_box(vec![1u8; 128]);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >=2 allocator calls (alloc+dealloc), got {alloc_calls}"
    );

    // 2. Zero-latency negative control (delay = 0): same pre-loop [0, 100) +
    //    short loop [100, 125) fixture must show 0 pre-loop contamination
    //    frames and bit-exact match with fresh from u = 0.
    let (src_l, src_r) = pre_loop_and_loop_stereo(24_000);
    let mut p = Proj::new();
    let media = p.add_media(vec![src_l, src_r]);
    let ret = p.add_track(bus());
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
            .apply(&track(vec![clip(media, 0, BEAT)]))
            .unwrap(),
    );
    p.set_loop(LOOP_START_TICKS, LOOP_END_TICKS);

    let loop_win = FRAMES - LOOP_START;
    let mut continuing = OfflineRenderer::new(Arc::new(p.compile(97)), 97).unwrap();
    let (mut cl, mut cr) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
    let mut cpart = 0;
    render_irregular(&mut continuing, &mut cl, &mut cr, 0, FRAMES, &mut cpart);

    let mut fresh = OfflineRenderer::new(Arc::new(p.compile(97)), 97).unwrap();
    fresh.start_at(LOOP_START as i64);
    let (mut fl, mut fr) = (vec![0.0; loop_win], vec![0.0; loop_win]);
    let mut fpart = 0;
    render_irregular(&mut fresh, &mut fl, &mut fr, 0, loop_win, &mut fpart);

    let cmp_zero_lat = compare_windows(&cl[LOOP_START..], &cr[LOOP_START..], &fl, &fr);
    assert_eq!(cmp_zero_lat.mismatch_count, 0);
    assert_eq!(cmp_zero_lat.first_valid_sample, Some(0));
    assert_eq!(cmp_zero_lat.max_abs_err_l, 0.0);
    assert_eq!(cmp_zero_lat.max_abs_err_r, 0.0);

    // 3. Single-sample contamination sensitivity on R at u = 80 (inside Wrap 3).
    let mut glitch_r = cr[LOOP_START..].to_vec();
    glitch_r[80] += 1e-4;
    let cmp_glitch = compare_windows(&cl[LOOP_START..], &glitch_r, &fl, &fr);
    assert_eq!(cmp_glitch.mismatch_count, 1);
    assert_eq!(cmp_glitch.first_valid_sample, Some(81));
    assert!(approx(cmp_glitch.max_abs_err_r, 1e-4, 1e-6));
    assert_eq!(cmp_glitch.max_abs_err_l, 0.0);

    // 4. One-sample phase-slip sensitivity: shifting reference by 1 sample
    //    must flag 100% of frames.
    let cmp_slip = compare_windows(
        &cl[LOOP_START..FRAMES - 1],
        &cr[LOOP_START..FRAMES - 1],
        &fl[1..],
        &fr[1..],
    );
    assert_eq!(cmp_slip.mismatch_count, loop_win - 1);
    assert_eq!(cmp_slip.first_valid_sample, None);

    eprintln!(
        "e25_negative_control alloc_guard_calls={alloc_calls} \
         zero_lat_mismatches={} zero_lat_first_clean={} \
         glitch_mismatches={} glitch_first_clean={} glitch_err_r={:.6} \
         phase_slip_mismatches={}/{} phase_slip_first_clean=None",
        cmp_zero_lat.mismatch_count,
        cmp_zero_lat.first_valid_sample.unwrap(),
        cmp_glitch.mismatch_count,
        cmp_glitch.first_valid_sample.unwrap(),
        cmp_glitch.max_abs_err_r,
        cmp_slip.mismatch_count,
        loop_win - 1,
    );
}
