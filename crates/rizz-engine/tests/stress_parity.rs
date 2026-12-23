//! Rolling-queue synthetic stress and offline-vs-stepped parity suite.
//!
//! Exercises a scaled 16-track combined fixture (6 audio-clip tracks, 4 live
//! Forge native-instrument tracks, 4 native synth pattern tracks, 2 return
//! buses) with built-in `rizz-dsp` effects, pre/post-fader sends, dense
//! automation lanes, and repeated plan swaps.
//!
//! Verifies:
//! 1. `OfflineRenderer` vs manually stepped `Engine::process_block` exact
//!    parity across block sizes 64, 127, 256, and 512, plus cross-block-size
//!    invariance characterization.
//! 2. Zero allocations and deallocations on every callback and render call,
//!    including plan-swap edges (R-RT-01).
//! 3. Repeated plan swaps (`recompile` and `compile`), continuity against a
//!    no-swap reference, active mix-change transition parity, and complete
//!    retirement/drain/deallocation of all retired plans after teardown.
//! 4. Negative controls proving the allocation guard, deallocation guard,
//!    parity comparator, and retired-plan liveness check cannot pass vacuously.

mod common;

use std::cell::Cell;
use std::f32::consts::TAU;
use std::sync::{Arc, Weak};
use std::time::Duration;

use common::*;
use rizz_core::document::Blake3Hex;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::processor::Processor;
use rizz_core::{
    BuiltinKind, Db, DeviceId, DeviceSlot, Document, NativeInstrumentSlot, ParamValues,
    Passthrough, Track, TrackId,
};
use rizz_engine::automation::{Lane, Lanes, Parameter, Point, Shape};
use rizz_engine::forge_score;
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rizz_engine::{
    Collector, DspProcessorFactory, Engine, NoPlugins, OfflineRenderer, ProcessorFactory,
    RenderPlan, compile, recompile,
};
use serde_json::json;

const BLOCK_SIZES: [usize; 4] = [64, 127, 256, 512];
const PARITY_FRAMES: usize = 48_000; // 1.0 s at 48 kHz (non-multiple of 127/256/512)
const SWAP_BLOCK: usize = 256;
const SWAP_FRAMES: usize = 49_152; // 192 blocks of 256
const SWAP_INTERVAL_BLOCKS: usize = 16; // 11 swaps at blocks 16, 32, ..., 176
const ACTIVE_SWAP_BLOCKS: usize = 128; // 32,768 frames, 7 swaps at blocks 16, 32, ..., 112

/// Production DSP factory plus live Forge recipe binding and creation counter
/// so `recompile` instance carry-over can be verified directly.
#[derive(Default)]
struct StressFactory {
    created: Cell<usize>,
    forge_bound: Cell<usize>,
}

impl ProcessorFactory for StressFactory {
    fn create_crush(
        &self,
        slot: &DeviceSlot,
        owner: Option<TrackId>,
    ) -> Result<Box<dyn Processor>, String> {
        self.created.set(self.created.get() + 1);
        DspProcessorFactory::new().create_crush(slot, owner)
    }

    fn create_clocked(&self, kind: BuiltinKind) -> Option<rizz_dsp::clocked::Effect> {
        DspProcessorFactory::new().create_clocked(kind)
    }

    fn create(&self, kind: BuiltinKind, slot: &DeviceSlot) -> Result<Box<dyn Processor>, String> {
        self.created.set(self.created.get() + 1);
        DspProcessorFactory::new().create(kind, slot)
    }

    fn forge_patch(
        &self,
        _doc: &Document,
        track: &Track,
        _score: &forge_score::Prepared,
    ) -> Result<rizz_engine::forge_node::Patch, &'static str> {
        let slot = track.native_instrument().ok_or("missing native slot")?;
        let patch = rizz_engine::forge_patch::RecipeBanks::default()
            .bind(&slot.patch_json)
            .map_err(|_| "bad forge patch")?;
        self.forge_bound.set(self.forge_bound.get() + 1);
        Ok(patch)
    }
}

struct ScaledFixture {
    proj: Proj,
    edit_track: TrackId,
    future_media: rizz_core::MediaId,
    active_gain_track: TrackId,
    track_count: usize,
    device_count: usize,
    lane_count: usize,
    breakpoint_count: usize,
    send_count: usize,
}

fn synth_tone_buffer(freq_hz: f32, amp: f32, len: usize, harmonic: f32) -> Vec<f32> {
    let mut out = Vec::with_capacity(len);
    for i in 0..len {
        let t = i as f32 / SR as f32;
        // Deterministic enveloped multi-harmonic waveform.
        let env = (1.0 - (i as f32 / len as f32) * 0.35).clamp(0.2, 1.0);
        let s = (TAU * freq_hz * t).sin() + harmonic * (TAU * 2.0 * freq_hz * t).cos();
        out.push(s * amp * env);
    }
    out
}

fn dense_lane(
    device: DeviceId,
    kind: BuiltinKind,
    key: &str,
    min_val: f64,
    max_val: f64,
    phase: usize,
) -> Lane {
    // 24 breakpoints across 1 bar (every 160 ticks = 4,000 samples).
    let mut points = Vec::with_capacity(24);
    for step in 0..24 {
        let tick = (step as i64) * 160;
        let norm = ((step + phase) % 8) as f64 / 7.0;
        let value = min_val + (max_val - min_val) * norm;
        let shape = if step % 5 == 0 {
            Shape::Step
        } else {
            Shape::Linear
        };
        points.push(Point { tick, value, shape });
    }
    Lane {
        device,
        parameter: Parameter::Builtin {
            kind,
            key: key.into(),
        },
        points,
    }
}

