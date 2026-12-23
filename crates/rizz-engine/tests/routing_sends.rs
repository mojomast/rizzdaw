//! B1: delayed parallel copies and pre-fader isolation on the real callback.
mod common;
use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, Db};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::Point;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use std::sync::Arc;

#[test]
fn changing_solo_never_reveals_hidden_dry_audio() {
    for delayed in [false, true] {
        let mut p = Proj::new();
        let device = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default().with(device.id(), || Box::new(LatencyProc::new(64)));
        let mut silent = track(vec![]);
        if delayed {
            silent = silent.with_devices(vec![Arc::new(device)]);
        }
        let b = p.add_track(silent);
        let a = p.add_track(
            Patch {
                role: Role::Return,
                ..Default::default()
            }
            .apply(&track(vec![]).with_solo(true))
            .unwrap(),
        );
        let media = p.mono(dc(0.25, 24000));
        p.add_track(
            Patch {
                sends: vec![Send {
                    target: a,
                    db: 0.,
                    tap: Tap::PreFader,
                }],
                ..Default::default()
            }
            .apply(&hard_left(track(vec![clip(media, 0, BEAT)])))
            .unwrap(),
        );
        let mut r = OfflineRenderer::new(Arc::new(p.compile_with(&factory, 97)), 97).unwrap();
        let (mut l, mut right) = ([0.; 512], [0.; 512]);
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        assert_eq!((l[511], right[511]), (0.25, 0.25));
        p.replace_track(p.track(a).with_solo(false));
        p.replace_track(p.track(b).with_solo(true));
        r.handle_mut()
            .submit_plan(Arc::new(p.compile_with(&factory, 97)))
            .unwrap();
        assert_no_alloc(|| r.render_into(&mut l, &mut right));
        // Only the stereo return's pending compensation may reach master.
        let pending = if delayed { 64 } else { 0 };
        assert!(right[..pending].iter().all(|&s| s == 0.25));
        assert!(right[pending..].iter().all(|&s| s == 0.));
        assert_eq!(l, right);
    }
}

#[test]
fn ninth_send_refusal_leaves_graph_and_output_unchanged() {
    let mut p = Proj::new();
    let mut sends = vec![];
    for index in 0..9 {
        let target = p.add_track(
            Patch {
                role: Role::Return,
                ..Default::default()
            }
            .apply(&track(vec![]))
            .unwrap(),
        );
        if index < 8 {
            sends.push(Send {
                target,
                db: -(index as f32),
                tap: Tap::PostFader,
            });
        }
    }
    let ninth = sends
        .last()
        .map(|_| p.doc.tracks().last().expect("ninth return").id())
        .expect("ninth return");
    let media = p.mono(dc(0.125, 24000));
    let source = track(vec![clip(media, 0, BEAT)]);
    let valid = Patch {
        sends,
        ..Default::default()
    };
    let source = valid.apply(&source).unwrap();
    let source_id = p.add_track(source);
    let before = render(p.compile(97), 97, 512);
    assert!(before.0.iter().any(|&x| x != 0.));

    let original = p.track(source_id);
    let mut invalid = Patch::read(&original).unwrap();
    invalid.sends.push(Send {
        target: ninth,
        db: 0.,
        tap: Tap::PostFader,
    });
    let error = invalid.apply(&original).unwrap_err();
    assert_eq!(error, "At most 8 sends per track");
    assert_eq!(Patch::read(&p.track(source_id)).unwrap(), valid);
    let after = render(p.compile(97), 97, 512);
    assert_eq!(after, before);
    eprintln!("routing_sends_ninth valid_slots=8 refusal={error:?} output_equal=1 graph_equal=1");
}

