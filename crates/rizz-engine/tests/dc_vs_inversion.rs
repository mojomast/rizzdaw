//! E32 (#176): Distinguish DC bias from channel inversion with equal RMS.
//!
//! Renders equal-RMS stereo fixtures (`TARGET_RMS = 0.25`, `-12.0412 dBFS`)
//! through `OfflineRenderer` and `DspProcessorFactory` (`BuiltinKind::GainPan`)
//! under the real-time allocation guard, then compares engine `MeterFrame`,
//! `analysis::analyze`, `analysis::review::review`, `lowend::crest_db`, and
//! DC-removed stereo diagnostics.
//!
//! These tests pin current behavior only. They do not assert a production
//! defect or introduce new public contracts.

mod common;

use std::f64::consts::TAU;
use std::sync::Arc;

use common::*;
use rizz_core::engine_api::MeterTarget;
use rizz_core::{
    BuiltinKind, DeviceId, DeviceKind, DeviceSlot, ParamValues, Ticks, Track, TrackId,
};
use rizz_engine::analysis::lowend::crest_db;
use rizz_engine::analysis::review::{self, Signal, Tap};
use rizz_engine::analysis::{Analysis, analyze};
use rizz_engine::{DspProcessorFactory, NoPlugins, OfflineRenderer, RenderPlan, compile};

const BLOCK: usize = 1024;
const FRAMES: usize = 96_000; // 2.0 s at 48 kHz = 4 beats (1 bar) at 120 BPM
const DURATION_TICKS: i64 = 4 * BEAT;
const TONE_HZ: f64 = 1000.0; // Exact 2000 cycles in 96,000 samples at 48 kHz
const TARGET_RMS: f64 = 0.25;
// Expected RMS in dBFS: 20 * log10(0.25) = -12.041199826559248 dBFS
const EXPECTED_RMS_DBFS: f64 = -12.041_199_826_559_248;
// Sine peak for RMS = 0.25: 0.25 * sqrt(2) = 0.3535533905932738 (-9.030899869919436 dBFS)
const EXPECTED_SINE_PEAK: f64 = 0.25 * std::f64::consts::SQRT_2;
const EXPECTED_SINE_CREST_DB: f64 = 3.010_299_956_639_812;
const SNAPSHOT_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SignalClass {
    InPhaseAc,
    ChannelInvertedAc,
    SamePolarityDc,
    InvertedDc,
    MixedDcAndInvertedAc,
}

#[derive(Debug)]
struct SignalMetrics {
    mean_l: f64,
    mean_r: f64,
    rms_l: f64,
    rms_r: f64,
    ac_rms_l: f64,
    ac_rms_r: f64,
    mono_rms: f64,
    ac_mono_rms: f64,
    centered_corr: Option<f64>,
    meter_rms_l: f32,
    meter_rms_r: f32,
    meter_peak_l: f32,
    meter_peak_r: f32,
    analysis: Analysis,
    crest_db: f64,
    class: SignalClass,
}

fn sine_channel(amplitude: f64, sign: f64, dc_offset: f64) -> Vec<f32> {
    (0..FRAMES)
        .map(|n| {
            let phase = TAU * TONE_HZ * (n as f64) / f64::from(SR);
            (dc_offset + sign * amplitude * phase.sin()) as f32
        })
        .collect()
}

/// Centered track (`pan = 0.0`) with a centered `BuiltinKind::GainPan` insert
/// (`pan = 0.0`, `gain_db = 0.0`). Both stages apply constant-power centre gain
/// `1/sqrt(2)`, so net linear gain per channel is `0.5` (with `-0.5` on L when
/// `phase_invert_l = 1.0`).
fn gain_pan_track(media: rizz_core::MediaId, invert_left: bool) -> Track {
    let mut params = ParamValues::new();
    if invert_left {
        params = params.with("phase_invert_l", 1.0);
    }
    let fx = DeviceSlot::new(DeviceId::new(), DeviceKind::Builtin(BuiltinKind::GainPan))
        .with_params(params);
    track(vec![clip(media, 0, DURATION_TICKS)]).with_devices(vec![Arc::new(fx)])
}