fn attach_lanes(track: Track, lanes: Lanes) -> Track {
    let extra = lanes.apply(&track).expect("valid automation lanes");
    track.with_passthrough(extra)
}

fn build_scaled_fixture() -> ScaledFixture {
    let mut p = Proj::new();
    let mut device_count = 0usize;
    let mut lane_count = 0usize;
    let mut breakpoint_count = 0usize;
    let mut send_count = 0usize;

    // -----------------------------------------------------------------------
    // Tracks 0..2: Two Return buses (Space Return + Echo Return)
    // -----------------------------------------------------------------------
    let ret0_rev = builtin(BuiltinKind::Reverb).with_params(ParamValues::new().with("mix", 100.0));
    let ret0_gain =
        builtin(BuiltinKind::GainPan).with_params(ParamValues::new().with("gain_db", -3.0));
    device_count += 2;
    let return_space = p.add_track(
        Patch {
            role: Role::Return,
            ..Default::default()
        }
        .apply(
            &track(vec![])
                .with_name("Return Space")
                .with_devices(vec![Arc::new(ret0_rev), Arc::new(ret0_gain)]),
        )
        .expect("valid space return"),
    );

    let ret1_delay = builtin(BuiltinKind::Delay);
    let ret1_filter =
        builtin(BuiltinKind::Filter).with_params(ParamValues::new().with("freq_hz", 3200.0));
    device_count += 2;
    let return_echo = p.add_track(
        Patch {
            role: Role::Return,
            ..Default::default()
        }
        .apply(
            &track(vec![])
                .with_name("Return Echo")
                .with_devices(vec![Arc::new(ret1_delay), Arc::new(ret1_filter)]),
        )
        .expect("valid echo return"),
    );

    // -----------------------------------------------------------------------
    // Tracks 2..8: Six Audio Clip tracks with built-in DSP chains,
    // pre/post-fader sends, and dense automation lanes.
    // -----------------------------------------------------------------------
    let audio_specs: &[(f32, f32, f32, BuiltinKind, BuiltinKind, bool)] = &[
        (
            110.0,
            -0.35,
            0.08,
            BuiltinKind::Filter,
            BuiltinKind::Compressor,
            true,
        ),
        (
            165.0,
            0.25,
            0.07,
            BuiltinKind::Equalizer,
            BuiltinKind::Saturation,
            false,
        ),
        (
            220.0,
            -0.15,
            0.07,
            BuiltinKind::Filter,
            BuiltinKind::Chorus,
            false,
        ),
        (
            277.2,
            0.40,
            0.06,
            BuiltinKind::Saturation,
            BuiltinKind::Compressor,
            true,
        ),
        (
            330.0,
            -0.50,
            0.06,
            BuiltinKind::Filter,
            BuiltinKind::Saturation,
            false,
        ),
        (
            440.0,
            0.15,
            0.05,
            BuiltinKind::Chorus,
            BuiltinKind::Filter,
            false,
        ),
    ];

    let mut active_gain_track = return_space;
    let mut edit_track = return_space;
    let future_media = p.mono(synth_tone_buffer(523.25, 0.05, 48_000, 0.1));

    for (idx, &(freq, pan, amp, fx_a, fx_b, pre_send)) in audio_specs.iter().enumerate() {
        let left_pcm = synth_tone_buffer(freq, amp, 96_000, 0.25);
        let right_pcm = synth_tone_buffer(freq * 1.005, amp * 0.9, 96_000, 0.15);
        let media = p.add_media(vec![left_pcm, right_pcm]);
        let start_a = (idx as i64) * 120;
        let mut clips = vec![clip(media, start_a, BAR)];
        if idx == 0 {
            // Place a far-future clip at bar 8 so continuity swaps can move it
            // structurally without affecting bars 0..1 audio.
            clips.push(clip(future_media, 8 * BAR, BEAT));
        }

        let dev_gain = builtin(BuiltinKind::GainPan);
        let dev_a = builtin(fx_a);
        let dev_b = builtin(fx_b);
        device_count += 3;

        let mut lanes = Lanes::default();
        lanes.lanes.push(dense_lane(
            dev_gain.id(),
            BuiltinKind::GainPan,
            "gain_db",
            -9.0,
            0.0,
            idx,
        ));
        lanes.lanes.push(dense_lane(
            dev_gain.id(),
            BuiltinKind::GainPan,
            "pan",
            -0.6,
            0.6,
            idx + 2,
        ));
        if fx_a == BuiltinKind::Filter {
            lanes.lanes.push(dense_lane(
                dev_a.id(),
                BuiltinKind::Filter,
                "freq_hz",
                400.0,
                6_000.0,
                idx + 1,
            ));
        } else if fx_a == BuiltinKind::Saturation {
            lanes.lanes.push(dense_lane(
                dev_a.id(),
                BuiltinKind::Saturation,
                "drive_db",
                1.0,
                12.0,
                idx + 3,
            ));
        }
        lane_count += lanes.lanes.len();
        breakpoint_count += lanes.lanes.iter().map(|l| l.points.len()).sum::<usize>();

        let mut sends = vec![Send {
            target: if idx % 2 == 0 {
                return_space
            } else {
                return_echo
            },
            db: -10.0,
            tap: if pre_send {
                Tap::PreFader
            } else {
                Tap::PostFader
            },
        }];
        if idx % 3 == 0 {
            sends.push(Send {
                target: if idx % 2 == 0 {
                    return_echo
                } else {
                    return_space
                },
                db: -12.0,
                tap: Tap::PostFader,
            });
        }
        send_count += sends.len();

        let base = track(clips)
            .with_name(format!("Audio {idx}"))
            .with_volume_db(Db::new(-3.0).expect("valid db"))
            .expect("valid gain")
            .with_pan(pan)
            .expect("valid pan")
            .with_devices(vec![Arc::new(dev_gain), Arc::new(dev_a), Arc::new(dev_b)]);
        let routed = Patch {
            sends,
            ..Default::default()
        }
        .apply(&base)
        .expect("valid audio track patch");
        let id = p.add_track(attach_lanes(routed, lanes));
        if idx == 0 {
            edit_track = id;
        }
        if idx == 1 {
            active_gain_track = id;
        }
    }

    // -----------------------------------------------------------------------
    // Tracks 8..12: Four live Forge native-instrument tracks
    // -----------------------------------------------------------------------
    let forge_keys: &[(u8, f64, f32)] = &[
        (36, 0.25, -0.2),
        (48, 0.30, 0.2),
        (55, 0.20, -0.35),
        (60, 0.22, 0.35),
    ];
    for (idx, &(base_key, depth, pan)) in forge_keys.iter().enumerate() {
        let inst_id = DeviceId::new();
        let src_media = p.mono(dc(0.0, 96_000));
        let backing_media = p.add_media(vec![dc(0.0, 96_000), dc(0.0, 96_000)]);
        let notes = json!([
            {"start": 0,    "duration": 720, "key": base_key,     "velocity": 96},
            {"start": 960,  "duration": 720, "key": base_key + 3, "velocity": 88},
            {"start": 1920, "duration": 720, "key": base_key + 7, "velocity": 100},
            {"start": 2880, "duration": 720, "key": base_key + 5, "velocity": 92}
        ]);
        let pat = json!({
            "org.rizzdaw.pattern": {
                "version": 1,
                "instrument": "synth",
                "midi": {
                    "version": 1,
                    "tone": "Silk",
                    "bars": 1,
                    "step": 240,
                    "root": 0,
                    "scale": "Chromatic",
                    "notes": notes
                }
            }
        });
        let orig =
            clip(src_media, 0, BAR).with_passthrough(Passthrough::from_json(pat.to_string()));
        let score = forge_score::extension(
            &p.doc,
            inst_id,
            &[orig],
            Blake3Hex::new("cd".repeat(32)).expect("valid digest"),
        )
        .expect("valid forge score extension");
        let wrapper = clip(backing_media, 0, BAR).with_passthrough(Passthrough::from_json(
            json!({ (forge_score::KEY): score }).to_string(),
        ));
        let patch_json = json!({
            "version": 1,
            "set": { "osc1.level": 0.22 },
            "route": [{ "source": "constant", "dest": "osc1.level", "slot": 1, "depth": depth }]
        });

        let dev_filter = builtin(BuiltinKind::Filter);
        let dev_gain = builtin(BuiltinKind::GainPan);
        device_count += 2;

        let mut lanes = Lanes::default();
        lanes.lanes.push(dense_lane(
            dev_filter.id(),
            BuiltinKind::Filter,
            "freq_hz",
            600.0,
            7_500.0,
            idx + 4,
        ));
        lanes.lanes.push(dense_lane(
            dev_gain.id(),
            BuiltinKind::GainPan,
            "gain_db",
            -12.0,
            -3.0,
            idx,
        ));
        lane_count += lanes.lanes.len();
        breakpoint_count += lanes.lanes.iter().map(|l| l.points.len()).sum::<usize>();

        let sends = vec![Send {
            target: if idx % 2 == 0 {
                return_space
            } else {
                return_echo
            },
            db: -11.0,
            tap: Tap::PostFader,
        }];
        send_count += sends.len();

        let base = track(vec![wrapper])
            .with_name(format!("Forge {idx}"))
            .with_volume_db(Db::new(-6.0).expect("valid db"))
            .expect("valid gain")
            .with_pan(pan)
            .expect("valid pan")
            .with_devices(vec![Arc::new(dev_filter), Arc::new(dev_gain)])
            .with_native_instrument(Some(NativeInstrumentSlot {
                id: inst_id,
                enabled: true,
                patch_json: patch_json.to_string(),
            }));
        let routed = Patch {
            sends,
            ..Default::default()
        }
        .apply(&base)
        .expect("valid forge track patch");
        p.add_track(attach_lanes(routed, lanes));
    }

    // -----------------------------------------------------------------------
    // Tracks 12..16: Four native synth pattern tracks
    // -----------------------------------------------------------------------
    let synth_specs: &[(&str, u8, f32)] = &[
        ("Silk", 52, -0.3),
        ("Mosaic", 57, 0.3),
        ("Silk", 64, -0.15),
        ("Mosaic", 67, 0.15),
    ];
    for (idx, &(tone, base_key, pan)) in synth_specs.iter().enumerate() {
        let silent_media = p.mono(dc(0.0, 96_000));
        let pat = json!({
            "org.rizzdaw.pattern": {
                "version": 1,
                "instrument": "synth",
                "midi": {
                    "version": 1,
                    "tone": tone,
                    "bars": 1,
                    "step": 240,
                    "root": 0,
                    "scale": "Chromatic",
                    "notes": [
                        {"start": 0,    "duration": 480, "key": base_key,     "velocity": 90},
                        {"start": 480,  "duration": 480, "key": base_key + 4, "velocity": 84},
                        {"start": 960,  "duration": 480, "key": base_key + 7, "velocity": 95},
                        {"start": 1440, "duration": 480, "key": base_key + 12,"velocity": 88}
                    ]
                }
            }
        });
        let synth_clip =
            clip(silent_media, 0, BAR).with_passthrough(Passthrough::from_json(pat.to_string()));

        let dev_sat = builtin(BuiltinKind::Saturation);
        let dev_gain = builtin(BuiltinKind::GainPan);
        device_count += 2;

        let mut lanes = Lanes::default();
        lanes.lanes.push(dense_lane(
            dev_gain.id(),
            BuiltinKind::GainPan,
            "gain_db",
            -14.0,
            -5.0,
            idx + 1,
        ));
        lane_count += lanes.lanes.len();
        breakpoint_count += lanes.lanes.iter().map(|l| l.points.len()).sum::<usize>();

        let sends = vec![Send {
            target: if idx % 2 == 0 {
                return_echo
            } else {
                return_space
            },
            db: -13.0,
            tap: Tap::PostFader,
        }];
        send_count += sends.len();

        let base = track(vec![synth_clip])
            .with_name(format!("Synth {idx}"))
            .with_volume_db(Db::new(-6.0).expect("valid db"))
            .expect("valid gain")
            .with_pan(pan)
            .expect("valid pan")
            .with_devices(vec![Arc::new(dev_sat), Arc::new(dev_gain)]);
        let routed = Patch {
            sends,
            ..Default::default()
        }
        .apply(&base)
        .expect("valid synth track patch");
        p.add_track(attach_lanes(routed, lanes));
    }

    let track_count = p.doc.tracks().len();
    assert_eq!(track_count, 16, "fixture must contain 16 tracks");
    ScaledFixture {
        proj: p,
        edit_track,
        future_media,
        active_gain_track,
        track_count,
        device_count,
        lane_count,
        breakpoint_count,
        send_count,
    }
}

