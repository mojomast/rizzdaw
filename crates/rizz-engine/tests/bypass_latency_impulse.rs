//! E35 (#119): measure compensated impulse location across bypass and re-enable
//! with unchanged latency, across parallel host-PDC tracks, compensated
//! send/return routing, 1-frame / sub-latency bypass durations, builtin and
//! plugin processors, and multiple block sizes under the RT allocation guard.
mod common;

use common::alloc_guard::{count_allocations, is_installed};
use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::params::ParamDesc;
use rizz_core::plugin_api::{ParamEvent, PluginProcessor};
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, DeviceKind, DeviceSlot};
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rizz_engine::{OfflineRenderer, PluginDevice, PluginProvider, RenderPlan, compile};
use std::sync::Arc;

const FRAMES: usize = 600;
const MEDIA_FRAMES: usize = 24_000;
const BLOCKS: [usize; 6] = [1, 7, 13, 31, 97, 313];
const PARTS: [usize; 7] = [19, 7, 64, 1, 31, 13, 97];

const WET_L: f32 = 0.5;
const WET_R: f32 = -0.25;
const AMP_TOL: f32 = 1e-6;

/// Builtin latency test double: delays stereo audio by `n` samples, reports
/// `latency_samples() == n`, and scales wet output by `(wet_l, wet_r)` so wet
/// and bypassed (dry) impulses are algebraically distinguishable.
struct SignedLatencyProc {
    n: usize,
    wet_l: f32,
    wet_r: f32,
    bl: Vec<f32>,
    br: Vec<f32>,
    pos: usize,
}

impl SignedLatencyProc {
    fn new(n: usize, wet_l: f32, wet_r: f32) -> Self {
        Self {
            n,
            wet_l,
            wet_r,
            bl: vec![0.0; n.max(1)],
            br: vec![0.0; n.max(1)],
            pos: 0,
        }
    }
}

impl Processor for SignedLatencyProc {
    fn params(&self) -> &'static [ParamDesc] {
        &[]
    }

    fn set_sample_rate(&mut self, _: u32, _: usize) {
        self.reset();
    }

    fn reset(&mut self) {
        self.bl.fill(0.0);
        self.br.fill(0.0);
        self.pos = 0;
    }

    fn latency_samples(&self) -> u32 {
        self.n as u32
    }

    fn process(&mut self, l: &mut [f32], r: &mut [f32], frames: usize, _: &ParamBlock) {
        if self.n == 0 {
            for i in 0..frames {
                l[i] *= self.wet_l;
                r[i] *= self.wet_r;
            }
            return;
        }
        for i in 0..frames {
            let out_l = self.bl[self.pos] * self.wet_l;
            let out_r = self.br[self.pos] * self.wet_r;
            self.bl[self.pos] = l[i];
            self.br[self.pos] = r[i];
            l[i] = out_l;
            r[i] = out_r;
            self.pos = (self.pos + 1) % self.n;
        }
    }
}

/// Plugin processor double matching [`SignedLatencyProc`] semantics.
struct SignedDelayPlugin {
    n: usize,
    wet_l: f32,
    wet_r: f32,
    bl: Vec<f32>,
    br: Vec<f32>,
    pos: usize,
}

impl PluginProcessor for SignedDelayPlugin {
    fn process(
        &mut self,
        inputs: &[&[f32]],
        outputs: &mut [&mut [f32]],
        frames: usize,
        _: &[ParamEvent],
    ) {
        for i in 0..frames {
            let (xl, xr) = (inputs[0][i], inputs[1][i]);
            if self.n == 0 {
                outputs[0][i] = xl * self.wet_l;
                outputs[1][i] = xr * self.wet_r;
                continue;
            }
            outputs[0][i] = self.bl[self.pos] * self.wet_l;
            outputs[1][i] = self.br[self.pos] * self.wet_r;
            self.bl[self.pos] = xl;
            self.br[self.pos] = xr;
            self.pos = (self.pos + 1) % self.n;
        }
    }
}

