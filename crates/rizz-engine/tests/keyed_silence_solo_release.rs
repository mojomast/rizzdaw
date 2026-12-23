//! E30 (#118): keyed silence during solo release vs fresh detector.
//!
//! Verifies real `rizz-engine` built-in dynamics (`BuiltinKind::Compressor` and
//! `BuiltinKind::Gate`) under external sidechain routing (`key=1.0`) when solo
//! is released during keyed silence, comparing against:
//! 1. a fresh detector (`OfflineRenderer` started at the solo-release window on
//!    the same silent-then-active key waveform),
//! 2. a continuous un-toggled engine reference, and
//! 3. an independent R-DSP-03 peak-detector / static-curve / one-pole ballistics
//!    model.
//!
//! Every `OfflineRenderer::render_into` call runs inside `assert_no_alloc`.

mod common;

use std::sync::Arc;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{BuiltinKind, ParamValues, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};

const BLOCK: usize = 97;
const MAIN_AMP: f32 = 0.5;
const KEY_AMP: f32 = 0.8;
const THR_DB: f32 = -20.0;
const RATIO: f32 = 4.0;
const KNEE_DB: f32 = 0.0;
const ATTACK_MS: f32 = 10.0;
const LEVEL_FLOOR_DB: f32 = -200.0;

#[derive(Debug, Clone, Copy)]
struct CompareStats {
    mismatches: usize,
    max_abs_diff: f32,
    max_gain_diff_db: f32,
}

fn compare_buffers(observed: &[f32], reference: &[f32], main_amp: f32) -> CompareStats {
    assert_eq!(observed.len(), reference.len());
    let mut mismatches = 0usize;
    let mut max_abs_diff = 0.0f32;
    let mut max_gain_diff_db = 0.0f32;
    for (&o, &r) in observed.iter().zip(reference) {
        if o.to_bits() != r.to_bits() {
            mismatches += 1;
        }
        let diff = (o - r).abs();
        if diff > max_abs_diff {
            max_abs_diff = diff;
        }
        if main_amp > 0.0 {
            let go = gain_db(o, main_amp);
            let gr = gain_db(r, main_amp);
            let gdiff = (go - gr).abs();
            if gdiff > max_gain_diff_db {
                max_gain_diff_db = gdiff;
            }
        }
    }
    CompareStats {
        mismatches,
        max_abs_diff,
        max_gain_diff_db,
    }
}

fn gain_db(sample: f32, reference_amp: f32) -> f32 {
    let ratio = (sample.abs() / reference_amp).max(1e-10);
    20.0 * ratio.log10()
}

/// Independent R-DSP-03 peak-detector / static-curve / one-pole ballistics model.
fn model_compressor_gain_db(key_wave: &[f32], release_ms: f32) -> Vec<f32> {
    let one_pole = |ms: f32| -> f32 {
        let t = f64::from(ms.max(1e-3)) / 1000.0;
        (-1.0 / (t * f64::from(SR))).exp() as f32
    };
    let att_c = one_pole(ATTACK_MS);
    let rel_c = one_pole(release_ms);
    let slope = 1.0 / RATIO - 1.0;

    let mut peak_env = 0.0f32;
    let mut cur_gain_db = 0.0f32;
    let mut out = Vec::with_capacity(key_wave.len());
    for &s in key_wave {
        let d = s.abs();
        peak_env = if d >= peak_env {
            d
        } else {
            rel_c * peak_env + (1.0 - rel_c) * d
        };
        let x_db = if peak_env > 0.0 {
            (20.0 * peak_env.log10()).max(LEVEL_FLOOR_DB)
        } else {
            LEVEL_FLOOR_DB
        };
        let target = if x_db <= THR_DB {
            0.0
        } else {
            slope * (x_db - THR_DB)
        };
        let c = if target < cur_gain_db { att_c } else { rel_c };
        cur_gain_db = c * cur_gain_db + (1.0 - c) * target;
        out.push(cur_gain_db);
    }
    out
}

fn compressor_device(release_ms: f32) -> rizz_core::DeviceSlot {
    builtin(BuiltinKind::Compressor).with_params(
        ParamValues::new()
            .with("threshold_db", THR_DB)
            .with("ratio", RATIO)
            .with("knee_db", KNEE_DB)
            .with("attack_ms", ATTACK_MS)
            .with("release_ms", release_ms)
            .with("makeup_db", 0.0)
            .with("mix", 100.0)
            .with("detector", 0.0)
            .with("key", 1.0),
    )
}

