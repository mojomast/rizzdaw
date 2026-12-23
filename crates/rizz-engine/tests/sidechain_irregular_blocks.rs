//! E24: external-key/sidechain compressor processing where silent and active
//! key blocks alternate at irregular render boundaries, compared sample-by-sample
//! against a single-call contiguous reference and analytical ballistics model,
//! with key-routing positive control and audible-key-leak + silent-key negative
//! controls.
mod common;

use common::*;
use rizz_core::{BuiltinKind, ParamValues, Track, TrackId};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;

const CLIP_LEN: usize = 24_000;
const TOTAL_FRAMES: usize = 14_400; // 300 ms at 48 kHz
const CLIP_GAP_FRAMES: usize = 12_000; // 250 ms at 48 kHz

const THRESHOLD_DB: f32 = -20.0;
const RATIO: f32 = 4.0;
const ATTACK_MS: f32 = 10.0;
const RELEASE_MS: f32 = 100.0;
const HIGH: f32 = 0.8;
const MID: f32 = 0.4;
const MAIN: f32 = 0.5;

/// Alternating silent (0.0) and active (> threshold) sidechain segments with
/// irregular (non-power-of-two, prime/odd) frame boundaries.
const SEGMENTS: [(usize, usize, f32); 9] = [
    (0, 1_009, 0.0),       // S0: silent lead-in (~21.02 ms; settles 20 ms smoothers)
    (1_009, 2_449, HIGH),  // A1: active 0.8 (30.00 ms)
    (2_449, 3_181, 0.0),   // S1: short silent release (15.25 ms)
    (3_181, 3_997, HIGH),  // A2: re-attack from partial release (17.00 ms)
    (3_997, 6_877, 0.0),   // S2: deeper silent release (60.00 ms)
    (6_877, 7_845, MID),   // A3: moderate active 0.4 (-7.96 dB, ~20.17 ms)
    (7_845, 9_697, 0.0),   // S3: silent release (~38.58 ms)
    (9_697, 11_571, HIGH), // A4: strong active 0.8 (~39.04 ms)
    (11_571, TOTAL_FRAMES, 0.0), // S4: final silent release tail (~58.94 ms)
];

const IRREGULAR_PRIMES: [usize; 12] = [1, 7, 13, 29, 31, 64, 97, 127, 193, 257, 389, 509];
const STRADDLE_FILL: [usize; 5] = [17, 53, 113, 331, 619];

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

fn expected_gain_series(detector: &[f32]) -> Vec<f32> {
    let mut model = ExpectedDetector::new();
    detector.iter().map(|&d| model.step(d)).collect()
}

fn compressor_slot() -> rizz_core::DeviceSlot {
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
            .with("key", 1.0),
    )
}

struct Rig {
    proj: Proj,
    factory: TestFactory,
    device: rizz_core::DeviceSlot,
    key_track: TrackId,
}

impl Rig {
    fn new(main_level: f32, key_l: Vec<f32>, key_r: Vec<f32>, connect_key: bool) -> Self {
        let mut proj = Proj::new();
        let key_media = proj.add_media(vec![key_l, key_r]);
        let key_track = proj.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));
        Self::from_key_track(proj, key_track, main_level, connect_key)
    }

    fn with_key_clips(main_level: f32, clips_spec: &[(i64, i64, f32)], connect_key: bool) -> Self {
        let mut proj = Proj::new();
        let mut key_clips = Vec::with_capacity(clips_spec.len());
        for &(start_tick, len_ticks, level) in clips_spec {
            let frames = (len_ticks as usize) * 25;
            let media = proj.add_media(vec![dc(level, frames), dc(level, frames)]);
            key_clips.push(clip(media, start_tick, len_ticks));
        }
        let key_track = proj.add_track(track(key_clips).with_mute(true));
        Self::from_key_track(proj, key_track, main_level, connect_key)
    }

    fn from_key_track(
        mut proj: Proj,
        key_track: TrackId,
        main_level: f32,
        connect_key: bool,
    ) -> Self {
        let main_media = proj.mono(dc(main_level, CLIP_LEN));
        let main_base = hard_left(track(vec![clip(main_media, 0, BEAT)]));

        let device = compressor_slot();
        let factory = TestFactory::default().with(device.id(), || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        });

        let slot = Arc::new(device.clone());
        let main: Track = main_base.with_devices(vec![slot]);
        let routed = if connect_key {
            Patch {
                device_keys: vec![DeviceKey {
                    device: device.id(),
                    source: key_track,
                    tap: Tap::PreFader,
                }],
                ..Default::default()
            }
            .apply(&main)
            .unwrap()
        } else {
            main
        };
        proj.add_track(routed);

        Self {
            proj,
            factory,
            device,
            key_track,
        }
    }

    fn compile(&self, max_block: usize) -> Arc<rizz_engine::RenderPlan> {
        Arc::new(self.proj.compile_with(&self.factory, max_block))
    }
}

