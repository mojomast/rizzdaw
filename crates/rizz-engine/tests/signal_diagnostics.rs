//! Rolling-queue signal diagnostics: master clipping boundaries, nonfinite
//! scrubbing, simultaneous post-fader stem taps, and offline master levels.
//!
//! These tests pin current behavior only. They do not assert production
//! telemetry contracts that do not exist in S.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::TrackId;
use rizz_engine::OfflineRenderer;

const BLOCK: usize = 2048;
const FRAMES: usize = 1024;
const EDGE: usize = 1000;

fn diagnostic_media() -> Vec<f32> {
    let mut samples = vec![0.0; FRAMES];
    samples[EDGE] = 2.0;
    samples[EDGE + 1] = -2.0;
    samples[EDGE + 2] = 1.0;
    samples[EDGE + 3] = -1.0;
    samples[EDGE + 4] = f32::NAN;
    samples[EDGE + 5] = f32::INFINITY;
    samples[EDGE + 6] = f32::NEG_INFINITY;
    samples[EDGE + 7] = 0.25;
    samples
}

fn diagnostic_project() -> (Proj, TrackId, TrackId) {
    let mut p = Proj::new();
    let media = p.mono(diagnostic_media());
    let active = p.add_track(hard_left(track(vec![clip(media, 0, 2 * BEAT)])));
    let muted_media = p.mono(dc(0.75, FRAMES));
    let muted = p.add_track(
        track(vec![clip(muted_media, 0, 2 * BEAT)])
            .with_pan(1.0)
            .unwrap()
            .with_mute(true),
    );
    (p, active, muted)
}

#[test]
fn post_fader_taps_preserve_headroom_and_nonfinite_while_master_clips_and_scrubs() {
    assert!(alloc_guard::is_installed());
    let (p, active, muted) = diagnostic_project();
    let plan = Arc::new(p.compile(BLOCK));
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();

    let mut left = vec![0.0; FRAMES];
    let mut right = vec![0.0; FRAMES];
    let mut active_tap = vec![[9.0, 9.0]; FRAMES + 8];
    let mut muted_tap = vec![[7.0, 7.0]; FRAMES + 8];
    {
        let mut taps: [(TrackId, &mut [[f32; 2]]); 2] = [
            (active, active_tap.as_mut_slice()),
            (muted, muted_tap.as_mut_slice()),
        ];
        assert_no_alloc(|| {
            renderer
                .render_taps_block(&mut left, &mut right, &mut taps)
                .unwrap()
        });
    }

    // The stem tap is post-fader but before final-mix compensation and before
    // the final device clamp: finite out-of-range headroom remains visible.
    assert_eq!(active_tap[EDGE][0], 2.0);
    assert_eq!(active_tap[EDGE + 1][0], -2.0);
    assert_eq!(active_tap[EDGE + 2][0], 1.0);
    assert_eq!(active_tap[EDGE + 3][0], -1.0);
    assert!(active_tap[EDGE + 4][0].is_nan());
    assert_eq!(active_tap[EDGE + 5][0], f32::INFINITY);
    assert_eq!(active_tap[EDGE + 6][0], f32::NEG_INFINITY);
    assert_eq!(active_tap[EDGE + 7][0], 0.25);
    assert!(
        active_tap[EDGE..EDGE + 8]
            .iter()
            .all(|pair| pair[1].abs() < 1e-6 || !pair[1].is_finite()),
        "hard-left tap unexpectedly put finite signal in the right channel"
    );

    // The final master clamps only outside the inclusive [-1, 1] range and
    // scrubs nonfinite samples to digital zero.
    assert_eq!(left[EDGE], 1.0);
    assert_eq!(left[EDGE + 1], -1.0);
    assert_eq!(left[EDGE + 2], 1.0);
    assert_eq!(left[EDGE + 3], -1.0);
    assert_eq!(left[EDGE + 4], 0.0);
    assert_eq!(left[EDGE + 5], 0.0);
    assert_eq!(left[EDGE + 6], 0.0);
    assert!(approx(left[EDGE + 7], 0.25, 1e-7));

    let snapshot = renderer.handle_mut().status().snapshot();
    assert_eq!(
        snapshot.master_clip_count, 2,
        "exact +/-1 and nonfinite samples must not increment the clip counter"
    );

    // A muted source still has a simultaneous post-fader tap, but it is
    // exactly silent. Oversized reusable capture buffers keep their suffix.
    assert!(
        muted_tap[..FRAMES]
            .iter()
            .all(|pair| pair[0] == 0.0 && pair[1] == 0.0),
        "muted track post-fader tap was not exactly silent"
    );
    assert!(
        active_tap[FRAMES..]
            .iter()
            .chain(&muted_tap[FRAMES..])
            .all(|pair| pair[0] != 0.0 && pair[1] != 0.0),
        "capture wrote beyond the requested block"
    );
    assert_eq!(active_tap[FRAMES], [9.0, 9.0]);
    assert_eq!(muted_tap[FRAMES], [7.0, 7.0]);
}

