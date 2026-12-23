//! B3: insert detector timing on the guarded offline callback.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, ParamValues, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::automation::{Lane, Lanes, Parameter, Point, Shape};
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

const BLOCKS: [usize; 5] = [64, 256, 480, 512, 4096];

// No smoothing: encode the simultaneous main, detector and automation
// target as a product. Missing dispatch produces silence, never a pass.
struct Probe;
impl Processor for Probe {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        rizz_dsp::compressor_params()
    }
    fn reset(&mut self) {}
    fn set_sample_rate(&mut self, _: u32, _: usize) {}
    fn process(&mut self, l: &mut [f32], _: &mut [f32], n: usize, _: &ParamBlock) {
        l[..n].fill(0.);
    }
    fn process_with_key(
        &mut self,
        l: &mut [f32],
        _: &mut [f32],
        n: usize,
        p: &ParamBlock,
        key: Option<(&[f32], &[f32])>,
    ) {
        let Some((kl, kr)) = key else {
            l[..n].fill(0.);
            return;
        };
        let scale = -p.get(0) / 32.;
        for (sample, (a, b)) in l.iter_mut().take(n).zip(kl.iter().zip(kr)) {
            *sample *= (a - b) * scale;
        }
    }
}

#[derive(Default)]
struct KeyProbeStats {
    frames: AtomicUsize,
    nonzero: AtomicUsize,
    missing: AtomicUsize,
    peak_bits: AtomicU32,
}

impl KeyProbeStats {
    fn clear(&self) {
        self.frames.store(0, Ordering::Relaxed);
        self.nonzero.store(0, Ordering::Relaxed);
        self.missing.store(0, Ordering::Relaxed);
        self.peak_bits.store(0, Ordering::Relaxed);
    }

    fn peak(&self) -> f32 {
        f32::from_bits(self.peak_bits.load(Ordering::Relaxed))
    }
}

// Test-only detector-input tap. It observes the exact key buffers delivered
// to this insert with atomics and leaves the program audio untouched.
struct KeyProbe {
    stats: Arc<KeyProbeStats>,
}

impl Processor for KeyProbe {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn reset(&mut self) {}
    fn set_sample_rate(&mut self, _: u32, _: usize) {}
    fn process(&mut self, _: &mut [f32], _: &mut [f32], _: usize, _: &ParamBlock) {}
    fn process_with_key(
        &mut self,
        _: &mut [f32],
        _: &mut [f32],
        n: usize,
        _: &ParamBlock,
        key: Option<(&[f32], &[f32])>,
    ) {
        self.stats.frames.fetch_add(n, Ordering::Relaxed);
        let Some((kl, kr)) = key else {
            self.stats.missing.fetch_add(n, Ordering::Relaxed);
            return;
        };
        let mut nonzero = 0;
        let mut peak = 0f32;
        for i in 0..n {
            let level = kl
                .get(i)
                .copied()
                .unwrap_or_default()
                .abs()
                .max(kr.get(i).copied().unwrap_or_default().abs());
            nonzero += usize::from(level != 0.);
            peak = peak.max(level);
        }
        self.stats.nonzero.fetch_add(nonzero, Ordering::Relaxed);
        self.stats
            .peak_bits
            .fetch_max(peak.to_bits(), Ordering::Relaxed);
    }
}