fn compile_real_dsp(p: &Proj) -> RenderPlan {
    compile(
        &p.doc,
        &p.media,
        &DspProcessorFactory,
        &NoPlugins,
        cfg(BLOCK),
    )
    .unwrap()
}

#[derive(Debug, Clone, Copy)]
struct MeterSummary {
    rms_l: f32,
    rms_r: f32,
    peak_l: f32,
    peak_r: f32,
}

struct RenderedFixture {
    proj: Proj,
    plan: Arc<RenderPlan>,
    left: Vec<f32>,
    right: Vec<f32>,
    meter: MeterSummary,
}

fn render_fixture(left_in: Vec<f32>, right_in: Vec<f32>, invert_left: bool) -> RenderedFixture {
    let mut p = Proj::new();
    let media = p.add_media(vec![left_in, right_in]);
    p.add_track(gain_pan_track(media, invert_left));
    let plan = Arc::new(compile_real_dsp(&p));
    let mut renderer = OfflineRenderer::new(Arc::clone(&plan), BLOCK).unwrap();

    let mut left = vec![0.0_f32; FRAMES];
    let mut right = vec![0.0_f32; FRAMES];
    assert_no_alloc(|| renderer.render_into(&mut left, &mut right));

    let mut last_master = None;
    while let Some(frame) = renderer.handle_mut().pop_meter() {
        if frame.target == MeterTarget::Master {
            last_master = Some(frame);
        }
    }
    let master = last_master.expect("expected at least one master MeterFrame");
    RenderedFixture {
        proj: p,
        plan,
        left,
        right,
        meter: MeterSummary {
            rms_l: master.rms_l,
            rms_r: master.rms_r,
            peak_l: master.peak_l,
            peak_r: master.peak_r,
        },
    }
}

fn compute_metrics(left: &[f32], right: &[f32], meter: MeterSummary) -> SignalMetrics {
    let n = left.len() as f64;
    let mean_l = left.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
    let mean_r = right.iter().map(|&x| f64::from(x)).sum::<f64>() / n;
    let rms_l = (left.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / n).sqrt();
    let rms_r = (right.iter().map(|&x| f64::from(x).powi(2)).sum::<f64>() / n).sqrt();

    let mut ac_pow_l = 0.0_f64;
    let mut ac_pow_r = 0.0_f64;
    let mut ac_cross = 0.0_f64;
    let mut mono_pow = 0.0_f64;
    let mut ac_mono_pow = 0.0_f64;

    for (&l, &r) in left.iter().zip(right.iter()) {
        let lf = f64::from(l);
        let rf = f64::from(r);
        let dl = lf - mean_l;
        let dr = rf - mean_r;
        ac_pow_l += dl * dl;
        ac_pow_r += dr * dr;
        ac_cross += dl * dr;
        let m = 0.5 * (lf + rf);
        let ac_m = 0.5 * (dl + dr);
        mono_pow += m * m;
        ac_mono_pow += ac_m * ac_m;
    }

    let ac_rms_l = (ac_pow_l / n).sqrt();
    let ac_rms_r = (ac_pow_r / n).sqrt();
    let mono_rms = (mono_pow / n).sqrt();
    let ac_mono_rms = (ac_mono_pow / n).sqrt();
    let ac_norm = (ac_pow_l * ac_pow_r).sqrt();
    let centered_corr = (ac_norm > 1e-12).then(|| (ac_cross / ac_norm).clamp(-1.0, 1.0));

    let interleaved = left
        .iter()
        .zip(right.iter())
        .flat_map(|(&l, &r)| [Ok::<f64, &str>(f64::from(l)), Ok(f64::from(r))]);
    let analysis = analyze(SR, 2, None, interleaved).unwrap();
    let crest = crest_db(analysis.sample_peak_dbfs, analysis.rms_dbfs).unwrap();

    let has_dc = mean_l.abs() > 1e-3 || mean_r.abs() > 1e-3;
    let has_ac = ac_rms_l > 1e-3 || ac_rms_r > 1e-3;
    let class = match (has_dc, has_ac) {
        (false, true) => {
            if analysis.stereo_correlation.unwrap_or(0.0) < -0.5 {
                SignalClass::ChannelInvertedAc
            } else {
                SignalClass::InPhaseAc
            }
        }
        (true, false) => {
            if analysis.stereo_correlation.unwrap_or(0.0) < -0.5 {
                SignalClass::InvertedDc
            } else {
                SignalClass::SamePolarityDc
            }
        }
        (true, true) => {
            if centered_corr.unwrap_or(0.0) < -0.5 {
                SignalClass::MixedDcAndInvertedAc
            } else {
                SignalClass::SamePolarityDc
            }
        }
        (false, false) => SignalClass::InPhaseAc,
    };

    SignalMetrics {
        mean_l,
        mean_r,
        rms_l,
        rms_r,
        ac_rms_l,
        ac_rms_r,
        mono_rms,
        ac_mono_rms,
        centered_corr,
        meter_rms_l: meter.rms_l,
        meter_rms_r: meter.rms_r,
        meter_peak_l: meter.peak_l,
        meter_peak_r: meter.peak_r,
        analysis,
        crest_db: crest,
        class,
    }
}

