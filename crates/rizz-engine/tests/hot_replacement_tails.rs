//! E17 (#119): distinguish continuous hot-replacement tails from replacement
//! priming using a dense decaying stereo fixture compared against an
//! unchanged-plan reference, measuring exact discontinuities and first valid
//! sample across irregular callback partitions.
mod common;

use common::alloc_guard::{count_allocations, is_installed};
use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

const FRAMES: usize = 1500;
const SWAP_AT: usize = 709;
const BLOCKS: [usize; 4] = [1, 31, 97, 313];
const PARTS: [usize; 7] = [31, 17, 128, 3, 97, 64, 251];

fn bus() -> Track {
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

/// Dense decaying stereo fixture: strictly nonzero at every sample on both
/// channels, opposite polarities, and distinct exponential decay constants so
/// any sample shift, priming zero, or channel swap is uniquely identifiable.
fn dense_decaying_stereo(frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = Vec::with_capacity(frames);
    let mut r = Vec::with_capacity(frames);
    for t in 0..frames {
        let tf = t as f64;
        l.push((0.8 * (-tf / 1200.0).exp()) as f32);
        r.push((-0.6 * (-tf / 900.0).exp()) as f32);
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
struct TransitionMetrics {
    /// First sample >= `swap_at` where `(l[t], r[t])` is bit-exact with `ref`
    /// and remains bit-exact through `frames - 1`.
    first_valid_sample: Option<usize>,
    /// Total frames in `swap_at..frames` that differ from `ref` on L or R.
    mismatch_count: usize,
    /// Exact zero frames `(0.0, 0.0)` inside `swap_at..first_valid_sample`.
    zero_frames_in_window: usize,
    /// Step magnitude at swap entry: `max(|l[s]-l[s-1]|, |r[s]-r[s-1]|)`.
    entry_step_l: f32,
    entry_step_r: f32,
    /// Reference natural step at swap boundary for comparison.
    ref_step_l: f32,
    ref_step_r: f32,
    /// Peak absolute error vs `ref` in `swap_at..frames`.
    max_abs_err_l: f32,
    max_abs_err_r: f32,
    /// Exit step at `first_valid_sample` (if `first_valid_sample > swap_at`).
    exit_step_l: f32,
    exit_step_r: f32,
}

fn measure_transition(
    l: &[f32],
    r: &[f32],
    ref_l: &[f32],
    ref_r: &[f32],
    swap_at: usize,
) -> TransitionMetrics {
    let frames = l.len();
    assert_eq!(r.len(), frames);
    assert_eq!(ref_l.len(), frames);
    assert_eq!(ref_r.len(), frames);

    let mut mismatch_count = 0usize;
    let mut last_mismatch: Option<usize> = None;
    let mut max_abs_err_l = 0.0f32;
    let mut max_abs_err_r = 0.0f32;

    for i in swap_at..frames {
        let dl = (l[i] - ref_l[i]).abs();
        let dr = (r[i] - ref_r[i]).abs();
        if dl > max_abs_err_l {
            max_abs_err_l = dl;
        }
        if dr > max_abs_err_r {
            max_abs_err_r = dr;
        }
        if l[i].to_bits() != ref_l[i].to_bits() || r[i].to_bits() != ref_r[i].to_bits() {
            mismatch_count += 1;
            last_mismatch = Some(i);
        }
    }

    let first_valid_sample = match last_mismatch {
        None => Some(swap_at),
        Some(last) if last + 1 < frames => Some(last + 1),
        Some(_) => None,
    };

    let window_end = first_valid_sample.unwrap_or(frames);
    let zero_frames_in_window = (swap_at..window_end)
        .filter(|&i| l[i] == 0.0 && r[i] == 0.0)
        .count();

    let entry_step_l = (l[swap_at] - l[swap_at - 1]).abs();
    let entry_step_r = (r[swap_at] - r[swap_at - 1]).abs();
    let ref_step_l = (ref_l[swap_at] - ref_l[swap_at - 1]).abs();
    let ref_step_r = (ref_r[swap_at] - ref_r[swap_at - 1]).abs();

    let (exit_step_l, exit_step_r) = match first_valid_sample {
        Some(fvs) if fvs > swap_at => ((l[fvs] - l[fvs - 1]).abs(), (r[fvs] - r[fvs - 1]).abs()),
        _ => (0.0, 0.0),
    };

    TransitionMetrics {
        first_valid_sample,
        mismatch_count,
        zero_frames_in_window,
        entry_step_l,
        entry_step_r,
        ref_step_l,
        ref_step_r,
        max_abs_err_l,
        max_abs_err_r,
        exit_step_l,
        exit_step_r,
    }
}

#[test]
fn same_latency_hot_replacement_primes_from_zero_vs_unchanged_plan() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = dense_decaying_stereo(24_000);
    let latency = 37usize;

    for block in BLOCKS {
        let mut p = Proj::new();
        let old_dev = builtin(BuiltinKind::GainPan);
        let new_dev = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(old_dev.id(), move || Box::new(LatencyProc::new(latency)))
            .with(new_dev.id(), move || Box::new(LatencyProc::new(latency)));

        let media = p.add_media(vec![src_l.clone(), src_r.clone()]);
        let src_track = p.add_track(
            track(vec![clip(media, 0, BEAT)]).with_devices(vec![Arc::new(old_dev.clone())]),
        );

        let initial_plan = Arc::new(p.compile_with(&factory, block));
        let mut unchanged =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
        let (mut ref_l, mut ref_r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut ref_part = 0;
        render_irregular(
            &mut unchanged,
            &mut ref_l,
            &mut ref_r,
            0,
            FRAMES,
            &mut ref_part,
        );

        let mut continuing = OfflineRenderer::new(initial_plan, block).unwrap();
        let (mut l, mut r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut part = 0;
        let pre_calls = render_irregular(&mut continuing, &mut l, &mut r, 0, SWAP_AT, &mut part);

        p.replace_track(p.track(src_track).with_devices(vec![Arc::new(new_dev)]));
        continuing
            .handle_mut()
            .submit_plan(Arc::new(p.compile_with(&factory, block)))
            .unwrap();
        let post_calls =
            render_irregular(&mut continuing, &mut l, &mut r, SWAP_AT, FRAMES, &mut part);

        // Pre-swap output must be bit-exact with unchanged-plan reference.
        assert!(
            (0..SWAP_AT)
                .all(|i| l[i].to_bits() == ref_l[i].to_bits()
                    && r[i].to_bits() == ref_r[i].to_bits()),
            "pre-swap mismatch at block {block}"
        );

        // Verify analytical reference values at SWAP_AT - 1 and SWAP_AT.
        let exp_prev_l = src_l[SWAP_AT - 1 - latency] * CENTRE;
        let exp_prev_r = src_r[SWAP_AT - 1 - latency] * CENTRE;
        assert!(approx(ref_l[SWAP_AT - 1], exp_prev_l, 1e-6));
        assert!(approx(ref_r[SWAP_AT - 1], exp_prev_r, 1e-6));

        let m = measure_transition(&l, &r, &ref_l, &ref_r, SWAP_AT);
        assert_eq!(m.first_valid_sample, Some(SWAP_AT + latency));
        assert_eq!(m.mismatch_count, latency);
        assert_eq!(m.zero_frames_in_window, latency);
        assert!(approx(m.entry_step_l, ref_l[SWAP_AT - 1].abs(), 1e-7));
        assert!(approx(m.entry_step_r, ref_r[SWAP_AT - 1].abs(), 1e-7));
        assert!(approx(m.exit_step_l, ref_l[SWAP_AT + latency].abs(), 1e-7));
        assert!(approx(m.exit_step_r, ref_r[SWAP_AT + latency].abs(), 1e-7));
        assert!(approx(m.max_abs_err_l, ref_l[SWAP_AT].abs(), 1e-7));
        assert!(approx(m.max_abs_err_r, ref_r[SWAP_AT].abs(), 1e-7));

        eprintln!(
            "e17_single_track block={block} latency={latency} swap_at={SWAP_AT} \
             first_valid_sample={} priming_frames={} zero_frames={} \
             entry_step_l={:.6} entry_step_r={:.6} ref_step_l={:.6} ref_step_r={:.6} \
             exit_step_l={:.6} exit_step_r={:.6} max_err_l={:.6} max_err_r={:.6} \
             callbacks={} alloc_free=1",
            m.first_valid_sample.unwrap(),
            m.mismatch_count,
            m.zero_frames_in_window,
            m.entry_step_l,
            m.entry_step_r,
            m.ref_step_l,
            m.ref_step_r,
            m.exit_step_l,
            m.exit_step_r,
            m.max_abs_err_l,
            m.max_abs_err_r,
            pre_calls + post_calls,
        );
    }
}

#[test]
fn parallel_return_hot_replacement_distinguishes_carried_tail_from_priming() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = dense_decaying_stereo(24_000);

    // Return A stays fixed at latency 21 with persistent DeviceId.
    // Return B is hot-replaced at SWAP_AT with a new DeviceId.
    let cases = [
        ("same_37_to_37", 37usize, 37usize, 37usize, 37usize),
        ("decrease_37_to_5", 37usize, 5usize, 37usize, 21usize),
        ("increase_5_to_37", 5usize, 37usize, 21usize, 37usize),
    ];

    for block in BLOCKS {
        for (label, old_lat, new_lat, old_graph_lat, new_graph_lat) in cases {
            let mut p = Proj::new();
            let ret_a_dev = builtin(BuiltinKind::GainPan);
            let old_ret_b_dev = builtin(BuiltinKind::GainPan);
            let new_ret_b_dev = builtin(BuiltinKind::GainPan);
            let factory = TestFactory::default()
                .with(ret_a_dev.id(), || Box::new(LatencyProc::new(21)))
                .with(old_ret_b_dev.id(), move || {
                    Box::new(LatencyProc::new(old_lat))
                })
                .with(new_ret_b_dev.id(), move || {
                    Box::new(LatencyProc::new(new_lat))
                });

            let ret_a = p.add_track(bus().with_devices(vec![Arc::new(ret_a_dev)]));
            let ret_b = p.add_track(bus().with_devices(vec![Arc::new(old_ret_b_dev)]));
            let media = p.add_media(vec![src_l.clone(), src_r.clone()]);
            let source = track(vec![clip(media, 0, BEAT)]);
            let patch = Patch {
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
            p.add_track(patch.apply(&source).unwrap());

            // Unchanged-plan reference (initial routing throughout 0..FRAMES).
            let mut unchanged =
                OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
            let (mut unch_l, mut unch_r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
            let mut unch_part = 0;
            render_irregular(
                &mut unchanged,
                &mut unch_l,
                &mut unch_r,
                0,
                FRAMES,
                &mut unch_part,
            );

            // Continuing render with hot replacement at SWAP_AT.
            let mut continuing =
                OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
            let (mut l, mut r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
            let mut part = 0;
            let pre_calls =
                render_irregular(&mut continuing, &mut l, &mut r, 0, SWAP_AT, &mut part);

            p.replace_track(p.track(ret_b).with_devices(vec![Arc::new(new_ret_b_dev)]));
            let final_plan = || Arc::new(p.compile_with(&factory, block));
            continuing.handle_mut().submit_plan(final_plan()).unwrap();
            let post_calls =
                render_irregular(&mut continuing, &mut l, &mut r, SWAP_AT, FRAMES, &mut part);

            // Fresh render of the final plan for post-convergence reference.
            let mut fresh = OfflineRenderer::new(final_plan(), block).unwrap();
            let (mut fin_l, mut fin_r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
            let mut fin_part = 0;
            render_irregular(&mut fresh, &mut fin_l, &mut fin_r, 0, FRAMES, &mut fin_part);

            // Pre-swap must be bit-exact with unchanged-plan reference.
            assert!(
                (0..SWAP_AT).all(|i| l[i].to_bits() == unch_l[i].to_bits()
                    && r[i].to_bits() == unch_r[i].to_bits()),
                "pre-swap mismatch for {label} block {block}"
            );

            let m_final = measure_transition(&l, &r, &fin_l, &fin_r, SWAP_AT);
            let expected_fvs = SWAP_AT + new_graph_lat;
            assert_eq!(
                m_final.first_valid_sample,
                Some(expected_fvs),
                "{label} block {block}"
            );
            assert_eq!(
                m_final.mismatch_count, new_graph_lat,
                "{label} block {block}"
            );

            // Classify every frame inside the transition window [SWAP_AT, expected_fvs):
            // Centered return buses pass post-fader sends at unity, so Dry, Return A, and
            // Return B each contribute CENTRE * src[t - latency] (1/3 of the 3*CENTRE sum).
            // Return A's compensation delay (pdc) sits AFTER its carried LatencyProc(21):
            // - same_37_to_37: Dry (carried pdc 37) + Return A (carried dev 21 + carried pdc 16)
            //   continue seamlessly (2 * CENTRE * src[t - 37]); Return B primes from 0 for 37 frames.
            // - decrease_37_to_5 (graph 37 -> 21): Return A's pdc drops 16 -> 0, so its carried
            //   LatencyProc(21) immediately emits CENTRE * src[t - 21] (1/3 of final sum) for all
            //   21 frames [SWAP_AT, SWAP_AT+21), while Dry (new pdc 21) and Return B (new dev 5 +
            //   new pdc 16) prime from 0.
            // - increase_5_to_37 (graph 21 -> 37): Return A's pdc grows 0 -> 16 (unprimed), so
            //   [SWAP_AT, SWAP_AT+16) is exact (0.0, 0.0) silence across all three paths; then
            //   [SWAP_AT+16, SWAP_AT+37) emits Return A's carried tail CENTRE * src[t - 37] (1/3
            //   of final sum) while Dry (new pdc 37) and Return B (new dev 37) finish priming.
            let mut carried_tail_frames = 0usize;
            let mut silence_frames = 0usize;
            let ret_a_new_pdc = new_graph_lat.saturating_sub(21);
            for t in SWAP_AT..expected_fvs {
                if old_lat == new_lat {
                    let exp_l = 2.0 * CENTRE * src_l[t - new_graph_lat];
                    let exp_r = 2.0 * CENTRE * src_r[t - new_graph_lat];
                    assert!(
                        approx(l[t], exp_l, 1e-5) && approx(r[t], exp_r, 1e-5),
                        "{label} block {block} frame {t}: got ({}, {}) expected ({exp_l}, {exp_r})",
                        l[t],
                        r[t]
                    );
                    carried_tail_frames += 1;
                } else if t < SWAP_AT + ret_a_new_pdc {
                    assert_eq!(l[t], 0.0, "{label} block {block} frame {t} L");
                    assert_eq!(r[t], 0.0, "{label} block {block} frame {t} R");
                    silence_frames += 1;
                } else {
                    let exp_l = CENTRE * src_l[t - new_graph_lat];
                    let exp_r = CENTRE * src_r[t - new_graph_lat];
                    assert!(
                        approx(l[t], exp_l, 1e-5) && approx(r[t], exp_r, 1e-5),
                        "{label} block {block} frame {t}: got ({}, {}) expected ({exp_l}, {exp_r})",
                        l[t],
                        r[t]
                    );
                    carried_tail_frames += 1;
                }
            }

            if old_lat != new_lat {
                assert_eq!(silence_frames, ret_a_new_pdc);
                assert_eq!(carried_tail_frames, 21);
            } else {
                assert_eq!(silence_frames, 0);
                assert_eq!(carried_tail_frames, 37);
            }

            // Measure entry discontinuity against unchanged-plan reference at SWAP_AT.
            let unch_err_l = (l[SWAP_AT] - unch_l[SWAP_AT]).abs();
            let unch_err_r = (r[SWAP_AT] - unch_r[SWAP_AT]).abs();

            eprintln!(
                "e17_parallel label={label} block={block} old_graph_lat={old_graph_lat} \
                 new_graph_lat={new_graph_lat} swap_at={SWAP_AT} first_valid_sample={expected_fvs} \
                 transition_frames={} carried_tail_frames={carried_tail_frames} \
                 silence_frames={silence_frames} entry_step_l={:.6} entry_step_r={:.6} \
                 unch_err_at_swap_l={unch_err_l:.6} unch_err_at_swap_r={unch_err_r:.6} \
                 exit_step_l={:.6} exit_step_r={:.6} callbacks={} alloc_free=1",
                m_final.mismatch_count,
                m_final.entry_step_l,
                m_final.entry_step_r,
                m_final.exit_step_l,
                m_final.exit_step_r,
                pre_calls + post_calls,
            );
        }
    }
}

#[test]
fn zero_latency_stateful_hot_replacement_resets_tail_vs_compatible_swap() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (src_l, src_r) = dense_decaying_stereo(24_000);
    let tau_ms = 50.0_f64;
    let c = (-1.0 / (tau_ms * 1e-3 * f64::from(SR))).exp() as f32;

    for block in BLOCKS {
        let mut p = Proj::new();
        let old_dev = builtin(BuiltinKind::Filter);
        let new_dev = builtin(BuiltinKind::Filter);
        let factory = TestFactory::default()
            .with(old_dev.id(), move || Box::new(OnePoleProc::new(tau_ms)))
            .with(new_dev.id(), move || Box::new(OnePoleProc::new(tau_ms)));

        let media = p.add_media(vec![src_l.clone(), src_r.clone()]);
        let src_track = p.add_track(
            track(vec![clip(media, 0, BEAT)]).with_devices(vec![Arc::new(old_dev.clone())]),
        );

        // Unchanged-plan reference.
        let mut unchanged =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
        let (mut ref_l, mut ref_r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut ref_part = 0;
        render_irregular(
            &mut unchanged,
            &mut ref_l,
            &mut ref_r,
            0,
            FRAMES,
            &mut ref_part,
        );

        // Compatible swap (same DeviceId) -> continuous tail, zero discontinuity.
        let mut compat =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
        let (mut cl, mut cr) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut cpart = 0;
        render_irregular(&mut compat, &mut cl, &mut cr, 0, SWAP_AT, &mut cpart);
        compat
            .handle_mut()
            .submit_plan(Arc::new(p.compile_with(&factory, block)))
            .unwrap();
        render_irregular(&mut compat, &mut cl, &mut cr, SWAP_AT, FRAMES, &mut cpart);
        let cm = measure_transition(&cl, &cr, &ref_l, &ref_r, SWAP_AT);
        assert_eq!(cm.first_valid_sample, Some(SWAP_AT));
        assert_eq!(cm.mismatch_count, 0);
        assert_eq!(cm.max_abs_err_l, 0.0);
        assert_eq!(cm.max_abs_err_r, 0.0);

        // Hot replacement (new DeviceId) -> zero-state IIR re-priming.
        let mut replaced =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, block)), block).unwrap();
        let (mut rl, mut rr) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
        let mut rpart = 0;
        render_irregular(&mut replaced, &mut rl, &mut rr, 0, SWAP_AT, &mut rpart);
        p.replace_track(p.track(src_track).with_devices(vec![Arc::new(new_dev)]));
        replaced
            .handle_mut()
            .submit_plan(Arc::new(p.compile_with(&factory, block)))
            .unwrap();
        render_irregular(&mut replaced, &mut rl, &mut rr, SWAP_AT, FRAMES, &mut rpart);

        let rm = measure_transition(&rl, &rr, &ref_l, &ref_r, SWAP_AT);
        // At SWAP_AT, replaced OnePoleProc starts from yl=0, yr=0:
        // y[SWAP_AT] = (1 - c) * CENTRE * src[SWAP_AT].
        let exp_at_swap_l = (1.0 - c) * CENTRE * src_l[SWAP_AT];
        let exp_at_swap_r = (1.0 - c) * CENTRE * src_r[SWAP_AT];
        assert!(approx(rl[SWAP_AT], exp_at_swap_l, 1e-6));
        assert!(approx(rr[SWAP_AT], exp_at_swap_r, 1e-6));
        // Error decays as c^(t - (SWAP_AT - 1)) * ref[SWAP_AT - 1], so it never reaches bit-exact within FRAMES.
        assert_eq!(rm.first_valid_sample, None);
        assert_eq!(rm.mismatch_count, FRAMES - SWAP_AT);
        assert!(
            rm.entry_step_l > 0.1,
            "expected sharp drop on L: {}",
            rm.entry_step_l
        );
        assert!(
            rm.entry_step_r > 0.05,
            "expected sharp drop on R: {}",
            rm.entry_step_r
        );

        eprintln!(
            "e17_stateful_iir block={block} swap_at={SWAP_AT} \
             compat_mismatches={} compat_fvs={} \
             replaced_mismatches={} replaced_fvs=None \
             entry_step_l={:.6} entry_step_r={:.6} \
             y_swap_l={:.6} ref_swap_l={:.6} y_swap_r={:.6} ref_swap_r={:.6} \
             end_err_l={:.6} end_err_r={:.6} alloc_free=1",
            cm.mismatch_count,
            cm.first_valid_sample.unwrap(),
            rm.mismatch_count,
            rm.entry_step_l,
            rm.entry_step_r,
            rl[SWAP_AT],
            ref_l[SWAP_AT],
            rr[SWAP_AT],
            ref_r[SWAP_AT],
            (rl[FRAMES - 1] - ref_l[FRAMES - 1]).abs(),
            (rr[FRAMES - 1] - ref_r[FRAMES - 1]).abs(),
        );
    }
}

#[test]
fn negative_control_continuity_channel_sensitivity_and_alloc_guard() {
    // 1. Allocation guard negative control: prove the counting allocator is
    //    active and catches real heap allocation/deallocation.
    assert!(is_installed(), "CountingAllocator must be installed");
    let (_, alloc_calls) = count_allocations(|| {
        let v = std::hint::black_box(vec![1u8; 128]);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >=2 allocator calls (alloc+dealloc), got {alloc_calls}"
    );

    // 2. Compatible swap negative control: adding an unrelated muted track at
    //    SWAP_AT forces a new RenderPlan while preserving DeviceId and routing.
    //    Output must be bit-exact with unchanged-plan reference (0 priming).
    let (src_l, src_r) = dense_decaying_stereo(24_000);
    let mut p = Proj::new();
    let dev = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default().with(dev.id(), || Box::new(LatencyProc::new(37)));
    let media = p.add_media(vec![src_l.clone(), src_r.clone()]);
    p.add_track(track(vec![clip(media, 0, BEAT)]).with_devices(vec![Arc::new(dev)]));

    let mut unchanged = OfflineRenderer::new(Arc::new(p.compile_with(&factory, 97)), 97).unwrap();
    let (mut ref_l, mut ref_r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
    let mut ref_part = 0;
    render_irregular(
        &mut unchanged,
        &mut ref_l,
        &mut ref_r,
        0,
        FRAMES,
        &mut ref_part,
    );

    let mut compat = OfflineRenderer::new(Arc::new(p.compile_with(&factory, 97)), 97).unwrap();
    let (mut l, mut r) = (vec![0.0; FRAMES], vec![0.0; FRAMES]);
    let mut part = 0;
    render_irregular(&mut compat, &mut l, &mut r, 0, SWAP_AT, &mut part);
    p.add_track(track(vec![]).with_mute(true));
    compat
        .handle_mut()
        .submit_plan(Arc::new(p.compile_with(&factory, 97)))
        .unwrap();
    render_irregular(&mut compat, &mut l, &mut r, SWAP_AT, FRAMES, &mut part);

    let m_compat = measure_transition(&l, &r, &ref_l, &ref_r, SWAP_AT);
    assert_eq!(m_compat.first_valid_sample, Some(SWAP_AT));
    assert_eq!(m_compat.mismatch_count, 0);
    assert_eq!(m_compat.zero_frames_in_window, 0);
    assert_eq!(m_compat.max_abs_err_l, 0.0);
    assert_eq!(m_compat.max_abs_err_r, 0.0);

    // 3. Discontinuity & stereo channel sensitivity negative control:
    //    (a) single-sample glitch on R at SWAP_AT + 10 is caught precisely;
    //    (b) swapping L and R after SWAP_AT is caught on every frame.
    let mut glitch_r = r.clone();
    glitch_r[SWAP_AT + 10] += 1e-4;
    let m_glitch = measure_transition(&l, &glitch_r, &ref_l, &ref_r, SWAP_AT);
    assert_eq!(m_glitch.mismatch_count, 1);
    assert_eq!(m_glitch.first_valid_sample, Some(SWAP_AT + 11));
    assert!(approx(m_glitch.max_abs_err_r, 1e-4, 1e-6));
    assert_eq!(m_glitch.max_abs_err_l, 0.0);

    let mut swapped_l = l.clone();
    let mut swapped_r = r.clone();
    swapped_l[SWAP_AT..].copy_from_slice(&r[SWAP_AT..]);
    swapped_r[SWAP_AT..].copy_from_slice(&l[SWAP_AT..]);
    let m_swapped = measure_transition(&swapped_l, &swapped_r, &ref_l, &ref_r, SWAP_AT);
    assert_eq!(m_swapped.mismatch_count, FRAMES - SWAP_AT);
    assert_eq!(m_swapped.first_valid_sample, None);

    eprintln!(
        "e17_negative_control alloc_guard_calls={alloc_calls} \
         compat_mismatches={} compat_fvs={} \
         glitch_mismatches={} glitch_fvs={} glitch_err_r={:.6} \
         lr_swap_mismatches={} lr_swap_fvs=None",
        m_compat.mismatch_count,
        m_compat.first_valid_sample.unwrap(),
        m_glitch.mismatch_count,
        m_glitch.first_valid_sample.unwrap(),
        m_glitch.max_abs_err_r,
        m_swapped.mismatch_count,
    );
}
