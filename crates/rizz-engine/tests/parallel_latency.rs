//! E10: changing unequal parallel latency across loop wraps and irregular callback partitions.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

fn bus() -> Track {
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

fn render_irregular(
    renderer: &mut OfflineRenderer,
    l: &mut [f32],
    r: &mut [f32],
    start: usize,
    end: usize,
    pattern_index: &mut usize,
) {
    const PARTS: [usize; 7] = [31, 17, 128, 3, 97, 64, 251];
    let mut pos = start;
    while pos < end {
        let n = PARTS[*pattern_index % PARTS.len()].min(end - pos);
        assert_no_alloc(|| renderer.render_into(&mut l[pos..pos + n], &mut r[pos..pos + n]));
        *pattern_index += 1;
        pos += n;
    }
}

fn impulse_positions(x: &[f32]) -> Vec<usize> {
    nonzero(x)
}

#[test]
fn changing_parallel_latency_converges_after_swap_without_stale_tail() {
    for block in [1, 31, 97, 313] {
        for (old_latency, new_latency, direction) in [(37, 5, "decrease"), (5, 37, "increase")] {
            let frames = 1500;
            let swap_at = 709;
            let mut p = Proj::new();
            let first_device = builtin(BuiltinKind::GainPan);
            let old_second = builtin(BuiltinKind::GainPan);
            let new_second = builtin(BuiltinKind::GainPan);
            let factory = TestFactory::default()
                .with(first_device.id(), || Box::new(LatencyProc::new(21)))
                .with(old_second.id(), move || {
                    Box::new(LatencyProc::new(old_latency))
                })
                .with(new_second.id(), move || {
                    Box::new(LatencyProc::new(new_latency))
                });
            let first = p.add_track(bus().with_devices(vec![Arc::new(first_device)]));
            let second = p.add_track(bus().with_devices(vec![Arc::new(old_second)]));
            let mut impulse_media = impulse(24000);
            impulse_media[0] = 0.25;
            let media = p.mono(impulse_media);
            let source = hard_left(track(vec![clip(media, 0, BEAT)]));
            let patch = Patch {
                sends: vec![
                    Send {
                        target: first,
                        db: 0.,
                        tap: Tap::PostFader,
                    },
                    Send {
                        target: second,
                        db: 0.,
                        tap: Tap::PostFader,
                    },
                ],
                ..Default::default()
            };
            p.add_track(patch.apply(&source).unwrap());
            p.set_loop(0, 1);

            let initial_plan = Arc::new(p.compile_with(&factory, block));
            let mut continuing = OfflineRenderer::new(initial_plan, block).unwrap();
            let (mut l, mut r) = (vec![0.; frames], vec![0.; frames]);
            let mut part = 0;
            render_irregular(&mut continuing, &mut l, &mut r, 0, swap_at, &mut part);

            p.replace_track(p.track(second).with_devices(vec![Arc::new(new_second)]));
            let final_plan = || Arc::new(p.compile_with(&factory, block));
            continuing.handle_mut().submit_plan(final_plan()).unwrap();
            render_irregular(&mut continuing, &mut l, &mut r, swap_at, frames, &mut part);

            let mut fresh = OfflineRenderer::new(final_plan(), block).unwrap();
            let (mut fl, mut fr) = (vec![0.; frames], vec![0.; frames]);
            let mut fresh_part = 0;
            render_irregular(&mut fresh, &mut fl, &mut fr, 0, frames, &mut fresh_part);

            let mismatch: Vec<_> = (swap_at..frames)
                .filter(|&i| l[i].to_bits() != fl[i].to_bits() || r[i].to_bits() != fr[i].to_bits())
                .collect();
            let first_mismatch = mismatch.first().copied();
            let last_mismatch = mismatch.last().copied();
            let positions = impulse_positions(&l);
            let pre_positions: Vec<_> =
                positions.iter().copied().filter(|&x| x < swap_at).collect();
            let post_positions: Vec<_> = positions
                .iter()
                .copied()
                .filter(|&x| x >= swap_at + 80)
                .collect();
            let post_first = positions.iter().copied().find(|&x| x >= swap_at);
            let pre_last = pre_positions.last().copied();
            let transition_gap = match (post_first, pre_last) {
                (Some(a), Some(b)) => a - b,
                _ => usize::MAX,
            };
            let mismatch_values: Vec<_> = mismatch
                .iter()
                .take(8)
                .map(|&i| (i, l[i], fl[i], r[i], fr[i]))
                .collect();
            let pre_spacing: Vec<_> = pre_positions
                .windows(2)
                .map(|pair| pair[1] - pair[0])
                .collect();
            let post_spacing: Vec<_> = post_positions
                .windows(2)
                .map(|pair| pair[1] - pair[0])
                .collect();
            assert!(
                pre_spacing.iter().all(|&x| x == 25),
                "pre-wrap spacing: {pre_positions:?}"
            );
            assert!(
                post_spacing.iter().all(|&x| x == 25),
                "post-wrap spacing: {post_positions:?}"
            );
            if let Some(last) = last_mismatch {
                assert!(
                    last < swap_at + 80,
                    "stale changed-latency tail at block {block}: last mismatch {last}, first {first_mismatch:?}"
                );
            }
            assert!(
                l[swap_at + 100..]
                    .iter()
                    .zip(&fl[swap_at + 100..])
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "post-change output never converged at block {block}"
            );
            eprintln!(
                "parallel_latency block={block} direction={direction} old_latency={old_latency} new_latency={new_latency} swap_at={swap_at} partitions=irregular first_offset={} final_reference_offset={} transition_gap={transition_gap} mismatches={} first_mismatch={first_mismatch:?} last_mismatch={last_mismatch:?} mismatch_values={mismatch_values:?} post80_equal=1 spacing25=1",
                positions.first().copied().unwrap_or(usize::MAX),
                impulse_positions(&fl)
                    .first()
                    .copied()
                    .unwrap_or(usize::MAX),
                mismatch.len()
            );
        }
    }
}
