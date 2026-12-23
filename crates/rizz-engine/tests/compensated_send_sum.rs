//! E18 (#116): nonzero compensated send delay combined with automated return
//! attenuation, transport seek, and hard-pan swaps, comparing separately
//! captured return/stem sums to an independent numerical reference and soloed
//! returns master within an explicitly stated tolerance, plus negative controls.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, DeviceSlot, Track, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

const LATENCY_SRC_B: usize = 23;
const LATENCY_RET_A: usize = 37;
const LATENCY_RET_B: usize = 11;
const TOTAL_LATENCY: usize = LATENCY_SRC_B + LATENCY_RET_A; // 60 frames
const RET_B_PDC: usize = TOTAL_LATENCY - (LATENCY_SRC_B + LATENCY_RET_B); // 26 frames

const SEEK1_AT: usize = 460;
const SEEK1_TARGET: i64 = 37;
const SWAP_AT: usize = 800;
const PAN_SETTLED_AT: usize = SWAP_AT + 960 + TOTAL_LATENCY; // 1820 (20 ms smoother + 60-frame latency)
const SEEK2_AT: usize = 1900;
const SEEK2_TARGET: i64 = 37;
const FRAMES: usize = 2360;

const SRC_A_AMP: f32 = 0.25;
const SRC_B_AMP: f32 = 0.4;
const SEND_B_DB: f32 = -6.0;

const REF_TOLERANCE: f32 = 1e-6;
const HARD_PAN_TOLERANCE: f32 = 1e-12;

struct Rig {
    p: Proj,
    factory: TestFactory,
    source_a: TrackId,
    source_b: TrackId,
    return_a: TrackId,
    return_b: TrackId,
}

struct Captured {
    master_l: Vec<f32>,
    master_r: Vec<f32>,
    source_a: Vec<[f32; 2]>,
    source_b: Vec<[f32; 2]>,
    return_a: Vec<[f32; 2]>,
    return_b: Vec<[f32; 2]>,
    delay_source_a: usize,
    delay_source_b: usize,
    delay_return_a: usize,
    delay_return_b: usize,
    output_latency: usize,
}

fn return_bus(volume: Vec<Point>, dev: DeviceSlot, solo: bool) -> Track {
    let base = track(vec![])
        .with_devices(vec![Arc::new(dev)])
        .with_solo(solo);
    Patch {
        role: Role::Return,
        volume,
        ..Default::default()
    }
    .apply(&base)
    .unwrap()
}