struct SignedTestPlugins {
    wet_l: f32,
    wet_r: f32,
}

impl PluginProvider for SignedTestPlugins {
    fn processor(&self, slot: &DeviceSlot, _: u32, _: usize) -> Result<PluginDevice, String> {
        let DeviceKind::Clap { plugin_id, .. } = slot.kind() else {
            return Err("not a plugin".into());
        };
        let n: usize = plugin_id
            .strip_prefix("test.signed_latency")
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| format!("plugin {plugin_id} not installed"))?;
        Ok(PluginDevice {
            processor: Box::new(SignedDelayPlugin {
                n,
                wet_l: self.wet_l,
                wet_r: self.wet_r,
                bl: vec![0.0; n.max(1)],
                br: vec![0.0; n.max(1)],
                pos: 0,
            }),
            latency_samples: n as u32,
        })
    }
}

#[derive(Clone, Copy, Debug)]
struct ExpectedImpulse {
    label: &'static str,
    input_frame: usize,
    expected_frame: usize,
    expected_l: f32,
    expected_r: f32,
}

#[derive(Debug, Default)]
struct ComparisonReport {
    observed_nonzero: Vec<usize>,
    missing_frames: Vec<usize>,
    extra_frames: Vec<usize>,
    amp_mismatches: usize,
    max_err_l: f32,
    max_err_r: f32,
}

impl ComparisonReport {
    fn is_exact(&self) -> bool {
        self.missing_frames.is_empty() && self.extra_frames.is_empty() && self.amp_mismatches == 0
    }
}

fn compare_impulses(l: &[f32], r: &[f32], expected: &[ExpectedImpulse]) -> ComparisonReport {
    assert_eq!(l.len(), r.len());
    let mut observed_nonzero = Vec::new();
    for i in 0..l.len() {
        if l[i] != 0.0 || r[i] != 0.0 {
            observed_nonzero.push(i);
        }
    }
    let expected_frames: Vec<usize> = expected.iter().map(|e| e.expected_frame).collect();
    let missing_frames: Vec<usize> = expected_frames
        .iter()
        .copied()
        .filter(|f| !observed_nonzero.contains(f))
        .collect();
    let extra_frames: Vec<usize> = observed_nonzero
        .iter()
        .copied()
        .filter(|f| !expected_frames.contains(f))
        .collect();

    let mut amp_mismatches = 0;
    let mut max_err_l = 0.0f32;
    let mut max_err_r = 0.0f32;
    for e in expected {
        let el = (l[e.expected_frame] - e.expected_l).abs();
        let er = (r[e.expected_frame] - e.expected_r).abs();
        max_err_l = max_err_l.max(el);
        max_err_r = max_err_r.max(er);
        if el > AMP_TOL || er > AMP_TOL {
            amp_mismatches += 1;
        }
    }

    ComparisonReport {
        observed_nonzero,
        missing_frames,
        extra_frames,
        amp_mismatches,
        max_err_l,
        max_err_r,
    }
}

fn stereo_impulse_train(
    frames: usize,
    hits: &[usize],
    amp_l: f32,
    amp_r: f32,
) -> (Vec<f32>, Vec<f32>) {
    let mut l = vec![0.0; frames];
    let mut r = vec![0.0; frames];
    for &t in hits {
        l[t] = amp_l;
        r[t] = amp_r;
    }
    (l, r)
}

fn render_segment_irregular(
    renderer: &mut OfflineRenderer,
    l: &mut [f32],
    r: &mut [f32],
    start: usize,
    end: usize,
    part_idx: &mut usize,
) -> usize {
    let mut pos = start;
    let mut calls = 0;
    while pos < end {
        let n = PARTS[*part_idx % PARTS.len()].min(end - pos);
        assert_no_alloc(|| renderer.render_into(&mut l[pos..pos + n], &mut r[pos..pos + n]));
        *part_idx += 1;
        pos += n;
        calls += 1;
    }
    calls
}