#[test]
fn detector_seek_drops_stale_input_and_gain_release() {
    let block = 97;
    let onset = 6000;
    let key_end = 12000;
    let mut trigger = dc(0., 24000);
    trigger[onset..key_end].fill(1.);
    let mut p = Proj::new();
    let key = audio(&mut p, dc(0., 24000), trigger);
    let source = p.add_track(key.with_mute(true));
    let probe = Arc::new(builtin(BuiltinKind::Compressor));
    let gate = Arc::new(builtin(BuiltinKind::Gate).with_params(ParamValues::new().with("key", 1.)));
    let main = hard_left(audio(&mut p, dc(0.25, 24000), dc(0., 24000)))
        .with_devices(vec![probe.clone(), gate.clone()]);
    let patch = Patch {
        device_keys: vec![
            DeviceKey {
                device: probe.id(),
                source,
                tap: Tap::PreFader,
            },
            DeviceKey {
                device: gate.id(),
                source,
                tap: Tap::PreFader,
            },
        ],
        ..Default::default()
    };
    p.add_track(patch.apply(&main).unwrap());

    let subject_stats = Arc::new(KeyProbeStats::default());
    let reference_stats = Arc::new(KeyProbeStats::default());
    let make_factory = |stats: &Arc<KeyProbeStats>| {
        let probe_stats = Arc::clone(stats);
        TestFactory::default()
            .with(probe.id(), move || {
                Box::new(KeyProbe {
                    stats: Arc::clone(&probe_stats),
                })
            })
            .with(gate.id(), rizz_dsp::gate::create)
    };
    let subject_factory = make_factory(&subject_stats);
    let reference_factory = make_factory(&reference_stats);
    let plan = |factory: &TestFactory| Arc::new(p.compile_with(factory, block));

    let mut subject = OfflineRenderer::new(plan(&subject_factory), block).unwrap();
    let mut l = vec![0.; 12500];
    let mut r = l.clone();
    assert_no_alloc(|| subject.render_into(&mut l, &mut r));
    assert_eq!(
        subject_stats.nonzero.load(Ordering::Relaxed),
        key_end - onset
    );
    assert_eq!(subject_stats.missing.load(Ordering::Relaxed), 0);
    assert_eq!(subject_stats.peak(), 1.);

    for (target, frames, expect_nonzero) in [(13000usize, 1000usize, 0usize), (5000, 2000, 1000)] {
        subject_stats.clear();
        reference_stats.clear();
        subject.start_at(target as i64);
        let mut sought_l = vec![0.; frames];
        let mut sought_r = sought_l.clone();
        assert_no_alloc(|| subject.render_into(&mut sought_l, &mut sought_r));

        let mut reference = OfflineRenderer::new(plan(&reference_factory), block).unwrap();
        reference.start_at(target as i64);
        let mut reference_l = vec![0.; frames];
        let mut reference_r = reference_l.clone();
        assert_no_alloc(|| reference.render_into(&mut reference_l, &mut reference_r));

        same(&sought_l, &reference_l);
        same(&sought_r, &reference_r);
        assert_eq!(subject_stats.frames.load(Ordering::Relaxed), frames);
        assert_eq!(
            subject_stats.nonzero.load(Ordering::Relaxed),
            expect_nonzero
        );
        assert_eq!(subject_stats.missing.load(Ordering::Relaxed), 0);
        assert_eq!(
            reference_stats.nonzero.load(Ordering::Relaxed),
            expect_nonzero
        );
        assert_eq!(
            subject_stats.peak(),
            if expect_nonzero == 0 { 0. } else { 1. }
        );
        let silent_prefix = if target < onset {
            (onset - target).min(frames)
        } else {
            frames
        };
        let prefix_peak = sought_l[..silent_prefix]
            .iter()
            .fold(0f32, |a, x| a.max(x.abs()));
        assert!(
            prefix_peak < 0.0001,
            "stale gain release at target {target}: {prefix_peak}"
        );
        eprintln!(
            "detector_seek target={target} frames={frames} nonzero_key_frames={} peak={} prefix_peak={prefix_peak} reference_equal=1",
            subject_stats.nonzero.load(Ordering::Relaxed),
            subject_stats.peak(),
        );
    }
}