fn compile_stress(proj: &Proj, factory: &StressFactory, max_block: usize) -> RenderPlan {
    let forge_before = factory.forge_bound.get();
    let plan = compile(&proj.doc, &proj.media, factory, &NoPlugins, cfg(max_block))
        .expect("scaled fixture must compile");
    assert!(
        plan.report().warnings.is_empty(),
        "unexpected compile warnings: {:?}",
        plan.report().warnings
    );
    assert_eq!(
        factory.forge_bound.get() - forge_before,
        4,
        "all 4 live Forge tracks must bind without falling back to compatibility print"
    );
    plan
}

#[derive(Debug, Clone, Copy)]
struct DiffStats {
    max_abs_diff: f32,
    rms_diff: f64,
    bit_mismatches: usize,
    non_finite: usize,
    peak_a: f32,
    rms_a: f64,
}

fn compare_stereo(a_l: &[f32], a_r: &[f32], b_l: &[f32], b_r: &[f32]) -> DiffStats {
    assert_eq!(a_l.len(), b_l.len());
    assert_eq!(a_r.len(), b_r.len());
    assert_eq!(a_l.len(), a_r.len());
    let mut max_abs_diff = 0.0f32;
    let mut sum_sq_diff = 0.0f64;
    let mut bit_mismatches = 0usize;
    let mut non_finite = 0usize;
    let mut peak_a = 0.0f32;
    let mut sum_sq_a = 0.0f64;
    let total_samples = (a_l.len() * 2) as f64;

    for (&x, &y) in a_l.iter().chain(a_r).zip(b_l.iter().chain(b_r)) {
        if !x.is_finite() || !y.is_finite() {
            non_finite += 1;
            continue;
        }
        peak_a = peak_a.max(x.abs());
        sum_sq_a += f64::from(x) * f64::from(x);
        let d = (x - y).abs();
        if d > max_abs_diff {
            max_abs_diff = d;
        }
        sum_sq_diff += f64::from(d) * f64::from(d);
        if x.to_bits() != y.to_bits() {
            bit_mismatches += 1;
        }
    }

    DiffStats {
        max_abs_diff,
        rms_diff: (sum_sq_diff / total_samples).sqrt(),
        bit_mismatches,
        non_finite,
        peak_a,
        rms_a: (sum_sq_a / total_samples).sqrt(),
    }
}