fn run_bypass_reenable_sequence(
    plan_on: RenderPlan,
    plan_off: RenderPlan,
    plan_resumed: RenderPlan,
    block: usize,
    t_bypass: usize,
    t_reenable: usize,
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut renderer = OfflineRenderer::new(Arc::new(plan_on), block).unwrap();
    let mut l = vec![0.0; FRAMES];
    let mut r = vec![0.0; FRAMES];
    let mut part_idx = 0usize;
    let mut calls = 0usize;

    calls += render_segment_irregular(&mut renderer, &mut l, &mut r, 0, t_bypass, &mut part_idx);
    renderer
        .handle_mut()
        .submit_plan(Arc::new(plan_off))
        .unwrap();
    calls += render_segment_irregular(
        &mut renderer,
        &mut l,
        &mut r,
        t_bypass,
        t_reenable,
        &mut part_idx,
    );
    renderer
        .handle_mut()
        .submit_plan(Arc::new(plan_resumed))
        .unwrap();
    calls += render_segment_irregular(
        &mut renderer,
        &mut l,
        &mut r,
        t_reenable,
        FRAMES,
        &mut part_idx,
    );
    (l, r, calls)
}

fn set_first_device_enabled(p: &mut Proj, track_id: rizz_core::TrackId, enabled: bool) {
    let t = p.track(track_id);
    let mut chain = t.devices().to_vec();
    chain[0] = Arc::new(chain[0].as_ref().clone().with_enabled(enabled));
    p.replace_track(t.with_devices(chain));
}

#[test]
fn compensated_parallel_tracks_impulse_locations_across_bypass_and_reenable() {
    assert!(is_installed(), "CountingAllocator must be installed");

    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const PDC_B: usize = LAT_A - LAT_B;
    const T_BYPASS: usize = 100;
    const T_REENABLE: usize = 220;
    // t1 = 85 enters wet 15 frames before bypass -> 22 frames remain frozen in
    // wet buffer, so stale wet would exit at T_REENABLE + 22 = 242 if unguarded.
    const STALE_WET_FRAME: usize = T_REENABLE + (LAT_A - (T_BYPASS - 85));
    const HITS: [usize; 6] = [20, 85, 140, 200, 220, 300];
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let wet_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let wet_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let dry_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let dry_r = CENTRE * (AMP_A.1 + AMP_B.1);

    let expected = [
        ExpectedImpulse {
            label: "pre_bypass_wet",
            input_frame: 20,
            expected_frame: 20 + LAT_A,
            expected_l: wet_l,
            expected_r: wet_r,
        },
        ExpectedImpulse {
            label: "in_flight_across_bypass_dry",
            input_frame: 85,
            expected_frame: 85 + LAT_A,
            expected_l: dry_l,
            expected_r: dry_r,
        },
        ExpectedImpulse {
            label: "steady_bypass_dry",
            input_frame: 140,
            expected_frame: 140 + LAT_A,
            expected_l: dry_l,
            expected_r: dry_r,
        },
        ExpectedImpulse {
            label: "in_flight_across_reenable_warmup_dry",
            input_frame: 200,
            expected_frame: 200 + LAT_A,
            expected_l: dry_l,
            expected_r: dry_r,
        },
        ExpectedImpulse {
            label: "exact_reenable_boundary_wet",
            input_frame: 220,
            expected_frame: 220 + LAT_A,
            expected_l: wet_l,
            expected_r: wet_r,
        },
        ExpectedImpulse {
            label: "post_reenable_steady_wet",
            input_frame: 300,
            expected_frame: 300 + LAT_A,
            expected_l: wet_l,
            expected_r: wet_r,
        },
    ];

    let mut p = Proj::new();
    let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_A.0, AMP_A.1);
    let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_B.0, AMP_B.1);
    let ma = p.add_media(vec![al, ar]);
    let mb = p.add_media(vec![bl, br]);
    let dev_a = builtin(BuiltinKind::GainPan);
    let dev_b = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default()
        .with(dev_a.id(), || {
            Box::new(SignedLatencyProc::new(LAT_A, WET_L, WET_R))
        })
        .with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));

    let track_a = p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
    let track_b = p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

    let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        set_first_device_enabled(&mut p, track_a, true);
        let plan_on = p.compile_with(&factory, block);
        set_first_device_enabled(&mut p, track_a, false);
        let plan_off = p.compile_with(&factory, block);
        set_first_device_enabled(&mut p, track_a, true);
        let plan_resumed = p.compile_with(&factory, block);

        for (stage, plan) in [
            ("on", &plan_on),
            ("off", &plan_off),
            ("resumed", &plan_resumed),
        ] {
            assert!(plan.report().is_clean(), "{stage}: {:?}", plan.report());
            assert_eq!(plan.output_latency(), LAT_A, "stage={stage} block={block}");
            assert_eq!(plan.track_compensation(track_a), Some(0));
            assert_eq!(plan.track_compensation(track_b), Some(PDC_B));
        }

        let (l, r, calls) = run_bypass_reenable_sequence(
            plan_on,
            plan_off,
            plan_resumed,
            block,
            T_BYPASS,
            T_REENABLE,
        );
        let report = compare_impulses(&l, &r, &expected);
        assert!(
            report.is_exact(),
            "parallel tracks mismatch block={block}: {report:?}"
        );
        assert_eq!(
            (l[STALE_WET_FRAME], r[STALE_WET_FRAME]),
            (0.0, 0.0),
            "stale frozen wet impulse leaked at {STALE_WET_FRAME} block={block}"
        );

        if let Some((rl, rr)) = &ref_out {
            assert_eq!(
                l, *rl,
                "L differs from block={} at block={block}",
                BLOCKS[0]
            );
            assert_eq!(
                r, *rr,
                "R differs from block={} at block={block}",
                BLOCKS[0]
            );
        } else {
            println!(
                "[E35 parallel_tracks] lat_a={LAT_A} lat_b={LAT_B} pdc_b={PDC_B} \
                 t_bypass={T_BYPASS} t_reenable={T_REENABLE} stale_wet_frame={STALE_WET_FRAME} \
                 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            for e in &expected {
                println!(
                    "  {} in={} exp_frame={} obs_l={:.6} (exp {:.6}) obs_r={:.6} (exp {:.6})",
                    e.label,
                    e.input_frame,
                    e.expected_frame,
                    l[e.expected_frame],
                    e.expected_l,
                    r[e.expected_frame],
                    e.expected_r
                );
            }
            ref_out = Some((l, r));
        }
    }
}