fn build_alternating_key() -> Vec<f32> {
    let mut key = vec![0.0; CLIP_LEN];
    for &(start, end, level) in &SEGMENTS {
        key[start..end].fill(level);
    }
    key
}

fn build_prime_schedule(total: usize) -> Vec<usize> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut idx = 0;
    while pos < total {
        let n = IRREGULAR_PRIMES[idx % IRREGULAR_PRIMES.len()].min(total - pos);
        out.push(n);
        pos += n;
        idx += 1;
    }
    out
}

/// Builds an adversarial chunk schedule that explicitly places 1-frame cuts
/// across every silent<->active boundary (`b - 1`, `b`, `b + 1`) and fills
/// interiors with irregular prime sizes.
fn build_boundary_straddle_schedule(total: usize, boundaries: &[usize]) -> Vec<usize> {
    let mut cuts = vec![0, total];
    for &b in boundaries {
        if b > 0 && b < total {
            cuts.push(b.saturating_sub(1));
            cuts.push(b);
            if b + 1 < total {
                cuts.push(b + 1);
            }
        }
    }
    cuts.sort_unstable();
    cuts.dedup();

    let mut chunks = Vec::new();
    let mut fill_idx = 0;
    for w in cuts.windows(2) {
        let mut pos = w[0];
        let end = w[1];
        while pos < end {
            let n = STRADDLE_FILL[fill_idx % STRADDLE_FILL.len()].min(end - pos);
            chunks.push(n);
            pos += n;
            fill_idx += 1;
        }
    }
    chunks
}

fn render_with_schedule(
    rig: &Rig,
    total: usize,
    schedule: &[usize],
) -> (Vec<f32>, Vec<f32>, Arc<rizz_engine::RenderPlan>, f32) {
    assert_eq!(schedule.iter().sum::<usize>(), total);
    let max_block = schedule.iter().copied().max().unwrap_or(1);
    let plan = rig.compile(max_block);
    let mut renderer = OfflineRenderer::new(plan.clone(), max_block).unwrap();
    let mut l = vec![0.0; total];
    let mut r = vec![0.0; total];
    let mut max_key_peak = 0.0f32;
    assert_no_alloc(|| {
        let mut pos = 0;
        for &n in schedule {
            renderer.render_into(&mut l[pos..pos + n], &mut r[pos..pos + n]);
            if let Some((_, peak)) = plan.device_key_peak(rig.device.id()) {
                max_key_peak = max_key_peak.max(peak);
            }
            pos += n;
        }
    });
    (l, r, plan, max_key_peak)
}