fn approx_f64(actual: f64, expected: f64, tol: f64, label: &str) {
    assert!(
        (actual - expected).abs() <= tol,
        "{label}: expected {expected:.8}, observed {actual:.8} (tol {tol})"
    );
}

#[test]
fn equal_rms_dc_bias_and_channel_inversion_are_distinguished() {
    assert!(alloc_guard::is_installed());

    // Source amplitudes are 2x target because GainPan(pan=0) * Track(pan=0) = 0.5.
    let sine_in_amp = 2.0 * EXPECTED_SINE_PEAK;
    let dc_in = 2.0 * TARGET_RMS as f32;

    let f_in = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        false,
    );
    let f_inv = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        true,
    );
    let f_dc = render_fixture(dc(dc_in, FRAMES), dc(dc_in, FRAMES), false);
    let f_idc = render_fixture(dc(dc_in, FRAMES), dc(dc_in, FRAMES), true);

    let cases = [
        (
            "in_phase_ac",
            compute_metrics(&f_in.left, &f_in.right, f_in.meter),
        ),
        (
            "inverted_ac",
            compute_metrics(&f_inv.left, &f_inv.right, f_inv.meter),
        ),
        (
            "same_polarity_dc",
            compute_metrics(&f_dc.left, &f_dc.right, f_dc.meter),
        ),
        (
            "inverted_dc",
            compute_metrics(&f_idc.left, &f_idc.right, f_idc.meter),
        ),
    ];

    for (name, m) in &cases {
        eprintln!(
            "E32 case={name} class={:?} rms_dbfs={:.6} meter_rms=({:.6},{:.6}) meter_peak=({:.6},{:.6}) \
             peak={:.6} crest_db={:.6} mean=({:.6},{:.6}) ac_rms=({:.6},{:.6}) \
             mono_rms={:.6} corr={:?} centered_corr={:?} lufs={:?}",
            m.class,
            m.analysis.rms_dbfs.unwrap(),
            m.meter_rms_l,
            m.meter_rms_r,
            m.meter_peak_l,
            m.meter_peak_r,
            m.analysis.sample_peak,
            m.crest_db,
            m.mean_l,
            m.mean_r,
            m.ac_rms_l,
            m.ac_rms_r,
            m.mono_rms,
            m.analysis.stereo_correlation,
            m.centered_corr,
            m.analysis.integrated_lufs,
        );

        // Equal RMS across all four fixtures in both offline analysis and RT MeterFrame.
        approx_f64(m.rms_l, TARGET_RMS, 1e-5, &format!("{name} rms_l"));
        approx_f64(m.rms_r, TARGET_RMS, 1e-5, &format!("{name} rms_r"));
        approx_f64(
            m.analysis.rms_dbfs.unwrap(),
            EXPECTED_RMS_DBFS,
            1e-4,
            &format!("{name} rms_dbfs"),
        );
        approx_f64(
            f64::from(m.meter_rms_l),
            TARGET_RMS,
            1e-4,
            &format!("{name} meter_rms_l"),
        );
        approx_f64(
            f64::from(m.meter_rms_r),
            TARGET_RMS,
            1e-4,
            &format!("{name} meter_rms_r"),
        );
        assert_eq!(m.analysis.clipped_samples, 0);
    }

    let in_ac = &cases[0].1;
    let inv_ac = &cases[1].1;
    let pos_dc = &cases[2].1;
    let inv_dc = &cases[3].1;

    // 1) In-phase AC reference
    assert_eq!(in_ac.class, SignalClass::InPhaseAc);
    approx_f64(in_ac.mean_l, 0.0, 1e-6, "in_phase_ac mean_l");
    approx_f64(in_ac.mean_r, 0.0, 1e-6, "in_phase_ac mean_r");
    approx_f64(in_ac.ac_rms_l, TARGET_RMS, 1e-5, "in_phase_ac ac_rms_l");
    approx_f64(
        in_ac.crest_db,
        EXPECTED_SINE_CREST_DB,
        1e-3,
        "in_phase_ac crest_db",
    );
    approx_f64(in_ac.mono_rms, TARGET_RMS, 1e-5, "in_phase_ac mono_rms");
    approx_f64(
        in_ac.analysis.stereo_correlation.unwrap(),
        1.0,
        1e-6,
        "in_phase_ac corr",
    );
    assert!(
        !in_ac
            .analysis
            .advice
            .iter()
            .any(|s| s.contains("cancel in mono")),
        "in-phase AC must not trigger mono-cancellation advice"
    );

    // 2) Channel-inverted AC
    assert_eq!(inv_ac.class, SignalClass::ChannelInvertedAc);
    approx_f64(inv_ac.mean_l, 0.0, 1e-6, "inverted_ac mean_l");
    approx_f64(inv_ac.mean_r, 0.0, 1e-6, "inverted_ac mean_r");
    approx_f64(inv_ac.ac_rms_l, TARGET_RMS, 1e-5, "inverted_ac ac_rms_l");
    approx_f64(
        inv_ac.crest_db,
        EXPECTED_SINE_CREST_DB,
        1e-3,
        "inverted_ac crest_db",
    );
    approx_f64(inv_ac.mono_rms, 0.0, 1e-6, "inverted_ac mono_rms");
    approx_f64(
        inv_ac.analysis.stereo_correlation.unwrap(),
        -1.0,
        1e-6,
        "inverted_ac corr",
    );
    assert!(
        inv_ac
            .analysis
            .advice
            .iter()
            .any(|s| s.contains("cancel in mono")),
        "channel-inverted AC must trigger mono-cancellation advice"
    );

    // 3) Same-polarity DC bias
    assert_eq!(pos_dc.class, SignalClass::SamePolarityDc);
    approx_f64(pos_dc.mean_l, TARGET_RMS, 1e-5, "same_polarity_dc mean_l");
    approx_f64(pos_dc.mean_r, TARGET_RMS, 1e-5, "same_polarity_dc mean_r");
    approx_f64(pos_dc.ac_rms_l, 0.0, 1e-6, "same_polarity_dc ac_rms_l");
    approx_f64(pos_dc.crest_db, 0.0, 1e-4, "same_polarity_dc crest_db");
    approx_f64(
        pos_dc.mono_rms,
        TARGET_RMS,
        1e-5,
        "same_polarity_dc mono_rms",
    );
    approx_f64(
        pos_dc.analysis.stereo_correlation.unwrap(),
        1.0,
        1e-6,
        "same_polarity_dc corr",
    );
    assert_eq!(pos_dc.centered_corr, None);
    assert!(
        !pos_dc
            .analysis
            .advice
            .iter()
            .any(|s| s.contains("cancel in mono")),
        "same-polarity DC must not trigger mono-cancellation advice"
    );

    // 4) Opposite-polarity (channel-inverted) DC bias
    assert_eq!(inv_dc.class, SignalClass::InvertedDc);
    approx_f64(inv_dc.mean_l, -TARGET_RMS, 1e-5, "inverted_dc mean_l");
    approx_f64(inv_dc.mean_r, TARGET_RMS, 1e-5, "inverted_dc mean_r");
    approx_f64(inv_dc.ac_rms_l, 0.0, 1e-6, "inverted_dc ac_rms_l");
    approx_f64(inv_dc.crest_db, 0.0, 1e-4, "inverted_dc crest_db");
    approx_f64(inv_dc.mono_rms, 0.0, 1e-6, "inverted_dc mono_rms");
    approx_f64(
        inv_dc.analysis.stereo_correlation.unwrap(),
        -1.0,
        1e-6,
        "inverted_dc corr",
    );
    assert_eq!(inv_dc.centered_corr, None);
    assert!(
        inv_dc
            .analysis
            .advice
            .iter()
            .any(|s| s.contains("cancel in mono")),
        "inverted DC has -1.0 correlation and triggers mono-cancellation advice"
    );
}