#[test]
fn compensated_send_return_bypass_and_reenable_keeps_dry_and_return_locked() {
    assert!(is_installed(), "CountingAllocator must be installed");

    const SRC_LAT: usize = 37;
    const RET_LAT: usize = 21;
    const TOTAL_LAT: usize = SRC_LAT + RET_LAT;
    const T_BYPASS: usize = 150;
    const T_REENABLE: usize = 260;
    // Input t1 = 105 arrives at Return at 105 + 37 = 142, 8 frames before
    // T_BYPASS = 150 -> 13 frames remain frozen in Return wet buffer, so stale
    // wet would exit at T_REENABLE + 13 = 273 if unguarded.
    const STALE_WET_FRAME: usize = T_REENABLE + (RET_LAT - (T_BYPASS - (105 + SRC_LAT)));
    const HITS: [usize; 6] = [20, 105, 170, 210, 223, 310];
    const SRC_AMP: (f32, f32) = (0.4, 0.3);

    // Centered source applies constant-power pan (CENTRE); PostFader 0 dB send
    // to a centered Return bus passes at unity, so Dry and Return each carry
    // CENTRE * src (Return wet scales by (WET_L, WET_R)).
    let dry_path_l = CENTRE * SRC_AMP.0;
    let dry_path_r = CENTRE * SRC_AMP.1;
    let ret_dry_l = dry_path_l;
    let ret_dry_r = dry_path_r;
    let ret_wet_l = ret_dry_l * WET_L;
    let ret_wet_r = ret_dry_r * WET_R;

    let sum_wet_l = dry_path_l + ret_wet_l;
    let sum_wet_r = dry_path_r + ret_wet_r;
    let sum_dry_l = dry_path_l + ret_dry_l;
    let sum_dry_r = dry_path_r + ret_dry_r;

    let expected = [
        ExpectedImpulse {
            label: "pre_bypass_wet",
            input_frame: 20,
            expected_frame: 20 + TOTAL_LAT,
            expected_l: sum_wet_l,
            expected_r: sum_wet_r,
        },
        ExpectedImpulse {
            label: "in_flight_across_bypass_dry",
            input_frame: 105,
            expected_frame: 105 + TOTAL_LAT,
            expected_l: sum_dry_l,
            expected_r: sum_dry_r,
        },
        ExpectedImpulse {
            label: "steady_bypass_dry",
            input_frame: 170,
            expected_frame: 170 + TOTAL_LAT,
            expected_l: sum_dry_l,
            expected_r: sum_dry_r,
        },
        ExpectedImpulse {
            label: "in_flight_across_reenable_warmup_dry",
            input_frame: 210,
            expected_frame: 210 + TOTAL_LAT,
            expected_l: sum_dry_l,
            expected_r: sum_dry_r,
        },
        ExpectedImpulse {
            label: "exact_reenable_boundary_wet",
            input_frame: 223,
            expected_frame: 223 + TOTAL_LAT,
            expected_l: sum_wet_l,
            expected_r: sum_wet_r,
        },
        ExpectedImpulse {
            label: "post_reenable_steady_wet",
            input_frame: 310,
            expected_frame: 310 + TOTAL_LAT,
            expected_l: sum_wet_l,
            expected_r: sum_wet_r,
        },
    ];

    let mut p = Proj::new();
    let (sl, sr) = stereo_impulse_train(MEDIA_FRAMES, &HITS, SRC_AMP.0, SRC_AMP.1);
    let ms = p.add_media(vec![sl, sr]);
    let dev_src = builtin(BuiltinKind::GainPan);
    let dev_ret = builtin(BuiltinKind::GainPan);
    let factory = TestFactory::default()
        .with(dev_src.id(), || Box::new(LatencyProc::new(SRC_LAT)))
        .with(dev_ret.id(), || {
            Box::new(SignedLatencyProc::new(RET_LAT, WET_L, WET_R))
        });

    let ret_bus = Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]).with_devices(vec![Arc::new(dev_ret)]))
    .unwrap();
    let ret_id = p.add_track(ret_bus);

    let src_track = Patch {
        sends: vec![Send {
            target: ret_id,
            db: 0.0,
            tap: Tap::PostFader,
        }],
        ..Default::default()
    }
    .apply(&track(vec![clip(ms, 0, BEAT)]).with_devices(vec![Arc::new(dev_src)]))
    .unwrap();
    let src_id = p.add_track(src_track);

    let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        set_first_device_enabled(&mut p, ret_id, true);
        let plan_on = p.compile_with(&factory, block);
        set_first_device_enabled(&mut p, ret_id, false);
        let plan_off = p.compile_with(&factory, block);
        set_first_device_enabled(&mut p, ret_id, true);
        let plan_resumed = p.compile_with(&factory, block);

        for (stage, plan) in [
            ("on", &plan_on),
            ("off", &plan_off),
            ("resumed", &plan_resumed),
        ] {
            assert!(plan.report().is_clean(), "{stage}: {:?}", plan.report());
            assert_eq!(
                plan.output_latency(),
                TOTAL_LAT,
                "stage={stage} block={block}"
            );
            assert_eq!(plan.track_compensation(src_id), Some(RET_LAT));
            assert_eq!(plan.track_compensation(ret_id), Some(0));
        }

        let (l, r, calls) = run_bypass_reenable_sequence(
            plan_on,
            plan_off,
            plan_resumed,
            block,
            T_BYPASS,
            T_REENABLE,
        );
        let report = compare_impulses(&l, &r, &expected);
        assert!(
            report.is_exact(),
            "send/return mismatch block={block}: {report:?}"
        );
        assert_eq!(
            (l[STALE_WET_FRAME], r[STALE_WET_FRAME]),
            (0.0, 0.0),
            "stale frozen wet impulse leaked at {STALE_WET_FRAME} block={block}"
        );

        if let Some((rl, rr)) = &ref_out {
            assert_eq!(
                l, *rl,
                "L differs from block={} at block={block}",
                BLOCKS[0]
            );
            assert_eq!(
                r, *rr,
                "R differs from block={} at block={block}",
                BLOCKS[0]
            );
        } else {
            println!(
                "[E35 send_return] src_lat={SRC_LAT} ret_lat={RET_LAT} total_lat={TOTAL_LAT} \
                 t_bypass={T_BYPASS} t_reenable={T_REENABLE} stale_wet_frame={STALE_WET_FRAME} \
                 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            for e in &expected {
                println!(
                    "  {} in={} exp_frame={} obs_l={:.6} (exp {:.6}) obs_r={:.6} (exp {:.6})",
                    e.label,
                    e.input_frame,
                    e.expected_frame,
                    l[e.expected_frame],
                    e.expected_l,
                    r[e.expected_frame],
                    e.expected_r
                );
            }
            ref_out = Some((l, r));
        }
    }
}