#[test]
fn pre_post_tap_change_follows_volume_automation_across_swap() {
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let target = p.add_track(
            Patch {
                role: Role::Return,
                ..Default::default()
            }
            .apply(&track(vec![]).with_solo(true))
            .unwrap(),
        );
        let media = p.add_media(vec![dc(0.5, 24000), dc(0.5, 24000)]);
        let source = track(vec![clip(media, 0, BEAT)])
            .with_volume_db(Db::new(-12.).unwrap())
            .unwrap();
        let pre = Patch {
            sends: vec![Send {
                target,
                db: 0.,
                tap: Tap::PreFader,
            }],
            volume: vec![
                Point { tick: 0, value: 0. },
                Point {
                    tick: 96,
                    value: -24.,
                },
            ],
            ..Default::default()
        };
        let source = pre.apply(&source).unwrap();
        let source_id = p.add_track(source);
        let frames = 2400;
        let split = 600;
        let (pre_reference_l, pre_reference_r) = render(p.compile(block), block, frames);
        let mut r = OfflineRenderer::new(Arc::new(p.compile(block)), block).unwrap();
        let (mut l, mut right) = (vec![0.; frames], vec![0.; frames]);
        assert_no_alloc(|| r.render_into(&mut l[..split], &mut right[..split]));

        let mut post = Patch::read(&p.track(source_id)).unwrap();
        post.sends[0].tap = Tap::PostFader;
        let replacement = post.apply(&p.track(source_id)).unwrap();
        p.replace_track(replacement);
        let replacement_plan = Arc::new(p.compile(block));
        r.handle_mut().submit_plan(replacement_plan).unwrap();
        assert_no_alloc(|| r.render_into(&mut l[split..], &mut right[split..]));

        let reference_proj = Proj {
            doc: p.doc.clone(),
            media: p.media.clone(),
        };
        let (reference_l, reference_r) = render(reference_proj.compile(block), block, frames);
        assert_eq!(l[split..], reference_l[split..]);
        assert_eq!(right[split..], reference_r[split..]);
        assert_eq!(l[..split], pre_reference_l[..split]);
        assert_eq!(right[..split], pre_reference_r[..split]);
        let pre_level = l[500];
        let pre_at_post_early = pre_reference_l[700];
        let post_early = l[700];
        let post_late = l[2300];
        let tap_ratio = post_early / pre_at_post_early;
        assert!(pre_level > 0.2 && pre_level < 0.5, "{pre_level}");
        let expected_ratio = 10f32.powf(-12. / 20.) * std::f32::consts::FRAC_1_SQRT_2;
        assert!(
            (tap_ratio - expected_ratio).abs() < 0.02,
            "post tap did not apply the -12 dB fader and centre pan under automation: ratio {tap_ratio}"
        );
        assert!(
            post_late < post_early * 0.5,
            "post tap did not continue falling: {post_early} -> {post_late}"
        );
        eprintln!(
            "routing_sends_tap_automation block={block} pre_level={pre_level} post_early={post_early} post_late={post_late} tap_ratio={tap_ratio} pre_reference_equal=1 replacement_reference_equal=1 allocation_free=1"
        );
    }
}

#[test]
fn eight_sends_align_at_master_under_allocation_guard() {
    let mut p = Proj::new();
    let device = Arc::new(builtin(BuiltinKind::GainPan));
    let factory = TestFactory::default().with(device.id(), || Box::new(LatencyProc::new(64)));
    let mut patch = Patch::default();
    for index in 0..8 {
        let mut bus = track(vec![]);
        if index == 0 {
            bus = bus.with_devices(vec![device.clone()]);
        }
        let target = p.add_track(
            Patch {
                role: Role::Return,
                ..Default::default()
            }
            .apply(&bus)
            .unwrap(),
        );
        patch.sends.push(Send {
            target,
            db: 0.,
            tap: if index < 2 {
                Tap::PreFader
            } else {
                Tap::PostFader
            },
        });
    }
    let mut x = vec![0.; 24000];
    x[0] = 0.0625;
    x[4095] = -0.03125;
    let media = p.mono(x);
    p.add_track(
        patch
            .apply(&hard_left(track(vec![clip(media, 0, BEAT)])))
            .unwrap(),
    );
    // Two stereo pre copies, six hard-left post copies and hard-left dry.
    let mut left = vec![0.; 4201];
    let mut right = left.clone();
    left[64] = 0.5625;
    right[64] = 0.125;
    left[4159] = -0.28125;
    right[4159] = -0.0625;
    let expected = (left, right);
    for block in [1, 64, 97, 256, 480, 512, 4096] {
        // common::render guards every process_block call.
        assert_eq!(
            render(p.compile_with(&factory, block), block, 4201),
            expected,
            "block {block}"
        );
    }
}

#[test]
fn solo_return_preserves_pending_pre_send_across_swap_without_dry_leak() {
    let mut p = Proj::new();
    let bus = Patch {
        role: Role::Return,
        ..Default::default()
    };
    let target = p.add_track(bus.apply(&track(vec![]).with_solo(true)).unwrap());
    let device = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default().with(device.id(), || Box::new(LatencyProc::new(64)));
    let mut patch = Patch {
        sends: vec![Send {
            target,
            db: 0.,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    };
    p.add_track(
        patch
            .apply(&track(vec![]).with_devices(vec![Arc::new(device)]))
            .unwrap(),
    );
    patch.sends[0].tap = Tap::PreFader;
    let media = p.mono(impulse(24000));
    p.add_track(
        patch
            .apply(&hard_left(track(vec![clip(media, 0, BEAT)])))
            .unwrap(),
    );
    let plan = || Arc::new(p.compile_with(&factory, 97));
    let mut r = OfflineRenderer::new(plan(), 97).unwrap();
    let (mut l, mut right) = ([0.; 150], [0.; 150]);
    assert_no_alloc(|| r.render_into(&mut l[..31], &mut right[..31]));
    r.handle_mut().submit_plan(plan()).unwrap();
    assert_no_alloc(|| r.render_into(&mut l[31..], &mut right[31..]));
    assert_eq!(nonzero(&l), [64]);
    assert_eq!(l, right);
    assert_eq!(l[64], 1.);
}