#[test]
fn review_report_separates_dc_bias_and_channel_inversion_across_momentary_windows() {
    assert!(alloc_guard::is_installed());

    let sine_in_amp = 2.0 * EXPECTED_SINE_PEAK;
    let dc_in = 2.0 * TARGET_RMS as f32;

    let f_in = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        false,
    );
    let f_inv = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        true,
    );
    let f_dc = render_fixture(dc(dc_in, FRAMES), dc(dc_in, FRAMES), false);
    let f_idc = render_fixture(dc(dc_in, FRAMES), dc(dc_in, FRAMES), true);

    let run_review = |f: &RenderedFixture| {
        let sig = [Signal {
            tap: Tap::Master,
            left: &f.left,
            right: Some(&f.right),
        }];
        review::review(
            SNAPSHOT_ID,
            &f.proj.doc,
            &f.plan,
            Ticks(0)..Ticks(DURATION_TICKS),
            &sig,
            &[],
            || false,
        )
        .unwrap()
    };

    let rep_in = run_review(&f_in);
    let rep_inv = run_review(&f_inv);
    let rep_dc = run_review(&f_dc);
    let rep_idc = run_review(&f_idc);

    for (name, rep) in [
        ("in_phase_ac", &rep_in),
        ("inverted_ac", &rep_inv),
        ("same_polarity_dc", &rep_dc),
        ("inverted_dc", &rep_idc),
    ] {
        let lvl = &rep.audio[0];
        let steady: Vec<Option<f64>> = lvl
            .momentary
            .iter()
            .filter(|w| w.start_frame >= 48_000)
            .map(|w| w.lufs)
            .collect();
        eprintln!(
            "E32 review={name} rms_dbfs={:.6} corr={:?} integrated_lufs={:?} warnings={:?} \
             unavailable={:?} momentary_count={} first_lufs={:?} last_lufs={:?}",
            lvl.rms_dbfs.unwrap(),
            lvl.stereo_correlation,
            lvl.integrated_lufs,
            lvl.warnings,
            lvl.unavailable,
            lvl.momentary_window_count,
            lvl.momentary.first().and_then(|w| w.lufs),
            steady.last().copied().flatten(),
        );
        approx_f64(
            lvl.rms_dbfs.unwrap(),
            EXPECTED_RMS_DBFS,
            1e-4,
            &format!("review {name} rms_dbfs"),
        );
        assert_eq!(lvl.momentary_window_count, 17);
    }

    // Warnings pin polarity inversion (-1.0) vs positive correlation (+1.0).
    assert!(!rep_in.audio[0].warnings.contains(&"negative_correlation"));
    assert!(rep_inv.audio[0].warnings.contains(&"negative_correlation"));
    assert!(!rep_dc.audio[0].warnings.contains(&"negative_correlation"));
    assert!(rep_idc.audio[0].warnings.contains(&"negative_correlation"));

    // AC fixtures sustain steady-state K-weighted loudness near -9.03 LUFS across
    // all steady-state 400 ms momentary windows (start_frame >= 48_000).
    for (name, rep) in [("in_phase_ac", &rep_in), ("inverted_ac", &rep_inv)] {
        let lvl = &rep.audio[0];
        approx_f64(
            lvl.integrated_lufs.unwrap(),
            -9.03,
            0.15,
            &format!("{name} integrated_lufs"),
        );
        for w in lvl.momentary.iter().filter(|w| w.start_frame >= 48_000) {
            approx_f64(
                w.lufs.expect("AC steady-state momentary LUFS must exist"),
                -9.03,
                0.15,
                &format!("{name} steady momentary lufs"),
            );
        }
    }

    // Pure DC fixtures decay under BS.1770-5 K-weighting high-pass: after the
    // initial onset transient, every steady-state 400 ms momentary window
    // (start_frame >= 48_000) falls far below the -70 LUFS absolute gate.
    for (name, rep) in [("same_polarity_dc", &rep_dc), ("inverted_dc", &rep_idc)] {
        let lvl = &rep.audio[0];
        for w in lvl.momentary.iter().filter(|w| w.start_frame >= 48_000) {
            if let Some(lufs) = w.lufs {
                assert!(
                    lufs < -100.0,
                    "{name} steady-state DC momentary window should be deeply attenuated (< -100 LUFS), got {lufs}"
                );
            }
        }
    }
}