fn build_rig(solo_returns: bool) -> Rig {
    let mut p = Proj::new();
    let dev_src_b = builtin(BuiltinKind::GainPan);
    let dev_ret_a = builtin(BuiltinKind::GainPan);
    let dev_ret_b = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default()
        .with(dev_src_b.id(), || Box::new(LatencyProc::new(LATENCY_SRC_B)))
        .with(dev_ret_a.id(), || Box::new(LatencyProc::new(LATENCY_RET_A)))
        .with(dev_ret_b.id(), || Box::new(LatencyProc::new(LATENCY_RET_B)));

    let return_a = p.add_track(return_bus(
        vec![
            Point {
                tick: 0,
                value: 0.0,
            },
            Point {
                tick: 8,
                value: -60.0,
            },
            Point {
                tick: 16,
                value: 0.0,
            },
        ],
        dev_ret_a,
        solo_returns,
    ));
    let return_b = p.add_track(return_bus(vec![], dev_ret_b, solo_returns));

    let media_a = p.mono(dc(SRC_A_AMP, 24000));
    let a = hard_left(track(vec![clip(media_a, 0, BEAT)]));
    let source_a = p.add_track(
        Patch {
            sends: vec![Send {
                target: return_a,
                db: 0.0,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        }
        .apply(&a)
        .unwrap(),
    );

    let media_b = p.mono(dc(SRC_B_AMP, 24000));
    let b = track(vec![clip(media_b, 0, BEAT)])
        .with_devices(vec![Arc::new(dev_src_b)])
        .with_pan(1.0)
        .unwrap();
    let source_b = p.add_track(
        Patch {
            sends: vec![
                Send {
                    target: return_a,
                    db: SEND_B_DB,
                    tap: Tap::PostFader,
                },
                Send {
                    target: return_b,
                    db: SEND_B_DB,
                    tap: Tap::PostFader,
                },
            ],
            ..Default::default()
        }
        .apply(&b)
        .unwrap(),
    );

    Rig {
        p,
        factory,
        source_a,
        source_b,
        return_a,
        return_b,
    }
}

fn swap_hard_pans(rig: &mut Rig) {
    let a = rig.p.track(rig.source_a).with_pan(1.0).unwrap();
    let b = rig.p.track(rig.source_b).with_pan(-1.0).unwrap();
    rig.p.replace_track(a);
    rig.p.replace_track(b);
}

fn render_rig(rig: &mut Rig, block: usize) -> Captured {
    let plan = Arc::new(rig.p.compile_with(&rig.factory, block));
    let output_latency = plan.output_latency();
    let delay_source_a = plan.post_fader_delay(rig.source_a).unwrap();
    let delay_source_b = plan.post_fader_delay(rig.source_b).unwrap();
    let delay_return_a = plan.post_fader_delay(rig.return_a).unwrap();
    let delay_return_b = plan.post_fader_delay(rig.return_b).unwrap();

    let mut r = OfflineRenderer::new(plan, block).unwrap();
    let mut out = Captured {
        master_l: vec![0.0; FRAMES],
        master_r: vec![0.0; FRAMES],
        source_a: vec![[0.0; 2]; FRAMES],
        source_b: vec![[0.0; 2]; FRAMES],
        return_a: vec![[0.0; 2]; FRAMES],
        return_b: vec![[0.0; 2]; FRAMES],
        delay_source_a,
        delay_source_b,
        delay_return_a,
        delay_return_b,
        output_latency,
    };

    let source_a = rig.source_a;
    let source_b = rig.source_b;
    let return_a = rig.return_a;
    let return_b = rig.return_b;

    let mut pos = 0;
    let mut render_to = |r: &mut OfflineRenderer, end: usize, out: &mut Captured| {
        while pos < end {
            let n = block.min(end - pos);
            let mut taps = [
                (source_a, &mut out.source_a[pos..pos + n][..]),
                (source_b, &mut out.source_b[pos..pos + n][..]),
                (return_a, &mut out.return_a[pos..pos + n][..]),
                (return_b, &mut out.return_b[pos..pos + n][..]),
            ];
            assert_no_alloc(|| {
                r.render_taps_block(
                    &mut out.master_l[pos..pos + n],
                    &mut out.master_r[pos..pos + n],
                    &mut taps,
                )
                .unwrap()
            });
            pos += n;
        }
    };

    render_to(&mut r, SEEK1_AT, &mut out);
    r.start_at(SEEK1_TARGET);
    render_to(&mut r, SWAP_AT, &mut out);
    swap_hard_pans(rig);
    r.handle_mut()
        .submit_plan(Arc::new(rig.p.compile_with(&rig.factory, block)))
        .unwrap();
    render_to(&mut r, SEEK2_AT, &mut out);
    r.start_at(SEEK2_TARGET);
    render_to(&mut r, FRAMES, &mut out);
    out
}

/// Applies a pure stereo delay of `delay` frames, resetting its ring buffer at
/// each seek boundary (matching the engine's `t.pdc.reset()` on seek).
fn delay_stem_with_seek_resets(stem: &[[f32; 2]], delay: usize, resets: &[usize]) -> Vec<[f32; 2]> {
    if delay == 0 {
        return stem.to_vec();
    }
    let mut ring = vec![[0.0f32; 2]; delay];
    let mut head = 0usize;
    let mut out = vec![[0.0f32; 2]; stem.len()];
    for (i, &sample) in stem.iter().enumerate() {
        if resets.contains(&i) {
            ring.fill([0.0; 2]);
            head = 0;
        }
        out[i] = ring[head];
        ring[head] = sample;
        head = (head + 1) % delay;
    }
    out
}

fn expected_return_a_db(timeline_frame: i64) -> f32 {
    if timeline_frame < 0 {
        0.0
    } else if timeline_frame <= 200 {
        -60.0 * timeline_frame as f32 / 200.0
    } else if timeline_frame <= 400 {
        -60.0 + 60.0 * (timeline_frame - 200) as f32 / 200.0
    } else {
        0.0
    }
}

/// Independent analytical reference for the aligned return sum
/// `aligned(return_a) + aligned(return_b)` on settled frames.
fn analytical_return_sum(timeline_frame: i64, swapped: bool) -> [f32; 2] {
    let g_auto = 10f32.powf(expected_return_a_db(timeline_frame) / 20.0);
    let g_send_b = 10f32.powf(SEND_B_DB / 20.0);
    let a_contrib = SRC_A_AMP * g_auto;
    let b_contrib = SRC_B_AMP * g_send_b * g_auto + SRC_B_AMP * g_send_b;
    if swapped {
        [b_contrib, a_contrib]
    } else {
        [a_contrib, b_contrib]
    }
}

fn settled_timeline(output_frame: usize) -> Option<(i64, bool)> {
    if (TOTAL_LATENCY..SEEK1_AT).contains(&output_frame) {
        Some(((output_frame - TOTAL_LATENCY) as i64, false))
    } else if (SEEK1_AT + TOTAL_LATENCY..SWAP_AT).contains(&output_frame) {
        Some((
            SEEK1_TARGET + (output_frame - SEEK1_AT - TOTAL_LATENCY) as i64,
            false,
        ))
    } else if (PAN_SETTLED_AT..SEEK2_AT).contains(&output_frame) {
        Some((
            SEEK1_TARGET + (output_frame - SEEK1_AT - TOTAL_LATENCY) as i64,
            true,
        ))
    } else if (SEEK2_AT + TOTAL_LATENCY..FRAMES).contains(&output_frame) {
        Some((
            SEEK2_TARGET + (output_frame - SEEK2_AT - TOTAL_LATENCY) as i64,
            true,
        ))
    } else {
        None
    }
}

fn max_stereo_diff(a: &[[f32; 2]], b: &[[f32; 2]]) -> (f32, Option<usize>) {
    let mut max_err = 0.0f32;
    let mut worst = None;
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let err = (x[0] - y[0]).abs().max((x[1] - y[1]).abs());
        if err > max_err {
            max_err = err;
            worst = Some(i);
        }
    }
    (max_err, worst)
}

#[test]
fn compensated_send_delay_automated_attenuation_seek_and_hard_pan_swap_match_reference() {
    assert!(
        common::alloc_guard::is_installed(),
        "counting allocator must be active"
    );
    let resets = [SEEK1_AT, SEEK2_AT];

    for block in [1, 64, 97, 256] {
        let mut full_rig = build_rig(false);
        let full = render_rig(&mut full_rig, block);

        let mut solo_rig = build_rig(true);
        let solo = render_rig(&mut solo_rig, block);

        assert_eq!(full.output_latency, TOTAL_LATENCY);
        assert_eq!(full.delay_source_a, TOTAL_LATENCY);
        assert_eq!(full.delay_source_b, TOTAL_LATENCY - LATENCY_SRC_B);
        assert_eq!(full.delay_return_a, 0);
        assert_eq!(full.delay_return_b, RET_B_PDC);

        assert_eq!(solo.output_latency, TOTAL_LATENCY);
        assert_eq!(solo.delay_return_a, 0);
        assert_eq!(solo.delay_return_b, RET_B_PDC);

        let aligned_ret_a =
            delay_stem_with_seek_resets(&full.return_a, full.delay_return_a, &resets);
        let aligned_ret_b =
            delay_stem_with_seek_resets(&full.return_b, full.delay_return_b, &resets);
        let aligned_src_a =
            delay_stem_with_seek_resets(&full.source_a, full.delay_source_a, &resets);
        let aligned_src_b =
            delay_stem_with_seek_resets(&full.source_b, full.delay_source_b, &resets);

        let separate_return_sum: Vec<[f32; 2]> = aligned_ret_a
            .iter()
            .zip(&aligned_ret_b)
            .map(|(a, b)| [a[0] + b[0], a[1] + b[1]])
            .collect();

        let solo_master: Vec<[f32; 2]> = solo
            .master_l
            .iter()
            .zip(&solo.master_r)
            .map(|(&l, &r)| [l, r])
            .collect();

        let (ret_vs_solo_err, ret_vs_solo_idx) =
            max_stereo_diff(&separate_return_sum, &solo_master);
        assert!(
            ret_vs_solo_err <= REF_TOLERANCE,
            "block {block}: separate return sum vs soloed returns master error {ret_vs_solo_err} at frame {ret_vs_solo_idx:?}"
        );

        // Full stem sum in topological/master summation order (sources before returns).
        let full_stem_sum: Vec<[f32; 2]> = (0..FRAMES)
            .map(|i| {
                let mut l = 0.0f32;
                let mut r = 0.0f32;
                for stem in [
                    &aligned_src_a,
                    &aligned_src_b,
                    &aligned_ret_a,
                    &aligned_ret_b,
                ] {
                    l += stem[i][0];
                    r += stem[i][1];
                }
                [l, r]
            })
            .collect();
        let full_master: Vec<[f32; 2]> = full
            .master_l
            .iter()
            .zip(&full.master_r)
            .map(|(&l, &r)| [l, r])
            .collect();
        let (full_sum_err, full_sum_idx) = max_stereo_diff(&full_stem_sum, &full_master);
        assert_eq!(
            full_sum_err, 0.0,
            "block {block}: full aligned stem sum vs master mismatch at frame {full_sum_idx:?}"
        );

        // Initial latency window must be silent before the 60-frame arrival.
        assert!(
            separate_return_sum[..TOTAL_LATENCY]
                .iter()
                .all(|x| x[0] == 0.0 && x[1] == 0.0),
            "block {block}: nonzero return sum before compensated latency {TOTAL_LATENCY}"
        );

        // Compare separate return sum to independent analytical reference on all settled frames.
        let mut ref_max_err = 0.0f32;
        let mut ref_worst = None;
        let mut settled_count = 0usize;
        for (i, got) in separate_return_sum.iter().enumerate() {
            if let Some((timeline, swapped)) = settled_timeline(i) {
                settled_count += 1;
                let expected = analytical_return_sum(timeline, swapped);
                let err = (got[0] - expected[0])
                    .abs()
                    .max((got[1] - expected[1]).abs());
                if err > ref_max_err {
                    ref_max_err = err;
                    ref_worst = Some((i, timeline, swapped, *got, expected));
                }
            }
        }
        assert_eq!(settled_count, 1160);
        assert!(
            ref_max_err <= REF_TOLERANCE,
            "block {block}: separate return sum vs analytical reference exceeded {REF_TOLERANCE}: max_err={ref_max_err} worst={ref_worst:?}"
        );

        // Hard-pan isolation on Return B (only fed by Source B).
        let pre_swap_bleed_l = aligned_ret_b[TOTAL_LATENCY..SWAP_AT]
            .iter()
            .map(|x| x[0].abs())
            .fold(0.0f32, f32::max);
        let post_swap_bleed_r = aligned_ret_b[PAN_SETTLED_AT..FRAMES]
            .iter()
            .map(|x| x[1].abs())
            .fold(0.0f32, f32::max);
        assert!(
            pre_swap_bleed_l < HARD_PAN_TOLERANCE,
            "block {block}: Return B pre-swap left bleed {pre_swap_bleed_l}"
        );
        assert!(
            post_swap_bleed_r < HARD_PAN_TOLERANCE,
            "block {block}: Return B post-swap right bleed {post_swap_bleed_r}"
        );

        if block == 97 {
            for probe in [60, 160, 260, 360, 520, 683, 799, 1850, 1960, 2123, 2323] {
                let (timeline, swapped) = settled_timeline(probe).unwrap();
                let expected = analytical_return_sum(timeline, swapped);
                let got = separate_return_sum[probe];
                let solo_m = solo_master[probe];
                eprintln!(
                    "e18_probe output={probe} timeline={timeline} swapped={} got_l={} exp_l={} got_r={} exp_r={} solo_l={} solo_r={}",
                    u8::from(swapped),
                    got[0],
                    expected[0],
                    got[1],
                    expected[1],
                    solo_m[0],
                    solo_m[1],
                );
            }
        }
        eprintln!(
            "e18_summary block={block} output_latency={} send_comp_delay={} ret_b_pdc={} settled_frames={settled_count} tolerance={REF_TOLERANCE} ret_vs_solo_err={ret_vs_solo_err} full_sum_err={full_sum_err} ref_max_err={ref_max_err} pre_swap_bleed_l={pre_swap_bleed_l} post_swap_bleed_r={post_swap_bleed_r} allocation_free=1",
            full.output_latency, LATENCY_SRC_B, full.delay_return_b
        );
    }
}

#[test]
fn negative_control_detects_missing_compensation_delay_pan_swap_and_attenuation() {
    assert!(
        common::alloc_guard::is_installed(),
        "counting allocator must be active"
    );
    let block = 97;
    let resets = [SEEK1_AT, SEEK2_AT];
    let mut full_rig = build_rig(false);
    let full = render_rig(&mut full_rig, block);

    let mut solo_rig = build_rig(true);
    let solo = render_rig(&mut solo_rig, block);
    let solo_master: Vec<[f32; 2]> = solo
        .master_l
        .iter()
        .zip(&solo.master_r)
        .map(|(&l, &r)| [l, r])
        .collect();

    // Negative control 1: omit Return B's 26-frame compensation delay when summing returns.
    let uncompensated_return_sum: Vec<[f32; 2]> = full
        .return_a
        .iter()
        .zip(&full.return_b)
        .map(|(a, b)| [a[0] + b[0], a[1] + b[1]])
        .collect();
    let (uncomp_err, uncomp_idx) = max_stereo_diff(&uncompensated_return_sum, &solo_master);
    assert!(
        uncomp_err > 0.1,
        "negative control 1 failed: omitting 26-frame Return B compensation should produce large error, got {uncomp_err}"
    );

    // Negative control 2: compare post-swap aligned return sum against un-swapped pan reference.
    let aligned_ret_a = delay_stem_with_seek_resets(&full.return_a, full.delay_return_a, &resets);
    let aligned_ret_b = delay_stem_with_seek_resets(&full.return_b, full.delay_return_b, &resets);
    let aligned_return_sum: Vec<[f32; 2]> = aligned_ret_a
        .iter()
        .zip(&aligned_ret_b)
        .map(|(a, b)| [a[0] + b[0], a[1] + b[1]])
        .collect();
    let mut wrong_pan_err = 0.0f32;
    let mut no_atten_err = 0.0f32;
    for (i, got) in aligned_return_sum.iter().enumerate() {
        if let Some((timeline, swapped)) = settled_timeline(i) {
            if swapped {
                let wrong_pan = analytical_return_sum(timeline, false);
                wrong_pan_err = wrong_pan_err
                    .max((got[0] - wrong_pan[0]).abs())
                    .max((got[1] - wrong_pan[1]).abs());
            }
            // Compare against static 0 dB (no automated attenuation).
            let static_0db = analytical_return_sum(400, swapped);
            no_atten_err = no_atten_err
                .max((got[0] - static_0db[0]).abs())
                .max((got[1] - static_0db[1]).abs());
        }
    }
    assert!(
        wrong_pan_err > 0.1,
        "negative control 2 failed: ignoring hard-pan swap should produce large error, got {wrong_pan_err}"
    );
    assert!(
        no_atten_err > 0.1,
        "negative control 3 failed: ignoring automated attenuation should produce large error, got {no_atten_err}"
    );

    eprintln!(
        "e18_negative_control tolerance={REF_TOLERANCE} uncomp_err={uncomp_err} uncomp_frame={uncomp_idx:?} wrong_pan_err={wrong_pan_err} no_atten_err={no_atten_err}"
    );
}
