//! Characterize existing detector key polling without proposing a production
//! contract: input observation, detector execution, invalidation and silence.

mod common;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::{BuiltinKind, DeviceId, DeviceSlot, ParamValues, Ticks, TrackId};
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use rizz_engine::{recompile, OfflineRenderer, RenderPlan};
use std::sync::Arc;

const BLOCK: usize = 97;
const LEN: usize = 2048;
const KEY: f32 = 0.8;
const MAIN: f32 = 0.5;

fn compressor(enabled: bool) -> DeviceSlot {
    builtin(BuiltinKind::Compressor)
        .with_enabled(enabled)
        .with_params(
            ParamValues::new()
                .with("threshold_db", -20.0)
                .with("ratio", 4.0)
                .with("knee_db", 0.0)
                .with("attack_ms", 10.0)
                .with("release_ms", 100.0)
                .with("makeup_db", 0.0)
                .with("mix", 100.0)
                .with("detector", 0.0)
                .with("key", 1.0),
        )
}

struct Rig {
    project: Proj,
    factory: TestFactory,
    plan: Arc<RenderPlan>,
    source: TrackId,
    device: DeviceId,
}

/// Builds a stereo external-key rig. The key pulse is right-channel only; the
/// main signal is hard-left DC. `missing` selects an unavailable plugin while
/// keeping the same resolved key edge shape.
fn rig(key_wave: Vec<f32>, tap: Tap, muted_source: bool, enabled: bool, missing: bool) -> Rig {
    let len = key_wave.len();
    let ticks = (len as i64) / 25 + 100;
    let mut project = Proj::new();
    let key_media = project.add_media(vec![vec![0.0; len], key_wave]);
    let key_track = track(vec![clip(key_media, 0, ticks)]).with_mute(muted_source);
    let source = project.add_track(key_track);

    let device_slot = if missing {
        plugin_slot("vst3:0123456789ABCDEF0123456789ABCDEF")
    } else {
        compressor(enabled)
    };
    let device = device_slot.id();
    let factory = if missing {
        TestFactory::default()
    } else {
        TestFactory::default().with(device, || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        })
    };
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device,
            source,
            tap,
        }],
        ..Default::default()
    };
    let main_media = project.add_media(vec![dc(MAIN, len), vec![0.0; len]]);
    let main = hard_left(track(vec![clip(main_media, 0, ticks)]))
        .with_devices(vec![Arc::new(device_slot)]);
    project.add_track(patch.apply(&main).unwrap());
    let plan = Arc::new(project.compile_with(&factory, BLOCK));
    Rig {
        project,
        factory,
        plan,
        source,
        device,
    }
}

fn render_guarded(renderer: &mut OfflineRenderer, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0; frames];
    let mut r = vec![0.0; frames];
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    (l, r)
}

fn meter(plan: &RenderPlan, device: DeviceId) -> Option<(TrackId, f32)> {
    plan.device_key_peak(device)
}

#[test]
fn key_input_observation_is_not_detector_execution() {
    assert!(alloc_guard::is_installed());
    for enabled in [true, false] {
        let rig = rig(dc(KEY, LEN), Tap::PreFader, true, enabled, false);
        assert_eq!(rig.plan.device_available(rig.device), Some(true));
        let mut renderer = OfflineRenderer::new(Arc::clone(&rig.plan), BLOCK).unwrap();
        let (l, r) = render_guarded(&mut renderer, 1024);
        assert!(r.iter().all(|&x| x == 0.0));
        let reading = meter(&rig.plan, rig.device);
        assert_eq!(reading.map(|(source, _)| source), Some(rig.source));
        assert!(
            reading.unwrap().1 > 0.79,
            "enabled={enabled} key input reading {:?}",
            reading
        );
        if enabled {
            assert!(
                l[1023] < 0.49,
                "enabled compressor must show direct processing evidence, got {}",
                l[1023]
            );
        } else {
            assert!(
                l.iter().all(|&x| x == MAIN),
                "bypassed compressor must pass dry audio despite nonzero key observation"
            );
        }
        eprintln!(
            "KEYPOLL execution enabled={enabled} input_peak={:.9} final_main={:.9} dry_expected={MAIN:.9}",
            reading.unwrap().1,
            l[1023]
        );
    }

    // Existing behavior for an unavailable plugin is the sharper contrast:
    // auxiliary input is still aligned and metered, while no processor exists
    // whose detector could engage. The output is exactly dry.
    let missing = rig(dc(KEY, LEN), Tap::PreFader, true, true, true);
    assert_eq!(missing.plan.device_available(missing.device), Some(false));
    let mut renderer = OfflineRenderer::new(Arc::clone(&missing.plan), BLOCK).unwrap();
    let (l, _) = render_guarded(&mut renderer, 256);
    assert!(l.iter().all(|&x| x == MAIN));
    let reading = meter(&missing.plan, missing.device).unwrap();
    assert_eq!(reading.0, missing.source);
    assert!(reading.1 > 0.79, "missing-plugin input reading {reading:?}");
    eprintln!(
        "KEYPOLL missing_plugin input_peak={:.9} output_peak={:.9} available={:?}",
        reading.1,
        l.iter().fold(0.0f32, |a, x| a.max(x.abs())),
        missing.plan.device_available(missing.device)
    );
}