#[test]
fn short_bypass_one_frame_and_sub_latency_suppresses_frozen_wet_echo_builtin_and_plugin() {
    assert!(is_installed(), "CountingAllocator must be installed");

    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const PDC_B: usize = LAT_A - LAT_B;
    const T_BYPASS: usize = 100;
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let wet_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let wet_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let dry_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let dry_r = CENTRE * (AMP_A.1 + AMP_B.1);

    for (mode, use_plugin) in [("builtin", false), ("plugin", true)] {
        for (case_name, bypass_len) in [("one_frame", 1usize), ("sub_latency_13", 13usize)] {
            let t_reenable = T_BYPASS + bypass_len;
            // t1 = 85 enters wet 15 frames before T_BYPASS = 100 -> 22 frames
            // remain frozen in wet; stale wet would exit at t_reenable + 22.
            let stale_wet_frame = t_reenable + (LAT_A - (T_BYPASS - 85));
            let hits = [20usize, 85, T_BYPASS, t_reenable, 250];
            let expected = [
                ExpectedImpulse {
                    label: "pre_bypass_wet",
                    input_frame: 20,
                    expected_frame: 20 + LAT_A,
                    expected_l: wet_l,
                    expected_r: wet_r,
                },
                ExpectedImpulse {
                    label: "in_flight_across_short_bypass_dry",
                    input_frame: 85,
                    expected_frame: 85 + LAT_A,
                    expected_l: dry_l,
                    expected_r: dry_r,
                },
                ExpectedImpulse {
                    label: "injected_at_bypass_start_warmup_dry",
                    input_frame: T_BYPASS,
                    expected_frame: T_BYPASS + LAT_A,
                    expected_l: dry_l,
                    expected_r: dry_r,
                },
                ExpectedImpulse {
                    label: "exact_reenable_boundary_wet",
                    input_frame: t_reenable,
                    expected_frame: t_reenable + LAT_A,
                    expected_l: wet_l,
                    expected_r: wet_r,
                },
                ExpectedImpulse {
                    label: "post_reenable_steady_wet",
                    input_frame: 250,
                    expected_frame: 250 + LAT_A,
                    expected_l: wet_l,
                    expected_r: wet_r,
                },
            ];

            let mut p = Proj::new();
            let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &hits, AMP_A.0, AMP_A.1);
            let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &hits, AMP_B.0, AMP_B.1);
            let ma = p.add_media(vec![al, ar]);
            let mb = p.add_media(vec![bl, br]);
            let dev_a = if use_plugin {
                plugin_slot("test.signed_latency37")
            } else {
                builtin(BuiltinKind::GainPan)
            };
            let dev_b = builtin(BuiltinKind::GainPan);
            let factory = TestFactory::default()
                .with(dev_a.id(), || {
                    Box::new(SignedLatencyProc::new(LAT_A, WET_L, WET_R))
                })
                .with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
            let plugins = SignedTestPlugins {
                wet_l: WET_L,
                wet_r: WET_R,
            };

            let track_a =
                p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
            let track_b =
                p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

            let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
            for &block in &BLOCKS {
                set_first_device_enabled(&mut p, track_a, true);
                let plan_on = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
                set_first_device_enabled(&mut p, track_a, false);
                let plan_off = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
                set_first_device_enabled(&mut p, track_a, true);
                let plan_resumed =
                    compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();

                for plan in [&plan_on, &plan_off, &plan_resumed] {
                    assert!(plan.report().is_clean(), "{:?}", plan.report());
                    assert_eq!(plan.output_latency(), LAT_A);
                    assert_eq!(plan.track_compensation(track_a), Some(0));
                    assert_eq!(plan.track_compensation(track_b), Some(PDC_B));
                }

                let (l, r, calls) = run_bypass_reenable_sequence(
                    plan_on,
                    plan_off,
                    plan_resumed,
                    block,
                    T_BYPASS,
                    t_reenable,
                );
                let report = compare_impulses(&l, &r, &expected);
                assert!(
                    report.is_exact(),
                    "mode={mode} case={case_name} block={block}: {report:?}"
                );
                assert_eq!(
                    (l[stale_wet_frame], r[stale_wet_frame]),
                    (0.0, 0.0),
                    "stale wet leaked at {stale_wet_frame} mode={mode} case={case_name} block={block}"
                );

                if let Some((rl, rr)) = &ref_out {
                    assert_eq!(l, *rl);
                    assert_eq!(r, *rr);
                } else {
                    println!(
                        "[E35 short_bypass {mode}/{case_name}] bypass_len={bypass_len} \
                         t_reenable={t_reenable} stale_wet_frame={stale_wet_frame} \
                         callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                        report.max_err_l, report.max_err_r, report.observed_nonzero
                    );
                    ref_out = Some((l, r));
                }
            }
        }
    }
}