fn render_offline_guarded(
    plan: Arc<RenderPlan>,
    block: usize,
    frames: usize,
) -> (Vec<f32>, Vec<f32>, u64) {
    let mut renderer = OfflineRenderer::new(plan, block).expect("offline renderer");
    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    let ((), allocs) = alloc_guard::count_allocations(|| {
        renderer.render_into(&mut l, &mut r);
    });
    assert!(!renderer.engine_mut().is_faulted());
    drop(renderer);
    (l, r, allocs)
}

fn render_stepped_guarded(
    plan: Arc<RenderPlan>,
    block: usize,
    frames: usize,
) -> (Vec<f32>, Vec<f32>, u64, usize) {
    let parts = Engine::create(cfg(block)).expect("engine create");
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);
    handle.submit_plan(plan).expect("submit plan");
    engine.start_without_fade();

    let (mut l, mut r) = (vec![0.0; frames], vec![0.0; frames]);
    let mut total_allocs = 0u64;
    let mut callbacks = 0usize;
    let mut off = 0usize;
    while off < frames {
        let n = block.min(frames - off);
        let ((), allocs) = alloc_guard::count_allocations(|| {
            let mut out: [&mut [f32]; 2] = [&mut l[off..off + n], &mut r[off..off + n]];
            engine.process_block(&mut out, n);
        });
        total_allocs += allocs;
        callbacks += 1;
        off += n;
    }

    assert!(!engine.is_faulted());
    assert!(!engine.has_held_plan());
    assert_eq!(handle.status().snapshot().missed_plan_count, 0);
    while retired.pop().is_some() {}
    drop(engine);
    drop(handle);
    drop(retired);
    (l, r, total_allocs, callbacks)
}