#[test]
fn numeric_zero_conflates_silence_exclusion_and_no_route_is_distinct() {
    assert!(alloc_guard::is_installed());
    let pulse = {
        let mut wave = vec![0.0; LEN];
        wave[17] = KEY;
        wave
    };
    let silent_pre = rig(vec![0.0; LEN], Tap::PreFader, false, true, false);
    let excluded_post = rig(pulse.clone(), Tap::PostFader, true, true, false);
    let audible_post = rig(pulse, Tap::PostFader, false, true, false);

    for rig in [&silent_pre, &excluded_post, &audible_post] {
        let mut renderer = OfflineRenderer::new(Arc::clone(&rig.plan), BLOCK).unwrap();
        let _ = render_guarded(&mut renderer, 128);
    }
    let silent = meter(&silent_pre.plan, silent_pre.device).unwrap();
    let excluded = meter(&excluded_post.plan, excluded_post.device).unwrap();
    let audible = meter(&audible_post.plan, audible_post.device).unwrap();

    assert_eq!(silent.0, silent_pre.source);
    assert_eq!(excluded.0, excluded_post.source);
    assert_eq!(silent.1.to_bits(), 0.0f32.to_bits());
    assert_eq!(excluded.1.to_bits(), silent.1.to_bits());
    assert!(
        audible.1 > 0.5,
        "unmuted Post key pulse must be observed: {audible:?}"
    );
    assert_ne!(
        silent.0, excluded.0,
        "source identity is the only public distinction in this fixture"
    );
    eprintln!(
        "KEYPOLL zero_states silent={:.9} excluded_post={:.9} audible_post={:.9} no_route=None",
        silent.1, excluded.1, audible.1
    );

    // Without a resolved key edge there is no object to poll at all. This is
    // distinguishable from routed numeric silence only by `None` versus `Some`.
    let len = LEN;
    let ticks = (len as i64) / 25 + 100;
    let mut project = Proj::new();
    let main_media = project.add_media(vec![dc(MAIN, len), vec![0.0; len]]);
    let device = compressor(true);
    let device_id = device.id();
    project.add_track(
        hard_left(track(vec![clip(main_media, 0, ticks)])).with_devices(vec![Arc::new(device)]),
    );
    let plan = project.compile_with(&TestFactory::default(), BLOCK);
    assert_eq!(plan.device_key_peak(device_id), None);
}