#[test]
fn stepped_external_key_measures_hold_hysteresis_attack_and_release() {
    let block = 97;
    let onset = 3000;
    let medium_end = 4000;
    let retrigger = 8000;
    let frames = 11000;
    let mut trigger = dc(0., 24000);
    trigger[onset..3500].fill(0.2);
    trigger[3500..medium_end].fill(0.07);
    trigger[retrigger..9000].fill(0.07);

    let mut external_out = None;
    for mode in ["external", "internal", "bypass"] {
        let mut p = Proj::new();
        let key = audio(&mut p, dc(0., 24000), trigger.clone());
        let source = p.add_track(key.with_mute(true));
        let gate = Arc::new(
            builtin(BuiltinKind::Gate).with_params(
                ParamValues::new()
                    .with("threshold_db", -20.)
                    .with("attack_ms", 10.)
                    .with("hold_ms", 20.)
                    .with("release_ms", 5.)
                    .with("range_db", 80.)
                    .with("hysteresis_db", 6.)
                    .with("key", if mode == "internal" { 0. } else { 1. }),
            ),
        );
        let enabled = mode != "bypass";
        let main = hard_left(audio(&mut p, dc(0.25, 24000), dc(0., 24000)))
            .with_devices(vec![Arc::new((*gate).clone().with_enabled(enabled))]);
        if mode == "internal" {
            p.add_track(main);
        } else {
            let patch = Patch {
                device_keys: vec![DeviceKey {
                    device: gate.id(),
                    source,
                    tap: Tap::PreFader,
                }],
                ..Default::default()
            };
            p.add_track(patch.apply(&main).unwrap());
        }
        let factory = TestFactory::default().with(gate.id(), rizz_dsp::gate::create);
        let (l, r) = render(p.compile_with(&factory, block), block, frames);
        assert!(r.iter().all(|x| *x == 0.));
        if mode == "external" {
            external_out = Some(l);
        } else if mode == "internal" {
            assert!(
                l[onset - 1] > 0.2,
                "internal detector must follow the program signal: {}",
                l[onset - 1]
            );
        } else {
            assert!(l.iter().all(|&x| x == 0.25), "bypass must remain dry");
        }
    }

    let l = external_out.unwrap();
    let gain: Vec<f32> = l.iter().map(|x| x / 0.25).collect();
    let first_above = |threshold, start| {
        gain[start..]
            .iter()
            .position(|x| *x > threshold)
            .map(|i| start + i)
    };
    let attack_half = first_above(0.5, onset).unwrap() - onset;
    let release_half = gain[medium_end..].iter().position(|x| *x < 0.5).unwrap();
    let hold_gain = gain[medium_end + 500];
    let post_release_gain = gain[6000];
    let pre_retrigger_gain = gain[retrigger - 1];
    let retrigger_peak = gain[retrigger..9000].iter().fold(0f32, |a, x| a.max(*x));
    eprintln!(
        "detector_step attack_half_frames={attack_half} hold_gain_at_plus500={hold_gain} release_half_after_silence_frames={release_half} post_release_gain_6000={post_release_gain} pre_retrigger_gain={pre_retrigger_gain} hysteresis_retrigger_peak={retrigger_peak}"
    );
    assert!(
        (250..=450).contains(&attack_half),
        "10 ms attack half-time outside expected envelope: {attack_half}"
    );
    assert!(
        hold_gain > 0.8,
        "20 ms hold did not keep the open gain: {hold_gain}"
    );
    assert!(
        (1000..=1250).contains(&release_half),
        "hold + 5 ms release half-time outside expected envelope: {release_half}"
    );
    assert!(
        post_release_gain < 0.02,
        "release did not substantially decay: {post_release_gain}"
    );
    assert!(
        pre_retrigger_gain < 0.0002,
        "release tail did not reach the gate floor: {pre_retrigger_gain}"
    );
    assert!(
        retrigger_peak < 0.0002,
        "hysteresis band reopened a closed gate: {retrigger_peak}"
    );
}