#[test]
fn alternating_silent_and_active_sidechain_blocks_match_contiguous_reference() {
    let key = build_alternating_key();
    let rig = Rig::new(MAIN, key.clone(), key.clone(), true);

    // Single-call contiguous reference (max_block = TOTAL_FRAMES).
    let (ref_l, ref_r, ref_plan, ref_end_key_peak) =
        render_with_schedule(&rig, TOTAL_FRAMES, &[TOTAL_FRAMES]);
    assert_eq!(
        ref_plan
            .device_key_peak(rig.device.id())
            .map(|(src, _)| src),
        Some(rig.key_track),
        "contiguous reference did not report expected external key source"
    );
    assert!(
        ref_end_key_peak > 0.45,
        "contiguous reference decayed key peak unexpectedly low: {ref_end_key_peak}"
    );
    let ref_right_max = ref_r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    assert_eq!(
        ref_right_max, 0.0,
        "contiguous reference right channel nonzero: {ref_right_max}"
    );

    let expected_db = expected_gain_series(&key[..TOTAL_FRAMES]);
    let mut ref_max_model_err_db = 0.0f32;
    for i in 0..TOTAL_FRAMES {
        let measured_db = 20.0 * (ref_l[i] / MAIN).log10();
        ref_max_model_err_db = ref_max_model_err_db.max((measured_db - expected_db[i]).abs());
    }
    assert!(
        ref_max_model_err_db < 0.02,
        "contiguous reference exceeded analytical model bound: {ref_max_model_err_db} dB"
    );

    // Verify lead-in silence is bit-exact dry and active blocks actually compress.
    assert!(
        ref_l[..1_009]
            .iter()
            .all(|&x| x.to_bits() == MAIN.to_bits()),
        "initial silent key block altered main signal"
    );
    let a1_end_db = 20.0 * (ref_l[2_448] / MAIN).log10();
    let s1_end_db = 20.0 * (ref_l[3_180] / MAIN).log10();
    let a2_end_db = 20.0 * (ref_l[3_996] / MAIN).log10();
    let s2_end_db = 20.0 * (ref_l[6_876] / MAIN).log10();
    let a4_end_db = 20.0 * (ref_l[11_570] / MAIN).log10();
    let s4_end_db = 20.0 * (ref_l[TOTAL_FRAMES - 1] / MAIN).log10();
    assert!(a1_end_db < -12.0, "A1 did not engage: {a1_end_db} dB");
    assert!(
        s1_end_db < -12.0,
        "S1 (15.25 ms gap) unexpectedly lost compression: {s1_end_db} dB"
    );
    assert!(
        a2_end_db < a1_end_db,
        "A2 did not deepen compression past A1: {a2_end_db} vs {a1_end_db}"
    );
    assert!(
        s2_end_db > a2_end_db,
        "S2 (60 ms gap) did not release: {s2_end_db} vs {a2_end_db}"
    );
    assert!(a4_end_db < -12.0, "A4 did not engage: {a4_end_db} dB");
    assert!(
        s4_end_db > a4_end_db,
        "S4 (58.94 ms gap) did not release: {s4_end_db} vs {a4_end_db}"
    );

    // Three irregular block partitions: cycling primes, boundary-straddling 1-frame cuts,
    // and fixed non-power-of-two 97-frame blocks.
    let boundaries: Vec<usize> = SEGMENTS[1..].iter().map(|&(s, _, _)| s).collect();
    let prime_sched = build_prime_schedule(TOTAL_FRAMES);
    let straddle_sched = build_boundary_straddle_schedule(TOTAL_FRAMES, &boundaries);
    let fixed97_sched = {
        let mut s = vec![97; TOTAL_FRAMES / 97];
        if !TOTAL_FRAMES.is_multiple_of(97) {
            s.push(TOTAL_FRAMES % 97);
        }
        s
    };

    for (label, sched) in [
        ("irregular_primes", prime_sched.as_slice()),
        ("boundary_straddle", straddle_sched.as_slice()),
        ("fixed_97", fixed97_sched.as_slice()),
    ] {
        let (l, r, _plan, max_key_peak) = render_with_schedule(&rig, TOTAL_FRAMES, sched);
        assert!(
            (max_key_peak - HIGH).abs() < 1e-6,
            "{label} max observed key peak mismatch: {max_key_peak}"
        );
        let mut bit_mismatches = 0usize;
        let mut max_abs_diff = 0.0f32;
        let mut max_gain_diff_db = 0.0f32;
        let mut max_model_err_db = 0.0f32;

        for i in 0..TOTAL_FRAMES {
            if l[i].to_bits() != ref_l[i].to_bits() {
                bit_mismatches += 1;
            }
            max_abs_diff = max_abs_diff.max((l[i] - ref_l[i]).abs());
            let measured_db = 20.0 * (l[i] / MAIN).log10();
            let ref_db = 20.0 * (ref_l[i] / MAIN).log10();
            max_gain_diff_db = max_gain_diff_db.max((measured_db - ref_db).abs());
            max_model_err_db = max_model_err_db.max((measured_db - expected_db[i]).abs());
        }
        let right_max = r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));

        assert_eq!(
            bit_mismatches, 0,
            "{label} differed from contiguous reference on {bit_mismatches} frames (max_abs={max_abs_diff}, max_db={max_gain_diff_db})"
        );
        assert_eq!(
            right_max, 0.0,
            "{label} had nonzero right channel: {right_max}"
        );
        assert!(
            max_model_err_db < 0.02,
            "{label} exceeded analytical model error bound: {max_model_err_db} dB"
        );

        eprintln!(
            "e24_partition label={label} chunks={} bit_mismatches={bit_mismatches} max_abs_diff={max_abs_diff} max_gain_diff_db={max_gain_diff_db} max_model_err_db={max_model_err_db} right_max={right_max} allocation_free=1",
            sched.len()
        );
    }

    // Print representative probe frames across all alternating silent/active segments.
    for i in [
        0, 1_008, 1_249, 2_448, 3_180, 3_996, 6_876, 7_844, 9_696, 11_570, 14_399,
    ] {
        let ratio = ref_l[i] / MAIN;
        let measured_db = 20.0 * ratio.log10();
        eprintln!(
            "e24_probe frame={i} key={} measured_db={measured_db} expected_db={} ratio={ratio}",
            key[i], expected_db[i]
        );
    }
    eprintln!(
        "e24_contiguous_ref total_frames={TOTAL_FRAMES} ref_max_model_err_db={ref_max_model_err_db} ref_right_max={ref_right_max} allocation_free=1"
    );
}