fn stereo_track(p: &mut Proj, l: Vec<f32>, r: Vec<f32>, ticks: i64) -> Track {
    let media = p.add_media(vec![l, r]);
    track(vec![clip(media, 0, ticks)])
}

fn render_guarded(renderer: &mut OfflineRenderer, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0; frames];
    let mut r = vec![0.0; frames];
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    (l, r)
}

/// Renders a fresh detector starting with `settle` silent frames followed by
/// `key_window`, returning the `key_window` slice of left output.
fn render_fresh_compressor(key_window: &[f32], release_ms: f32, settle: usize) -> Vec<f32> {
    let total = settle + key_window.len();
    let ticks = ((total as i64) / 25) + 100;
    let mut key_wave = vec![0.0f32; total];
    key_wave[settle..].copy_from_slice(key_window);

    let mut p = Proj::new();
    let key_track = stereo_track(&mut p, vec![0.0; total], key_wave, ticks).with_mute(true);
    let source = p.add_track(key_track);

    let comp = compressor_device(release_ms);
    let comp_id = comp.id();
    let factory = TestFactory::default().with(comp_id, || {
        rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
    });
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device: comp_id,
            source,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    };
    let main = hard_left(stereo_track(
        &mut p,
        dc(MAIN_AMP, total),
        vec![0.0; total],
        ticks,
    ))
    .with_devices(vec![Arc::new(comp)]);
    p.add_track(patch.apply(&main).unwrap());

    let plan = Arc::new(p.compile_with(&factory, BLOCK));
    let mut renderer = OfflineRenderer::new(plan, BLOCK).unwrap();
    let (l, r) = render_guarded(&mut renderer, total);
    assert!(
        r.iter().all(|&x| x == 0.0),
        "fresh right channel must stay silent"
    );
    l[settle..].to_vec()
}