#[test]
fn same_polarity_dc_bias_masks_inverted_ac_in_uncentered_stereo_correlation() {
    assert!(alloc_guard::is_installed());

    // Equal total RMS = 0.25 with d = 0.20 same-polarity DC and inverted 1 kHz AC:
    // a = sqrt(2 * (0.25^2 - 0.20^2)) = sqrt(0.045) = 0.21213203435596426.
    // Exact uncentered L/R correlation = (d^2 - a^2/2) / (d^2 + a^2/2)
    //                                  = (0.04 - 0.0225) / 0.0625 = +0.28.
    let dc_out = 0.20_f64;
    let ac_out_amp = (2.0 * (TARGET_RMS * TARGET_RMS - dc_out * dc_out)).sqrt();
    let expected_uncentered_corr =
        (dc_out * dc_out - 0.5 * ac_out_amp * ac_out_amp) / (TARGET_RMS * TARGET_RMS);

    let f = render_fixture(
        sine_channel(2.0 * ac_out_amp, -1.0, 2.0 * dc_out),
        sine_channel(2.0 * ac_out_amp, 1.0, 2.0 * dc_out),
        false,
    );
    let m = compute_metrics(&f.left, &f.right, f.meter);

    let sig = [Signal {
        tap: Tap::Master,
        left: &f.left,
        right: Some(&f.right),
    }];
    let rep = review::review(
        SNAPSHOT_ID,
        &f.proj.doc,
        &f.plan,
        Ticks(0)..Ticks(DURATION_TICKS),
        &sig,
        &[],
        || false,
    )
    .unwrap();

    eprintln!(
        "E32 composite rms_dbfs={:.6} expected_uncentered_corr={:.6} observed_corr={:.6} \
         centered_corr={:.6} mean=({:.6},{:.6}) mono_rms={:.6} ac_mono_rms={:.6} warnings={:?}",
        m.analysis.rms_dbfs.unwrap(),
        expected_uncentered_corr,
        m.analysis.stereo_correlation.unwrap(),
        m.centered_corr.unwrap(),
        m.mean_l,
        m.mean_r,
        m.mono_rms,
        m.ac_mono_rms,
        rep.audio[0].warnings,
    );

    assert_eq!(m.class, SignalClass::MixedDcAndInvertedAc);
    approx_f64(
        m.analysis.rms_dbfs.unwrap(),
        EXPECTED_RMS_DBFS,
        1e-4,
        "composite rms_dbfs",
    );
    approx_f64(m.mean_l, dc_out, 1e-5, "composite mean_l");
    approx_f64(m.mean_r, dc_out, 1e-5, "composite mean_r");
    approx_f64(
        m.analysis.stereo_correlation.unwrap(),
        expected_uncentered_corr,
        1e-5,
        "composite uncentered stereo_correlation",
    );
    approx_f64(
        m.centered_corr.unwrap(),
        -1.0,
        1e-6,
        "composite centered_corr",
    );
    approx_f64(m.mono_rms, dc_out, 1e-5, "composite mono_rms");
    approx_f64(m.ac_mono_rms, 0.0, 1e-6, "composite ac_mono_rms");
    // Uncentered correlation is +0.28 > 0, so current advice/review warnings do not fire.
    assert!(
        !m.analysis
            .advice
            .iter()
            .any(|s| s.contains("cancel in mono"))
    );
    assert!(!rep.audio[0].warnings.contains(&"negative_correlation"));
}