#[test]
fn alternating_key_clip_gaps_at_irregular_boundaries_match_contiguous_reference() {
    // Separate clips on the muted external key track with genuine unclipped silent gaps
    // between them. At 120 BPM, 1 tick = 25 samples at 48 kHz.
    let clips_spec: [(i64, i64, f32); 3] = [
        (43, 58, HIGH),  // frames [1075, 2525) active 0.8 (30.21 ms)
        (139, 40, MID),  // frames [3475, 4475) active 0.4 (20.83 ms)
        (271, 78, HIGH), // frames [6775, 8725) active 0.8 (40.625 ms)
    ];
    let mut detector = vec![0.0; CLIP_GAP_FRAMES];
    let mut boundaries = Vec::new();
    for &(start_tick, len_ticks, level) in &clips_spec {
        let s = (start_tick as usize) * 25;
        let e = ((start_tick + len_ticks) as usize) * 25;
        detector[s..e].fill(level);
        boundaries.push(s);
        boundaries.push(e);
    }

    let rig = Rig::with_key_clips(MAIN, &clips_spec, true);
    let (ref_l, ref_r, ref_plan, ref_end_key_peak) =
        render_with_schedule(&rig, CLIP_GAP_FRAMES, &[CLIP_GAP_FRAMES]);
    assert_eq!(
        ref_plan
            .device_key_peak(rig.device.id())
            .map(|(src, _)| src),
        Some(rig.key_track)
    );
    assert!(
        ref_end_key_peak > 0.40,
        "clip-gap contiguous reference decayed key peak unexpectedly low: {ref_end_key_peak}"
    );
    assert!(ref_r.iter().all(|&x| x == 0.0));

    let expected_db = expected_gain_series(&detector);
    let prime_sched = build_prime_schedule(CLIP_GAP_FRAMES);
    let straddle_sched = build_boundary_straddle_schedule(CLIP_GAP_FRAMES, &boundaries);

    for (label, sched) in [
        ("clip_gap_primes", prime_sched.as_slice()),
        ("clip_gap_straddle", straddle_sched.as_slice()),
    ] {
        let (l, r, _plan, max_key_peak) = render_with_schedule(&rig, CLIP_GAP_FRAMES, sched);
        assert!(
            (max_key_peak - HIGH).abs() < 1e-6,
            "{label} max observed key peak mismatch: {max_key_peak}"
        );
        let mut bit_mismatches = 0usize;
        let mut max_abs_diff = 0.0f32;
        let mut max_model_err_db = 0.0f32;

        for i in 0..CLIP_GAP_FRAMES {
            if l[i].to_bits() != ref_l[i].to_bits() {
                bit_mismatches += 1;
            }
            max_abs_diff = max_abs_diff.max((l[i] - ref_l[i]).abs());
            let measured_db = 20.0 * (l[i] / MAIN).log10();
            max_model_err_db = max_model_err_db.max((measured_db - expected_db[i]).abs());
        }
        let right_max = r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));

        assert_eq!(
            bit_mismatches, 0,
            "{label} differed from contiguous reference on {bit_mismatches} frames (max_abs={max_abs_diff})"
        );
        assert_eq!(
            right_max, 0.0,
            "{label} had nonzero right channel: {right_max}"
        );
        assert!(
            max_model_err_db < 0.02,
            "{label} exceeded analytical model error bound: {max_model_err_db} dB"
        );
        eprintln!(
            "e24_clip_gaps label={label} chunks={} bit_mismatches={bit_mismatches} max_abs_diff={max_abs_diff} max_model_err_db={max_model_err_db} right_max={right_max} allocation_free=1",
            sched.len()
        );
    }
}

