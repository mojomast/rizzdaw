//! Supplemental #118 compressor controls through the real engine and guarded DSP path.
//!
//! Test-only evidence: source assignment versus external mode, Pre/Post tap
//! behavior for a muted key, external key high-pass filtering, and sensitivity
//! of the allocation guard used by the numerical measurements. No production
//! behavior is changed or asserted defective here.

mod common;

use common::*;
use rizz_core::processor::ParamBlock;
use rizz_core::{BuiltinKind, ParamValues, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;

const BLOCK: usize = 64;
const MAIN: f32 = 0.5;
const KEY: f32 = 0.8;
const THRESHOLD_DB: f32 = -20.0;
const RATIO: f32 = 4.0;
const ATTACK_MS: f32 = 10.0;
const RELEASE_MS: f32 = 100.0;
const FRAMES: usize = 4800;

fn compressor_params(external: bool) -> ParamBlock {
    let params = ParamBlock::from_descs(rizz_dsp::compressor_params());
    params.set(0, THRESHOLD_DB);
    params.set(1, RATIO);
    params.set(2, 0.0);
    params.set(3, ATTACK_MS);
    params.set(4, RELEASE_MS);
    params.set(5, 0.0);
    params.set(6, 100.0);
    params.set(7, 0.0);
    params.set(8, if external { 1.0 } else { 0.0 });
    params
}

fn compressor_device_with_key(external: bool) -> rizz_core::DeviceSlot {
    builtin(BuiltinKind::Compressor).with_params(
        ParamValues::new()
            .with("threshold_db", THRESHOLD_DB)
            .with("ratio", RATIO)
            .with("knee_db", 0.0)
            .with("attack_ms", ATTACK_MS)
            .with("release_ms", RELEASE_MS)
            .with("makeup_db", 0.0)
            .with("mix", 100.0)
            .with("detector", 0.0)
            .with("key", if external { 1.0 } else { 0.0 }),
    )
}

fn direct_external_measure(guarded: bool) -> Vec<f32> {
    let mut compressor = rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap();
    compressor.set_sample_rate(SR, 512);
    let params = compressor_params(true);
    let mut l = vec![MAIN; FRAMES];
    let mut r = vec![MAIN; FRAMES];
    let key = vec![KEY; FRAMES];
    if guarded {
        assert_no_alloc(|| {
            compressor.process_with_key(&mut l, &mut r, FRAMES, &params, Some((&key, &key)));
        });
    } else {
        compressor.process_with_key(&mut l, &mut r, FRAMES, &params, Some((&key, &key)));
    }
    l
}

#[test]
fn allocation_guard_control_is_sensitive_and_does_not_change_processing() {
    assert!(alloc_guard::is_installed());
    let ((), allocations) = alloc_guard::count_allocations(|| {
        let deliberate = std::hint::black_box(vec![0u8; 16]);
        drop(deliberate);
    });
    assert!(
        allocations >= 2,
        "guard sensitivity control counted only {allocations} allocator calls"
    );

    let plain = direct_external_measure(false);
    let guarded = direct_external_measure(true);
    assert_eq!(
        guarded, plain,
        "guard wrapper changed the compressor measurement"
    );
    assert!(
        guarded[FRAMES - 1] < MAIN * 0.35,
        "positive control did not compress: final {} main {}",
        guarded[FRAMES - 1],
        MAIN
    );
    eprintln!(
        "compressor_engine_guard_control allocations={allocations} final={} equality=bit_exact",
        guarded[FRAMES - 1]
    );
}

fn render_key_case_mode(
    tap: Option<Tap>,
    frames: usize,
    external: bool,
) -> (Vec<f32>, Vec<f32>, Option<(TrackId, f32)>) {
    let mut p = Proj::new();
    let key_media = p.mono(dc(KEY, 24_000));
    let key_track = p.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));
    let main_media = p.mono(dc(MAIN, 24_000));
    let device = Arc::new(compressor_device_with_key(external));
    let device_id = device.id();
    let main =
        hard_left(track(vec![clip(main_media, 0, BEAT)])).with_devices(vec![Arc::clone(&device)]);
    let patch = match tap {
        Some(tap) => Patch {
            device_keys: vec![DeviceKey {
                device: device_id,
                source: key_track,
                tap,
            }],
            ..Default::default()
        },
        None => Patch::default(),
    };
    p.add_track(patch.apply(&main).unwrap());
    let factory = TestFactory::default().with(device_id, || {
        rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
    });
    let plan = Arc::new(p.compile_with(&factory, BLOCK));
    let mut renderer = OfflineRenderer::new(Arc::clone(&plan), BLOCK).unwrap();
    let mut l = vec![0.0; frames];
    let mut r = vec![0.0; frames];
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    let peak = plan.device_key_peak(device_id);
    if tap.is_some() {
        assert_eq!(
            peak.map(|(source, _)| source),
            Some(key_track),
            "device key meter source does not match the assigned key track"
        );
    }
    (l, r, peak)
}

