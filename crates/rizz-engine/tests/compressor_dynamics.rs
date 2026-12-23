//! E9: numerical compressor detector dynamics for internal, external and bypass modes.
mod common;

use common::*;
use rizz_core::processor::ParamBlock;
use rizz_core::{BuiltinKind, ParamValues};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;

const THRESHOLD_DB: f32 = -20.;
const RATIO: f32 = 4.;
const ATTACK_MS: f32 = 10.;
const RELEASE_MS: f32 = 100.;
const HIGH: f32 = 0.8;
const LOW: f32 = 0.05;
const MAIN: f32 = 0.5;
const HIGH_END: usize = 1440; // 30 ms at 48 kHz.
const FRAMES: usize = 4800;

fn curve_gain_db(x_db: f32) -> f32 {
    if x_db < THRESHOLD_DB {
        0.
    } else {
        (1. / RATIO - 1.) * (x_db - THRESHOLD_DB)
    }
}

struct ExpectedDetector {
    peak_env: f32,
    gain_db: f32,
    attack_coef: f32,
    release_coef: f32,
}

impl ExpectedDetector {
    fn new() -> Self {
        let attack_coef = (-1. / (0.010 * SR as f32)).exp();
        let release_coef = (-1. / (0.100 * SR as f32)).exp();
        Self {
            peak_env: 0.,
            gain_db: 0.,
            attack_coef,
            release_coef,
        }
    }

    fn step(&mut self, input: f32) -> f32 {
        self.peak_env = if input >= self.peak_env {
            input
        } else {
            self.release_coef * self.peak_env + (1. - self.release_coef) * input
        };
        let x_db = if self.peak_env > 0. {
            20. * self.peak_env.log10()
        } else {
            -200.
        };
        let target = curve_gain_db(x_db);
        let coef = if target < self.gain_db {
            self.attack_coef
        } else {
            self.release_coef
        };
        self.gain_db = coef * self.gain_db + (1. - coef) * target;
        self.gain_db
    }
}

fn params(external: bool) -> ParamBlock {
    let params = ParamBlock::from_descs(rizz_dsp::compressor_params());
    params.set(0, THRESHOLD_DB);
    params.set(1, RATIO);
    params.set(2, 0.);
    params.set(3, ATTACK_MS);
    params.set(4, RELEASE_MS);
    params.set(5, 0.);
    params.set(6, 100.);
    params.set(7, 0.);
    params.set(8, if external { 1. } else { 0. });
    params
}

fn measure(external: bool, silent_key: bool) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let mut compressor = rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap();
    compressor.set_sample_rate(SR, 512);
    let params = params(external);
    let mut warm_l = vec![0.; 2400];
    let mut warm_r = vec![0.; 2400];
    let warm_key_l = vec![0.; 2400];
    let warm_key_r = vec![0.; 2400];
    assert_no_alloc(|| {
        if external {
            compressor.process_with_key(
                &mut warm_l,
                &mut warm_r,
                2400,
                &params,
                Some((&warm_key_l, &warm_key_r)),
            );
        } else {
            compressor.process(&mut warm_l, &mut warm_r, 2400, &params);
        }
    });

    let mut input = vec![MAIN; FRAMES];
    let mut detector = vec![0.; FRAMES];
    for i in 0..HIGH_END {
        detector[i] = HIGH;
        if !external {
            input[i] = HIGH;
        }
    }
    if !external {
        for x in &mut input[HIGH_END..] {
            *x = LOW;
        }
        detector = input.clone();
    } else if silent_key {
        detector.fill(0.);
    }
    let mut l = input.clone();
    let mut r = input.clone();
    let key = detector.clone();
    assert_no_alloc(|| {
        if external {
            compressor.process_with_key(&mut l, &mut r, FRAMES, &params, Some((&key, &key)));
        } else {
            compressor.process(&mut l, &mut r, FRAMES, &params);
        }
    });
    (input, l, detector)
}

fn expected_series(detector: &[f32]) -> Vec<f32> {
    let mut expected = ExpectedDetector::new();
    detector.iter().map(|&d| expected.step(d)).collect()
}

#[test]
fn compressor_attack_release_gain_matches_shaped_pulse_model() {
    for (mode, external) in [("internal", false), ("external", true)] {
        let (input, output, detector) = measure(external, false);
        let expected = expected_series(&detector);
        let mut max_error_db = 0f32;
        let mut measured = vec![0.; FRAMES];
        for i in 0..FRAMES {
            let ratio = output[i] / input[i];
            measured[i] = 20. * ratio.log10();
            max_error_db = max_error_db.max((measured[i] - expected[i]).abs());
        }
        assert!(
            max_error_db < 0.02,
            "{mode} max gain error {max_error_db} dB"
        );
        for i in [240, 480, 1439, 1920, 3840, 4799] {
            eprintln!(
                "compressor_dynamics_{mode} frame={i} input={} measured_db={} expected_db={} ratio={}",
                input[i],
                measured[i],
                expected[i],
                output[i] / input[i]
            );
        }
        assert!(measured[480] < -1., "attack did not start in {mode}");
        assert!(
            measured[1439] < measured[480],
            "attack did not deepen in {mode}"
        );
        assert!(
            measured[3840] > measured[1439],
            "release did not recover in {mode}"
        );
        eprintln!("compressor_dynamics_{mode} max_error_db={max_error_db}");
    }

    let (input, output, _) = measure(true, true);
    assert_eq!(output, input, "silent external key changed the main signal");
    eprintln!("compressor_dynamics_negative silent_key_output_equal=1");
}

#[test]
fn bypassed_external_key_compressor_is_bit_exact_dry() {
    let mut p = Proj::new();
    let device = builtin(BuiltinKind::Compressor)
        .with_params(
            ParamValues::new()
                .with("threshold_db", THRESHOLD_DB)
                .with("ratio", RATIO)
                .with("knee_db", 0.)
                .with("attack_ms", ATTACK_MS)
                .with("release_ms", RELEASE_MS)
                .with("key", 1.),
        )
        .with_enabled(false);
    let key_media = p.mono(dc(HIGH, 24000));
    let key_track = p.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));
    let main_media = p.mono(dc(MAIN, 24000));
    let device = Arc::new(device);
    let main = hard_left(track(vec![clip(main_media, 0, BEAT)])).with_devices(vec![device.clone()]);
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device: device.id(),
            source: key_track,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    };
    p.add_track(patch.apply(&main).unwrap());
    let factory = TestFactory::default().with(device.id(), || {
        rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
    });
    let mut renderer = OfflineRenderer::new(Arc::new(p.compile_with(&factory, 64)), 64).unwrap();
    let (mut l, mut r) = (vec![0.; 480], vec![0.; 480]);
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    assert_eq!(l, vec![MAIN; 480]);
    assert_eq!(r, vec![0.; 480]);
    eprintln!("compressor_dynamics_bypass dry_equal=1 key_rejected=1 allocation_free=1");
}