#[test]
fn offline_vs_stepped_engine_parity_across_block_sizes() {
    assert!(
        alloc_guard::is_installed(),
        "CountingAllocator must be installed"
    );
    let fixture = build_scaled_fixture();
    println!(
        "FIXTURE tracks={} devices={} lanes={} breakpoints={} sends={} frames={}",
        fixture.track_count,
        fixture.device_count,
        fixture.lane_count,
        fixture.breakpoint_count,
        fixture.send_count,
        PARITY_FRAMES
    );

    let mut per_block_outputs: Vec<(usize, Vec<f32>, Vec<f32>)> = Vec::new();

    for &block in &BLOCK_SIZES {
        let factory_off = StressFactory::default();
        let factory_step = StressFactory::default();
        let plan_off = Arc::new(compile_stress(&fixture.proj, &factory_off, block));
        let plan_step = Arc::new(compile_stress(&fixture.proj, &factory_step, block));
        let weak_off = Arc::downgrade(&plan_off);
        let weak_step = Arc::downgrade(&plan_step);

        let (off_l, off_r, off_allocs) = render_offline_guarded(plan_off, block, PARITY_FRAMES);
        let (step_l, step_r, step_allocs, callbacks) =
            render_stepped_guarded(plan_step, block, PARITY_FRAMES);

        assert_eq!(
            off_allocs, 0,
            "OfflineRenderer allocated/deallocated at block {block}"
        );
        assert_eq!(
            step_allocs, 0,
            "Engine::process_block allocated/deallocated at block {block}"
        );
        assert!(
            weak_off.upgrade().is_none() && weak_off.strong_count() == 0,
            "offline plan leaked after teardown at block {block}"
        );
        assert!(
            weak_step.upgrade().is_none() && weak_step.strong_count() == 0,
            "stepped plan leaked after teardown at block {block}"
        );

        let diff = compare_stereo(&off_l, &off_r, &step_l, &step_r);
        println!(
            "PARITY block={block} callbacks={callbacks} off_allocs={off_allocs} step_allocs={step_allocs} peak={:.6} rms={:.6} max_abs_diff={:.9e} rms_diff={:.9e} bit_mismatches={} non_finite={}",
            diff.peak_a,
            diff.rms_a,
            diff.max_abs_diff,
            diff.rms_diff,
            diff.bit_mismatches,
            diff.non_finite
        );

        assert_eq!(diff.non_finite, 0, "non-finite samples at block {block}");
        assert!(
            diff.peak_a > 0.05 && diff.rms_a > 0.01,
            "fixture output unexpectedly quiet at block {block}: peak={} rms={}",
            diff.peak_a,
            diff.rms_a
        );
        assert_eq!(
            diff.max_abs_diff, 0.0,
            "OfflineRenderer vs stepped Engine diverged at block {block}: max_abs_diff={}",
            diff.max_abs_diff
        );
        assert_eq!(
            diff.bit_mismatches, 0,
            "OfflineRenderer vs stepped Engine bit mismatch at block {block}"
        );

        per_block_outputs.push((block, off_l, off_r));
    }

    // Cross-block-size invariance check against block=256 reference.
    let (_, ref_l, ref_r) = per_block_outputs
        .iter()
        .find(|(b, _, _)| *b == 256)
        .expect("256 reference");
    for (block, l, r) in &per_block_outputs {
        let diff = compare_stereo(ref_l, ref_r, l, r);
        println!(
            "CROSS_BLOCK ref=256 target={block} max_abs_diff={:.9e} rms_diff={:.9e} bit_mismatches={}",
            diff.max_abs_diff, diff.rms_diff, diff.bit_mismatches
        );
        assert_eq!(diff.non_finite, 0);
        assert_eq!(
            diff.max_abs_diff, 0.0,
            "cross-block drift for block {block}: max_abs_diff={}",
            diff.max_abs_diff
        );
        assert_eq!(
            diff.bit_mismatches, 0,
            "cross-block bit mismatch for block {block}: bits={}",
            diff.bit_mismatches
        );
    }
}

fn mutate_future_clip(fixture: &ScaledFixture, swap_idx: usize) -> Proj {
    let mut next_proj = Proj {
        doc: fixture.proj.doc.clone(),
        media: fixture.proj.media.clone(),
    };
    let mut t = next_proj.track(fixture.edit_track);
    let mut clips: Vec<Arc<rizz_core::Clip>> = t.clips().to_vec();
    let last = clips.len() - 1;
    let new_start = (8 + (swap_idx as i64)) * BAR;
    clips[last] = Arc::new(clip(fixture.future_media, new_start, BEAT));
    t = t.with_clips(clips);
    next_proj.replace_track(t);
    next_proj
}

fn mutate_active_gain(fixture: &ScaledFixture, swap_idx: usize) -> Proj {
    let mut next_proj = Proj {
        doc: fixture.proj.doc.clone(),
        media: fixture.proj.media.clone(),
    };
    let gains_db = [-9.0, -3.0, -12.0, 0.0];
    let pans = [-0.4, 0.4, -0.2, 0.2];
    let g = gains_db[swap_idx % gains_db.len()];
    let pan = pans[swap_idx % pans.len()];
    let t = next_proj
        .track(fixture.active_gain_track)
        .with_volume_db(Db::new(g).expect("valid db"))
        .expect("valid gain")
        .with_pan(pan)
        .expect("valid pan");
    next_proj.replace_track(t);
    next_proj
}