#[test]
fn align_both_directions_before_automation_and_keep_pending_audio_on_swap() {
    let signal: Vec<_> = (0..24000).map(|i| (1 + i % 31) as f32 / 64.).collect();
    let trigger: Vec<_> = (0..24000).map(|i| (1 + i % 127) as f32 / 256.).collect();
    let mut expected = vec![0.; 4317];
    // At 120 BPM one tick is 25 samples. The target changes at tick 5,
    // after both streams have travelled 64 frames to the insert.
    for (i, x) in expected[64..].iter_mut().enumerate() {
        *x = signal[i] * (0.25 + trigger[i]) * if i < 125 { 0.5 } else { 1. };
    }
    for delay_key in [false, true] {
        let mut p = Proj::new();
        let delay = Arc::new(builtin(BuiltinKind::GainPan));
        let effect = Arc::new(
            builtin(BuiltinKind::Compressor).with_params(ParamValues::new().with("key", 1.)),
        );
        let factory = TestFactory::default()
            .with(delay.id(), || Box::new(LatencyProc::new(64)))
            .with(effect.id(), || Box::new(Probe));
        let mut key = audio(
            &mut p,
            dc(0.25, 24000),
            trigger.iter().map(|x| -x).collect(),
        )
        .with_mute(true);
        let mut chain = vec![];
        if delay_key {
            key = key.with_devices(vec![delay]);
        } else {
            chain.push(delay);
        }
        chain.push(effect.clone());
        let source = p.add_track(key);
        let patch = Patch {
            device_keys: vec![DeviceKey {
                device: effect.id(),
                source,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        };
        let main = hard_left(audio(&mut p, signal.clone(), dc(0., 24000))).with_devices(chain);
        let mut lanes = Lanes::default();
        lanes.lanes.push(Lane {
            device: effect.id(),
            parameter: Parameter::Builtin {
                kind: BuiltinKind::Compressor,
                key: "threshold_db".into(),
            },
            points: vec![
                Point {
                    tick: 0,
                    value: -16.,
                    shape: Shape::Step,
                },
                Point {
                    tick: 5,
                    value: -32.,
                    shape: Shape::Step,
                },
            ],
        });
        let extra = lanes.apply(&main).unwrap();
        p.add_track(patch.apply(&main.with_passthrough(extra)).unwrap());
        for block in BLOCKS {
            let plan = || Arc::new(p.compile_with(&factory, block));
            let mut renderer = OfflineRenderer::new(plan(), block).unwrap();
            let mut l = vec![0.; expected.len()];
            let mut r = l.clone();
            // Swap with both delay lines partially filled.
            assert_no_alloc(|| renderer.render_into(&mut l[..31], &mut r[..31]));
            renderer.handle_mut().submit_plan(plan()).unwrap();
            assert_no_alloc(|| renderer.render_into(&mut l[31..], &mut r[31..]));
            same(&l, &expected);
            assert!(r.iter().all(|x| *x == 0.));
        }
    }
}

fn audio(p: &mut Proj, l: Vec<f32>, r: Vec<f32>) -> Track {
    let media = p.add_media(vec![l, r]);
    track(vec![clip(media, 0, BEAT)])
}

#[test]
fn muted_and_solo_excluded_pre_keys_drive_real_devices_without_bleed() {
    for kind in [BuiltinKind::Compressor, BuiltinKind::Gate] {
        for muted in [true, false] {
            let mut p = Proj::new();
            let mut trigger = dc(-0.5011872, 24000);
            trigger[..1200].fill(0.);
            let key = audio(&mut p, dc(0., 24000), trigger);
            let source = p.add_track(key.with_mute(muted));
            let effect = builtin(kind).with_params(
                ParamValues::new()
                    .with("key", 1.)
                    .with("threshold_db", -20.),
            );
            let factory = TestFactory::default()
                .with(effect.id(), move || rizz_dsp::create_builtin(kind).unwrap());
            let patch = Patch {
                device_keys: vec![DeviceKey {
                    device: effect.id(),
                    source,
                    tap: Tap::PreFader,
                }],
                ..Default::default()
            };
            let main = hard_left(audio(&mut p, dc(0.04, 24000), dc(0., 24000)))
                .with_solo(!muted)
                .with_devices(vec![Arc::new(effect)]);
            p.add_track(patch.apply(&main).unwrap());
            let plan = |block| Arc::new(p.compile_with(&factory, block));
            let (reference, right) = render(p.compile_with(&factory, 64), 64, 7200);
            assert!(right.iter().all(|x| *x == 0.));
            if kind == BuiltinKind::Compressor {
                assert!(reference[..1200].iter().all(|&x| x == 0.04));
                assert!((20. * (reference[7199] / 0.04).log10() + 10.5).abs() < 0.5);
            } else {
                assert!(reference[..1200].iter().all(|&x| x < 0.00001));
                assert!((reference[7199] - 0.04).abs() < 1e-6);
            }
            for block in BLOCKS {
                // Recompile during the attack; losing the envelope changes the tail.
                let mut renderer = OfflineRenderer::new(plan(block), block).unwrap();
                let (mut l, mut r) = (vec![0.; 7200], vec![0.; 7200]);
                assert_no_alloc(|| renderer.render_into(&mut l[..1311], &mut r[..1311]));
                renderer.handle_mut().submit_plan(plan(block)).unwrap();
                assert_no_alloc(|| renderer.render_into(&mut l[1311..], &mut r[1311..]));
                same(&l, &reference);
                same(&r, &right);
            }
        }
    }
}

fn same(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.to_bits(), y.to_bits(), "frame {i}: {x} vs {y}");
    }
}

