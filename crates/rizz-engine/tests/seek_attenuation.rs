//! E26 (#116): compare automated send attenuation immediately before vs after
//! a seek landing on the same automation tick, isolating both stereo channels
//! via hard-panned paths, simultaneous stem captures, soloed-returns reference,
//! independent analytical reference, exact boundary-frame checks, and negative
//! controls.
mod common;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::{Ticks, TimeMap, Track, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

// 120 BPM @ 48 kHz, 960 ticks/beat => 25 samples/tick.
const TICK_MID_RAMP: i64 = 4; // sample 100
const TICK_TARGET: i64 = 8; // sample 200 (breakpoint knot on both returns)
const TICK_DISTANT: i64 = 16; // sample 400 (Return L at -60 dB floor, Return R at -48 dB)
const TICK_END: i64 = 24; // sample 600

const SAMPLE_MID_RAMP: i64 = 100;
const SAMPLE_TARGET: i64 = 200;
const SAMPLE_DISTANT: i64 = 400;

// Output schedule (702 frames total):
//   0..201   (201 frames): continuous pass timeline 0..=200 (ends ON tick 8)
//   Seek 1:  TransportCmd::Seek(Ticks(8)) -> timeline 200 (in-place same-tick seek)
//   201..402 (201 frames): post-Seek-1 pass timeline 200..=400 (starts ON tick 8, ends ON tick 16)
//   Seek 2:  TransportCmd::Seek(Ticks(8)) -> timeline 200 (distant backward seek from tick 16)
//   402..602 (200 frames): post-Seek-2 pass timeline 200..400 (starts ON tick 8)
//   Seek 3:  OfflineRenderer::start_at(100) -> timeline 100 (mid-ramp seek to tick 4)
//   602..702 (100 frames): post-Seek-3 pass timeline 100..200 (starts ON tick 4)
const SEG1_END: usize = 201;
const SEG2_END: usize = 402;
const SEG3_END: usize = 602;
const FRAMES: usize = 702;

const SRC_L_AMP: f32 = 0.25;
const SRC_R_AMP: f32 = 0.40;
const SEND_L_DB: f32 = 0.0;
const SEND_R_DB: f32 = -6.0;

const REF_TOLERANCE: f32 = 1e-6;
const HARD_PAN_TOLERANCE: f32 = 1e-12;

struct Rig {
    p: Proj,
    source_l: TrackId,
    source_r: TrackId,
    return_l: TrackId,
    return_r: TrackId,
}

struct Captured {
    master_l: Vec<f32>,
    master_r: Vec<f32>,
    source_l: Vec<[f32; 2]>,
    source_r: Vec<[f32; 2]>,
    return_l: Vec<[f32; 2]>,
    return_r: Vec<[f32; 2]>,
}

fn return_bus(volume: Vec<Point>, solo: bool) -> Track {
    let base = track(vec![]).with_solo(solo);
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

    // Return L: 0 dB -> -24 dB (tick 8) -> -60 dB (tick 16) -> 0 dB (tick 24)
    let return_l = p.add_track(return_bus(
        vec![
            Point {
                tick: 0,
                value: 0.0,
            },
            Point {
                tick: TICK_TARGET,
                value: -24.0,
            },
            Point {
                tick: TICK_DISTANT,
                value: -60.0,
            },
            Point {
                tick: TICK_END,
                value: 0.0,
            },
        ],
        solo_returns,
    ));

    // Return R: -60 dB -> -12 dB (tick 8) -> -48 dB (tick 16) -> -6 dB (tick 24)
    let return_r = p.add_track(return_bus(
        vec![
            Point {
                tick: 0,
                value: -60.0,
            },
            Point {
                tick: TICK_TARGET,
                value: -12.0,
            },
            Point {
                tick: TICK_DISTANT,
                value: -48.0,
            },
            Point {
                tick: TICK_END,
                value: -6.0,
            },
        ],
        solo_returns,
    ));

    let media_l = p.mono(dc(SRC_L_AMP, 24_000));
    let src_l = hard_left(track(vec![clip(media_l, 0, BEAT)]));
    let source_l = p.add_track(
        Patch {
            sends: vec![Send {
                target: return_l,
                db: SEND_L_DB,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        }
        .apply(&src_l)
        .unwrap(),
    );

    let media_r = p.mono(dc(SRC_R_AMP, 24_000));
    let src_r = track(vec![clip(media_r, 0, BEAT)]).with_pan(1.0).unwrap();
    let source_r = p.add_track(
        Patch {
            sends: vec![Send {
                target: return_r,
                db: SEND_R_DB,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        }
        .apply(&src_r)
        .unwrap(),
    );

    Rig {
        p,
        source_l,
        source_r,
        return_l,
        return_r,
    }
}

fn render_rig(rig: &Rig, block: usize) -> Captured {
    let plan = Arc::new(rig.p.compile(block));
    assert_eq!(plan.output_latency(), 0);
    assert_eq!(
        plan.time_map().ticks_to_samples(Ticks(TICK_MID_RAMP)).get(),
        SAMPLE_MID_RAMP
    );
    assert_eq!(
        plan.time_map().ticks_to_samples(Ticks(TICK_TARGET)).get(),
        SAMPLE_TARGET
    );
    assert_eq!(
        plan.time_map().ticks_to_samples(Ticks(TICK_DISTANT)).get(),
        SAMPLE_DISTANT
    );

    let mut r = OfflineRenderer::new(plan, block).unwrap();
    let mut out = Captured {
        master_l: vec![0.0; FRAMES],
        master_r: vec![0.0; FRAMES],
        source_l: vec![[0.0; 2]; FRAMES],
        source_r: vec![[0.0; 2]; FRAMES],
        return_l: vec![[0.0; 2]; FRAMES],
        return_r: vec![[0.0; 2]; FRAMES],
    };

    let source_l = rig.source_l;
    let source_r = rig.source_r;
    let return_l = rig.return_l;
    let return_r = rig.return_r;

    let mut pos = 0usize;
    let mut render_to = |r: &mut OfflineRenderer, end: usize, out: &mut Captured| {
        while pos < end {
            let n = block.min(end - pos);
            let mut taps = [
                (source_l, &mut out.source_l[pos..pos + n][..]),
                (source_r, &mut out.source_r[pos..pos + n][..]),
                (return_l, &mut out.return_l[pos..pos + n][..]),
                (return_r, &mut out.return_r[pos..pos + n][..]),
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

    // Segment 1: continuous playback 0..=200 (frame 200 is tick 8 immediately before Seek 1).
    render_to(&mut r, SEG1_END, &mut out);
    // Seek 1: in-place tick seek to the exact same tick 8 (sample 200).
    r.handle_mut()
        .transport(TransportCmd::Seek(Ticks(TICK_TARGET)))
        .unwrap();
    // Segment 2: timeline 200..=400 (frame 201 is tick 8 immediately after Seek 1;
    // frame 401 is tick 16 immediately before Seek 2).
    render_to(&mut r, SEG2_END, &mut out);
    // Seek 2: distant backward tick seek from tick 16 (-60 dB L / -48 dB R) back to tick 8.
    r.handle_mut()
        .transport(TransportCmd::Seek(Ticks(TICK_TARGET)))
        .unwrap();
    // Segment 3: timeline 200..400 (frame 402 is tick 8 immediately after Seek 2).
    render_to(&mut r, SEG3_END, &mut out);
    // Seek 3: sample-exact mid-ramp seek to tick 4 (sample 100).
    r.start_at(SAMPLE_MID_RAMP);
    // Segment 4: timeline 100..200.
    render_to(&mut r, FRAMES, &mut out);
    out
}

fn timeline_at(output_frame: usize) -> i64 {
    if output_frame < SEG1_END {
        output_frame as i64
    } else if output_frame < SEG2_END {
        SAMPLE_TARGET + (output_frame - SEG1_END) as i64
    } else if output_frame < SEG3_END {
        SAMPLE_TARGET + (output_frame - SEG2_END) as i64
    } else {
        SAMPLE_MID_RAMP + (output_frame - SEG3_END) as i64
    }
}

fn expected_return_l_db(sample: i64) -> f32 {
    if sample <= 0 {
        0.0
    } else if sample <= 200 {
        -24.0 * sample as f32 / 200.0
    } else if sample <= 400 {
        -24.0 + (-60.0 - -24.0) * (sample - 200) as f32 / 200.0
    } else if sample <= 600 {
        -60.0 + 60.0 * (sample - 400) as f32 / 200.0
    } else {
        0.0
    }
}

fn expected_return_r_db(sample: i64) -> f32 {
    if sample <= 0 {
        -60.0
    } else if sample <= 200 {
        -60.0 + (-12.0 - -60.0) * sample as f32 / 200.0
    } else if sample <= 400 {
        -12.0 + (-48.0 - -12.0) * (sample - 200) as f32 / 200.0
    } else if sample <= 600 {
        -48.0 + (-6.0 - -48.0) * (sample - 400) as f32 / 200.0
    } else {
        -6.0
    }
}

fn analytical_returns(sample: i64) -> [f32; 2] {
    let g_l = 10f32.powf(expected_return_l_db(sample) / 20.0);
    let g_r = 10f32.powf(expected_return_r_db(sample) / 20.0);
    let send_l = 10f32.powf(SEND_L_DB / 20.0);
    let send_r = 10f32.powf(SEND_R_DB / 20.0);
    [SRC_L_AMP * send_l * g_l, SRC_R_AMP * send_r * g_r]
}

#[test]
fn same_tick_seek_before_vs_after_isolated_channels_match_reference() {
    assert!(
        common::alloc_guard::is_installed(),
        "counting allocator must be active"
    );

    let full_rig = build_rig(false);
    let solo_rig = build_rig(true);

    let mut baseline_full: Option<Captured> = None;

    for block in [1, 64, 97, 256] {
        let full = render_rig(&full_rig, block);
        let solo = render_rig(&solo_rig, block);

        // Cross-block-size bit-identity check.
        if let Some(base) = &baseline_full {
            assert_eq!(full.master_l, base.master_l, "block {block} master_l diff");
            assert_eq!(full.master_r, base.master_r, "block {block} master_r diff");
            assert_eq!(full.return_l, base.return_l, "block {block} return_l diff");
            assert_eq!(full.return_r, base.return_r, "block {block} return_r diff");
        } else {
            baseline_full = Some(Captured {
                master_l: full.master_l.clone(),
                master_r: full.master_r.clone(),
                source_l: full.source_l.clone(),
                source_r: full.source_r.clone(),
                return_l: full.return_l.clone(),
                return_r: full.return_r.clone(),
            });
        }

        // 1. Exact same-tick boundary comparison:
        //    - output 200: timeline 200 (tick 8), immediately BEFORE Seek 1
        //    - output 201: timeline 200 (tick 8), immediately AFTER Seek 1 (in-place)
        //    - output 402: timeline 200 (tick 8), immediately AFTER Seek 2 (from tick 16)
        assert_eq!(full.return_l[200][0], full.return_l[201][0]);
        assert_eq!(full.return_r[200][1], full.return_r[201][1]);
        assert_eq!(full.master_l[200], full.master_l[201]);
        assert_eq!(full.master_r[200], full.master_r[201]);

        assert_eq!(full.return_l[200][0], full.return_l[402][0]);
        assert_eq!(full.return_r[200][1], full.return_r[402][1]);
        assert_eq!(full.master_l[200], full.master_l[402]);
        assert_eq!(full.master_r[200], full.master_r[402]);

        // Full 200-frame post-Seek-1 window (201..401) must be bit-identical to
        // post-Seek-2 window (402..602) on both isolated returns and master.
        assert_eq!(full.return_l[201..401], full.return_l[402..602]);
        assert_eq!(full.return_r[201..401], full.return_r[402..602]);
        assert_eq!(full.master_l[201..401], full.master_l[402..602]);
        assert_eq!(full.master_r[201..401], full.master_r[402..602]);

        // Mid-ramp Seek 3 window (602..702, timeline 100..200) must be bit-identical
        // to the pre-seek continuous pass (100..200) on both isolated returns and master.
        assert_eq!(full.return_l[100..200], full.return_l[602..702]);
        assert_eq!(full.return_r[100..200], full.return_r[602..702]);
        assert_eq!(full.master_l[100..200], full.master_l[602..702]);
        assert_eq!(full.master_r[100..200], full.master_r[602..702]);

        // 2. Compare all 702 frames against independent analytical reference,
        //    soloed-returns master, and full stem sum.
        let mut ref_max_err_l = 0.0f32;
        let mut ref_max_err_r = 0.0f32;
        let mut solo_max_err = 0.0f32;
        let mut full_sum_max_err = 0.0f32;

        for i in 0..FRAMES {
            let t = timeline_at(i);
            let exp = analytical_returns(t);
            let err_l = (full.return_l[i][0] - exp[0]).abs();
            let err_r = (full.return_r[i][1] - exp[1]).abs();
            ref_max_err_l = ref_max_err_l.max(err_l);
            ref_max_err_r = ref_max_err_r.max(err_r);

            let ret_sum_l = full.return_l[i][0] + full.return_r[i][0];
            let ret_sum_r = full.return_l[i][1] + full.return_r[i][1];
            solo_max_err = solo_max_err
                .max((ret_sum_l - solo.master_l[i]).abs())
                .max((ret_sum_r - solo.master_r[i]).abs());

            // Document/master summation order: returns first, then sources.
            let mut sum_l = 0.0f32;
            let mut sum_r = 0.0f32;
            for stem in [
                &full.return_l[i],
                &full.return_r[i],
                &full.source_l[i],
                &full.source_r[i],
            ] {
                sum_l += stem[0];
                sum_r += stem[1];
            }
            full_sum_max_err = full_sum_max_err
                .max((sum_l - full.master_l[i]).abs())
                .max((sum_r - full.master_r[i]).abs());
        }

        assert!(
            ref_max_err_l <= REF_TOLERANCE && ref_max_err_r <= REF_TOLERANCE,
            "block {block}: analytical reference error L={ref_max_err_l} R={ref_max_err_r} exceeded {REF_TOLERANCE}"
        );
        assert_eq!(
            solo_max_err, 0.0,
            "block {block}: separate return sum vs soloed master mismatch {solo_max_err}"
        );
        assert_eq!(
            full_sum_max_err, 0.0,
            "block {block}: full stem sum vs master mismatch {full_sum_max_err}"
        );

        // 3. Hard-pan stereo channel isolation across all 702 frames.
        let src_l_bleed_r = full
            .source_l
            .iter()
            .map(|x| x[1].abs())
            .fold(0.0f32, f32::max);
        let ret_l_bleed_r = full
            .return_l
            .iter()
            .map(|x| x[1].abs())
            .fold(0.0f32, f32::max);
        let src_r_bleed_l = full
            .source_r
            .iter()
            .map(|x| x[0].abs())
            .fold(0.0f32, f32::max);
        let ret_r_bleed_l = full
            .return_r
            .iter()
            .map(|x| x[0].abs())
            .fold(0.0f32, f32::max);

        assert!(src_l_bleed_r < HARD_PAN_TOLERANCE);
        assert!(ret_l_bleed_r < HARD_PAN_TOLERANCE);
        assert!(src_r_bleed_l < HARD_PAN_TOLERANCE);
        assert!(ret_r_bleed_l < HARD_PAN_TOLERANCE);

        if block == 97 {
            for probe in [99, 100, 199, 200, 201, 202, 400, 401, 402, 403, 602, 603] {
                let t = timeline_at(probe);
                let exp = analytical_returns(t);
                eprintln!(
                    "e26_probe output={probe} timeline={t} ret_l={} exp_l={} ret_r={} exp_r={} solo_l={} solo_r={}",
                    full.return_l[probe][0],
                    exp[0],
                    full.return_r[probe][1],
                    exp[1],
                    solo.master_l[probe],
                    solo.master_r[probe],
                );
            }
        }
        eprintln!(
            "e26_summary block={block} frames={FRAMES} tolerance={REF_TOLERANCE} ref_max_err_l={ref_max_err_l} ref_max_err_r={ref_max_err_r} solo_max_err={solo_max_err} full_sum_max_err={full_sum_max_err} src_l_bleed_r={src_l_bleed_r} ret_l_bleed_r={ret_l_bleed_r} src_r_bleed_l={src_r_bleed_l} ret_r_bleed_l={ret_r_bleed_l} allocation_free=1"
        );
    }
}

#[test]
fn negative_control_detects_one_sample_shift_stale_attenuation_and_channel_swap() {
    assert!(
        common::alloc_guard::is_installed(),
        "counting allocator must be active"
    );

    let full_rig = build_rig(false);
    let full = render_rig(&full_rig, 97);

    // Negative control 1: 1-sample boundary shift at target tick 8 (sample 200)
    // must be detected on BOTH isolated channels.
    let exp_at_200 = analytical_returns(SAMPLE_TARGET);
    let shift_early_l = (full.return_l[199][0] - exp_at_200[0]).abs();
    let shift_early_r = (full.return_r[199][1] - exp_at_200[1]).abs();
    let shift_late_l = (full.return_l[202][0] - exp_at_200[0]).abs();
    let shift_late_r = (full.return_r[202][1] - exp_at_200[1]).abs();
    assert!(
        shift_early_l > REF_TOLERANCE * 100.0 && shift_early_r > REF_TOLERANCE * 100.0,
        "negative control 1a failed: 1-sample early shift too small L={shift_early_l} R={shift_early_r}"
    );
    assert!(
        shift_late_l > REF_TOLERANCE * 100.0 && shift_late_r > REF_TOLERANCE * 100.0,
        "negative control 1b failed: 1-sample late shift too small L={shift_late_l} R={shift_late_r}"
    );

    // Negative control 2: stale pre-Seek-2 attenuation carryover from tick 16
    // (-60 dB L / -48 dB R at output 401) vs post-Seek-2 tick 8 (-24 dB L / -12 dB R at output 402).
    let stale_err_l = (full.return_l[402][0] - full.return_l[401][0]).abs();
    let stale_err_r = (full.return_r[402][1] - full.return_r[401][1]).abs();
    assert!(
        stale_err_l > 0.01 && stale_err_r > 0.04,
        "negative control 2 failed: stale pre-seek carryover delta too small L={stale_err_l} R={stale_err_r}"
    );

    // Negative control 3: cross-channel swap at target tick 8 proves L and R
    // attenuation paths are distinct and isolated.
    let swapped_err_l = (full.return_l[201][0] - exp_at_200[1]).abs();
    let swapped_err_r = (full.return_r[201][1] - exp_at_200[0]).abs();
    assert!(
        swapped_err_l > 0.03 && swapped_err_r > 0.03,
        "negative control 3 failed: channel-swap delta too small L={swapped_err_l} R={swapped_err_r}"
    );

    eprintln!(
        "e26_negative_control tolerance={REF_TOLERANCE} shift_early_l={shift_early_l} shift_early_r={shift_early_r} shift_late_l={shift_late_l} shift_late_r={shift_late_r} stale_err_l={stale_err_l} stale_err_r={stale_err_r} swapped_err_l={swapped_err_l} swapped_err_r={swapped_err_r}"
    );
}
