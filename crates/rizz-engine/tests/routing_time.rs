//! R-ENG-04/05: transport and mix automation on delayed paths.
mod common;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch as PatchV2, Role as RoleV2, Send, Tap};
use rizz_engine::mix::{Patch, Point, Role};
use std::sync::Arc;

struct Coincidence;
impl Processor for Coincidence {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn reset(&mut self) {}
    fn set_sample_rate(&mut self, _: u32, _: usize) {}
    fn process(&mut self, l: &mut [f32], r: &mut [f32], n: usize, _: &ParamBlock) {
        l[..n].fill(0.);
        r[..n].fill(0.);
    }
    fn process_with_key(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        n: usize,
        _: &ParamBlock,
        key: Option<(&[f32], &[f32])>,
    ) {
        let Some((kl, kr)) = key else {
            l[..n].fill(0.);
            r[..n].fill(0.);
            return;
        };
        for i in 0..n {
            let k = kl
                .get(i)
                .copied()
                .unwrap_or_default()
                .abs()
                .max(kr.get(i).copied().unwrap_or_default().abs());
            l[i] *= k;
            r[i] *= k;
        }
    }
}

fn same_bits(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.to_bits(), y.to_bits(), "frame {i}: {x} vs {y}");
    }
}

fn impulse_offsets(l: &[f32]) -> (usize, Vec<usize>) {
    let positions = nonzero(l);
    let first = positions.first().copied().unwrap_or(usize::MAX);
    let spacing = positions.windows(2).map(|pair| pair[1] - pair[0]).collect();
    (first, spacing)
}

fn source(p: &mut Proj, samples: Vec<f32>) -> Track {
    let media = p.mono(samples);
    hard_left(track(vec![clip(media, 0, BEAT)]))
}

fn falling() -> Vec<Point> {
    vec![
        Point { tick: 0, value: 0. },
        Point {
            tick: 1,
            value: -20.,
        },
    ]
}

#[test]
fn impulse_uses_its_own_gain_after_device_latency() {
    let mut p = Proj::new();
    let device = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default().with(device.id(), || Box::new(LatencyProc::new(37)));
    let input = source(&mut p, impulse(24000)).with_devices(vec![Arc::new(device)]);
    let patch = Patch {
        volume: falling(),
        ..Patch::default()
    };
    p.add_track(patch.apply(&input).unwrap());
    let (l, _) = render(p.compile_with(&factory, 64), 64, 128);
    assert_eq!(nonzero(&l), [37]);
    assert_eq!(l[37], 1.);
}

#[test]
fn dry_and_return_impulses_align_through_loop_swap_seek_and_blocks() {
    let frames = 600;
    let mut first_offsets = vec![];
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let source_delay = builtin(BuiltinKind::GainPan);
        let return_delay = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(source_delay.id(), || Box::new(LatencyProc::new(37)))
            .with(return_delay.id(), || Box::new(LatencyProc::new(21)));
        let bus = hard_left(track(vec![])).with_devices(vec![Arc::new(return_delay)]);
        let return_patch = PatchV2 {
            role: RoleV2::Return,
            ..Default::default()
        };
        let return_track = p.add_track(return_patch.apply(&bus).unwrap());
        let mut impulse_media = impulse(24000);
        impulse_media[0] = 0.25;
        let input = source(&mut p, impulse_media).with_devices(vec![Arc::new(source_delay)]);
        let patch = PatchV2 {
            sends: vec![Send {
                target: return_track,
                db: 0.,
                tap: Tap::PostFader,
            }],
            ..Default::default()
        };
        p.add_track(patch.apply(&input).unwrap());
        p.set_loop(0, 1);
        let plan = || Arc::new(p.compile_with(&factory, block));

        let mut swapped = OfflineRenderer::new(plan(), block).unwrap();
        let (mut swapped_l, mut swapped_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| swapped.render_into(&mut swapped_l[..283], &mut swapped_r[..283]));
        swapped.handle_mut().submit_plan(plan()).unwrap();
        assert_no_alloc(|| swapped.render_into(&mut swapped_l[283..], &mut swapped_r[283..]));

        let (reference_l, reference_r) = render(p.compile_with(&factory, block), block, frames);
        same_bits(&swapped_l, &reference_l);
        same_bits(&swapped_r, &reference_r);
        let positions = nonzero(&swapped_l);
        let (first, spacing) = impulse_offsets(&swapped_l);
        assert!(
            first != usize::MAX,
            "no dry/return impulse at block {block}"
        );
        assert!(
            spacing.iter().all(|&x| x == 25),
            "loop impulse spacing at block {block}: {positions:?}"
        );
        assert!(
            approx(swapped_l[first], 0.5, 1e-6),
            "dry+return amplitude at block {block} frame {first}: {}",
            swapped_l[first]
        );
        first_offsets.push(first);

        swapped.start_at(17);
        let (mut sought_l, mut sought_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| swapped.render_into(&mut sought_l, &mut sought_r));
        let mut fresh = OfflineRenderer::new(plan(), block).unwrap();
        fresh.start_at(17);
        let (mut fresh_l, mut fresh_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| fresh.render_into(&mut fresh_l, &mut fresh_r));
        same_bits(&sought_l, &fresh_l);
        same_bits(&sought_r, &fresh_r);
        let (seek_first, seek_spacing) = impulse_offsets(&sought_l);
        eprintln!(
            "routing_time_dry_return block={block} first_offset={first} spacing={spacing:?} positions={positions:?} seek_first_offset={seek_first} seek_spacing={seek_spacing:?} swap_equal=1 seek_reference_equal=1"
        );
    }
    assert!(
        first_offsets.windows(2).all(|pair| pair[0] == pair[1]),
        "block-dependent dry/return impulse offsets: {first_offsets:?}"
    );
}