#[test]
fn repeated_plan_swaps_continuity_parity_and_retired_plan_drain() {
    assert!(
        alloc_guard::is_installed(),
        "CountingAllocator must be installed"
    );
    let fixture = build_scaled_fixture();

    // -----------------------------------------------------------------------
    // Phase A: 11 repeated structural-edit swaps (`recompile`) during 49,152
    // frames on both OfflineRenderer and manually stepped Engine::process_block
    // compared against a no-swap reference.
    // -----------------------------------------------------------------------
    let ref_factory = StressFactory::default();
    let ref_plan = Arc::new(compile_stress(&fixture.proj, &ref_factory, SWAP_BLOCK));
    let (ref_l, ref_r, ref_allocs) = render_offline_guarded(ref_plan, SWAP_BLOCK, SWAP_FRAMES);
    assert_eq!(ref_allocs, 0);

    let off_factory = StressFactory::default();
    let step_factory = StressFactory::default();
    let mut prev_off = Arc::new(compile_stress(&fixture.proj, &off_factory, SWAP_BLOCK));
    let mut prev_step = Arc::new(compile_stress(&fixture.proj, &step_factory, SWAP_BLOCK));
    let off_created_initial = off_factory.created.get();
    let step_created_initial = step_factory.created.get();

    let mut off_weaks: Vec<Weak<RenderPlan>> = vec![Arc::downgrade(&prev_off)];
    let mut step_weaks: Vec<Weak<RenderPlan>> = vec![Arc::downgrade(&prev_step)];

    let mut renderer = OfflineRenderer::new(Arc::clone(&prev_off), SWAP_BLOCK).expect("offline");
    let parts = Engine::create(cfg(SWAP_BLOCK)).expect("engine");
    let (mut engine, mut handle, mut retired) = (parts.engine, parts.handle, parts.retired);
    handle.submit_plan(Arc::clone(&prev_step)).expect("submit");
    engine.start_without_fade();

    let (mut off_l, mut off_r) = (vec![0.0; SWAP_FRAMES], vec![0.0; SWAP_FRAMES]);
    let (mut step_l, mut step_r) = (vec![0.0; SWAP_FRAMES], vec![0.0; SWAP_FRAMES]);

    let total_blocks = SWAP_FRAMES / SWAP_BLOCK;
    let mut swap_edges: Vec<usize> = Vec::new();
    let mut off_allocs = 0u64;
    let mut step_allocs = 0u64;
    let mut step_retired_drained = 0usize;
    let mut off_retired_drained = 0usize;

    for blk in 0..total_blocks {
        if blk > 0 && blk % SWAP_INTERVAL_BLOCKS == 0 {
            let swap_idx = blk / SWAP_INTERVAL_BLOCKS;
            swap_edges.push(blk * SWAP_BLOCK);
            let next_proj = mutate_future_clip(&fixture, swap_idx);

            let next_off = Arc::new(
                recompile(
                    &next_proj.doc,
                    &next_proj.media,
                    &off_factory,
                    &NoPlugins,
                    cfg(SWAP_BLOCK),
                    &prev_off,
                )
                .expect("recompile offline"),
            );
            off_weaks.push(Arc::downgrade(&next_off));
            renderer
                .handle_mut()
                .submit_plan(Arc::clone(&next_off))
                .expect("submit offline swap");
            prev_off = next_off;

            let next_step = Arc::new(
                recompile(
                    &next_proj.doc,
                    &next_proj.media,
                    &step_factory,
                    &NoPlugins,
                    cfg(SWAP_BLOCK),
                    &prev_step,
                )
                .expect("recompile stepped"),
            );
            step_weaks.push(Arc::downgrade(&next_step));
            handle
                .submit_plan(Arc::clone(&next_step))
                .expect("submit stepped swap");
            prev_step = next_step;
        }

        let start = blk * SWAP_BLOCK;
        let end = start + SWAP_BLOCK;

        let ((), a_off) = alloc_guard::count_allocations(|| {
            renderer.render_into(&mut off_l[start..end], &mut off_r[start..end]);
        });
        off_allocs += a_off;

        let ((), a_step) = alloc_guard::count_allocations(|| {
            let mut out: [&mut [f32]; 2] = [&mut step_l[start..end], &mut step_r[start..end]];
            engine.process_block(&mut out, SWAP_BLOCK);
        });
        step_allocs += a_step;

        while renderer.retired().pop().is_some() {
            off_retired_drained += 1;
        }
        while retired.pop().is_some() {
            step_retired_drained += 1;
        }
    }

    let expected_swaps = swap_edges.len();
    assert_eq!(expected_swaps, 11);
    assert_eq!(off_allocs, 0, "offline swaps allocated/deallocated");
    assert_eq!(step_allocs, 0, "stepped swaps allocated/deallocated");
    assert_eq!(
        off_factory.created.get(),
        off_created_initial,
        "recompile must carry unchanged devices without creating new instances"
    );
    assert_eq!(
        step_factory.created.get(),
        step_created_initial,
        "stepped recompile must carry unchanged devices without creating new instances"
    );
    assert_eq!(off_retired_drained, expected_swaps);
    assert_eq!(step_retired_drained, expected_swaps);
    assert_eq!(handle.status().snapshot().missed_plan_count, 0);
    assert!(!engine.has_held_plan());
    assert!(!engine.is_faulted());

    // Teardown and verify every submitted RenderPlan Arc is dead.
    drop(prev_off);
    drop(prev_step);
    drop(renderer);
    drop(engine);
    drop(handle);
    drop(retired);

    let off_alive = off_weaks.iter().filter(|w| w.upgrade().is_some()).count();
    let step_alive = step_weaks.iter().filter(|w| w.upgrade().is_some()).count();
    assert_eq!(
        off_alive, 0,
        "all offline plans must be dead after teardown"
    );
    assert_eq!(
        step_alive, 0,
        "all stepped plans must be dead after teardown"
    );

    let swap_path_diff = compare_stereo(&off_l, &off_r, &step_l, &step_r);
    let cont_diff = compare_stereo(&ref_l, &ref_r, &step_l, &step_r);

    // Measure max sample-to-sample step across all 11 swap edges vs surrounding 1 ms.
    let mut max_edge_delta = 0.0f32;
    let mut max_around_delta = 0.0f32;
    for &edge in &swap_edges {
        let dl = (step_l[edge] - step_l[edge - 1]).abs();
        let dr = (step_r[edge] - step_r[edge - 1]).abs();
        max_edge_delta = max_edge_delta.max(dl).max(dr);
        for i in (edge - 48)..(edge + 48) {
            if i == edge {
                continue;
            }
            let al = (step_l[i] - step_l[i - 1]).abs();
            let ar = (step_r[i] - step_r[i - 1]).abs();
            max_around_delta = max_around_delta.max(al).max(ar);
        }
    }

    println!(
        "SWAP_CONTINUITY swaps={expected_swaps} off_allocs={off_allocs} step_allocs={step_allocs} path_max_diff={:.9e} path_bits={} cont_max_diff={:.9e} cont_bits={} max_edge_delta={:.6} max_around_delta={:.6} retired_off={off_retired_drained} retired_step={step_retired_drained} alive_after_teardown=0/{}",
        swap_path_diff.max_abs_diff,
        swap_path_diff.bit_mismatches,
        cont_diff.max_abs_diff,
        cont_diff.bit_mismatches,
        max_edge_delta,
        max_around_delta,
        off_weaks.len() + step_weaks.len()
    );

    assert_eq!(swap_path_diff.max_abs_diff, 0.0);
    assert_eq!(swap_path_diff.bit_mismatches, 0);
    assert_eq!(cont_diff.max_abs_diff, 0.0);
    assert_eq!(cont_diff.bit_mismatches, 0);
    assert!(
        max_edge_delta <= max_around_delta + 1e-6,
        "discontinuity at swap edge: {max_edge_delta} > {max_around_delta}"
    );

    // -----------------------------------------------------------------------
    // Phase B: 7 repeated active mix-change swaps (gain + pan edits) with
    // background `Collector` draining retired plans on the stepped engine.
    // -----------------------------------------------------------------------
    let active_frames = ACTIVE_SWAP_BLOCKS * SWAP_BLOCK;
    let act_off_factory = StressFactory::default();
    let act_step_factory = StressFactory::default();
    let mut act_prev_off = Arc::new(compile_stress(&fixture.proj, &act_off_factory, SWAP_BLOCK));
    let mut act_prev_step = Arc::new(compile_stress(&fixture.proj, &act_step_factory, SWAP_BLOCK));
    let mut act_weaks: Vec<Weak<RenderPlan>> = vec![
        Arc::downgrade(&act_prev_off),
        Arc::downgrade(&act_prev_step),
    ];

    let mut act_renderer =
        OfflineRenderer::new(Arc::clone(&act_prev_off), SWAP_BLOCK).expect("offline");
    let act_parts = Engine::create(cfg(SWAP_BLOCK)).expect("engine");
    let (mut act_engine, mut act_handle, act_retired) =
        (act_parts.engine, act_parts.handle, act_parts.retired);
    let collector = Collector::spawn(act_retired).expect("spawn collector");
    act_handle
        .submit_plan(Arc::clone(&act_prev_step))
        .expect("submit");
    act_engine.start_without_fade();

    let (mut act_off_l, mut act_off_r) = (vec![0.0; active_frames], vec![0.0; active_frames]);
    let (mut act_step_l, mut act_step_r) = (vec![0.0; active_frames], vec![0.0; active_frames]);
    let mut act_off_allocs = 0u64;
    let mut act_step_allocs = 0u64;
    let mut act_swaps = 0usize;

    for blk in 0..ACTIVE_SWAP_BLOCKS {
        if blk > 0 && blk % 16 == 0 {
            let next_proj = mutate_active_gain(&fixture, act_swaps);
            act_swaps += 1;

            let next_off = Arc::new(
                recompile(
                    &next_proj.doc,
                    &next_proj.media,
                    &act_off_factory,
                    &NoPlugins,
                    cfg(SWAP_BLOCK),
                    &act_prev_off,
                )
                .expect("recompile active offline"),
            );
            act_weaks.push(Arc::downgrade(&next_off));
            act_renderer
                .handle_mut()
                .submit_plan(Arc::clone(&next_off))
                .expect("submit active offline");
            act_prev_off = next_off;

            let next_step = Arc::new(
                recompile(
                    &next_proj.doc,
                    &next_proj.media,
                    &act_step_factory,
                    &NoPlugins,
                    cfg(SWAP_BLOCK),
                    &act_prev_step,
                )
                .expect("recompile active stepped"),
            );
            act_weaks.push(Arc::downgrade(&next_step));
            act_handle
                .submit_plan(Arc::clone(&next_step))
                .expect("submit active stepped");
            act_prev_step = next_step;
        }

        let start = blk * SWAP_BLOCK;
        let end = start + SWAP_BLOCK;

        let ((), a_off) = alloc_guard::count_allocations(|| {
            act_renderer.render_into(&mut act_off_l[start..end], &mut act_off_r[start..end]);
        });
        act_off_allocs += a_off;

        let ((), a_step) = alloc_guard::count_allocations(|| {
            let mut out: [&mut [f32]; 2] =
                [&mut act_step_l[start..end], &mut act_step_r[start..end]];
            act_engine.process_block(&mut out, SWAP_BLOCK);
        });
        act_step_allocs += a_step;

        while act_renderer.retired().pop().is_some() {}
    }

    assert_eq!(act_swaps, 7);
    assert_eq!(act_off_allocs, 0);
    assert_eq!(act_step_allocs, 0);
    assert_eq!(act_handle.status().snapshot().missed_plan_count, 0);

    // Wait briefly for Collector to drain all retired plans, then stop it.
    std::thread::sleep(Duration::from_millis(25));
    let collected = collector.collected();
    let remaining_q = collector.stop().expect("stop collector");
    assert_eq!(collected, act_swaps as u64);
    assert!(remaining_q.is_empty());

    drop(act_prev_off);
    drop(act_prev_step);
    drop(act_renderer);
    drop(act_engine);
    drop(act_handle);
    drop(remaining_q);

    let act_alive = act_weaks.iter().filter(|w| w.upgrade().is_some()).count();
    assert_eq!(
        act_alive, 0,
        "all active-swap plans must be dead after teardown"
    );

    let act_parity = compare_stereo(&act_off_l, &act_off_r, &act_step_l, &act_step_r);
    let act_vs_ref = compare_stereo(
        &ref_l[..active_frames],
        &ref_r[..active_frames],
        &act_step_l,
        &act_step_r,
    );
    println!(
        "SWAP_ACTIVE swaps={act_swaps} off_allocs={act_off_allocs} step_allocs={act_step_allocs} path_max_diff={:.9e} path_bits={} vs_noswap_max_diff={:.6} vs_noswap_rms_diff={:.6} collected={collected} alive_after_teardown=0/{}",
        act_parity.max_abs_diff,
        act_parity.bit_mismatches,
        act_vs_ref.max_abs_diff,
        act_vs_ref.rms_diff,
        act_weaks.len()
    );

    assert_eq!(act_parity.non_finite, 0);
    assert_eq!(act_parity.max_abs_diff, 0.0);
    assert_eq!(act_parity.bit_mismatches, 0);
    assert!(
        act_vs_ref.max_abs_diff > 1e-3,
        "active mix edits must produce measurable output transition vs no-swap reference"
    );
}