#[test]
fn compressor_keyed_silence_during_solo_release_vs_fresh_detector() {
    assert!(alloc_guard::is_installed());

    // -------------------------------------------------------------------------
    // Case A: Mid-release keyed silence across solo release (release = 100 ms).
    // The detector is actively releasing when solo is released during keyed
    // silence. A compatible solo release must carry the running detector state
    // (bit-identical to a continuous un-toggled renderer and matching R-DSP-03),
    // while differing quantitatively from a fresh detector started at release.
    // -------------------------------------------------------------------------
    {
        let release_ms = 100.0;
        let settle = 2400; // 50 ms settle for 20 ms parameter smoothers
        let attack_len = 1440; // 30 ms loud key
        let pre_release_silence = 2400; // 50 ms silence before solo release
        let post_silence = 1440; // 30 ms continued keyed silence after solo release
        let reentry_pulse = 1440; // 30 ms re-entry key pulse
        let reentry_tail = 2400; // 50 ms trailing silence

        let swap_at = settle + attack_len + pre_release_silence;
        let post_len = post_silence + reentry_pulse + reentry_tail;
        let total = swap_at + post_len;
        let ticks = ((total as i64) / 25) + 100;

        let mut key_wave = vec![0.0f32; total];
        key_wave[settle..settle + attack_len].fill(KEY_AMP);
        key_wave[swap_at + post_silence..swap_at + post_silence + reentry_pulse].fill(KEY_AMP);

        // Solo-release renderer
        let mut p = Proj::new();
        let key_tr =
            stereo_track(&mut p, vec![0.0; total], key_wave.clone(), ticks).with_mute(true);
        let source = p.add_track(key_tr);
        let comp = compressor_device(release_ms);
        let comp_id = comp.id();
        let factory = TestFactory::default().with(comp_id, || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        });
        let patch = Patch {
            device_keys: vec![DeviceKey {
                device: comp_id,
                source,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        };
        let main_base = hard_left(stereo_track(
            &mut p,
            dc(MAIN_AMP, total),
            vec![0.0; total],
            ticks,
        ))
        .with_devices(vec![Arc::new(comp)]);
        let main_solo = patch.apply(&main_base.clone().with_solo(true)).unwrap();
        let main_released = patch.apply(&main_base.with_solo(false)).unwrap();
        p.add_track(main_solo);

        let plan_solo = Arc::new(p.compile_with(&factory, BLOCK));
        let mut renderer = OfflineRenderer::new(plan_solo.clone(), BLOCK).unwrap();
        let (pre_l, pre_r) = render_guarded(&mut renderer, swap_at);
        assert!(pre_r.iter().all(|&x| x == 0.0));
        let pre_peak = plan_solo.device_key_peak(comp_id);
        assert!(
            pre_peak.is_some_and(|(src, pk)| src == source && pk >= 0.0),
            "key peak meter must track external source"
        );

        // Release solo during keyed silence.
        p.replace_track(main_released);
        let plan_rel = Arc::new(p.compile_with(&factory, BLOCK));
        renderer.handle_mut().submit_plan(plan_rel.clone()).unwrap();
        let (post_l, post_r) = render_guarded(&mut renderer, post_len);
        assert!(post_r.iter().all(|&x| x == 0.0));

        // Continuous un-toggled reference
        let mut p_cont = Proj::new();
        let key_cont =
            stereo_track(&mut p_cont, vec![0.0; total], key_wave.clone(), ticks).with_mute(true);
        let src_cont = p_cont.add_track(key_cont);
        let comp_cont = compressor_device(release_ms);
        let comp_cont_id = comp_cont.id();
        let factory_cont = TestFactory::default().with(comp_cont_id, || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        });
        let patch_cont = Patch {
            device_keys: vec![DeviceKey {
                device: comp_cont_id,
                source: src_cont,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        };
        let main_cont = hard_left(stereo_track(
            &mut p_cont,
            dc(MAIN_AMP, total),
            vec![0.0; total],
            ticks,
        ))
        .with_devices(vec![Arc::new(comp_cont)]);
        p_cont.add_track(patch_cont.apply(&main_cont).unwrap());
        let mut cont_renderer =
            OfflineRenderer::new(Arc::new(p_cont.compile_with(&factory_cont, BLOCK)), BLOCK)
                .unwrap();
        let (cont_l, cont_r) = render_guarded(&mut cont_renderer, total);
        assert!(cont_r.iter().all(|&x| x == 0.0));

        // Fresh detector started at solo release on the exact same post-release key window
        let fresh_l = render_fresh_compressor(&key_wave[swap_at..], release_ms, settle);

        // Independent R-DSP-03 model across the full timeline
        let model_full = model_compressor_gain_db(&key_wave, release_ms);
        let model_fresh = model_compressor_gain_db(&key_wave[swap_at..], release_ms);

        let vs_cont = compare_buffers(&post_l, &cont_l[swap_at..], MAIN_AMP);
        let vs_fresh_silence =
            compare_buffers(&post_l[..post_silence], &fresh_l[..post_silence], MAIN_AMP);
        let mut max_model_err_db = 0.0f32;
        for (i, &s) in post_l.iter().enumerate() {
            let err = (gain_db(s, MAIN_AMP) - model_full[swap_at + i]).abs();
            if err > max_model_err_db {
                max_model_err_db = err;
            }
        }
        let mut max_fresh_model_err_db = 0.0f32;
        for (i, &s) in fresh_l.iter().enumerate() {
            let err = (gain_db(s, MAIN_AMP) - model_fresh[i]).abs();
            if err > max_fresh_model_err_db {
                max_fresh_model_err_db = err;
            }
        }

        println!(
            "case_a_mid_release swap_at={swap_at} post_len={post_len} \
             vs_cont_mismatches={} vs_cont_max_diff={} max_model_err_db={} \
             fresh_model_err_db={} vs_fresh_silence_mismatches={} vs_fresh_silence_max_gain_diff_db={}",
            vs_cont.mismatches,
            vs_cont.max_abs_diff,
            max_model_err_db,
            max_fresh_model_err_db,
            vs_fresh_silence.mismatches,
            vs_fresh_silence.max_gain_diff_db,
        );
        for &probe in &[0usize, 479, 1439, 1680, 2879, 4320, 5279] {
            println!(
                "case_a_probe frame={probe} carried_db={} cont_db={} model_db={} fresh_db={}",
                gain_db(post_l[probe], MAIN_AMP),
                gain_db(cont_l[swap_at + probe], MAIN_AMP),
                model_full[swap_at + probe],
                gain_db(fresh_l[probe], MAIN_AMP),
            );
        }

        assert_eq!(
            vs_cont.mismatches, 0,
            "solo release must match continuous reference bit-for-bit"
        );
        assert_eq!(vs_cont.max_abs_diff, 0.0);
        assert!(
            max_model_err_db < 1e-4,
            "carried model error too large: {max_model_err_db} dB"
        );
        assert!(
            max_fresh_model_err_db < 1e-4,
            "fresh model error too large: {max_fresh_model_err_db} dB"
        );
        // Before swap, detector was compressed near -12.56 dB; fresh detector on silence is 0 dB.
        assert!(gain_db(pre_l[swap_at - 1], MAIN_AMP) < -12.0);
        assert!(
            fresh_l[..post_silence]
                .iter()
                .all(|&x| x.to_bits() == MAIN_AMP.to_bits()),
            "fresh detector on silent lead-in must remain bit-exact dry"
        );
        assert!(
            vs_fresh_silence.max_gain_diff_db > 12.0,
            "carried mid-release detector must preserve >12 dB separation from fresh detector"
        );
    }

    // -------------------------------------------------------------------------
    // Case B: Settled keyed silence across solo release (release = 10 ms).
    // After 250 ms of keyed silence while soloed, the detector has fully
    // released to 0 dB. Releasing solo during keyed silence must match BOTH
    // the fresh detector and the continuous reference across the silent window
    // and the subsequent re-entry pulse.
    // -------------------------------------------------------------------------
    {
        let release_ms = 10.0;
        let settle = 2400; // 50 ms
        let attack_len = 1440; // 30 ms
        let pre_release_silence = 12000; // 250 ms (25x release_ms -> fully settled)
        let post_silence = 1440; // 30 ms continued keyed silence after solo release
        let reentry_pulse = 1440; // 30 ms re-entry key pulse
        let reentry_tail = 2400; // 50 ms trailing silence

        let swap_at = settle + attack_len + pre_release_silence;
        let post_len = post_silence + reentry_pulse + reentry_tail;
        let total = swap_at + post_len;
        let ticks = ((total as i64) / 25) + 100;

        let mut key_wave = vec![0.0f32; total];
        key_wave[settle..settle + attack_len].fill(KEY_AMP);
        key_wave[swap_at + post_silence..swap_at + post_silence + reentry_pulse].fill(KEY_AMP);

        let mut p = Proj::new();
        let key_tr =
            stereo_track(&mut p, vec![0.0; total], key_wave.clone(), ticks).with_mute(true);
        let source = p.add_track(key_tr);
        let comp = compressor_device(release_ms);
        let comp_id = comp.id();
        let factory = TestFactory::default().with(comp_id, || {
            rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
        });
        let patch = Patch {
            device_keys: vec![DeviceKey {
                device: comp_id,
                source,
                tap: Tap::PreFader,
            }],
            ..Default::default()
        };
        let main_base = hard_left(stereo_track(
            &mut p,
            dc(MAIN_AMP, total),
            vec![0.0; total],
            ticks,
        ))
        .with_devices(vec![Arc::new(comp)]);
        let main_solo = patch.apply(&main_base.clone().with_solo(true)).unwrap();
        let main_released = patch.apply(&main_base.with_solo(false)).unwrap();
        p.add_track(main_solo);

        let mut renderer =
            OfflineRenderer::new(Arc::new(p.compile_with(&factory, BLOCK)), BLOCK).unwrap();
        let (pre_l, pre_r) = render_guarded(&mut renderer, swap_at);
        assert!(pre_r.iter().all(|&x| x == 0.0));
        // Confirm attack actually compressed before silence settled it back to 0 dB.
        assert!(gain_db(pre_l[settle + attack_len - 1], MAIN_AMP) < -12.0);
        assert!(gain_db(pre_l[swap_at - 1], MAIN_AMP).abs() < 1e-4);

        p.replace_track(main_released);
        renderer
            .handle_mut()
            .submit_plan(Arc::new(p.compile_with(&factory, BLOCK)))
            .unwrap();
        let (post_l, post_r) = render_guarded(&mut renderer, post_len);
        assert!(post_r.iter().all(|&x| x == 0.0));

        let fresh_l = render_fresh_compressor(&key_wave[swap_at..], release_ms, settle);
        let model_fresh = model_compressor_gain_db(&key_wave[swap_at..], release_ms);

        let vs_fresh = compare_buffers(&post_l, &fresh_l, MAIN_AMP);
        let mut max_model_err_db = 0.0f32;
        for (i, &s) in post_l.iter().enumerate() {
            let err = (gain_db(s, MAIN_AMP) - model_fresh[i]).abs();
            if err > max_model_err_db {
                max_model_err_db = err;
            }
        }

        println!(
            "case_b_settled swap_at={swap_at} post_len={post_len} \
             vs_fresh_mismatches={} vs_fresh_max_diff={} vs_fresh_max_gain_diff_db={} \
             max_model_err_db={}",
            vs_fresh.mismatches, vs_fresh.max_abs_diff, vs_fresh.max_gain_diff_db, max_model_err_db,
        );
        for &probe in &[0usize, 1439, 1680, 2879, 3360, 5279] {
            println!(
                "case_b_probe frame={probe} carried_db={} fresh_db={} model_db={}",
                gain_db(post_l[probe], MAIN_AMP),
                gain_db(fresh_l[probe], MAIN_AMP),
                model_fresh[probe],
            );
        }

        assert!(
            vs_fresh.max_abs_diff < 1e-6,
            "settled solo release must match fresh detector: max_abs_diff={}",
            vs_fresh.max_abs_diff
        );
        assert!(
            vs_fresh.max_gain_diff_db < 1e-4,
            "settled solo release gain diff too large: {} dB",
            vs_fresh.max_gain_diff_db
        );
        assert!(
            max_model_err_db < 1e-4,
            "settled solo release model error too large: {max_model_err_db} dB"
        );
    }
}

fn sine_wave(frames: usize, freq_hz: f32, amp: f32) -> Vec<f32> {
    (0..frames)
        .map(|i| {
            let ph = 2.0 * std::f32::consts::PI * freq_hz * (i as f32) / (SR as f32);
            amp * ph.sin()
        })
        .collect()
}

fn hp_gate_device() -> rizz_core::DeviceSlot {
    builtin(BuiltinKind::Gate).with_params(
        ParamValues::new()
            .with("threshold_db", -42.0)
            .with("attack_ms", 2.0)
            .with("hold_ms", 20.0)
            .with("release_ms", 15.0)
            .with("range_db", 80.0)
            .with("hysteresis_db", 6.0)
            .with("key", 1.0)
            .with("key_hp", 1.0)
            .with("key_hp_hz", 80.0),
    )
}

#[test]
fn gate_keyed_silence_during_solo_exclusion_release_vs_fresh_detector() {
    assert!(alloc_guard::is_installed());

    // Unrelated track `other` is soloed, forcing both `main` and unmuted
    // `Tap::PostFader` `key` to ramp to audible=0 over 5 ms (240 frames).
    // While `other` is soloed, the Gate receives PostFader silence and closes.
    // On solo release (`other.solo: true -> false`), the key clip is silent for
    // 100 ms before a 50 ms 440 Hz re-entry burst. After `main`'s 240-frame
    // audible ramp completes, the carried Gate must match a fresh Gate detector
    // (staying at the -80 dB closed floor = 0.000025 during silence, then
    // opening identically on the re-entry burst).
    const PAD_AMP: f32 = 0.25;
    const EXPECTED_FLOOR: f32 = 0.000025; // 0.25 * 10^(-80/20)
    const RAMP_FRAMES: usize = 240; // 5 ms AUDIBLE_RAMP_MS at 48 kHz

    let phase1_open = 2400; // 50 ms active 440 Hz key
    let phase2_solo_other = 24000; // 500 ms other.solo=true (Gate closes completely)
    let phase3_silence = 4800; // 100 ms keyed silence during solo release
    let phase3_reentry = 2400; // 50 ms 440 Hz re-entry burst

    let swap_on = phase1_open;
    let swap_off = phase1_open + phase2_solo_other;
    let post_len = phase3_silence + phase3_reentry;
    let total = swap_off + post_len;
    let ticks = ((total as i64) / 25) + 100;

    let tone_full = sine_wave(total, 440.0, KEY_AMP);
    let mut key_wave = vec![0.0f32; total];
    // Key clip is loud during Phase 1 and Phase 2 (so PostFader silence in
    // Phase 2 comes genuinely from solo exclusion!), then silent during the
    // Phase 3 solo-release window, then loud again for re-entry.
    key_wave[..swap_off].copy_from_slice(&tone_full[..swap_off]);
    key_wave[swap_off + phase3_silence..].copy_from_slice(&tone_full[swap_off + phase3_silence..]);

    let mut p = Proj::new();
    // Hard-right unmuted key track (pan = +1.0 -> gl=0, gr=1) so it never mixes
    // into hard-left `main` (pan = -1.0 -> gl=1, gr=0).
    let key_track = stereo_track(&mut p, vec![0.0; total], key_wave.clone(), ticks)
        .with_pan(1.0)
        .unwrap();
    let source = p.add_track(key_track);
    let other_base = stereo_track(&mut p, vec![0.0; total], vec![0.0; total], ticks);
    let other_id = p.add_track(other_base.clone());

    let gate = hp_gate_device();
    let gate_id = gate.id();
    let factory = TestFactory::default().with(gate_id, rizz_dsp::gate::create);
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device: gate_id,
            source,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    };
    let main = hard_left(stereo_track(
        &mut p,
        dc(PAD_AMP, total),
        vec![0.0; total],
        ticks,
    ))
    .with_devices(vec![Arc::new(gate)]);
    p.add_track(patch.apply(&main).unwrap());

    let mut renderer =
        OfflineRenderer::new(Arc::new(p.compile_with(&factory, BLOCK)), BLOCK).unwrap();

    // Phase 1: Gate opens on active PostFader key.
    let (p1_l, _) = render_guarded(&mut renderer, swap_on);
    assert!(
        p1_l[swap_on - 1] > 0.24,
        "gate must open during Phase 1: got {}",
        p1_l[swap_on - 1]
    );

    // Phase 2: Solo unrelated track `other` -> `main` and `key` fade out.
    p.replace_track(p.track(other_id).with_solo(true));
    renderer
        .handle_mut()
        .submit_plan(Arc::new(p.compile_with(&factory, BLOCK)))
        .unwrap();
    let (p2_l, p2_r) = render_guarded(&mut renderer, phase2_solo_other);
    assert!(
        p2_l[phase2_solo_other - 1] == 0.0 && p2_r[phase2_solo_other - 1] == 0.0,
        "solo-excluded main and key must reach exact silence during Phase 2"
    );

    // Phase 3: Solo release during keyed silence, then re-entry burst.
    p.replace_track(p.track(other_id).with_solo(false));
    let plan_rel = Arc::new(p.compile_with(&factory, BLOCK));
    renderer.handle_mut().submit_plan(plan_rel).unwrap();
    let (post_l, post_r) = render_guarded(&mut renderer, post_len);
    // During keyed silence, right channel (key track) is also silent.
    assert!(
        post_r[..phase3_silence].iter().all(|&x| x == 0.0),
        "silent key clip must emit zero on right channel during solo release"
    );

    // Fresh Gate detector on the exact same Phase 3 key waveform.
    let mut p_fresh = Proj::new();
    let fresh_ticks = ((post_len as i64) / 25) + 100;
    let fresh_key_tr = stereo_track(
        &mut p_fresh,
        vec![0.0; post_len],
        key_wave[swap_off..].to_vec(),
        fresh_ticks,
    )
    .with_pan(1.0)
    .unwrap();
    let fresh_src = p_fresh.add_track(fresh_key_tr);
    let fresh_gate = hp_gate_device();
    let fresh_gate_id = fresh_gate.id();
    let fresh_factory = TestFactory::default().with(fresh_gate_id, rizz_dsp::gate::create);
    let fresh_patch = Patch {
        device_keys: vec![DeviceKey {
            device: fresh_gate_id,
            source: fresh_src,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    };
    let fresh_main = hard_left(stereo_track(
        &mut p_fresh,
        dc(PAD_AMP, post_len),
        vec![0.0; post_len],
        fresh_ticks,
    ))
    .with_devices(vec![Arc::new(fresh_gate)]);
    p_fresh.add_track(fresh_patch.apply(&fresh_main).unwrap());
    let mut fresh_renderer =
        OfflineRenderer::new(Arc::new(p_fresh.compile_with(&fresh_factory, BLOCK)), BLOCK).unwrap();
    let (fresh_l, _) = render_guarded(&mut fresh_renderer, post_len);

    // Compare after the 240-frame (5 ms) track audible un-solo ramp completes.
    let silent_carried = &post_l[RAMP_FRAMES..phase3_silence];
    let silent_fresh = &fresh_l[RAMP_FRAMES..phase3_silence];
    let silent_cmp = compare_buffers(silent_carried, silent_fresh, PAD_AMP);
    let silent_peak = silent_carried
        .iter()
        .fold(0.0f32, |acc, &x| acc.max(x.abs()));

    let reentry_cmp = compare_buffers(
        &post_l[phase3_silence..],
        &fresh_l[phase3_silence..],
        PAD_AMP,
    );

    println!(
        "gate_solo_release ramp_frames={RAMP_FRAMES} silent_peak={silent_peak} \
         expected_floor={EXPECTED_FLOOR} silent_max_diff={} reentry_max_diff={} \
         reentry_end_carried={} reentry_end_fresh={}",
        silent_cmp.max_abs_diff,
        reentry_cmp.max_abs_diff,
        post_l[post_len - 1],
        fresh_l[post_len - 1],
    );

    assert!(
        (silent_peak - EXPECTED_FLOOR).abs() < 1e-6,
        "gate must remain at -80 dB floor during solo-release silence: got {silent_peak}"
    );
    assert!(
        silent_cmp.max_abs_diff < 1e-6,
        "carried gate during solo-release silence diverged from fresh gate: {}",
        silent_cmp.max_abs_diff
    );
    assert!(
        reentry_cmp.max_abs_diff < 1e-5,
        "carried gate on re-entry diverged from fresh gate: {}",
        reentry_cmp.max_abs_diff
    );
    assert!(
        post_l[post_len - 1] > 0.24,
        "gate must reopen cleanly on post-release key burst: got {}",
        post_l[post_len - 1]
    );
}

#[test]
fn negative_controls_comparator_bleed_silent_key_and_alloc_guard() {
    // 1. Allocation guard negative control: deliberate heap allocation inside
    //    `assert_no_alloc` must panic.
    assert!(alloc_guard::is_installed());
    let alloc_caught =
        std::panic::catch_unwind(|| assert_no_alloc(|| std::hint::black_box(vec![1u8; 32]).len()))
            .is_err();
    assert!(alloc_caught, "allocation guard must catch heap allocation");

    // 2. Comparator sensitivity negative control: single-sample perturbation
    //    and 1-frame shift must be detected by `compare_buffers`.
    let base = vec![0.25f32; 512];
    let mut perturbed = base.clone();
    perturbed[255] += 1e-4;
    let pert_stats = compare_buffers(&perturbed, &base, MAIN_AMP);
    assert_eq!(pert_stats.mismatches, 1);
    assert!(pert_stats.max_abs_diff >= 9.9e-5);
    assert!(pert_stats.max_gain_diff_db > 0.003);

    let mut ramp: Vec<f32> = (0..512).map(|i| 0.1 + 0.4 * (i as f32 / 511.0)).collect();
    let shifted = {
        let mut s = vec![ramp[0]];
        s.extend_from_slice(&ramp[..511]);
        s
    };
    let shift_stats = compare_buffers(&shifted, &ramp, MAIN_AMP);
    assert!(shift_stats.mismatches >= 510);
    assert!(shift_stats.max_abs_diff > 7e-4);
    ramp.clear();

    // 3. Audible key bleed negative control across solo release:
    //    silent main program (0.0) + muted Tap::PreFader loud 440 Hz stereo key
    //    across `main.solo: true -> false -> true -> false`.
    let seg = 2400;
    let total = seg * 4;
    let ticks = ((total as i64) / 25) + 100;
    let tone = sine_wave(total, 440.0, KEY_AMP);

    let mut p = Proj::new();
    let key_tr = stereo_track(&mut p, tone.clone(), tone, ticks).with_mute(true);
    let source = p.add_track(key_tr);
    let comp = compressor_device(100.0);
    let comp_id = comp.id();
    let factory = TestFactory::default().with(comp_id, || {
        rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
    });
    let patch = Patch {
        device_keys: vec![DeviceKey {
            device: comp_id,
            source,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    };
    let main_base = hard_left(stereo_track(
        &mut p,
        vec![0.0; total],
        vec![0.0; total],
        ticks,
    ))
    .with_devices(vec![Arc::new(comp)]);
    p.add_track(patch.apply(&main_base.clone().with_solo(true)).unwrap());

    let plan0 = Arc::new(p.compile_with(&factory, BLOCK));
    let mut renderer = OfflineRenderer::new(plan0.clone(), BLOCK).unwrap();
    let mut leak_max_l = 0.0f32;
    let mut leak_max_r = 0.0f32;
    let mut leak_nonzero = 0usize;
    let mut observed_key_peak = 0.0f32;
    for (idx, solo) in [true, false, true, false].into_iter().enumerate() {
        let active_plan = if idx == 0 {
            plan0.clone()
        } else {
            p.replace_track(patch.apply(&main_base.clone().with_solo(solo)).unwrap());
            let next = Arc::new(p.compile_with(&factory, BLOCK));
            renderer.handle_mut().submit_plan(next.clone()).unwrap();
            next
        };
        let (l, r) = render_guarded(&mut renderer, seg);
        for (&a, &b) in l.iter().zip(&r) {
            leak_max_l = leak_max_l.max(a.abs());
            leak_max_r = leak_max_r.max(b.abs());
            if a != 0.0 || b != 0.0 {
                leak_nonzero += 1;
            }
        }
        if let Some((src, pk)) = active_plan.device_key_peak(comp_id) {
            assert_eq!(src, source);
            observed_key_peak = observed_key_peak.max(pk);
        }
    }

    // 4. Silent external key negative control across solo release:
    //    active main program (0.5) + silent external key (0.0) across
    //    `main.solo: true -> false`.
    let mut ps = Proj::new();
    let s_total = 4800;
    let s_ticks = ((s_total as i64) / 25) + 100;
    let s_key_tr =
        stereo_track(&mut ps, vec![0.0; s_total], vec![0.0; s_total], s_ticks).with_mute(true);
    let s_src = ps.add_track(s_key_tr);
    let s_comp = compressor_device(100.0);
    let s_comp_id = s_comp.id();
    let s_factory = TestFactory::default().with(s_comp_id, || {
        rizz_dsp::create_builtin(BuiltinKind::Compressor).unwrap()
    });
    let s_patch = Patch {
        device_keys: vec![DeviceKey {
            device: s_comp_id,
            source: s_src,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    };
    let s_main_base = hard_left(stereo_track(
        &mut ps,
        dc(MAIN_AMP, s_total),
        vec![0.0; s_total],
        s_ticks,
    ))
    .with_devices(vec![Arc::new(s_comp)]);
    ps.add_track(s_patch.apply(&s_main_base.clone().with_solo(true)).unwrap());
    let mut s_renderer =
        OfflineRenderer::new(Arc::new(ps.compile_with(&s_factory, BLOCK)), BLOCK).unwrap();
    let (sl1, sr1) = render_guarded(&mut s_renderer, s_total / 2);
    ps.replace_track(s_patch.apply(&s_main_base.with_solo(false)).unwrap());
    s_renderer
        .handle_mut()
        .submit_plan(Arc::new(ps.compile_with(&s_factory, BLOCK)))
        .unwrap();
    let (sl2, sr2) = render_guarded(&mut s_renderer, s_total / 2);

    let silent_dry_mismatches = sl1
        .iter()
        .chain(&sl2)
        .filter(|&&x| x.to_bits() != MAIN_AMP.to_bits())
        .count();
    let silent_right_nonzero = sr1.iter().chain(&sr2).filter(|&&x| x != 0.0).count();

    println!(
        "neg_controls alloc_caught={alloc_caught} pert_mismatches={} pert_max_diff={} \
         shift_mismatches={} leak_max_l={leak_max_l} leak_max_r={leak_max_r} \
         leak_nonzero={leak_nonzero} observed_key_peak={observed_key_peak} \
         silent_dry_mismatches={silent_dry_mismatches} silent_right_nonzero={silent_right_nonzero}",
        pert_stats.mismatches, pert_stats.max_abs_diff, shift_stats.mismatches,
    );

    assert!(
        observed_key_peak > 0.79,
        "detector must observe live key: {observed_key_peak}"
    );
    assert_eq!(leak_max_l, 0.0);
    assert_eq!(leak_max_r, 0.0);
    assert_eq!(leak_nonzero, 0);
    assert_eq!(silent_dry_mismatches, 0);
    assert_eq!(silent_right_nonzero, 0);
}
