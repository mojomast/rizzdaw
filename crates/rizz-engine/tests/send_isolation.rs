//! E11: automated return-send attenuation, hard-pan isolation and separate-stem summing.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

struct Rig {
    p: Proj,
    source_a: rizz_core::TrackId,
    source_b: rizz_core::TrackId,
    return_a: rizz_core::TrackId,
    return_a2: rizz_core::TrackId,
    return_b: rizz_core::TrackId,
}

struct Captured {
    master_l: Vec<f32>,
    master_r: Vec<f32>,
    source_a: Vec<[f32; 2]>,
    source_b: Vec<[f32; 2]>,
    return_a: Vec<[f32; 2]>,
    return_a2: Vec<[f32; 2]>,
    return_b: Vec<[f32; 2]>,
}

fn bus(volume: Vec<Point>) -> rizz_core::Track {
    Patch {
        role: Role::Return,
        volume,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

fn build() -> Rig {
    let mut p = Proj::new();
    let return_a = p.add_track(bus(vec![
        Point { tick: 0, value: 0. },
        Point {
            tick: 8,
            value: -60.,
        },
        Point {
            tick: 16,
            value: 0.,
        },
    ]));
    let return_a2 = p.add_track(bus(vec![]));
    let return_b = p.add_track(bus(vec![]));

    let media_a = p.mono(dc(0.25, 24000));
    let a = hard_left(track(vec![clip(media_a, 0, BEAT)]));
    let source_a = p.add_track(
        Patch {
            sends: vec![Send {
                target: return_a,
                db: 0.,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        }
        .apply(&a)
        .unwrap(),
    );

    let media_b = p.mono(dc(0.4, 24000));
    let b = track(vec![clip(media_b, 0, BEAT)]).with_pan(1.).unwrap();
    let source_b = p.add_track(
        Patch {
            sends: vec![Send {
                target: return_b,
                db: -6.,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        }
        .apply(&b)
        .unwrap(),
    );
    Rig {
        p,
        source_a,
        source_b,
        return_a,
        return_a2,
        return_b,
    }
}

fn retarget_a(rig: &mut Rig) {
    let track = rig.p.track(rig.source_a);
    let mut patch = Patch::read(&track).unwrap();
    patch.sends[0].target = rig.return_a2;
    rig.p.replace_track(patch.apply(&track).unwrap());
}

fn render_rig(rig: &mut Rig, block: usize, frames: usize) -> Captured {
    let mut r = OfflineRenderer::new(Arc::new(rig.p.compile(97)), block).unwrap();
    let mut out = Captured {
        master_l: vec![0.; frames],
        master_r: vec![0.; frames],
        source_a: vec![[0.; 2]; frames],
        source_b: vec![[0.; 2]; frames],
        return_a: vec![[0.; 2]; frames],
        return_a2: vec![[0.; 2]; frames],
        return_b: vec![[0.; 2]; frames],
    };
    let source_a = rig.source_a;
    let source_b = rig.source_b;
    let return_a = rig.return_a;
    let return_a2 = rig.return_a2;
    let return_b = rig.return_b;
    let mut pos = 0;
    let mut render_to = |r: &mut OfflineRenderer, end: usize, out: &mut Captured| {
        while pos < end {
            let n = block.min(end - pos);
            let mut taps = [
                (source_a, &mut out.source_a[pos..pos + n][..]),
                (source_b, &mut out.source_b[pos..pos + n][..]),
                (return_a, &mut out.return_a[pos..pos + n][..]),
                (return_a2, &mut out.return_a2[pos..pos + n][..]),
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
    render_to(&mut r, 400, &mut out);
    r.start_at(37);
    render_to(&mut r, 700, &mut out);
    retarget_a(rig);
    r.handle_mut()
        .submit_plan(Arc::new(rig.p.compile(97)))
        .unwrap();
    render_to(&mut r, frames, &mut out);
    out
}

fn timeline_at(output_frame: usize) -> i64 {
    if output_frame < 400 {
        output_frame as i64
    } else {
        37 + (output_frame - 400) as i64
    }
}

fn expected_return_a_db(at: i64) -> f32 {
    if at < 0 {
        return 0.;
    }
    if at <= 200 {
        -60. * at as f32 / 200.
    } else if at <= 400 {
        -60. + 60. * (at - 200) as f32 / 200.
    } else {
        0.
    }
}

#[test]
fn automated_send_attenuation_and_hard_pan_sum_match_separate_stems_across_seek_and_swap() {
    let frames = 1200;
    let mut rig = build();
    let got = render_rig(&mut rig, 97, frames);
    let mut reference_l = vec![0.; frames];
    let mut reference_r = vec![0.; frames];
    // Match the document/master summation order: returns first, then sources.
    for stem in [
        &got.return_a,
        &got.return_a2,
        &got.return_b,
        &got.source_a,
        &got.source_b,
    ] {
        for i in 0..frames {
            reference_l[i] += stem[i][0];
            reference_r[i] += stem[i][1];
        }
    }

    let mut max_error = 0f32;
    let mut first_bad = None;
    for i in 0..frames {
        let error = (got.master_l[i] - reference_l[i])
            .abs()
            .max((got.master_r[i] - reference_r[i]).abs());
        max_error = max_error.max(error);
        if error != 0. && first_bad.is_none() {
            first_bad = Some((
                i,
                got.master_l[i],
                reference_l[i],
                got.master_r[i],
                reference_r[i],
            ));
        }
    }
    assert_eq!(max_error, 0., "first mismatch {first_bad:?}");

    let mut bleed = Vec::new();
    for (name, stem, silent_left) in [
        ("source_a", &got.source_a, false),
        ("return_a", &got.return_a, false),
        ("return_a2", &got.return_a2, false),
        ("source_b", &got.source_b, true),
        ("return_b", &got.return_b, true),
    ] {
        let silent_channel = if silent_left { 0 } else { 1 };
        let max_bleed = stem
            .iter()
            .map(|x| x[silent_channel].abs())
            .fold(0f32, f32::max);
        bleed.push((name, max_bleed));
        assert!(
            max_bleed < 1e-12,
            "{name} leaked across hard-panned channels: max {max_bleed}"
        );
    }
    assert!(
        got.return_a2[..700].iter().all(|x| x[0] == 0.),
        "replacement return received audio before the route swap"
    );
    assert!(
        got.return_a2[700..].iter().any(|x| x[0] != 0.),
        "replacement return did not receive audio after the route swap"
    );
    assert!(
        got.return_a[700..].iter().all(|x| x[0] == 0.),
        "replaced return retained audio after the route swap"
    );

    let mut automation_error = 0f32;
    for output in [0, 100, 200, 300, 450, 600, 699] {
        let at = timeline_at(output);
        let expected_gain = 10f32.powf(expected_return_a_db(at) / 20.);
        let measured_ratio = got.return_a[output][0] / 0.25;
        automation_error = automation_error.max((measured_ratio - expected_gain).abs());
        eprintln!(
            "send_isolation_automation output={output} timeline={at} measured_ratio={measured_ratio} expected_ratio={expected_gain} return_a={} master_l={}",
            got.return_a[output][0], got.master_l[output]
        );
    }
    assert!(
        automation_error < 0.00001,
        "automation gain error {automation_error}"
    );
    assert_eq!(got.return_a2[701][0], 0.25);
    assert_eq!(got.return_a[701][0], 0.);
    eprintln!(
        "send_isolation sum_equal=1 max_error={max_error} automation_error={automation_error} hard_pan_bleed={bleed:?} seek_timeline=1 replacement_route=1 allocation_free=1"
    );
}