#[test]
fn binding_an_internal_detector_preserves_audible_v1_audio() {
    for kind in [
        BuiltinKind::Compressor,
        BuiltinKind::Gate,
        BuiltinKind::Squash,
    ] {
        let mut p = Proj::new();
        let key = audio(&mut p, dc(0., 24000), dc(0.8, 24000));
        let source = p.add_track(key.with_mute(true));
        let device = builtin(kind);
        let factory = TestFactory::default()
            .with(device.id(), move || rizz_dsp::create_builtin(kind).unwrap());
        let mut signal = dc(0.4, 24000);
        signal[..211].fill(0.001);
        let t = hard_left(audio(&mut p, signal, dc(0., 24000)))
            .with_devices(vec![Arc::new(device.clone())]);
        let legacy = rizz_engine::mix::Patch {
            send_db: -9.,
            ..Default::default()
        };
        p.add_track(legacy.apply(&t).unwrap());
        let reference = render(p.compile_with(&factory, 256), 256, 5000);
        assert!(reference.0[4999] > 0.1);
        let mut patch = Patch::from(legacy);
        patch.device_keys.push(DeviceKey {
            device: device.id(),
            source,
            tap: Tap::PreFader,
        });
        p.replace_track(patch.apply(&t).unwrap());
        for block in BLOCKS {
            let (l, r) = render(p.compile_with(&factory, block), block, 5000);
            same(&l, &reference.0);
            same(&r, &reference.1);
        }
    }
}

#[test]
fn squash_external_key_reaches_the_low_detector_without_mixing_the_trigger() {
    let mut p = Proj::new();
    let key = audio(&mut p, dc(0., 24000), dc(1., 24000));
    let source = p.add_track(key.with_mute(true));
    let device = builtin(BuiltinKind::Squash)
        .with_params(ParamValues::new().with("depth", 100.).with("key", 1.));
    let id = device.id();
    let main = hard_left(audio(&mut p, dc(0.1, 24000), dc(0., 24000)))
        .with_devices(vec![Arc::new(device)]);
    let factory = rizz_engine::DspProcessorFactory::new();
    for tap in [Tap::PreFader, Tap::PostFader] {
        let patch = Patch {
            device_keys: vec![DeviceKey {
                device: id,
                source,
                tap,
            }],
            ..Default::default()
        };
        let target = patch.apply(&main).unwrap();
        if tap == Tap::PreFader {
            p.add_track(target);
        } else {
            p.replace_track(target);
        }
        for block in BLOCKS {
            let plan = Arc::new(
                rizz_engine::compile(
                    &p.doc,
                    &p.media,
                    &factory,
                    &rizz_engine::NoPlugins,
                    cfg(block),
                )
                .unwrap(),
            );
            assert_eq!(plan.device_available(id), Some(true));
            let mut offline = OfflineRenderer::new(plan.clone(), block).unwrap();
            let (mut l, mut r) = (vec![0.; 8192], vec![0.; 8192]);
            assert_no_alloc(|| offline.render_into(&mut l, &mut r));
            let pre = tap == Tap::PreFader;
            assert_eq!(
                plan.device_key_peak(id),
                Some((source, if pre { 1. } else { 0. }))
            );
            assert!(r.iter().all(|x| *x == 0.));
            let gain_db = 20. * (l[8191] / 0.1).log10();
            if pre {
                assert!((gain_db + 18.).abs() < 0.1, "{gain_db}");
            } else {
                assert!(gain_db > -0.1, "{gain_db}");
            }
        }
    }
}

fn high_pass_gate() -> rizz_core::DeviceSlot {
    builtin(BuiltinKind::Gate).with_params(
        ParamValues::new()
            .with("key", 1.)
            .with("key_hp", 1.)
            .with("key_hp_hz", 80.)
            .with("threshold_db", -42.),
    )
}

fn guarded_pad(renderer: &mut OfflineRenderer, frames: usize) -> Vec<f32> {
    let mut pad = vec![0.; frames];
    let mut right = vec![0.; frames];
    assert_no_alloc(|| renderer.render_into(&mut pad, &mut right));
    assert!(right.iter().all(|&x| x == 0.));
    pad
}

