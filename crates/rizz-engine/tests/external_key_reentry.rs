//! E19: external-key silence then re-entry across bypass toggles, compared
//! against a fresh engine reference and analytical ballistics model, with
//! numerical negative controls excluding audible key leakage.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, ParamValues, Track, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;

const BLOCK: usize = 97;
const CLIP_LEN: usize = 24_000;

const THRESHOLD_DB: f32 = -20.0;
const RATIO: f32 = 4.0;
const ATTACK_MS: f32 = 10.0;
const RELEASE_MS: f32 = 100.0;
const HIGH: f32 = 0.8;
const MAIN: f32 = 0.5;

// Phase boundaries (48 kHz; total 16,800 frames < 24,000-frame 1-beat clip).
const P1_LOUD_END: usize = 1_440; // 30 ms enabled, loud key
const P2_SILENT_END: usize = 3_840; // 50 ms enabled, silent key (clearly into release recovery)
const P3_BYPASS_LOUD_END: usize = 4_560; // 15 ms bypassed, loud key during bypass
const P3_BYPASS_END: usize = 5_280; // 15 ms bypassed, silent key
const REENTRY_LEAD_SILENCE: usize = 480; // 10 ms silence after re-enable
const REENTRY_ATTACK_LEN: usize = 1_440; // 30 ms loud key re-entry
const REENTRY_RELEASE_LEN: usize = 3_360; // 70 ms silent key release
const REENTRY_LEN: usize = REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN + REENTRY_RELEASE_LEN; // 5,280 frames
const P4_REENTRY1_END: usize = P3_BYPASS_END + REENTRY_LEN; // 10,560
const P5_BYPASS2_END: usize = P4_REENTRY1_END + 960; // 11,520 (20 ms bypassed during release)
const P6_REENTRY2_END: usize = P5_BYPASS2_END + REENTRY_LEN; // 16,800

fn curve_gain_db(x_db: f32) -> f32 {
    if x_db < THRESHOLD_DB {
        0.0
    } else {
        (1.0 / RATIO - 1.0) * (x_db - THRESHOLD_DB)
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
        let attack_coef = (-1.0 / (f64::from(ATTACK_MS) * 1e-3 * f64::from(SR))).exp() as f32;
        let release_coef = (-1.0 / (f64::from(RELEASE_MS) * 1e-3 * f64::from(SR))).exp() as f32;
        Self {
            peak_env: 0.0,
            gain_db: 0.0,
            attack_coef,
            release_coef,
        }
    }

    fn step(&mut self, input: f32) -> f32 {
        let d = input.abs();
        self.peak_env = if d >= self.peak_env {
            d
        } else {
            self.release_coef * self.peak_env + (1.0 - self.release_coef) * d
        };
        let x_db = if self.peak_env > 0.0 {
            20.0 * self.peak_env.log10()
        } else {
            -200.0
        };
        let target = curve_gain_db(x_db);
        let coef = if target < self.gain_db {
            self.attack_coef
        } else {
            self.release_coef
        };
        self.gain_db = coef * self.gain_db + (1.0 - coef) * target;
        self.gain_db
    }
}

fn expected_reentry_series() -> Vec<f32> {
    let mut detector = vec![0.0; REENTRY_LEN];
    detector[REENTRY_LEAD_SILENCE..REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN].fill(HIGH);
    let mut model = ExpectedDetector::new();
    detector.iter().map(|&d| model.step(d)).collect()
}

fn compressor_slot(enabled: bool) -> rizz_core::DeviceSlot {
    builtin(BuiltinKind::Compressor)
        .with_params(
            ParamValues::new()
                .with("threshold_db", THRESHOLD_DB)
                .with("ratio", RATIO)
                .with("knee_db", 0.0)
                .with("attack_ms", ATTACK_MS)
                .with("release_ms", RELEASE_MS)
                .with("makeup_db", 0.0)
                .with("mix", 100.0)
                .with("detector", 0.0)
                .with("key", 1.0),
        )
        .with_enabled(enabled)
}

struct Rig {
    proj: Proj,
    factory: TestFactory,
    device: rizz_core::DeviceSlot,
    key_track: TrackId,
    main_base: Track,
}