#[test]
fn sidechain_key_routing_positive_and_leakage_negative_controls() {
    let prime_sched = build_prime_schedule(TOTAL_FRAMES);

    // Positive control: with sub-threshold main signal (0.05 = -26.02 dB < -20 dB),
    // the routed alternating external key (0.8) compresses deeply (< -12 dB), while
    // disconnecting the external key route falls back to internal detection on the
    // sub-threshold main signal and stays bit-exact dry (0.0 dB).
    const SUB_THRESHOLD_MAIN: f32 = 0.05;
    let key = build_alternating_key();
    let routed_rig = Rig::new(SUB_THRESHOLD_MAIN, key.clone(), key.clone(), true);
    let (routed_l, routed_r, routed_plan, routed_key_peak) =
        render_with_schedule(&routed_rig, TOTAL_FRAMES, &prime_sched);
    assert_eq!(
        routed_plan
            .device_key_peak(routed_rig.device.id())
            .map(|(src, _)| src),
        Some(routed_rig.key_track)
    );
    let routed_min_gain_db = routed_l
        .iter()
        .map(|&x| 20.0 * (x / SUB_THRESHOLD_MAIN).log10())
        .fold(0.0f32, f32::min);
    assert!(
        (routed_key_peak - HIGH).abs() < 1e-6,
        "positive control key peak mismatch: {routed_key_peak}"
    );
    assert!(
        routed_min_gain_db < -12.0,
        "positive control did not achieve expected gain reduction: {routed_min_gain_db} dB"
    );
    assert!(routed_r.iter().all(|&x| x == 0.0));

    let unrouted_rig = Rig::new(SUB_THRESHOLD_MAIN, key.clone(), key, false);
    let (unrouted_l, unrouted_r, unrouted_plan, unrouted_key_peak) =
        render_with_schedule(&unrouted_rig, TOTAL_FRAMES, &prime_sched);
    assert_eq!(unrouted_key_peak, 0.0);
    assert_eq!(
        unrouted_plan.device_key_peak(unrouted_rig.device.id()),
        None,
        "unrouted external-key device should not report a key source"
    );
    let unrouted_dry_mismatches = unrouted_l
        .iter()
        .filter(|&&x| x.to_bits() != SUB_THRESHOLD_MAIN.to_bits())
        .count();
    let unrouted_r_nonzero = unrouted_r.iter().filter(|&&x| x != 0.0).count();
    assert_eq!(
        unrouted_dry_mismatches, 0,
        "unrouted sub-threshold main signal deviated from dry"
    );
    assert_eq!(unrouted_r_nonzero, 0);

    // Negative control 1 (audible key leakage): silent main program (0.0) with a
    // loud 440 Hz stereo external key gated by the same alternating irregular blocks.
    // Any audible key leakage onto L or R produces nonzero output.
    let mut sine_key_l = vec![0.0; CLIP_LEN];
    let mut sine_key_r = vec![0.0; CLIP_LEN];
    for &(start, end, level) in &SEGMENTS {
        if level > 0.0 {
            for i in start..end {
                let phase = (i as f32) * 2.0 * std::f32::consts::PI * 440.0 / (SR as f32);
                sine_key_l[i] = level * phase.sin();
                sine_key_r[i] = level * phase.cos();
            }
        }
    }
    let leak_rig = Rig::new(0.0, sine_key_l, sine_key_r, true);
    let (leak_l, leak_r, leak_plan, leak_observed_key_peak) =
        render_with_schedule(&leak_rig, TOTAL_FRAMES, &prime_sched);
    assert_eq!(
        leak_plan
            .device_key_peak(leak_rig.device.id())
            .map(|(src, _)| src),
        Some(leak_rig.key_track)
    );
    assert!(
        leak_observed_key_peak > 0.79,
        "external key did not reach compressor detector in leakage negative control: peak={leak_observed_key_peak}"
    );
    let leak_max_l = leak_l.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    let leak_max_r = leak_r.iter().fold(0.0f32, |acc, &x| acc.max(x.abs()));
    let leak_nonzero = leak_l
        .iter()
        .chain(leak_r.iter())
        .filter(|&&x| x != 0.0)
        .count();
    assert_eq!(
        leak_nonzero, 0,
        "audible key leakage detected: nonzero={leak_nonzero}, max_l={leak_max_l}, max_r={leak_max_r}"
    );

    // Negative control 2 (silent external key): active main program (0.5) with
    // completely silent key across irregular render boundaries stays bit-exact dry.
    let silent_key = vec![0.0; CLIP_LEN];
    let silent_rig = Rig::new(MAIN, silent_key.clone(), silent_key, true);
    let (silent_l, silent_r, _silent_plan, silent_key_peak) =
        render_with_schedule(&silent_rig, TOTAL_FRAMES, &prime_sched);
    assert_eq!(silent_key_peak, 0.0);
    let silent_dry_mismatches = silent_l
        .iter()
        .filter(|&&x| x.to_bits() != MAIN.to_bits())
        .count();
    let silent_r_nonzero = silent_r.iter().filter(|&&x| x != 0.0).count();
    assert_eq!(
        silent_dry_mismatches, 0,
        "silent-key main deviated from dry"
    );
    assert_eq!(silent_r_nonzero, 0, "silent-key right channel was nonzero");

    eprintln!(
        "e24_controls routed_key_peak={routed_key_peak} routed_min_gain_db={routed_min_gain_db} unrouted_dry_mismatches={unrouted_dry_mismatches} leak_observed_key_peak={leak_observed_key_peak} leak_max_l={leak_max_l} leak_max_r={leak_max_r} leak_nonzero={leak_nonzero} silent_key_dry_mismatches={silent_dry_mismatches} silent_key_right_nonzero={silent_r_nonzero} allocation_free=1"
    );
}