#[test]
fn settled_gate_stays_closed_on_same_route_and_silent_key_rebind() {
    let mut p = Proj::new();
    let key = p.mono(dc(1., 4 * SR as usize));
    let steady = p.add_track(track(vec![clip(key, 0, 8 * BEAT)]).with_mute(true));
    let silent = p.add_track(track(vec![]).with_mute(true));
    let pad = p.mono(dc(0.25, 4 * SR as usize));
    let gate = Arc::new(high_pass_gate());
    let factory = TestFactory::default().with(gate.id(), rizz_dsp::gate::create);
    let main = hard_left(track(vec![clip(pad, 0, 8 * BEAT)])).with_devices(vec![gate.clone()]);
    let routed = |source| {
        Patch {
            device_keys: vec![DeviceKey {
                device: gate.id(),
                source,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        }
        .apply(&main)
        .unwrap()
    };
    p.add_track(routed(steady));
    let plan = |p: &Proj| Arc::new(p.compile_with(&factory, 480));
    let mut renderer = OfflineRenderer::new(plan(&p), 480).unwrap();
    let onset = guarded_pad(&mut renderer, 3 * SR as usize);
    // The initial DC edge really opens the Gate, then the HP rejects DC.
    assert!(onset[480] > 0.24);
    assert!(
        onset[onset.len() - 1024..]
            .iter()
            .all(|&x| x.abs() < 0.0001)
    );

    // Resetting the filter on a compatible swap would replay that edge.
    renderer.handle_mut().submit_plan(plan(&p)).unwrap();
    let control = guarded_pad(&mut renderer, 4096);
    assert!(control.iter().all(|&x| x.abs() < 0.0001));
    // Carrying it across a source change would invent the opposite edge.
    p.replace_track(routed(silent));
    renderer.handle_mut().submit_plan(plan(&p)).unwrap();
    let rebound = guarded_pad(&mut renderer, 4096);
    assert!(rebound.iter().all(|&x| x.abs() < 0.0001));
}

#[test]
fn gate_reentry_rejects_stale_dc_but_keeps_the_pending_key_pulse() {
    let mut p = Proj::new();
    let span = 3 * SR as usize;
    let mut trigger = dc(0., 7 * SR as usize);
    trigger[..span].fill(1.);
    // The falling edge reaches the detector during bypass. This later hit
    // enters the 64-frame compensation line 32 frames before re-enable.
    trigger[2 * span - 32] = 1.;
    let key = p.mono(trigger);
    let source = p.add_track(track(vec![clip(key, 0, 14 * BEAT)]).with_mute(true));
    let pad = p.mono(dc(0.25, 7 * SR as usize));
    let main = hard_left(track(vec![clip(pad, 0, 14 * BEAT)]));
    let gate = high_pass_gate();
    let delay = Arc::new(builtin(BuiltinKind::GainPan));
    let factory = TestFactory::default()
        .with(delay.id(), || Box::new(LatencyProc::new(64)))
        .with(gate.id(), rizz_dsp::gate::create);
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device: gate.id(),
            source,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    };
    let routed = |enabled| {
        let chain = vec![delay.clone(), Arc::new(gate.clone().with_enabled(enabled))];
        patch.apply(&main.clone().with_devices(chain)).unwrap()
    };
    let plan = |p: &Proj| Arc::new(p.compile_with(&factory, 97));
    p.add_track(routed(true));
    let mut renderer = OfflineRenderer::new(plan(&p), 97).unwrap();
    let wet = guarded_pad(&mut renderer, span);
    assert!(wet[..64].iter().all(|&x| x == 0.));
    assert!(wet[64 + 480] > 0.24);
    assert!(wet[span - 1].abs() < 0.0001);

    p.replace_track(routed(false));
    renderer.handle_mut().submit_plan(plan(&p)).unwrap();
    let dry = guarded_pad(&mut renderer, span);
    assert!(dry.iter().all(|&x| x == 0.25));

    p.replace_track(routed(true));
    renderer.handle_mut().submit_plan(plan(&p)).unwrap();
    let resumed = guarded_pad(&mut renderer, 1024);
    // A frozen HP memory opens immediately. A cleared or paused delay
    // loses the hit. With real Gate attack and hold it opens on frame 32.
    assert!(resumed[..32].iter().all(|&x| x.abs() < 0.0001));
    assert!(resumed[32] > 0.001);
    assert!(resumed[512] > 0.24);
}