#[test]
fn seek_drops_host_compensation_after_device_latency_has_drained() {
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let source_delay = builtin(BuiltinKind::GainPan);
        let dummy_delay = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(source_delay.id(), || Box::new(LatencyProc::new(1)))
            .with(dummy_delay.id(), || Box::new(LatencyProc::new(100)));
        let dummy = hard_left(track(vec![])).with_devices(vec![Arc::new(dummy_delay)]);
        p.add_track(dummy);
        let input = source(&mut p, impulse(24000)).with_devices(vec![Arc::new(source_delay)]);
        p.add_track(input);
        let plan = || Arc::new(p.compile_with(&factory, block));
        let mut r = OfflineRenderer::new(plan(), block).unwrap();
        let (mut l, mut right) = ([0.; 150], [0.; 150]);
        assert_no_alloc(|| r.render_into(&mut l[..10], &mut right[..10]));
        r.start_at(500);
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        assert!(
            nonzero(&l).is_empty() && nonzero(&right).is_empty(),
            "stale host compensation at block {block}: {:?}",
            nonzero(&l)
        );
        r.start_at(0);
        let (mut l, mut right) = ([0.; 120], [0.; 120]);
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        assert_eq!(nonzero(&l), [100], "block {block}");
        eprintln!(
            "routing_time_host_compensation block={block} offset=100 seek_tail=0 restart_equal=1"
        );
    }
}

#[test]
fn detector_impulse_aligns_through_loop_swap_seek_and_blocks() {
    let frames = 600;
    let mut first_offsets = vec![];
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let main_delay = builtin(BuiltinKind::GainPan);
        let key_delay = builtin(BuiltinKind::GainPan);
        let probe = builtin(BuiltinKind::Compressor);
        let factory = TestFactory::default()
            .with(main_delay.id(), || Box::new(LatencyProc::new(37)))
            .with(key_delay.id(), || Box::new(LatencyProc::new(11)))
            .with(probe.id(), || Box::new(Coincidence));
        let key = source(&mut p, impulse(24000)).with_devices(vec![Arc::new(key_delay)]);
        let key_track = p.add_track(key.with_mute(true));
        let probe = Arc::new(probe);
        let main =
            source(&mut p, impulse(24000)).with_devices(vec![Arc::new(main_delay), probe.clone()]);
        let patch = PatchV2 {
            device_keys: vec![DeviceKey {
                device: probe.id(),
                source: key_track,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        };
        p.add_track(patch.apply(&main).unwrap());
        p.set_loop(0, 1);
        let plan = || Arc::new(p.compile_with(&factory, block));

        let mut swapped = OfflineRenderer::new(plan(), block).unwrap();
        let (mut swapped_l, mut swapped_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| swapped.render_into(&mut swapped_l[..283], &mut swapped_r[..283]));
        swapped.handle_mut().submit_plan(plan()).unwrap();
        assert_no_alloc(|| swapped.render_into(&mut swapped_l[283..], &mut swapped_r[283..]));

        let (reference_l, reference_r) = render(p.compile_with(&factory, block), block, frames);
        same_bits(&swapped_l, &reference_l);
        same_bits(&swapped_r, &reference_r);
        let positions = nonzero(&swapped_l);
        let (first, spacing) = impulse_offsets(&swapped_l);
        assert!(
            first != usize::MAX,
            "detector impulse missing at block {block}"
        );
        assert!(
            spacing.iter().all(|&x| x == 25),
            "loop detector impulse spacing at block {block}: {positions:?}"
        );
        first_offsets.push(first);

        swapped.start_at(17);
        let (mut sought_l, mut sought_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| swapped.render_into(&mut sought_l, &mut sought_r));
        let mut fresh = OfflineRenderer::new(plan(), block).unwrap();
        fresh.start_at(17);
        let (mut fresh_l, mut fresh_r) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| fresh.render_into(&mut fresh_l, &mut fresh_r));
        same_bits(&sought_l, &fresh_l);
        same_bits(&sought_r, &fresh_r);
        let (seek_first, seek_spacing) = impulse_offsets(&sought_l);
        eprintln!(
            "routing_time_detector block={block} first_offset={first} spacing={spacing:?} positions={positions:?} seek_first_offset={seek_first} seek_spacing={seek_spacing:?} swap_equal=1 seek_reference_equal=1"
        );
    }
    assert!(
        first_offsets.windows(2).all(|pair| pair[0] == pair[1]),
        "block-dependent detector impulse offsets: {first_offsets:?}"
    );
}