#[test]
fn post_fader_stem_taps_preserve_equal_rms_dc_and_inversion_without_allocations() {
    assert!(alloc_guard::is_installed());

    let sine_in_amp = 2.0 * EXPECTED_SINE_PEAK;
    let dc_in = 2.0 * TARGET_RMS as f32;

    let mut p = Proj::new();
    let dc_media = p.add_media(vec![dc(dc_in, FRAMES), dc(dc_in, FRAMES)]);
    let ac_media = p.add_media(vec![
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
    ]);
    let dc_track = p.add_track(gain_pan_track(dc_media, false));
    let inv_track = p.add_track(gain_pan_track(ac_media, true));

    let plan = Arc::new(compile_real_dsp(&p));
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();

    let mut master_l = vec![0.0_f32; BLOCK];
    let mut master_r = vec![0.0_f32; BLOCK];
    let mut dc_block = vec![[0.0_f32; 2]; BLOCK];
    let mut inv_block = vec![[0.0_f32; 2]; BLOCK];

    let mut dc_l = Vec::with_capacity(FRAMES);
    let mut dc_r = Vec::with_capacity(FRAMES);
    let mut inv_l = Vec::with_capacity(FRAMES);
    let mut inv_r = Vec::with_capacity(FRAMES);

    let mut offset = 0;
    while offset < FRAMES {
        let n = BLOCK.min(FRAMES - offset);
        {
            let mut taps: [(TrackId, &mut [[f32; 2]]); 2] = [
                (dc_track, &mut dc_block[..n]),
                (inv_track, &mut inv_block[..n]),
            ];
            assert_no_alloc(|| {
                renderer
                    .render_taps_block(&mut master_l[..n], &mut master_r[..n], &mut taps)
                    .unwrap()
            });
        }
        for pair in &dc_block[..n] {
            dc_l.push(pair[0]);
            dc_r.push(pair[1]);
        }
        for pair in &inv_block[..n] {
            inv_l.push(pair[0]);
            inv_r.push(pair[1]);
        }
        offset += n;
    }

    let zero_meter = MeterSummary {
        rms_l: 0.0,
        rms_r: 0.0,
        peak_l: 0.0,
        peak_r: 0.0,
    };
    let dc_m = compute_metrics(&dc_l, &dc_r, zero_meter);
    let inv_m = compute_metrics(&inv_l, &inv_r, zero_meter);

    assert_eq!(dc_m.class, SignalClass::SamePolarityDc);
    assert_eq!(inv_m.class, SignalClass::ChannelInvertedAc);
    approx_f64(
        dc_m.analysis.rms_dbfs.unwrap(),
        EXPECTED_RMS_DBFS,
        1e-4,
        "dc stem rms_dbfs",
    );
    approx_f64(
        inv_m.analysis.rms_dbfs.unwrap(),
        EXPECTED_RMS_DBFS,
        1e-4,
        "inv stem rms_dbfs",
    );
    approx_f64(dc_m.mean_l, TARGET_RMS, 1e-5, "dc stem mean_l");
    approx_f64(inv_m.mean_l, 0.0, 1e-6, "inv stem mean_l");
    approx_f64(
        dc_m.analysis.stereo_correlation.unwrap(),
        1.0,
        1e-6,
        "dc stem corr",
    );
    approx_f64(
        inv_m.analysis.stereo_correlation.unwrap(),
        -1.0,
        1e-6,
        "inv stem corr",
    );
}