fn render_key_case(
    tap: Option<Tap>,
    frames: usize,
) -> (Vec<f32>, Vec<f32>, Option<(TrackId, f32)>) {
    render_key_case_mode(tap, frames, true)
}

#[test]
fn internal_key_selection_ignores_the_route_while_its_meter_still_observes() {
    let (internal_l, internal_r, internal_peak) =
        render_key_case_mode(Some(Tap::PreFader), FRAMES, false);
    let (unrouted_l, unrouted_r, unrouted_peak) = render_key_case_mode(None, FRAMES, false);
    let (external_l, _, _) = render_key_case_mode(Some(Tap::PreFader), FRAMES, true);

    assert_eq!(
        internal_l, unrouted_l,
        "internal detector output changed when an external route was present"
    );
    assert_eq!(internal_r, unrouted_r);
    assert!(
        internal_peak.is_some_and(|(_, peak)| peak > KEY * 0.99),
        "internal mode did not observe the routed key meter: {internal_peak:?}"
    );
    assert_eq!(unrouted_peak, None);
    let final_internal = internal_l[FRAMES - 1];
    let final_external = external_l[FRAMES - 1];
    assert!(
        final_external < final_internal,
        "external positive control did not compress more deeply than internal: external {final_external}, internal {final_internal}"
    );
    eprintln!(
        "compressor_engine_internal_key internal={final_internal} external={final_external} internal_peak={internal_peak:?} unrouted_peak={unrouted_peak:?}"
    );
}

#[test]
fn enabled_external_pre_key_compresses_while_muted_post_key_is_silent() {
    let (pre_l, pre_r, pre_peak) = render_key_case(Some(Tap::PreFader), FRAMES);
    let (post_l, post_r, post_peak) = render_key_case(Some(Tap::PostFader), FRAMES);
    let (unrouted_l, unrouted_r, unrouted_peak) = render_key_case(None, FRAMES);

    assert!(pre_r.iter().all(|&x| x == 0.0));
    assert!(post_r.iter().all(|&x| x == 0.0));
    assert!(unrouted_r.iter().all(|&x| x == 0.0));
    assert!(
        pre_peak.is_some_and(|(_, peak)| peak >= 0.0),
        "enabled Pre key did not publish a source meter"
    );
    assert!(
        post_peak.is_some_and(|(_, peak)| peak >= 0.0),
        "enabled Post key did not publish a source meter"
    );
    assert!(
        unrouted_peak.is_none(),
        "unrouted external key published a meter"
    );

    let final_pre = pre_l[FRAMES - 1];
    let final_post = post_l[FRAMES - 1];
    let final_unrouted = unrouted_l[FRAMES - 1];
    assert!(
        final_pre < MAIN * 0.25,
        "Pre key did not deeply compress: {final_pre}"
    );
    assert_eq!(
        final_post, MAIN,
        "muted Post key was not silent at the detector"
    );
    assert!(
        final_unrouted < MAIN && final_unrouted > final_pre,
        "unrouted external fallback should use the smaller main signal: {final_unrouted} vs {final_pre}"
    );
    assert!(
        final_post > final_unrouted,
        "external source assignment is indistinct from fallback: post {final_post}, unrouted {final_unrouted}"
    );
    eprintln!(
        "compressor_engine_source_control pre={final_pre} post={final_post} unrouted={final_unrouted} pre_peak={pre_peak:?} post_peak={post_peak:?} unrouted_peak={unrouted_peak:?}"
    );
}

#[test]
fn key_high_pass_filter_suppresses_low_frequency_external_detector() {
    let key_10hz: Vec<f32> = (0..FRAMES)
        .map(|i| KEY * (std::f32::consts::TAU * 10.0 * i as f32 / SR as f32).sin())
        .collect();
    let render = |hp_enabled: bool| {
        let mut compressor = rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap();
        compressor.set_sample_rate(SR, 512);
        let params = compressor_params(true);
        params.set(9, if hp_enabled { 1.0 } else { 0.0 });
        params.set(10, 500.0);
        let mut l = vec![MAIN; FRAMES];
        let mut r = vec![MAIN; FRAMES];
        assert_no_alloc(|| {
            compressor.process_with_key(
                &mut l,
                &mut r,
                FRAMES,
                &params,
                Some((&key_10hz, &key_10hz)),
            );
        });
        l
    };

    let unfiltered = render(false);
    let filtered = render(true);
    let final_unfiltered = unfiltered[FRAMES - 1];
    let final_filtered = filtered[FRAMES - 1];
    assert!(
        final_unfiltered < MAIN * 0.45,
        "unfiltered 10 Hz key did not trigger compression: {final_unfiltered}"
    );
    assert!(
        final_filtered > final_unfiltered * 1.5,
        "500 Hz key high-pass did not suppress the 10 Hz detector: filtered {final_filtered}, unfiltered {final_unfiltered}"
    );
    eprintln!(
        "compressor_engine_key_hp unfiltered={final_unfiltered} filtered={final_filtered} ratio={}",
        final_filtered / final_unfiltered
    );
}