#[test]
fn measured_master_counts_preclamp_overs_after_skip_and_excludes_nonfinite() {
    assert!(alloc_guard::is_installed());
    let (p, active, _) = diagnostic_project();
    let plan = Arc::new(p.compile(BLOCK));
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();
    let mut left = vec![0.0; FRAMES];
    let mut right = vec![0.0; FRAMES];
    let mut tap = vec![[0.0, 0.0]; FRAMES];

    let levels = {
        let mut taps: [(TrackId, &mut [[f32; 2]]); 1] = [(active, tap.as_mut_slice())];
        assert_no_alloc(|| {
            renderer
                .render_measured_block(&mut left, &mut right, &mut taps, EDGE)
                .unwrap()
        })
    };

    assert_eq!(levels.peak, 2.0);
    assert_eq!(
        levels.clipped, 2,
        "pre-clamp measurement must count only finite abs(x)>1 after skip"
    );
    assert_eq!(
        renderer.handle_mut().status().snapshot().master_clip_count,
        2
    );
    assert_eq!(left[EDGE], 1.0);
    assert_eq!(left[EDGE + 1], -1.0);
    assert_eq!(left[EDGE + 4], 0.0);
    assert_eq!(left[EDGE + 5], 0.0);
    assert_eq!(left[EDGE + 6], 0.0);
}

#[test]
fn capture_validation_rejects_bad_shapes_before_advancing_transport() {
    assert!(alloc_guard::is_installed());
    let (p, active, _) = diagnostic_project();
    let plan = Arc::new(p.compile(BLOCK));

    for case in ["short_tap", "mismatched_master", "empty"] {
        let mut renderer = OfflineRenderer::new(Arc::clone(&plan), BLOCK).unwrap();
        let before = renderer.engine_mut().position_samples();
        let result = match case {
            "short_tap" => {
                let mut left = vec![0.0; 8];
                let mut right = vec![0.0; 8];
                let mut tap = vec![[0.0, 0.0]; 7];
                let mut taps: [(TrackId, &mut [[f32; 2]]); 1] = [(active, tap.as_mut_slice())];
                renderer.render_taps_block(&mut left, &mut right, &mut taps)
            }
            "mismatched_master" => {
                let mut left = vec![0.0; 8];
                let mut right = vec![0.0; 7];
                let mut tap = vec![[0.0, 0.0]; 8];
                let mut taps: [(TrackId, &mut [[f32; 2]]); 1] = [(active, tap.as_mut_slice())];
                renderer.render_taps_block(&mut left, &mut right, &mut taps)
            }
            _ => {
                let mut left: Vec<f32> = vec![];
                let mut right: Vec<f32> = vec![];
                let mut taps: [(TrackId, &mut [[f32; 2]]); 0] = [];
                renderer.render_taps_block(&mut left, &mut right, &mut taps)
            }
        };
        assert!(result.is_err(), "{case} unexpectedly succeeded");
        assert_eq!(
            renderer.engine_mut().position_samples(),
            before,
            "{case} advanced transport despite invalid capture shape"
        );
    }
}

#[test]
fn negative_control_clip_counter_and_capture_sensitivity() {
    assert!(alloc_guard::is_installed());

    // Counter sensitivity: a single over-range finite sample increments the
    // master clip counter, while a single exact full-scale sample does not.
    for (value, expected_count) in [(1.0, 0), (-1.0, 0), (1.000_001, 1), (-1.000_001, 1)] {
        let mut p = Proj::new();
        let mut samples = vec![0.0; FRAMES];
        samples[EDGE] = value;
        let media = p.mono(samples);
        p.add_track(hard_left(track(vec![clip(media, 0, 2 * BEAT)])));
        let mut renderer = OfflineRenderer::new(Arc::new(p.compile(BLOCK)), BLOCK).unwrap();
        let mut left = vec![0.0; FRAMES];
        let mut right = vec![0.0; FRAMES];
        assert_no_alloc(|| renderer.render_into(&mut left, &mut right));
        assert_eq!(
            renderer.handle_mut().status().snapshot().master_clip_count,
            expected_count,
            "wrong clip count for {value}"
        );
    }

    // Guard sensitivity: allocation and deallocation are observed.
    let (_, calls) = alloc_guard::count_allocations(|| {
        drop(Box::new(42u64));
    });
    assert!(calls >= 2, "allocation guard counted only {calls} calls");
}