impl Rig {
    fn new(main_level: f32, key_l: Vec<f32>, key_r: Vec<f32>, initial_enabled: bool) -> Self {
        let mut proj = Proj::new();
        let key_media = proj.add_media(vec![key_l, key_r]);
        let key_track = proj.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));

        let main_media = proj.mono(dc(main_level, CLIP_LEN));
        let main_base = hard_left(track(vec![clip(main_media, 0, BEAT)]));

        let device = compressor_slot(initial_enabled);
        let factory = TestFactory::default().with(device.id(), || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        });

        let mut rig = Self {
            proj,
            factory,
            device,
            key_track,
            main_base,
        };
        let initial_main = rig.routed_main(initial_enabled);
        rig.proj.add_track(initial_main);
        rig
    }

    fn routed_main(&self, enabled: bool) -> Track {
        let slot = Arc::new(self.device.clone().with_enabled(enabled));
        let main = self.main_base.clone().with_devices(vec![slot]);
        Patch {
            device_keys: vec![DeviceKey {
                device: self.device.id(),
                source: self.key_track,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        }
        .apply(&main)
        .unwrap()
    }

    fn set_enabled(&mut self, enabled: bool) {
        let updated = self.routed_main(enabled);
        self.proj.replace_track(updated);
    }

    fn compile(&self) -> Arc<rizz_engine::RenderPlan> {
        Arc::new(self.proj.compile_with(&self.factory, BLOCK))
    }
}

fn build_reentry_timeline_key() -> Vec<f32> {
    let mut key = vec![0.0; CLIP_LEN];
    // Phase 1: initial loud key while enabled.
    key[..P1_LOUD_END].fill(HIGH);
    // Phase 2: key silence while enabled [P1_LOUD_END..P2_SILENT_END).
    // Phase 3: loud key burst during bypass #1, then silence before re-enable.
    key[P2_SILENT_END..P3_BYPASS_LOUD_END].fill(HIGH);
    // Phase 4: Re-entry #1 (10 ms silence, 30 ms loud attack, 70 ms silent release).
    let r1_on = P3_BYPASS_END + REENTRY_LEAD_SILENCE;
    key[r1_on..r1_on + REENTRY_ATTACK_LEN].fill(HIGH);
    // Phase 5: bypass #2 [P4_REENTRY1_END..P5_BYPASS2_END), key silent.
    // Phase 6: Re-entry #2 (10 ms silence, 30 ms loud attack, 70 ms silent release).
    let r2_on = P5_BYPASS2_END + REENTRY_LEAD_SILENCE;
    key[r2_on..r2_on + REENTRY_ATTACK_LEN].fill(HIGH);
    key
}

fn render_fresh_reference() -> (Vec<f32>, Vec<f32>) {
    let mut key = vec![0.0; CLIP_LEN];
    key[REENTRY_LEAD_SILENCE..REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN].fill(HIGH);
    let rig = Rig::new(MAIN, key.clone(), key, true);
    let plan = rig.compile();
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();
    let (mut l, mut r) = (vec![0.0; REENTRY_LEN], vec![0.0; REENTRY_LEN]);
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    (l, r)
}

#[test]
fn external_key_silence_then_reentry_across_bypass_toggles_matches_fresh_reference() {
    let key = build_reentry_timeline_key();
    let mut rig = Rig::new(MAIN, key.clone(), key, true);
    let initial_plan = rig.compile();
    let mut renderer = OfflineRenderer::new(initial_plan.clone(), BLOCK).unwrap();

    let mut l = vec![0.0; P6_REENTRY2_END];
    let mut r = vec![0.0; P6_REENTRY2_END];

    // Phase 1: enabled, loud key.
    assert_no_alloc(|| {
        renderer.render_into(&mut l[..P1_LOUD_END], &mut r[..P1_LOUD_END]);
    });
    assert_eq!(
        initial_plan.device_key_peak(rig.device.id()),
        Some((rig.key_track, HIGH))
    );
    // Phase 2: enabled, key silence.
    assert_no_alloc(|| {
        renderer.render_into(
            &mut l[P1_LOUD_END..P2_SILENT_END],
            &mut r[P1_LOUD_END..P2_SILENT_END],
        );
    });
    let p1_end_gain_db = 20.0 * (l[P1_LOUD_END - 1] / MAIN).log10();
    let p2_end_gain_db = 20.0 * (l[P2_SILENT_END - 1] / MAIN).log10();
    assert!(
        p1_end_gain_db < -12.0,
        "initial loud key did not engage compressor: {p1_end_gain_db} dB"
    );
    assert!(
        p2_end_gain_db > p1_end_gain_db,
        "initial key silence did not begin release: {p2_end_gain_db} vs {p1_end_gain_db}"
    );

    // Phase 3: toggle bypass ON (disabled), render across loud key burst + silence.
    rig.set_enabled(false);
    let bypass1_plan = rig.compile();
    renderer
        .handle_mut()
        .submit_plan(bypass1_plan.clone())
        .unwrap();
    assert_no_alloc(|| {
        renderer.render_into(
            &mut l[P2_SILENT_END..P3_BYPASS_END],
            &mut r[P2_SILENT_END..P3_BYPASS_END],
        );
    });
    assert!(
        l[P2_SILENT_END..P3_BYPASS_END]
            .iter()
            .all(|&x| x.to_bits() == MAIN.to_bits()),
        "bypass #1 was not bit-exact dry during loud key burst"
    );

    // Phase 4: toggle bypass OFF (re-enabled), render Re-entry #1.
    rig.set_enabled(true);
    let reentry1_plan = rig.compile();
    renderer
        .handle_mut()
        .submit_plan(reentry1_plan.clone())
        .unwrap();
    assert_no_alloc(|| {
        renderer.render_into(
            &mut l[P3_BYPASS_END..P4_REENTRY1_END],
            &mut r[P3_BYPASS_END..P4_REENTRY1_END],
        );
    });

    // Phase 5: toggle bypass ON (disabled) while still in release tail.
    rig.set_enabled(false);
    let bypass2_plan = rig.compile();
    renderer.handle_mut().submit_plan(bypass2_plan).unwrap();
    assert_no_alloc(|| {
        renderer.render_into(
            &mut l[P4_REENTRY1_END..P5_BYPASS2_END],
            &mut r[P4_REENTRY1_END..P5_BYPASS2_END],
        );
    });
    assert!(
        l[P4_REENTRY1_END..P5_BYPASS2_END]
            .iter()
            .all(|&x| x.to_bits() == MAIN.to_bits()),
        "bypass #2 was not bit-exact dry"
    );

    // Phase 6: toggle bypass OFF (re-enabled), render Re-entry #2.
    rig.set_enabled(true);
    let reentry2_plan = rig.compile();
    renderer.handle_mut().submit_plan(reentry2_plan).unwrap();
    assert_no_alloc(|| {
        renderer.render_into(
            &mut l[P5_BYPASS2_END..P6_REENTRY2_END],
            &mut r[P5_BYPASS2_END..P6_REENTRY2_END],
        );
    });

    // Right channel must remain bit-exact silent throughout (no stereo key bleed).
    let max_right_abs = r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    assert_eq!(
        max_right_abs, 0.0,
        "right channel had nonzero bleed: {max_right_abs}"
    );

    // Compare both re-entry windows against the fresh engine reference and analytical model.
    let (fresh_l, fresh_r) = render_fresh_reference();
    assert!(fresh_r.iter().all(|&x| x == 0.0));
    let expected_db = expected_reentry_series();

    for (label, slice) in [
        ("reentry1", &l[P3_BYPASS_END..P4_REENTRY1_END]),
        ("reentry2", &l[P5_BYPASS2_END..P6_REENTRY2_END]),
    ] {
        assert_eq!(slice.len(), REENTRY_LEN);
        let mut ref_mismatches = 0usize;
        let mut max_ref_diff = 0.0f32;
        let mut max_model_err_db = 0.0f32;

        for i in 0..REENTRY_LEN {
            if slice[i].to_bits() != fresh_l[i].to_bits() {
                ref_mismatches += 1;
            }
            max_ref_diff = max_ref_diff.max((slice[i] - fresh_l[i]).abs());
            let measured_db = 20.0 * (slice[i] / MAIN).log10();
            max_model_err_db = max_model_err_db.max((measured_db - expected_db[i]).abs());
        }

        // Silence lead-in must be bit-exact dry (no stale gain reduction carried across bypass).
        assert!(
            slice[..REENTRY_LEAD_SILENCE]
                .iter()
                .all(|&x| x.to_bits() == MAIN.to_bits()),
            "{label} lead-in silence carried stale gain reduction"
        );
        assert_eq!(
            ref_mismatches, 0,
            "{label} differed from fresh reference on {ref_mismatches} frames (max_diff={max_ref_diff})"
        );
        assert!(
            max_model_err_db < 0.02,
            "{label} exceeded analytical model error bound: {max_model_err_db} dB"
        );

        // Probe frames: lead-in silence (0, 479), attack (720, 960, 1919), release (2400, 4320, 5279).
        for i in [0, 479, 720, 960, 1919, 2400, 4320, 5279] {
            let ratio = slice[i] / MAIN;
            let measured_db = 20.0 * ratio.log10();
            let fresh_db = 20.0 * (fresh_l[i] / MAIN).log10();
            eprintln!(
                "e19_{label} frame={i} measured_db={measured_db} fresh_db={fresh_db} expected_db={} ratio={ratio}",
                expected_db[i]
            );
        }
        eprintln!(
            "e19_{label}_summary ref_mismatches={ref_mismatches} max_ref_diff={max_ref_diff} max_model_err_db={max_model_err_db} right_max_abs={max_right_abs}"
        );
    }

    eprintln!(
        "e19_phases p1_end_db={p1_end_gain_db} p2_end_db={p2_end_gain_db} bypass1_dry_equal=1 bypass2_dry_equal=1 right_bleed_max={max_right_abs} allocation_free=1"
    );
}

#[test]
fn external_key_leakage_and_silent_key_negative_controls() {
    // Negative control 1: silent main program (0.0) with loud alternating/shaped stereo
    // external key across ON -> OFF -> ON -> OFF -> ON bypass toggles. Any audible key
    // leakage on L or R will produce nonzero output.
    let mut loud_key_l = vec![0.0; CLIP_LEN];
    let mut loud_key_r = vec![0.0; CLIP_LEN];
    for i in 0..P6_REENTRY2_END {
        let phase = (i as f32) * 2.0 * std::f32::consts::PI * 440.0 / (SR as f32);
        let env = if i < P1_LOUD_END
            || (P2_SILENT_END..P3_BYPASS_LOUD_END).contains(&i)
            || (P3_BYPASS_END + REENTRY_LEAD_SILENCE
                ..P3_BYPASS_END + REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN)
                .contains(&i)
            || (P5_BYPASS2_END + REENTRY_LEAD_SILENCE
                ..P5_BYPASS2_END + REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN)
                .contains(&i)
        {
            HIGH
        } else {
            0.0
        };
        loud_key_l[i] = env * phase.sin();
        loud_key_r[i] = env * phase.cos();
    }

    let mut leak_rig = Rig::new(0.0, loud_key_l, loud_key_r, true);
    let leak_plan0 = leak_rig.compile();
    let mut leak_renderer = OfflineRenderer::new(leak_plan0.clone(), BLOCK).unwrap();
    let mut leak_l = vec![0.0; P6_REENTRY2_END];
    let mut leak_r = vec![0.0; P6_REENTRY2_END];

    assert_no_alloc(|| {
        leak_renderer.render_into(&mut leak_l[..P1_LOUD_END], &mut leak_r[..P1_LOUD_END]);
    });
    let observed_key_peak = leak_plan0
        .device_key_peak(leak_rig.device.id())
        .map(|(_, peak)| peak)
        .unwrap_or(0.0);
    assert!(
        observed_key_peak > 0.79,
        "external key did not reach compressor detector in leakage negative control: peak={observed_key_peak}"
    );
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[P1_LOUD_END..P2_SILENT_END],
            &mut leak_r[P1_LOUD_END..P2_SILENT_END],
        );
    });

    leak_rig.set_enabled(false);
    leak_renderer
        .handle_mut()
        .submit_plan(leak_rig.compile())
        .unwrap();
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[P2_SILENT_END..P3_BYPASS_END],
            &mut leak_r[P2_SILENT_END..P3_BYPASS_END],
        );
    });

    leak_rig.set_enabled(true);
    let leak_plan_re1 = leak_rig.compile();
    leak_renderer
        .handle_mut()
        .submit_plan(leak_plan_re1.clone())
        .unwrap();
    let re1_attack_end = P3_BYPASS_END + REENTRY_LEAD_SILENCE + REENTRY_ATTACK_LEN;
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[P3_BYPASS_END..re1_attack_end],
            &mut leak_r[P3_BYPASS_END..re1_attack_end],
        );
    });
    let re1_key_peak = leak_plan_re1
        .device_key_peak(leak_rig.device.id())
        .map(|(_, peak)| peak)
        .unwrap_or(0.0);
    assert!(
        re1_key_peak > 0.79,
        "external key did not reach compressor detector after re-enable: peak={re1_key_peak}"
    );
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[re1_attack_end..P4_REENTRY1_END],
            &mut leak_r[re1_attack_end..P4_REENTRY1_END],
        );
    });

    leak_rig.set_enabled(false);
    leak_renderer
        .handle_mut()
        .submit_plan(leak_rig.compile())
        .unwrap();
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[P4_REENTRY1_END..P5_BYPASS2_END],
            &mut leak_r[P4_REENTRY1_END..P5_BYPASS2_END],
        );
    });

    leak_rig.set_enabled(true);
    leak_renderer
        .handle_mut()
        .submit_plan(leak_rig.compile())
        .unwrap();
    assert_no_alloc(|| {
        leak_renderer.render_into(
            &mut leak_l[P5_BYPASS2_END..P6_REENTRY2_END],
            &mut leak_r[P5_BYPASS2_END..P6_REENTRY2_END],
        );
    });

    let max_leak_l = leak_l.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    let max_leak_r = leak_r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    let nonzero_leak = leak_l
        .iter()
        .chain(leak_r.iter())
        .filter(|&&x| x != 0.0)
        .count();
    assert_eq!(
        nonzero_leak, 0,
        "audible key leakage detected: nonzero={nonzero_leak}, max_l={max_leak_l}, max_r={max_leak_r}"
    );

    // Negative control 2: active main program (0.5) with completely silent external key
    // across ON -> OFF -> ON bypass toggles must stay bit-exact dry (0.0 dB gain change).
    let silent_key = vec![0.0; CLIP_LEN];
    let mut silent_rig = Rig::new(MAIN, silent_key.clone(), silent_key, true);
    let mut silent_renderer = OfflineRenderer::new(silent_rig.compile(), BLOCK).unwrap();
    let mut sl = vec![0.0; P4_REENTRY1_END];
    let mut sr = vec![0.0; P4_REENTRY1_END];

    assert_no_alloc(|| {
        silent_renderer.render_into(&mut sl[..P2_SILENT_END], &mut sr[..P2_SILENT_END]);
    });
    silent_rig.set_enabled(false);
    silent_renderer
        .handle_mut()
        .submit_plan(silent_rig.compile())
        .unwrap();
    assert_no_alloc(|| {
        silent_renderer.render_into(
            &mut sl[P2_SILENT_END..P3_BYPASS_END],
            &mut sr[P2_SILENT_END..P3_BYPASS_END],
        );
    });
    silent_rig.set_enabled(true);
    silent_renderer
        .handle_mut()
        .submit_plan(silent_rig.compile())
        .unwrap();
    assert_no_alloc(|| {
        silent_renderer.render_into(
            &mut sl[P3_BYPASS_END..P4_REENTRY1_END],
            &mut sr[P3_BYPASS_END..P4_REENTRY1_END],
        );
    });

    let silent_l_mismatches = sl
        .iter()
        .filter(|&&x| x.to_bits() != MAIN.to_bits())
        .count();
    let silent_r_nonzero = sr.iter().filter(|&&x| x != 0.0).count();
    assert_eq!(silent_l_mismatches, 0, "silent-key main deviated from dry");
    assert_eq!(silent_r_nonzero, 0, "silent-key right channel was nonzero");

    eprintln!(
        "e19_negative_controls leak_max_l={max_leak_l} leak_max_r={max_leak_r} leak_nonzero={nonzero_leak} observed_key_peak={observed_key_peak} re1_key_peak={re1_key_peak} silent_key_dry_mismatches={silent_l_mismatches} silent_key_right_nonzero={silent_r_nonzero} allocation_free=1"
    );
}