#[test]
fn negative_control_alloc_guard_and_impulse_location_sensitivity() {
    // 1. Allocation guard sensitivity: must count intentional heap alloc + dealloc.
    assert!(is_installed(), "CountingAllocator must be installed");
    let (_, alloc_calls) = count_allocations(|| {
        let v = std::hint::black_box(vec![1u8; 128]);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >= 2 allocator calls (alloc + dealloc), got {alloc_calls}"
    );

    // Build a clean reference render for comparator sensitivity checks.
    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const T_BYPASS: usize = 100;
    const T_REENABLE: usize = 220;
    const HITS: [usize; 2] = [20, 140];
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let wet_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let wet_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let dry_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let dry_r = CENTRE * (AMP_A.1 + AMP_B.1);
    let expected = [
        ExpectedImpulse {
            label: "pre_bypass_wet",
            input_frame: 20,
            expected_frame: 20 + LAT_A,
            expected_l: wet_l,
            expected_r: wet_r,
        },
        ExpectedImpulse {
            label: "steady_bypass_dry",
            input_frame: 140,
            expected_frame: 140 + LAT_A,
            expected_l: dry_l,
            expected_r: dry_r,
        },
    ];

    let mut p = Proj::new();
    let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_A.0, AMP_A.1);
    let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_B.0, AMP_B.1);
    let ma = p.add_media(vec![al, ar]);
    let mb = p.add_media(vec![bl, br]);
    let dev_a = builtin(BuiltinKind::GainPan);
    let dev_b = builtin(BuiltinKind::GainPan);
    let dev_a_id = dev_a.id();
    let dev_b_id = dev_b.id();
    let factory = TestFactory::default()
        .with(dev_a_id, || {
            Box::new(SignedLatencyProc::new(LAT_A, WET_L, WET_R))
        })
        .with(dev_b_id, || Box::new(LatencyProc::new(LAT_B)));
    let track_a = p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
    let _track_b = p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

    set_first_device_enabled(&mut p, track_a, true);
    let plan_on = p.compile_with(&factory, 64);
    set_first_device_enabled(&mut p, track_a, false);
    let plan_off = p.compile_with(&factory, 64);
    set_first_device_enabled(&mut p, track_a, true);
    let plan_resumed = p.compile_with(&factory, 64);

    let (base_l, base_r, _) =
        run_bypass_reenable_sequence(plan_on, plan_off, plan_resumed, 64, T_BYPASS, T_REENABLE);
    assert!(compare_impulses(&base_l, &base_r, &expected).is_exact());

    // 2. Single-sample impulse location shift (+1 frame) must be caught.
    let mut shifted_l = vec![0.0; FRAMES];
    let mut shifted_r = vec![0.0; FRAMES];
    shifted_l[1..].copy_from_slice(&base_l[..FRAMES - 1]);
    shifted_r[1..].copy_from_slice(&base_r[..FRAMES - 1]);
    let shift_report = compare_impulses(&shifted_l, &shifted_r, &expected);
    assert_eq!(shift_report.missing_frames, vec![57, 177]);
    assert_eq!(shift_report.extra_frames, vec![58, 178]);

    // 3. Phantom stale-wet impulse (+1e-4 at frame 242) must be caught.
    let mut phantom_l = base_l.clone();
    phantom_l[242] = 1e-4;
    let phantom_report = compare_impulses(&phantom_l, &base_r, &expected);
    assert_eq!(phantom_report.extra_frames, vec![242]);
    assert!(phantom_report.missing_frames.is_empty());

    // 4. Single-channel amplitude error (+1e-4 on R at frame 177) must be caught.
    let mut glitch_r = base_r.clone();
    glitch_r[177] += 1e-4;
    let glitch_report = compare_impulses(&base_l, &glitch_r, &expected);
    assert_eq!(glitch_report.amp_mismatches, 1);
    assert!(approx(glitch_report.max_err_r, 1e-4, 1e-6));
    assert!(glitch_report.max_err_l <= AMP_TOL);

    // 5. Latency-change control: compiling bypassed plan with changed latency
    // (37 -> 29) changes output_latency and shifts impulse location 177 -> 169.
    let factory_changed = TestFactory::default()
        .with(dev_a_id, || {
            Box::new(SignedLatencyProc::new(29, WET_L, WET_R))
        })
        .with(dev_b_id, || Box::new(LatencyProc::new(LAT_B)));
    set_first_device_enabled(&mut p, track_a, true);
    let plan_on_2 = p.compile_with(&factory, 64);
    set_first_device_enabled(&mut p, track_a, false);
    let plan_off_changed = p.compile_with(&factory_changed, 64);
    set_first_device_enabled(&mut p, track_a, true);
    let plan_resumed_2 = p.compile_with(&factory, 64);
    assert_eq!(plan_off_changed.output_latency(), 29);
    let (changed_l, changed_r, _) = run_bypass_reenable_sequence(
        plan_on_2,
        plan_off_changed,
        plan_resumed_2,
        64,
        T_BYPASS,
        T_REENABLE,
    );
    let changed_report = compare_impulses(&changed_l, &changed_r, &expected);
    assert_eq!(changed_report.missing_frames, vec![177]);
    assert_eq!(changed_report.extra_frames, vec![169]);

    println!(
        "[E35 negative_control] alloc_calls={alloc_calls} \
         shift_missing={:?} shift_extra={:?} phantom_extra={:?} \
         glitch_mismatches={} glitch_err=({:.6}, {:.6}) \
         latency_change_missing={:?} latency_change_extra={:?}",
        shift_report.missing_frames,
        shift_report.extra_frames,
        phantom_report.extra_frames,
        glitch_report.amp_mismatches,
        glitch_report.max_err_l,
        glitch_report.max_err_r,
        changed_report.missing_frames,
        changed_report.extra_frames
    );
}