#[test]
fn negative_controls_prove_classifier_comparator_and_alloc_guard_sensitivity() {
    // Negative control 1: allocation guard observes real alloc + dealloc.
    assert!(alloc_guard::is_installed());
    let ((), alloc_calls) = alloc_guard::count_allocations(|| {
        let mut v = Vec::with_capacity(64);
        v.push(std::hint::black_box(42_u64));
        drop(std::hint::black_box(v));
    });
    assert!(
        alloc_calls >= 2,
        "allocation guard failed to observe alloc+dealloc (got {alloc_calls})"
    );

    // Negative control 2: polarity toggle on identical AC media flips correlation
    // and mono cancellation while preserving exact RMS.
    let sine_in_amp = 2.0 * EXPECTED_SINE_PEAK;
    let f0 = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        false,
    );
    let f1 = render_fixture(
        sine_channel(sine_in_amp, 1.0, 0.0),
        sine_channel(sine_in_amp, 1.0, 0.0),
        true,
    );
    let ref_m = compute_metrics(&f0.left, &f0.right, f0.meter);
    let flip_m = compute_metrics(&f1.left, &f1.right, f1.meter);
    assert_eq!(ref_m.class, SignalClass::InPhaseAc);
    assert_eq!(flip_m.class, SignalClass::ChannelInvertedAc);
    assert!(
        (ref_m.analysis.rms_dbfs.unwrap() - flip_m.analysis.rms_dbfs.unwrap()).abs() < 1e-5,
        "polarity flip should preserve RMS"
    );
    assert!(
        ref_m.analysis.stereo_correlation.unwrap() > 0.999
            && flip_m.analysis.stereo_correlation.unwrap() < -0.999
    );

    // Negative control 3: small DC perturbation (0.01) on in-phase AC is detected
    // by the mean estimator (does not pass vacuously).
    let small_dc = 0.01_f64;
    let fd = render_fixture(
        sine_channel(sine_in_amp, 1.0, 2.0 * small_dc),
        sine_channel(sine_in_amp, 1.0, 2.0 * small_dc),
        false,
    );
    let dc_pert = compute_metrics(&fd.left, &fd.right, fd.meter);
    approx_f64(
        dc_pert.mean_l,
        small_dc,
        1e-5,
        "small DC perturbation mean_l",
    );
    approx_f64(
        dc_pert.mean_r,
        small_dc,
        1e-5,
        "small DC perturbation mean_r",
    );
    assert_ne!(dc_pert.class, SignalClass::InPhaseAc);
}
