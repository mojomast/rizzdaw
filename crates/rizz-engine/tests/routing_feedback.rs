//! B3: nested feedback rejection is atomic and valid parallel groups stay aligned.
mod common;

use common::*;
use rizz_core::{BuiltinKind, Track, TrackId};
use rizz_engine::compile;
use rizz_engine::mix::v2::{Patch, Role, Tap};
use rizz_engine::mix::validate_graph;
use std::sync::Arc;

fn bus(role: Role) -> Track {
    Patch {
        role,
        ..Patch::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

fn wire(t: Track, output: Option<TrackId>, sends: Vec<(TrackId, f32, Tap)>) -> Track {
    let role = Patch::read(&t).unwrap().role;
    Patch {
        role,
        output,
        sends: sends
            .into_iter()
            .map(|(target, db, tap)| rizz_engine::mix::v2::Send { target, db, tap })
            .collect(),
        ..Patch::default()
    }
    .apply(&t)
    .unwrap()
}

fn shape(plan: &rizz_engine::RenderPlan) -> (Vec<TrackId>, Vec<Vec<usize>>) {
    (
        plan.track_ids().collect(),
        plan.nodes().iter().map(|node| node.deps.to_vec()).collect(),
    )
}

#[test]
fn nested_control_feedback_rejection_is_atomic_and_parallel_groups_align() {
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let nested_device = Arc::new(builtin(BuiltinKind::GainPan));
        let parallel_device = Arc::new(builtin(BuiltinKind::GainPan));
        let factory = TestFactory::default()
            .with(nested_device.id(), || Box::new(LatencyProc::new(21)))
            .with(parallel_device.id(), || Box::new(LatencyProc::new(34)));

        let outer = p.add_track(bus(Role::Group));
        let mid = p.add_track(wire(bus(Role::Group), Some(outer), vec![]));
        let inner = p.add_track(wire(
            bus(Role::Group).with_devices(vec![nested_device]),
            Some(mid),
            vec![],
        ));
        let parallel = p.add_track(wire(
            bus(Role::Group).with_devices(vec![parallel_device]),
            Some(outer),
            vec![],
        ));
        let media = p.mono(impulse(24000).into_iter().map(|x| x * 0.5).collect());
        let source = hard_left(track(vec![clip(media, 0, BEAT)]));
        let source = wire(source, Some(inner), vec![(parallel, 0., Tap::PostFader)]);
        let source_id = source.id();
        p.add_track(source);
        validate_graph(&p.doc).unwrap();

        let frames = 1200;
        let plan_before = p.compile_with(&factory, block);
        let shape_before = shape(&plan_before);
        let before = render(plan_before, block, frames);
        let positions = nonzero(&before.0);
        assert_eq!(
            positions.len(),
            1,
            "parallel impulses did not align at one master frame: {positions:?}"
        );
        assert!(nonzero(&before.1).is_empty());
        let expected = 1.;
        assert!(
            (before.0[positions[0]] - expected).abs() < 1e-6,
            "aligned parallel sum {} != {expected}",
            before.0[positions[0]]
        );

        let original = p.track(source_id);
        let mut feedback = Patch::read(&original).unwrap();
        feedback.duck_from = Some(outer);
        let replacement = feedback.apply(&original).unwrap();
        let tracks = p
            .doc
            .tracks()
            .iter()
            .map(|track| {
                if track.id() == source_id {
                    Arc::new(replacement.clone())
                } else {
                    Arc::clone(track)
                }
            })
            .collect();
        let candidate = p.doc.clone().with_tracks(tracks);
        let validation = validate_graph(&candidate);
        let error = validation.as_ref().expect_err("feedback accepted").clone();
        assert!(error.contains("Routing cycle"), "{error}");
        assert!(
            compile(
                &candidate,
                &p.media,
                &factory,
                &TestPlugins::default(),
                cfg(block)
            )
            .is_err()
        );
        if validation.is_ok() {
            p.doc = candidate;
        }

        let plan_after = p.compile_with(&factory, block);
        assert_eq!(shape(&plan_after), shape_before);
        let after = render(plan_after, block, frames);
        assert_eq!(after, before);
        assert_eq!(
            Patch::read(&p.track(source_id)).unwrap(),
            Patch::read(&original).unwrap()
        );
        eprintln!(
            "routing_feedback block={block} aligned_offset={} aligned_sum={} refusal={error:?} shape_equal=1 pcm_equal=1",
            positions[0], before.0[positions[0]]
        );
    }
}