#[test]
fn replacement_and_seek_are_invalidation_boundaries_not_meter_tail_transfer() {
    assert!(alloc_guard::is_installed());
    let mut pulse = vec![0.0; LEN];
    pulse[17] = KEY;
    let rig = rig(pulse, Tap::PreFader, true, true, false);
    let first = Arc::clone(&rig.plan);
    let first_generation = first.generation();
    let mut renderer = OfflineRenderer::new(Arc::clone(&first), BLOCK).unwrap();
    let _ = render_guarded(&mut renderer, 512);
    let stale_peak = meter(&first, rig.device).unwrap().1;
    assert!(stale_peak > 0.5, "first plan should hold a release tail");

    // Ordinary callbacks advance the transport but do not advance the command
    // revision. Thus that revision is a transport epoch, not a callback serial.
    let revision_before = renderer.engine_mut().transport_revision();
    let position_before = renderer.engine_mut().position_samples();
    let _ = render_guarded(&mut renderer, 64);
    assert_eq!(renderer.engine_mut().transport_revision(), revision_before);
    assert_eq!(
        renderer.engine_mut().position_samples(),
        position_before + 64
    );

    let second = Arc::new(
        recompile(
            &rig.project.doc,
            &rig.project.media,
            &rig.factory,
            &TestPlugins::default(),
            cfg(BLOCK),
            &first,
        )
        .unwrap(),
    );
    assert_ne!(second.generation(), first_generation);
    renderer
        .handle_mut()
        .submit_plan(Arc::clone(&second))
        .unwrap();
    let _ = render_guarded(&mut renderer, 64);
    assert_eq!(
        renderer.handle_mut().installed_generation(),
        Some(second.generation())
    );
    assert_eq!(meter(&second, rig.device), Some((rig.source, 0.0)));
    let retained_stale = meter(&first, rig.device).unwrap().1;
    assert!(
        retained_stale > 0.5,
        "the retired plan retains a numerically stale reading with no embedded freshness proof"
    );
    eprintln!(
        "KEYPOLL replacement first_gen={first_generation} second_gen={} retained_stale={retained_stale:.9} replacement_reading={:.9} transport_revision_unchanged_over_callback={revision_before}",
        second.generation(),
        meter(&second, rig.device).unwrap().1
    );

    // A seek resets the current plan's meter at the callback boundary. The
    // command revision changes only when the callback drains the command.
    let revision_before_seek = renderer.engine_mut().transport_revision();
    renderer
        .handle_mut()
        .transport(TransportCmd::Seek(Ticks(0)))
        .unwrap();
    assert_eq!(
        renderer.engine_mut().transport_revision(),
        revision_before_seek,
        "queueing alone must not be mistaken for completed transport application"
    );
    let _ = render_guarded(&mut renderer, 1);
    assert_ne!(
        renderer.engine_mut().transport_revision(),
        revision_before_seek
    );
    assert_eq!(meter(&second, rig.device), Some((rig.source, 0.0)));
    eprintln!(
        "KEYPOLL seek revision_before={revision_before_seek} revision_after={} reset_reading={:.9} position={}",
        renderer.engine_mut().transport_revision(),
        meter(&second, rig.device).unwrap().1,
        renderer.engine_mut().position_samples()
    );
}

#[test]
fn nonfinite_key_input_is_scrubbed_to_zero_in_the_existing_peak_reading() {
    assert!(alloc_guard::is_installed());
    let mut wave = vec![0.0; LEN];
    wave[0] = f32::NAN;
    wave[1] = f32::INFINITY;
    wave[2] = f32::NEG_INFINITY;
    let raw_nonfinite = wave.iter().filter(|x| !x.is_finite()).count();
    assert_eq!(raw_nonfinite, 3);

    // Keep the device bypassed so this test isolates input metering rather
    // than making any claim about processor behavior on nonfinite keys.
    let rig = rig(wave, Tap::PreFader, true, false, false);
    let mut renderer = OfflineRenderer::new(Arc::clone(&rig.plan), BLOCK).unwrap();
    let (l, _) = render_guarded(&mut renderer, 16);
    assert!(l.iter().all(|&x| x == MAIN));
    assert_eq!(meter(&rig.plan, rig.device), Some((rig.source, 0.0)));
    eprintln!(
        "KEYPOLL nonfinite raw_count={raw_nonfinite} meter_peak={:.9} main_first={:.9}",
        meter(&rig.plan, rig.device).unwrap().1,
        l[0]
    );
}

#[test]
fn negative_controls_comparator_and_allocation_guard_are_sensitive() {
    assert!(alloc_guard::is_installed());
    let ((), calls) = alloc_guard::count_allocations(|| {
        let deliberate = vec![1u8; 128];
        std::hint::black_box(deliberate);
    });
    assert!(calls >= 2, "allocation plus deallocation must be counted");
    let panicked = std::panic::catch_unwind(|| {
        alloc_guard::assert_no_alloc(|| {
            let deliberate = vec![1u8; 128];
            std::hint::black_box(deliberate);
        });
    })
    .is_err();
    assert!(
        panicked,
        "assert_no_alloc must reject the deliberate allocation"
    );

    let reading = (TrackId::new(), 0.0);
    let mut corrupted = reading;
    corrupted.1 = 1e-4;
    assert_ne!(reading, corrupted);
    assert!(
        corrupted.1 - reading.1 == 1e-4,
        "single numeric perturbation must remain visible"
    );
    eprintln!(
        "KEYPOLL negative alloc_calls={calls} assert_no_alloc_rejected={} perturbation={:.9}",
        usize::from(panicked),
        corrupted.1 - reading.1
    );
}
