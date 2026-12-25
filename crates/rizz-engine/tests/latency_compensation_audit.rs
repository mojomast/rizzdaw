//! RE2 bounded latency compensation audit on checkpoint 62db402fc9fa4eadc6c90d83391e989e4f5ca76e:
//! Measures latency compensation across:
//! 1. Effect activation (latency increase from 0 -> L)
//! 2. Effect bypass and re-enable (unchanged latency, parallel + send/return + short bypass + plugin)
//! 3. Effect removal (latency decrease from L -> 0)
//! 4. Effect replacement (new DeviceId: same, decreased, increased latency)
//! 5. Missing-plugin recovery (missing -> recovered, active -> missing -> recovered, 0-latency recovery)
//! 6. Live vs offline routing parity (Engine::process_block vs OfflineRenderer, with and without live start fade)
//! 7. Negative controls and RT allocation guard sensitivity
mod common;

use common::alloc_guard::{count_allocations, is_installed};
use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::params::ParamDesc;
use rizz_core::plugin_api::{ParamEvent, PluginProcessor};
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, DeviceKind, DeviceSlot, TrackId};
use rizz_engine::mix::v2::{Patch, Role, Send, Tap};
use rizz_engine::{
    CompileIssueKind, Engine, EngineParts, OfflineRenderer, PluginDevice, PluginProvider,
    RenderPlan, compile,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

const FRAMES: usize = 600;
const MEDIA_FRAMES: usize = 24_000;
const BLOCKS: [usize; 6] = [1, 7, 13, 31, 97, 313];
const PARTS: [usize; 7] = [19, 7, 64, 1, 31, 13, 97];

const WET_L: f32 = 0.5;
const WET_R: f32 = -0.25;
const ALT_WET_L: f32 = 0.25;
const ALT_WET_R: f32 = -0.5;
const AMP_TOL: f32 = 1e-6;
const LIVE_FADE_LEN: usize = 240; // 5 ms at 48 kHz

/// Builtin latency test double: delays stereo audio by `n` samples, reports
/// `latency_samples() == n`, and scales wet output by `(wet_l, wet_r)`.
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

/// Plugin processor double matching [`SignedLatencyProc`].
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

/// Toggleable plugin provider for missing-plugin recovery and plugin bypass audits.
struct ToggleableTestPlugins {
    available: AtomicBool,
    wet_l: f32,
    wet_r: f32,
}

impl ToggleableTestPlugins {
    fn new(available: bool, wet_l: f32, wet_r: f32) -> Self {
        Self {
            available: AtomicBool::new(available),
            wet_l,
            wet_r,
        }
    }

    fn set_available(&self, available: bool) {
        self.available.store(available, Ordering::SeqCst);
    }
}

impl PluginProvider for ToggleableTestPlugins {
    fn processor(&self, slot: &DeviceSlot, _: u32, _: usize) -> Result<PluginDevice, String> {
        let DeviceKind::Clap { plugin_id, .. } = slot.kind() else {
            return Err("not a plugin".into());
        };
        if !self.available.load(Ordering::SeqCst) {
            return Err(format!("plugin {plugin_id} temporarily missing"));
        }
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

#[derive(Debug, Default)]
struct BufferDiffReport {
    diff_samples: usize,
    max_abs_l: f32,
    max_abs_r: f32,
}

fn compare_buffers(al: &[f32], ar: &[f32], bl: &[f32], br: &[f32]) -> BufferDiffReport {
    assert_eq!(al.len(), bl.len());
    assert_eq!(ar.len(), br.len());
    assert_eq!(al.len(), ar.len());
    let mut out = BufferDiffReport::default();
    for i in 0..al.len() {
        let dl = (al[i] - bl[i]).abs();
        let dr = (ar[i] - br[i]).abs();
        if dl > 0.0 || dr > 0.0 {
            out.diff_samples += 1;
        }
        out.max_abs_l = out.max_abs_l.max(dl);
        out.max_abs_r = out.max_abs_r.max(dr);
    }
    out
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

fn render_segment_offline(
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

/// Runs a sequence of `(switch_frame, plan)` transitions on `OfflineRenderer`.
fn run_offline_schedule(
    initial: RenderPlan,
    swaps: Vec<(usize, RenderPlan)>,
    block: usize,
) -> (Vec<f32>, Vec<f32>, usize) {
    let mut renderer = OfflineRenderer::new(Arc::new(initial), block).unwrap();
    let mut l = vec![0.0; FRAMES];
    let mut r = vec![0.0; FRAMES];
    let mut part_idx = 0usize;
    let mut calls = 0usize;
    let mut cursor = 0usize;

    for (at, next_plan) in swaps {
        calls += render_segment_offline(&mut renderer, &mut l, &mut r, cursor, at, &mut part_idx);
        renderer
            .handle_mut()
            .submit_plan(Arc::new(next_plan))
            .unwrap();
        cursor = at;
    }
    calls += render_segment_offline(&mut renderer, &mut l, &mut r, cursor, FRAMES, &mut part_idx);
    (l, r, calls)
}

/// Runs the same `(switch_frame, plan)` schedule directly on live `Engine::process_block`.
fn run_live_schedule(
    initial: RenderPlan,
    swaps: Vec<(usize, RenderPlan)>,
    block: usize,
    with_live_fade: bool,
) -> (Vec<f32>, Vec<f32>, usize) {
    let EngineParts {
        mut engine,
        mut handle,
        mut retired,
    } = Engine::create(initial.config()).unwrap();
    handle.submit_plan(Arc::new(initial)).unwrap();
    if with_live_fade {
        handle.transport(TransportCmd::Play).unwrap();
    } else {
        engine.start_without_fade();
    }

    let mut l = vec![0.0; FRAMES];
    let mut r = vec![0.0; FRAMES];
    let mut buf_l = vec![0.0; block];
    let mut buf_r = vec![0.0; block];
    let mut part_idx = 0usize;
    let mut calls = 0usize;
    let mut cursor = 0usize;

    let mut render_span = |engine: &mut Engine, start: usize, end: usize| {
        let mut pos = start;
        while pos < end {
            let chunk = PARTS[part_idx % PARTS.len()].min(end - pos);
            part_idx += 1;
            let mut off = 0;
            while off < chunk {
                let n = block.min(chunk - off);
                assert_no_alloc(|| {
                    let mut out: [&mut [f32]; 2] = [&mut buf_l[..n], &mut buf_r[..n]];
                    engine.process_block(&mut out, n);
                });
                l[pos + off..pos + off + n].copy_from_slice(&buf_l[..n]);
                r[pos + off..pos + off + n].copy_from_slice(&buf_r[..n]);
                off += n;
                calls += 1;
            }
            pos += chunk;
        }
    };

    for (at, next_plan) in swaps {
        render_span(&mut engine, cursor, at);
        handle.submit_plan(Arc::new(next_plan)).unwrap();
        cursor = at;
    }
    render_span(&mut engine, cursor, FRAMES);
    while retired.pop().is_some() {}
    (l, r, calls)
}

fn set_first_device_enabled(p: &mut Proj, track_id: TrackId, enabled: bool) {
    let t = p.track(track_id);
    let mut chain = t.devices().to_vec();
    chain[0] = Arc::new(chain[0].as_ref().clone().with_enabled(enabled));
    p.replace_track(t.with_devices(chain));
}

// ---------------------------------------------------------------------------
// 1. Effect activation (0 -> L)
// ---------------------------------------------------------------------------

#[test]
fn audit_effect_activation_latency_compensation() {
    assert!(is_installed(), "CountingAllocator must be installed");

    // 1a. Parallel tracks: Track A starts with no effect (lat=0, pdc=11), Track B
    // has LatencyProc(11) (pdc=0). At t=100, Track A activates SignedLatencyProc(37)
    // (D: 11 -> 37, pdc_a: 11 -> 0, pdc_b: 0 -> 26).
    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const PDC_B_AFTER: usize = LAT_A - LAT_B;
    const T_ACTIVATE: usize = 100;
    const HITS: [usize; 5] = [20, 95, 100, 140, 250];
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let pre_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let pre_r = CENTRE * (AMP_A.1 + AMP_B.1);
    let solo_b_l = CENTRE * AMP_B.0;
    let solo_b_r = CENTRE * AMP_B.1;
    let post_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let post_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);

    // Hit 95 is in-flight at t=100 (due at 106 under D=11):
    // - Track A's pdc_a resizes 11 -> 0, dropping Track A's in-flight impulse.
    // - Track B's LatencyProc(11) carries and feeds into resized pdc_b(26),
    //   emerging at 95 + 11 + 26 = 132 as a solo Track B impulse.
    // Hits 100, 140, 250 converge to exact sample-locked alignment at t + 37.
    let expected_parallel = [
        ExpectedImpulse {
            expected_frame: 20 + LAT_B,
            expected_l: pre_l,
            expected_r: pre_r,
        },
        ExpectedImpulse {
            expected_frame: 95 + LAT_B + PDC_B_AFTER,
            expected_l: solo_b_l,
            expected_r: solo_b_r,
        },
        ExpectedImpulse {
            expected_frame: 100 + LAT_A,
            expected_l: post_l,
            expected_r: post_r,
        },
        ExpectedImpulse {
            expected_frame: 140 + LAT_A,
            expected_l: post_l,
            expected_r: post_r,
        },
        ExpectedImpulse {
            expected_frame: 250 + LAT_A,
            expected_l: post_l,
            expected_r: post_r,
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
    let track_a = p.add_track(track(vec![clip(ma, 0, BEAT)]));
    let track_b = p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));
    let dev_a_arc = Arc::new(dev_a);

    let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        p.replace_track(p.track(track_a).with_devices(vec![]));
        let plan_before = p.compile_with(&factory, block);
        p.replace_track(p.track(track_a).with_devices(vec![Arc::clone(&dev_a_arc)]));
        let plan_after = p.compile_with(&factory, block);

        assert!(plan_before.report().is_clean());
        assert!(plan_after.report().is_clean());
        assert_eq!(plan_before.output_latency(), LAT_B);
        assert_eq!(plan_before.track_compensation(track_a), Some(LAT_B));
        assert_eq!(plan_before.track_compensation(track_b), Some(0));
        assert_eq!(plan_after.output_latency(), LAT_A);
        assert_eq!(plan_after.track_compensation(track_a), Some(0));
        assert_eq!(plan_after.track_compensation(track_b), Some(PDC_B_AFTER));

        let (l, r, calls) =
            run_offline_schedule(plan_before, vec![(T_ACTIVATE, plan_after)], block);
        let report = compare_impulses(&l, &r, &expected_parallel);
        assert!(
            report.is_exact(),
            "activation parallel block={block}: {report:?}"
        );
        if let Some((rl, rr)) = &ref_out {
            assert_eq!(l, *rl);
            assert_eq!(r, *rr);
        } else {
            println!(
                "[AUDIT activation/parallel] D:11->37 pdc_a:11->0 pdc_b:0->26 \
                 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            ref_out = Some((l, r));
        }
    }

    // 1b. Send/Return activation: Source LatencyProc(37) -> Return gains SignedLatencyProc(21)
    // at t=150 (D: 37 -> 58, pdc_src: 0 -> 21).
    const SRC_LAT: usize = 37;
    const RET_LAT: usize = 21;
    const TOTAL_AFTER: usize = SRC_LAT + RET_LAT;
    const T_RET_ACT: usize = 150;
    const SR_HITS: [usize; 4] = [20, 113, 180, 260];
    const SRC_AMP: (f32, f32) = (0.4, 0.3);

    let dry_l = CENTRE * SRC_AMP.0;
    let dry_r = CENTRE * SRC_AMP.1;
    let sum_pre_l = dry_l + dry_l;
    let sum_pre_r = dry_r + dry_r;
    let sum_post_l = dry_l + dry_l * WET_L;
    let sum_post_r = dry_r + dry_r * WET_R;

    // Input 113 arrives at Source departure at 113 + 37 = 150 == T_RET_ACT, so
    // it enters both the newly created pdc_src(21) and Return's SignedLatencyProc(21)
    // simultaneously and exits sample-locked at 150 + 21 = 171!
    let expected_sr = [
        ExpectedImpulse {
            expected_frame: 20 + SRC_LAT,
            expected_l: sum_pre_l,
            expected_r: sum_pre_r,
        },
        ExpectedImpulse {
            expected_frame: 113 + TOTAL_AFTER,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
        ExpectedImpulse {
            expected_frame: 180 + TOTAL_AFTER,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
        ExpectedImpulse {
            expected_frame: 260 + TOTAL_AFTER,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
    ];

    let mut ps = Proj::new();
    let (sl, sr) = stereo_impulse_train(MEDIA_FRAMES, &SR_HITS, SRC_AMP.0, SRC_AMP.1);
    let ms = ps.add_media(vec![sl, sr]);
    let dev_src = builtin(BuiltinKind::GainPan);
    let dev_ret = builtin(BuiltinKind::GainPan);
    let factory_sr = TestFactory::default()
        .with(dev_src.id(), || Box::new(LatencyProc::new(SRC_LAT)))
        .with(dev_ret.id(), || {
            Box::new(SignedLatencyProc::new(RET_LAT, WET_L, WET_R))
        });
    let ret_bus = Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap();
    let ret_id = ps.add_track(ret_bus);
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
    let src_id = ps.add_track(src_track);
    let dev_ret_arc = Arc::new(dev_ret);

    let mut ref_sr: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        ps.replace_track(ps.track(ret_id).with_devices(vec![]));
        let p_before = ps.compile_with(&factory_sr, block);
        ps.replace_track(
            ps.track(ret_id)
                .with_devices(vec![Arc::clone(&dev_ret_arc)]),
        );
        let p_after = ps.compile_with(&factory_sr, block);

        assert_eq!(p_before.output_latency(), SRC_LAT);
        assert_eq!(p_before.track_compensation(src_id), Some(0));
        assert_eq!(p_after.output_latency(), TOTAL_AFTER);
        assert_eq!(p_after.track_compensation(src_id), Some(RET_LAT));

        let (l, r, calls) = run_offline_schedule(p_before, vec![(T_RET_ACT, p_after)], block);
        let report = compare_impulses(&l, &r, &expected_sr);
        assert!(
            report.is_exact(),
            "activation send/return block={block}: {report:?}"
        );
        if let Some((rl, rr)) = &ref_sr {
            assert_eq!(l, *rl);
            assert_eq!(r, *rr);
        } else {
            println!(
                "[AUDIT activation/send_return] D:37->58 pdc_src:0->21 \
                 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            ref_sr = Some((l, r));
        }
    }
}

// ---------------------------------------------------------------------------
// 2. Effect bypass and re-enable (unchanged latency — carried forward from E35)
// ---------------------------------------------------------------------------

#[test]
fn audit_effect_bypass_and_reenable_unchanged_latency() {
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
        for (case_name, bypass_len, hits) in [
            ("long_120", 120usize, vec![20, 85, 140, 200, 220, 300]),
            ("one_frame", 1usize, vec![20, 85, 100, 101, 250]),
            ("sub_latency_13", 13usize, vec![20, 85, 100, 113, 250]),
        ] {
            let t_reenable = T_BYPASS + bypass_len;
            let stale_wet_frame = t_reenable + (LAT_A - (T_BYPASS - 85));
            let expected: Vec<ExpectedImpulse> = hits
                .iter()
                .map(|&t| {
                    let out_frame = t + LAT_A;
                    let is_wet = out_frame < T_BYPASS || out_frame >= t_reenable + LAT_A;
                    ExpectedImpulse {
                        expected_frame: out_frame,
                        expected_l: if is_wet { wet_l } else { dry_l },
                        expected_r: if is_wet { wet_r } else { dry_r },
                    }
                })
                .collect();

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
            let plugins = ToggleableTestPlugins::new(true, WET_L, WET_R);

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
                    assert!(plan.report().is_clean());
                    assert_eq!(plan.output_latency(), LAT_A);
                    assert_eq!(plan.track_compensation(track_a), Some(0));
                    assert_eq!(plan.track_compensation(track_b), Some(PDC_B));
                }

                let (l, r, calls) = run_offline_schedule(
                    plan_on,
                    vec![(T_BYPASS, plan_off), (t_reenable, plan_resumed)],
                    block,
                );
                let report = compare_impulses(&l, &r, &expected);
                assert!(
                    report.is_exact(),
                    "bypass {mode}/{case_name} block={block}: {report:?}"
                );
                assert_eq!((l[stale_wet_frame], r[stale_wet_frame]), (0.0, 0.0));

                if let Some((rl, rr)) = &ref_out {
                    assert_eq!(l, *rl);
                    assert_eq!(r, *rr);
                } else {
                    println!(
                        "[AUDIT bypass {mode}/{case_name}] D=37 stale_wet={stale_wet_frame} \
                         callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                        report.max_err_l, report.max_err_r, report.observed_nonzero
                    );
                    ref_out = Some((l, r));
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 3. Effect removal (L -> 0)
// ---------------------------------------------------------------------------

#[test]
fn audit_effect_removal_latency_compensation() {
    assert!(is_installed(), "CountingAllocator must be installed");

    // 3a. Parallel tracks: Track A removes SignedLatencyProc(37) at t=100
    // (D: 37 -> 11, pdc_a: 0 -> 11, pdc_b: 26 -> 0).
    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const T_REMOVE: usize = 100;
    // Hit 20 exits at 57 (< 100, wet+B).
    // Hit 80 was in Track A's SignedLatencyProc(37) (dropped on removal) and
    // in Track B's pdc_b(26) (dropped when pdc_b resizes 26 -> 0) -> completely dropped!
    // Hit 95 is inside Track B's carried LatencyProc(11), exiting at 95 + 11 = 106
    // (solo Track B, while Track A's new pdc_a(11) is zero-priming [100, 111)).
    // Hits 100, 160, 260 exit sample-locked at t + 11 (Track A dry + Track B).
    const HITS: [usize; 6] = [20, 80, 95, 100, 160, 260];
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let pre_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let pre_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let solo_b_l = CENTRE * AMP_B.0;
    let solo_b_r = CENTRE * AMP_B.1;
    let post_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let post_r = CENTRE * (AMP_A.1 + AMP_B.1);

    let expected_parallel = [
        ExpectedImpulse {
            expected_frame: 20 + LAT_A,
            expected_l: pre_l,
            expected_r: pre_r,
        },
        ExpectedImpulse {
            expected_frame: 95 + LAT_B,
            expected_l: solo_b_l,
            expected_r: solo_b_r,
        },
        ExpectedImpulse {
            expected_frame: 100 + LAT_B,
            expected_l: post_l,
            expected_r: post_r,
        },
        ExpectedImpulse {
            expected_frame: 160 + LAT_B,
            expected_l: post_l,
            expected_r: post_r,
        },
        ExpectedImpulse {
            expected_frame: 260 + LAT_B,
            expected_l: post_l,
            expected_r: post_r,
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
    let dev_a_arc = Arc::new(dev_a);
    let track_a =
        p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::clone(&dev_a_arc)]));
    let track_b = p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

    let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        p.replace_track(p.track(track_a).with_devices(vec![Arc::clone(&dev_a_arc)]));
        let plan_before = p.compile_with(&factory, block);
        p.replace_track(p.track(track_a).with_devices(vec![]));
        let plan_after = p.compile_with(&factory, block);

        assert_eq!(plan_before.output_latency(), LAT_A);
        assert_eq!(plan_before.track_compensation(track_a), Some(0));
        assert_eq!(plan_before.track_compensation(track_b), Some(LAT_A - LAT_B));
        assert_eq!(plan_after.output_latency(), LAT_B);
        assert_eq!(plan_after.track_compensation(track_a), Some(LAT_B));
        assert_eq!(plan_after.track_compensation(track_b), Some(0));

        let (l, r, calls) = run_offline_schedule(plan_before, vec![(T_REMOVE, plan_after)], block);
        let report = compare_impulses(&l, &r, &expected_parallel);
        assert!(
            report.is_exact(),
            "removal parallel block={block}: {report:?}"
        );
        if let Some((rl, rr)) = &ref_out {
            assert_eq!(l, *rl);
            assert_eq!(r, *rr);
        } else {
            println!(
                "[AUDIT removal/parallel] D:37->11 pdc_a:0->11 pdc_b:26->0 \
                 dropped_hit=80 solo_b_hit=95@106 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            ref_out = Some((l, r));
        }
    }

    // 3b. Send/Return removal: Return removes SignedLatencyProc(21) at t=150
    // (D: 58 -> 37, pdc_src: 21 -> 0).
    const SRC_LAT: usize = 37;
    const RET_LAT: usize = 21;
    const T_RET_REM: usize = 150;
    // Hit 20 exits at 78 (< 150, wet+dry).
    // Hit 105 leaves Source at 142 (in pdc_src(21) and Return(21) at t=150) -> dropped!
    // Hit 113 leaves Source at 150 == T_RET_REM -> enters Dry (pdc 0) & Return (0) -> exits at 150!
    // Hits 180, 260 exit sample-locked at t + 37.
    const SR_HITS: [usize; 5] = [20, 105, 113, 180, 260];
    const SRC_AMP: (f32, f32) = (0.4, 0.3);

    let dry_l = CENTRE * SRC_AMP.0;
    let dry_r = CENTRE * SRC_AMP.1;
    let sum_pre_l = dry_l + dry_l * WET_L;
    let sum_pre_r = dry_r + dry_r * WET_R;
    let sum_post_l = dry_l + dry_l;
    let sum_post_r = dry_r + dry_r;

    let expected_sr = [
        ExpectedImpulse {
            expected_frame: 20 + SRC_LAT + RET_LAT,
            expected_l: sum_pre_l,
            expected_r: sum_pre_r,
        },
        ExpectedImpulse {
            expected_frame: 113 + SRC_LAT,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
        ExpectedImpulse {
            expected_frame: 180 + SRC_LAT,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
        ExpectedImpulse {
            expected_frame: 260 + SRC_LAT,
            expected_l: sum_post_l,
            expected_r: sum_post_r,
        },
    ];

    let mut ps = Proj::new();
    let (sl, sr) = stereo_impulse_train(MEDIA_FRAMES, &SR_HITS, SRC_AMP.0, SRC_AMP.1);
    let ms = ps.add_media(vec![sl, sr]);
    let dev_src = builtin(BuiltinKind::GainPan);
    let dev_ret = builtin(BuiltinKind::GainPan);
    let factory_sr = TestFactory::default()
        .with(dev_src.id(), || Box::new(LatencyProc::new(SRC_LAT)))
        .with(dev_ret.id(), || {
            Box::new(SignedLatencyProc::new(RET_LAT, WET_L, WET_R))
        });
    let dev_ret_arc = Arc::new(dev_ret);
    let ret_bus = Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]).with_devices(vec![Arc::clone(&dev_ret_arc)]))
    .unwrap();
    let ret_id = ps.add_track(ret_bus);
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
    let src_id = ps.add_track(src_track);

    let mut ref_sr: Option<(Vec<f32>, Vec<f32>)> = None;
    for &block in &BLOCKS {
        ps.replace_track(
            ps.track(ret_id)
                .with_devices(vec![Arc::clone(&dev_ret_arc)]),
        );
        let p_before = ps.compile_with(&factory_sr, block);
        ps.replace_track(ps.track(ret_id).with_devices(vec![]));
        let p_after = ps.compile_with(&factory_sr, block);

        assert_eq!(p_before.output_latency(), SRC_LAT + RET_LAT);
        assert_eq!(p_before.track_compensation(src_id), Some(RET_LAT));
        assert_eq!(p_after.output_latency(), SRC_LAT);
        assert_eq!(p_after.track_compensation(src_id), Some(0));

        let (l, r, calls) = run_offline_schedule(p_before, vec![(T_RET_REM, p_after)], block);
        let report = compare_impulses(&l, &r, &expected_sr);
        assert!(
            report.is_exact(),
            "removal send/return block={block}: {report:?}"
        );
        if let Some((rl, rr)) = &ref_sr {
            assert_eq!(l, *rl);
            assert_eq!(r, *rr);
        } else {
            println!(
                "[AUDIT removal/send_return] D:58->37 pdc_src:21->0 \
                 dropped_hit=105 callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                report.max_err_l, report.max_err_r, report.observed_nonzero
            );
            ref_sr = Some((l, r));
        }
    }
}

// ---------------------------------------------------------------------------
// 4. Effect replacement (new DeviceId: same, decreased, increased latency)
// ---------------------------------------------------------------------------

#[test]
fn audit_effect_replacement_same_decrease_and_increase_latency() {
    assert!(is_installed(), "CountingAllocator must be installed");

    const LAT_B: usize = 11;
    const T_REPLACE: usize = 100;
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let pre_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let pre_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let solo_b_l = CENTRE * AMP_B.0;
    let solo_b_r = CENTRE * AMP_B.1;
    let post_l = CENTRE * (AMP_A.0 * ALT_WET_L + AMP_B.0);
    let post_r = CENTRE * (AMP_A.1 * ALT_WET_R + AMP_B.1);

    for (label, old_lat, new_lat, hits, expected) in [
        (
            "same_37_to_37",
            37usize,
            37usize,
            vec![20, 85, 100, 160, 260],
            // pdc_b stays 26 (carried by swap_if_same_len), while Track A's new
            // DeviceId zero-primes [100, 137) -> hit 85 emerges at 122 as solo Track B!
            vec![
                ExpectedImpulse {
                    expected_frame: 20 + 37,
                    expected_l: pre_l,
                    expected_r: pre_r,
                },
                ExpectedImpulse {
                    expected_frame: 85 + 37,
                    expected_l: solo_b_l,
                    expected_r: solo_b_r,
                },
                ExpectedImpulse {
                    expected_frame: 100 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 160 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 260 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
            ],
        ),
        (
            "decrease_37_to_21",
            37usize,
            21usize,
            vec![20, 80, 95, 100, 160, 260],
            // pdc_b shrinks 26 -> 10 (drops hit 80); hit 95 in carried LatencyProc(11)
            // enters new pdc_b(10) at 106 -> exits at 116 as solo Track B!
            vec![
                ExpectedImpulse {
                    expected_frame: 20 + 37,
                    expected_l: pre_l,
                    expected_r: pre_r,
                },
                ExpectedImpulse {
                    expected_frame: 95 + 21,
                    expected_l: solo_b_l,
                    expected_r: solo_b_r,
                },
                ExpectedImpulse {
                    expected_frame: 100 + 21,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 160 + 21,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 260 + 21,
                    expected_l: post_l,
                    expected_r: post_r,
                },
            ],
        ),
        (
            "increase_21_to_37",
            21usize,
            37usize,
            vec![20, 85, 95, 100, 160, 260],
            // pdc_b grows 10 -> 26 (drops hit 85); hit 95 in carried LatencyProc(11)
            // enters new pdc_b(26) at 106 -> exits at 132 as solo Track B!
            vec![
                ExpectedImpulse {
                    expected_frame: 20 + 21,
                    expected_l: pre_l,
                    expected_r: pre_r,
                },
                ExpectedImpulse {
                    expected_frame: 95 + 37,
                    expected_l: solo_b_l,
                    expected_r: solo_b_r,
                },
                ExpectedImpulse {
                    expected_frame: 100 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 160 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
                ExpectedImpulse {
                    expected_frame: 260 + 37,
                    expected_l: post_l,
                    expected_r: post_r,
                },
            ],
        ),
    ] {
        let mut p = Proj::new();
        let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &hits, AMP_A.0, AMP_A.1);
        let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &hits, AMP_B.0, AMP_B.1);
        let ma = p.add_media(vec![al, ar]);
        let mb = p.add_media(vec![bl, br]);
        let dev_old = builtin(BuiltinKind::GainPan);
        let dev_new = builtin(BuiltinKind::GainPan);
        let dev_b = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default()
            .with(dev_old.id(), move || {
                Box::new(SignedLatencyProc::new(old_lat, WET_L, WET_R))
            })
            .with(dev_new.id(), move || {
                Box::new(SignedLatencyProc::new(new_lat, ALT_WET_L, ALT_WET_R))
            })
            .with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
        let dev_old_arc = Arc::new(dev_old);
        let dev_new_arc = Arc::new(dev_new);
        let track_a = p
            .add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::clone(&dev_old_arc)]));
        let track_b =
            p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

        let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
        for &block in &BLOCKS {
            p.replace_track(
                p.track(track_a)
                    .with_devices(vec![Arc::clone(&dev_old_arc)]),
            );
            let plan_before = p.compile_with(&factory, block);
            p.replace_track(
                p.track(track_a)
                    .with_devices(vec![Arc::clone(&dev_new_arc)]),
            );
            let plan_after = p.compile_with(&factory, block);

            assert_eq!(plan_before.output_latency(), old_lat);
            assert_eq!(
                plan_before.track_compensation(track_b),
                Some(old_lat - LAT_B)
            );
            assert_eq!(plan_after.output_latency(), new_lat);
            assert_eq!(
                plan_after.track_compensation(track_b),
                Some(new_lat - LAT_B)
            );

            let (l, r, calls) =
                run_offline_schedule(plan_before, vec![(T_REPLACE, plan_after)], block);
            let report = compare_impulses(&l, &r, &expected);
            assert!(
                report.is_exact(),
                "replacement {label} block={block}: {report:?}"
            );
            if let Some((rl, rr)) = &ref_out {
                assert_eq!(l, *rl);
                assert_eq!(r, *rr);
            } else {
                println!(
                    "[AUDIT replacement/{label}] D:{old_lat}->{new_lat} callbacks={calls} \
                     max_err=({:.8}, {:.8}) observed={:?}",
                    report.max_err_l, report.max_err_r, report.observed_nonzero
                );
                ref_out = Some((l, r));
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 5. Missing-plugin recovery
// ---------------------------------------------------------------------------

#[test]
fn audit_missing_plugin_recovery_latency_compensation() {
    assert!(is_installed(), "CountingAllocator must be installed");

    const LAT_P: usize = 37;
    const LAT_B: usize = 11;
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let dry_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let dry_r = CENTRE * (AMP_A.1 + AMP_B.1);
    let wet_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let wet_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let solo_b_l = CENTRE * AMP_B.0;
    let solo_b_r = CENTRE * AMP_B.1;

    // 5a. Missing -> Recovered (same DeviceId/PluginInstanceId, latency 0 -> 37).
    {
        const T_RECOVER: usize = 100;
        const HITS: [usize; 5] = [20, 95, 100, 160, 260];
        let expected = [
            ExpectedImpulse {
                expected_frame: 20 + LAT_B,
                expected_l: dry_l,
                expected_r: dry_r,
            },
            ExpectedImpulse {
                expected_frame: 95 + LAT_P,
                expected_l: solo_b_l,
                expected_r: solo_b_r,
            },
            ExpectedImpulse {
                expected_frame: 100 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
            ExpectedImpulse {
                expected_frame: 160 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
            ExpectedImpulse {
                expected_frame: 260 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
        ];

        let mut p = Proj::new();
        let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_A.0, AMP_A.1);
        let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_B.0, AMP_B.1);
        let ma = p.add_media(vec![al, ar]);
        let mb = p.add_media(vec![bl, br]);
        let dev_a = plugin_slot("test.signed_latency37");
        let dev_a_id = dev_a.id();
        let dev_b = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default().with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
        let plugins = ToggleableTestPlugins::new(false, WET_L, WET_R);
        let track_a =
            p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
        let track_b =
            p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

        let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
        for &block in &BLOCKS {
            plugins.set_available(false);
            let plan_missing = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            assert_eq!(plan_missing.device_available(dev_a_id), Some(false));
            assert!(
                plan_missing
                    .report()
                    .warnings
                    .iter()
                    .any(|w| w.kind == CompileIssueKind::DeviceUnavailable)
            );
            assert_eq!(plan_missing.output_latency(), LAT_B);
            assert_eq!(plan_missing.track_compensation(track_a), Some(LAT_B));
            assert_eq!(plan_missing.track_compensation(track_b), Some(0));

            plugins.set_available(true);
            let plan_recovered = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            assert_eq!(plan_recovered.device_available(dev_a_id), Some(true));
            assert!(plan_recovered.report().is_clean());
            assert_eq!(plan_recovered.output_latency(), LAT_P);
            assert_eq!(plan_recovered.track_compensation(track_a), Some(0));
            assert_eq!(
                plan_recovered.track_compensation(track_b),
                Some(LAT_P - LAT_B)
            );

            let (l, r, calls) =
                run_offline_schedule(plan_missing, vec![(T_RECOVER, plan_recovered)], block);
            let report = compare_impulses(&l, &r, &expected);
            assert!(
                report.is_exact(),
                "missing->recovered block={block}: {report:?}"
            );
            if let Some((rl, rr)) = &ref_out {
                assert_eq!(l, *rl);
                assert_eq!(r, *rr);
            } else {
                println!(
                    "[AUDIT missing_plugin/missing_to_recovered] D:11->37 callbacks={calls} \
                     max_err=({:.8}, {:.8}) observed={:?}",
                    report.max_err_l, report.max_err_r, report.observed_nonzero
                );
                ref_out = Some((l, r));
            }
        }
    }

    // 5b. Active -> Missing -> Recovered (37 -> 0 -> 37).
    {
        const T_DROP: usize = 100;
        const T_RECOVER: usize = 220;
        const HITS: [usize; 4] = [20, 140, 220, 320];
        let expected = [
            ExpectedImpulse {
                expected_frame: 20 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
            ExpectedImpulse {
                expected_frame: 140 + LAT_B,
                expected_l: dry_l,
                expected_r: dry_r,
            },
            ExpectedImpulse {
                expected_frame: 220 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
            ExpectedImpulse {
                expected_frame: 320 + LAT_P,
                expected_l: wet_l,
                expected_r: wet_r,
            },
        ];

        let mut p = Proj::new();
        let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_A.0, AMP_A.1);
        let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_B.0, AMP_B.1);
        let ma = p.add_media(vec![al, ar]);
        let mb = p.add_media(vec![bl, br]);
        let dev_a = plugin_slot("test.signed_latency37");
        let dev_b = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default().with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
        let plugins = ToggleableTestPlugins::new(true, WET_L, WET_R);
        p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
        p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

        let mut ref_out: Option<(Vec<f32>, Vec<f32>)> = None;
        for &block in &BLOCKS {
            plugins.set_available(true);
            let p1 = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            plugins.set_available(false);
            let p2 = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            plugins.set_available(true);
            let p3 = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();

            assert_eq!(p1.output_latency(), LAT_P);
            assert_eq!(p2.output_latency(), LAT_B);
            assert_eq!(p3.output_latency(), LAT_P);

            let (l, r, calls) =
                run_offline_schedule(p1, vec![(T_DROP, p2), (T_RECOVER, p3)], block);
            let report = compare_impulses(&l, &r, &expected);
            assert!(
                report.is_exact(),
                "active->missing->recovered block={block}: {report:?}"
            );
            if let Some((rl, rr)) = &ref_out {
                assert_eq!(l, *rl);
                assert_eq!(r, *rr);
            } else {
                println!(
                    "[AUDIT missing_plugin/active_missing_recovered] D:37->11->37 \
                     callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                    report.max_err_l, report.max_err_r, report.observed_nonzero
                );
                ref_out = Some((l, r));
            }
        }
    }

    // 5c. Missing -> Recovered with 0-latency plugin (has_instance: false -> true,
    // D stays 11 unchanged, zero dropped impulses).
    {
        const T_RECOVER: usize = 100;
        const HITS: [usize; 4] = [20, 95, 100, 180];
        // Hit 95 is in Track A's carried pdc_a(11) across recovery -> exits dry at 106;
        // hit 100 hits the newly recovered 0-latency wet plugin -> exits wet at 111!
        let expected = [
            ExpectedImpulse {
                expected_frame: 20 + LAT_B,
                expected_l: dry_l,
                expected_r: dry_r,
            },
            ExpectedImpulse {
                expected_frame: 95 + LAT_B,
                expected_l: dry_l,
                expected_r: dry_r,
            },
            ExpectedImpulse {
                expected_frame: 100 + LAT_B,
                expected_l: wet_l,
                expected_r: wet_r,
            },
            ExpectedImpulse {
                expected_frame: 180 + LAT_B,
                expected_l: wet_l,
                expected_r: wet_r,
            },
        ];

        let mut p = Proj::new();
        let (al, ar) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_A.0, AMP_A.1);
        let (bl, br) = stereo_impulse_train(MEDIA_FRAMES, &HITS, AMP_B.0, AMP_B.1);
        let ma = p.add_media(vec![al, ar]);
        let mb = p.add_media(vec![bl, br]);
        let dev_a = plugin_slot("test.signed_latency0");
        let dev_b = builtin(BuiltinKind::GainPan);
        let factory = TestFactory::default().with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
        let plugins = ToggleableTestPlugins::new(false, WET_L, WET_R);
        p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
        p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

        for &block in &BLOCKS {
            plugins.set_available(false);
            let p_miss = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            plugins.set_available(true);
            let p_rec = compile(&p.doc, &p.media, &factory, &plugins, cfg(block)).unwrap();
            assert_eq!(p_miss.output_latency(), LAT_B);
            assert_eq!(p_rec.output_latency(), LAT_B);

            let (l, r, calls) = run_offline_schedule(p_miss, vec![(T_RECOVER, p_rec)], block);
            let report = compare_impulses(&l, &r, &expected);
            assert!(
                report.is_exact(),
                "missing->recovered zero-lat block={block}: {report:?}"
            );
            if block == BLOCKS[0] {
                println!(
                    "[AUDIT missing_plugin/zero_latency_recovery] D:11->11 \
                     callbacks={calls} max_err=({:.8}, {:.8}) observed={:?}",
                    report.max_err_l, report.max_err_r, report.observed_nonzero
                );
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 6. Live vs Offline routing parity
// ---------------------------------------------------------------------------

#[test]
fn audit_live_vs_offline_routing_parity() {
    assert!(is_installed(), "CountingAllocator must be installed");

    // Compensated send/return topology with bypass + re-enable across both
    // pre-fade (< 240) and post-fade (>= 240) windows.
    const SRC_LAT: usize = 37;
    const RET_LAT: usize = 21;
    const TOTAL_LAT: usize = SRC_LAT + RET_LAT;
    const T_BYPASS: usize = 280;
    const T_REENABLE: usize = 360;
    // Hits:
    // - 20 -> output 78 (inside live 5 ms start fade [0, 240): gain = 79/240)
    // - 100 -> output 158 (inside live start fade: gain = 159/240)
    // - 200 -> output 258 (post-fade >= 240, wet, bit-exact)
    // - 240 -> output 298 (in-flight across bypass at 280, dry, bit-exact)
    // - 300 -> output 358 (steady bypassed, dry, bit-exact)
    // - 310 -> output 368 (in-flight across re-enable at 360, dry warmup, bit-exact)
    // - 323 -> output 381 (exact re-enable boundary on Return arrival clock, wet, bit-exact)
    // - 420 -> output 478 (post-reenable steady wet, bit-exact)
    const HITS: [usize; 8] = [20, 100, 200, 240, 300, 310, 323, 420];
    const SRC_AMP: (f32, f32) = (0.4, 0.3);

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
    p.add_track(src_track);

    let compile_triple = |proj: &mut Proj, block: usize| {
        set_first_device_enabled(proj, ret_id, true);
        let p_on = proj.compile_with(&factory, block);
        set_first_device_enabled(proj, ret_id, false);
        let p_off = proj.compile_with(&factory, block);
        set_first_device_enabled(proj, ret_id, true);
        let p_res = proj.compile_with(&factory, block);
        (p_on, p_off, p_res)
    };

    for &block in &BLOCKS {
        let (off_on, off_off, off_res) = compile_triple(&mut p, block);
        let (off_l, off_r, off_calls) = run_offline_schedule(
            off_on,
            vec![(T_BYPASS, off_off), (T_REENABLE, off_res)],
            block,
        );

        // 6a. Live Engine::process_block (start_without_fade) vs OfflineRenderer: bit-exact.
        let (live_nf_on, live_nf_off, live_nf_res) = compile_triple(&mut p, block);
        let (live_nf_l, live_nf_r, live_nf_calls) = run_live_schedule(
            live_nf_on,
            vec![(T_BYPASS, live_nf_off), (T_REENABLE, live_nf_res)],
            block,
            false,
        );
        let diff_nf = compare_buffers(&off_l, &off_r, &live_nf_l, &live_nf_r);
        assert_eq!(
            diff_nf.diff_samples, 0,
            "live(no_fade) vs offline diverged at block={block}: {diff_nf:?}"
        );

        // 6b. Live TransportCmd::Play (with 240-sample start fade) vs OfflineRenderer.
        let (live_f_on, live_f_off, live_f_res) = compile_triple(&mut p, block);
        let (live_f_l, live_f_r, live_f_calls) = run_live_schedule(
            live_f_on,
            vec![(T_BYPASS, live_f_off), (T_REENABLE, live_f_res)],
            block,
            true,
        );

        // Impulse locations must be 100% identical across all [0, FRAMES).
        let off_nz: Vec<usize> = (0..FRAMES)
            .filter(|&i| off_l[i] != 0.0 || off_r[i] != 0.0)
            .collect();
        let live_f_nz: Vec<usize> = (0..FRAMES)
            .filter(|&i| live_f_l[i] != 0.0 || live_f_r[i] != 0.0)
            .collect();
        let expected_nz: Vec<usize> = HITS.iter().map(|&t| t + TOTAL_LAT).collect();
        assert_eq!(off_nz, expected_nz);
        assert_eq!(live_f_nz, expected_nz);

        // Inside [0, LIVE_FADE_LEN), live gain == (i + 1) / LIVE_FADE_LEN.
        let mut fade_max_err = 0.0f32;
        for &f in &expected_nz {
            if f < LIVE_FADE_LEN {
                let g = (f + 1) as f32 / LIVE_FADE_LEN as f32;
                let el = (live_f_l[f] - off_l[f] * g).abs();
                let er = (live_f_r[f] - off_r[f] * g).abs();
                fade_max_err = fade_max_err.max(el).max(er);
                assert!(
                    el <= AMP_TOL && er <= AMP_TOL,
                    "start-fade mismatch at f={f} block={block}: el={el} er={er}"
                );
            }
        }

        // From LIVE_FADE_LEN onward, live TransportCmd::Play is bit-exact with offline.
        let diff_post_fade = compare_buffers(
            &off_l[LIVE_FADE_LEN..],
            &off_r[LIVE_FADE_LEN..],
            &live_f_l[LIVE_FADE_LEN..],
            &live_f_r[LIVE_FADE_LEN..],
        );
        assert_eq!(
            diff_post_fade.diff_samples, 0,
            "live(Play) post-fade vs offline diverged at block={block}: {diff_post_fade:?}"
        );

        if block == BLOCKS[0] {
            println!(
                "[AUDIT live_vs_offline] off_calls={off_calls} live_nf_calls={live_nf_calls} \
                 live_f_calls={live_f_calls} no_fade_diffs={} fade_window_max_err={:.8} \
                 post_fade_diffs={} impulse_frames={:?}",
                diff_nf.diff_samples, fade_max_err, diff_post_fade.diff_samples, live_f_nz
            );
        }
    }
}

// ---------------------------------------------------------------------------
// 7. Negative controls and RT allocation guard sensitivity
// ---------------------------------------------------------------------------

#[test]
fn negative_control_alloc_guard_and_comparator_sensitivity() {
    assert!(is_installed(), "CountingAllocator must be installed");
    let (_, alloc_calls) = count_allocations(|| {
        let v = std::hint::black_box(vec![1u8; 128]);
        drop(v);
    });
    assert!(
        alloc_calls >= 2,
        "expected >= 2 allocator calls (alloc + dealloc), got {alloc_calls}"
    );

    const LAT_A: usize = 37;
    const LAT_B: usize = 11;
    const HITS: [usize; 2] = [20, 140];
    const AMP_A: (f32, f32) = (0.4, 0.4);
    const AMP_B: (f32, f32) = (0.1, 0.2);

    let wet_l = CENTRE * (AMP_A.0 * WET_L + AMP_B.0);
    let wet_r = CENTRE * (AMP_A.1 * WET_R + AMP_B.1);
    let dry_l = CENTRE * (AMP_A.0 + AMP_B.0);
    let dry_r = CENTRE * (AMP_A.1 + AMP_B.1);
    let expected = [
        ExpectedImpulse {
            expected_frame: 20 + LAT_A,
            expected_l: wet_l,
            expected_r: wet_r,
        },
        ExpectedImpulse {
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
    let factory = TestFactory::default()
        .with(dev_a.id(), || {
            Box::new(SignedLatencyProc::new(LAT_A, WET_L, WET_R))
        })
        .with(dev_b.id(), || Box::new(LatencyProc::new(LAT_B)));
    let track_a = p.add_track(track(vec![clip(ma, 0, BEAT)]).with_devices(vec![Arc::new(dev_a)]));
    p.add_track(track(vec![clip(mb, 0, BEAT)]).with_devices(vec![Arc::new(dev_b)]));

    set_first_device_enabled(&mut p, track_a, true);
    let p_on = p.compile_with(&factory, 64);
    set_first_device_enabled(&mut p, track_a, false);
    let p_off = p.compile_with(&factory, 64);
    set_first_device_enabled(&mut p, track_a, true);
    let p_res = p.compile_with(&factory, 64);

    let (base_l, base_r, _) = run_offline_schedule(p_on, vec![(100, p_off), (220, p_res)], 64);
    assert!(compare_impulses(&base_l, &base_r, &expected).is_exact());

    // 1-sample shift caught
    let mut shifted_l = vec![0.0; FRAMES];
    let mut shifted_r = vec![0.0; FRAMES];
    shifted_l[1..].copy_from_slice(&base_l[..FRAMES - 1]);
    shifted_r[1..].copy_from_slice(&base_r[..FRAMES - 1]);
    let shift_report = compare_impulses(&shifted_l, &shifted_r, &expected);
    assert_eq!(shift_report.missing_frames, vec![57, 177]);
    assert_eq!(shift_report.extra_frames, vec![58, 178]);

    // Phantom stale-wet impulse caught
    let mut phantom_l = base_l.clone();
    phantom_l[242] = 1e-4;
    let phantom_report = compare_impulses(&phantom_l, &base_r, &expected);
    assert_eq!(phantom_report.extra_frames, vec![242]);

    // Single-channel amplitude glitch caught
    let mut glitch_r = base_r.clone();
    glitch_r[177] += 1e-4;
    let glitch_report = compare_impulses(&base_l, &glitch_r, &expected);
    assert_eq!(glitch_report.amp_mismatches, 1);
    assert!(approx(glitch_report.max_err_r, 1e-4, 1e-6));

    // Live/offline buffer diff comparator catches single-sample divergence
    let diff_report = compare_buffers(&base_l, &base_r, &base_l, &glitch_r);
    assert_eq!(diff_report.diff_samples, 1);
    assert!(approx(diff_report.max_abs_r, 1e-4, 1e-6));

    println!(
        "[AUDIT negative_control] alloc_calls={alloc_calls} \
         shift_missing={:?} shift_extra={:?} phantom_extra={:?} \
         glitch_mismatches={} buf_diff_samples={}",
        shift_report.missing_frames,
        shift_report.extra_frames,
        phantom_report.extra_frames,
        glitch_report.amp_mismatches,
        diff_report.diff_samples
    );
}