#[test]
fn group_lane_follows_actual_wraps_in_flight_across_swap_and_seek() {
    let mut p = Proj::new();
    let a = builtin(BuiltinKind::GainPan);
    let b = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default()
        .with(a.id(), || Box::new(LatencyProc::new(37)))
        .with(b.id(), || Box::new(LatencyProc::new(21)));
    let group = Patch {
        role: Role::Group,
        volume: falling(),
        ..Patch::default()
    };
    let bus = hard_left(track(vec![])).with_devices(vec![Arc::new(b)]);
    let sum = p.add_track(group.apply(&bus).unwrap());
    let input = source(&mut p, dc(0.5, 24000)).with_devices(vec![Arc::new(a)]);
    let patch = Patch {
        output: Some(sum),
        ..Patch::default()
    };
    p.add_track(patch.apply(&input).unwrap());
    p.set_loop(0, 1); // [0,25), shorter than the 58-frame departure time.
    let mut r = OfflineRenderer::new(Arc::new(p.compile_with(&factory, 13)), 97).unwrap();
    let (mut l, mut right) = ([0.; 250], [0.; 250]);
    assert_no_alloc(|| r.render_into(&mut l[..83], &mut right));
    r.handle_mut()
        .submit_plan(Arc::new(p.compile_with(&factory, 13)))
        .unwrap();
    assert_no_alloc(|| r.render_into(&mut l[83..], &mut right));
    assert!(nonzero(&l[..58]).is_empty());
    let check = |samples: &[f32], start: usize| {
        for (i, &value) in samples.iter().enumerate() {
            let phase = ((start + i) % 25) as f32 / 25.;
            assert!(approx(value, 0.5 * 10f32.powf(-phase), 1e-6), "{i}");
        }
    };
    check(&l[58..], 0);
    r.start_at(17);
    assert_no_alloc(|| r.render_into(&mut l, &mut right));
    check(&l[58..], 17);
    let (whole, _) = render(p.compile_with(&factory, 256), 256, 250);
    check(&whole[58..], 0);
}

#[test]
fn detector_alignment_delays_pan_but_final_master_compensation_does_not() {
    let mut p = Proj::new();
    let a = builtin(BuiltinKind::GainPan);
    let b = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default()
        .with(a.id(), || Box::new(LatencyProc::new(37)))
        .with(b.id(), || Box::new(LatencyProc::new(11)));
    let key = p.add_track(track(vec![]).with_devices(vec![Arc::new(a)]));
    let lane = Patch {
        duck_from: Some(key),
        pan: vec![Point { tick: 0, value: 0. }, Point { tick: 1, value: 1. }],
        ..Patch::default()
    };
    let input = source(&mut p, dc(0.5, 24000));
    p.add_track(lane.apply(&input).unwrap());
    // Another route has its own 11-frame tap, then 26 frames to master.
    let input = source(&mut p, dc(0.25, 24000)).with_devices(vec![Arc::new(b)]);
    let direct = Patch {
        duck_from: None,
        ..lane
    };
    p.add_track(direct.apply(&input).unwrap());
    let (l, _) = render(p.compile_with(&factory, 7), 97, 120);
    assert_eq!(nonzero(&l), (37..62).collect::<Vec<_>>());
    for (i, &value) in l[37..62].iter().enumerate() {
        assert!(approx(value, 0.75 * (1. - i as f32 / 25.), 1e-6));
    }
}

#[test]
fn stop_fades_stored_echo_once_at_the_output() {
    let mut p = Proj::new();
    let wet = Patch {
        role: Role::Echo,
        // The musical repeat at frame 12000 must use the return's current
        // gain, not the level at the original attack.
        volume: vec![
            Point {
                tick: 0,
                value: -20.,
            },
            Point {
                tick: 480,
                value: 0.,
            },
        ],
        ..Patch::default()
    };
    let echo = p.add_track(
        wet.apply(&hard_left(track(vec![])))
            .unwrap()
            .with_solo(true),
    );
    let input = source(&mut p, dc(0.5, 24000));
    let send = Patch {
        send: Some(echo),
        send_db: 0.,
        ..Patch::default()
    };
    p.add_track(send.apply(&input).unwrap());
    for block in [13, 512] {
        let mut r = OfflineRenderer::new(Arc::new(p.compile(block)), 512).unwrap();
        let (mut l, mut right) = ([0.; 512], [0.; 512]);
        for _ in 0..25 {
            assert_no_alloc(|| r.render_into(&mut l, &mut right));
        }
        assert_eq!(l[511], 0.5);
        r.handle_mut().transport(TransportCmd::Stop).unwrap();
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        for (i, &value) in l[..240].iter().enumerate() {
            assert!(approx(value, 0.5 * (239 - i) as f32 / 240., 1e-6), "{i}");
        }
        assert!(nonzero(&l[239..]).is_empty());
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        assert!(nonzero(&l).is_empty());
    }
}