#[test]
fn negative_controls_alloc_dealloc_parity_and_retained_plan() {
    assert!(
        alloc_guard::is_installed(),
        "CountingAllocator must be installed"
    );

    // 1. Controlled allocation inside guard must be counted and trip assert_no_alloc.
    let ((), alloc_calls) = alloc_guard::count_allocations(|| {
        let v = std::hint::black_box(vec![42u8; 64]);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected alloc+dealloc, got {alloc_calls}"
    );
    let alloc_panicked = std::panic::catch_unwind(|| {
        assert_no_alloc(|| std::hint::black_box(vec![1u8; 32]).len());
    })
    .is_err();
    assert!(alloc_panicked, "Vec allocation must trip assert_no_alloc");

    // 2. Controlled deallocation alone (allocated outside, dropped inside) must
    // be counted and trip assert_no_alloc (proving final Arc<RenderPlan> drop
    // on the audio thread would be caught).
    let boxed = Box::new([7u64; 16]);
    let ((), dealloc_calls) = alloc_guard::count_allocations(|| {
        drop(std::hint::black_box(boxed));
    });
    assert!(
        dealloc_calls >= 1,
        "expected dealloc count >= 1, got {dealloc_calls}"
    );
    let boxed2 = Box::new([9u64; 16]);
    let dealloc_panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        assert_no_alloc(|| drop(std::hint::black_box(boxed2)));
    }))
    .is_err();
    assert!(
        dealloc_panicked,
        "Box deallocation alone must trip assert_no_alloc"
    );

    // 3. Controlled parity mismatch: perturbing one sample by 1e-5 must be
    // detected by compare_stereo with nonzero max_abs_diff, rms_diff, and bits.
    let a = vec![0.25f32; 512];
    let mut b = a.clone();
    b[127] += 1e-5;
    let diff = compare_stereo(&a, &a, &b, &a);
    assert!(diff.max_abs_diff >= 9.9e-6 && diff.rms_diff > 0.0 && diff.bit_mismatches == 1);

    // 4. Controlled retained-plan check: holding one extra Arc<RenderPlan>
    // keeps Weak::upgrade() alive after Engine teardown until dropped.
    let fixture = build_scaled_fixture();
    let factory = StressFactory::default();
    let plan = Arc::new(compile_stress(&fixture.proj, &factory, 256));
    let retained = Arc::clone(&plan);
    let weak = Arc::downgrade(&plan);
    let (_, _, allocs, _) = render_stepped_guarded(plan, 256, 512);
    assert_eq!(allocs, 0);
    assert!(
        weak.upgrade().is_some() && weak.strong_count() == 1,
        "retained Arc must be detected as still alive"
    );
    drop(retained);
    assert!(
        weak.upgrade().is_none() && weak.strong_count() == 0,
        "dropping retained Arc must release plan"
    );

    println!(
        "NEGATIVE_CONTROLS alloc_calls={alloc_calls} alloc_panicked={alloc_panicked} dealloc_calls={dealloc_calls} dealloc_panicked={dealloc_panicked} parity_detected_max={:.6e} parity_detected_bits={} retained_detected=true",
        diff.max_abs_diff, diff.bit_mismatches
    );
}
