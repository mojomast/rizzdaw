//! E6 review: reset behavior of latency-reporting and keyed devices.
mod common;

use common::*;
use rizz_core::engine_api::{EngineCommandSink, TransportCmd};
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, Ticks};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

fn same_bits(a: &[f32], b: &[f32]) {
    assert_eq!(a.len(), b.len());
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        assert_eq!(x.to_bits(), y.to_bits(), "frame {i}: {x} vs {y}");
    }
}

fn pulse(p: &mut Proj) -> rizz_core::MediaId {
    let mut samples = vec![0.; 24000];
    samples[..100].fill(0.25);
    p.mono(samples)
}

fn latency_project(p: &mut Proj) {
    let media = pulse(p);
    let input = hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![
        Arc::new(builtin(BuiltinKind::Limiter)),
        Arc::new(builtin(BuiltinKind::Shaper)),
    ]);
    p.add_track(input);
}

#[test]
fn nonzero_latency_builtin_and_clocked_inventory() {
    assert!(rizz_engine::alloc_guard::is_installed());
    let mut nonzero = vec![];
    let mut builtin_latencies = vec![];
    let mut clocked = vec![];
    for kind in BuiltinKind::ALL {
        if let Ok(mut processor) = rizz_dsp::create_builtin(kind) {
            processor.set_sample_rate(SR, 512);
            let latency = processor.latency_samples();
            builtin_latencies.push((kind.type_str(), latency));
            if latency != 0 {
                nonzero.push((kind.type_str(), latency));
            }
        }
        if let Some(mut effect) = rizz_dsp::clocked::Effect::new(kind) {
            let processor = effect.processor();
            processor.set_sample_rate(SR, 512);
            clocked.push((kind.type_str(), processor.latency_samples()));
        }
    }
    assert_eq!(nonzero, [("builtin.limiter", 128), ("builtin.shaper", 120)]);
    assert_eq!(clocked, [("builtin.auto_filter", 0), ("builtin.pump", 0)]);
    eprintln!(
        "routing_reset_inventory builtins={builtin_latencies:?} nonzero={nonzero:?} clocked={clocked:?}"
    );
}

#[test]
fn direct_and_queued_seek_reset_actual_latency_devices_allocation_free() {
    for block in [1, 64, 97, 512] {
        for queued in [false, true] {
            let mut p = Proj::new();
            latency_project(&mut p);
            let plan = || Arc::new(p.compile_with(&TestFactory::default(), block));
            let mut continuing = OfflineRenderer::new(plan(), block).unwrap();
            let (mut pre_l, mut pre_r) = (vec![0.; 300], vec![0.; 300]);
            assert_no_alloc(|| continuing.render_into(&mut pre_l, &mut pre_r));
            assert!(
                nonzero(&pre_l).len() > 1,
                "latency device fixture produced no output at block {block}"
            );

            if queued {
                // Twenty ticks is exactly 500 samples in the default 120 BPM/48 kHz map.
                continuing
                    .handle_mut()
                    .transport(TransportCmd::Seek(Ticks(20)))
                    .unwrap();
            } else {
                continuing.start_at(500);
            }
            let (mut sought_l, mut sought_r) = (vec![0.; 512], vec![0.; 512]);
            assert_no_alloc(|| continuing.render_into(&mut sought_l, &mut sought_r));

            let mut fresh = OfflineRenderer::new(plan(), block).unwrap();
            fresh.start_at(500);
            let (mut fresh_l, mut fresh_r) = (vec![0.; 512], vec![0.; 512]);
            assert_no_alloc(|| fresh.render_into(&mut fresh_l, &mut fresh_r));
            same_bits(&sought_l, &fresh_l);
            same_bits(&sought_r, &fresh_r);
            assert!(nonzero(&sought_l).is_empty() && nonzero(&sought_r).is_empty());
            eprintln!(
                "routing_reset_actual block={block} mode={} pre_nonzero={} post_nonzero=0 reference_equal=1 allocation_free=1",
                if queued { "queued" } else { "direct" },
                nonzero(&pre_l).len()
            );
        }
    }
}

#[test]
fn repeated_seek_reset_work_is_bounded_for_maximum_builtin_latency_chain() {
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        latency_project(&mut p);
        let plan = || Arc::new(p.compile_with(&TestFactory::default(), block));
        let mut continuing = OfflineRenderer::new(plan(), block).unwrap();
        let mut reference = OfflineRenderer::new(plan(), block).unwrap();
        let (mut pre_l, mut pre_r) = (vec![0.; 300], vec![0.; 300]);
        assert_no_alloc(|| continuing.render_into(&mut pre_l, &mut pre_r));

        let mut timings = Vec::with_capacity(64);
        let frames = 64;
        for jump in 0..64 {
            let position = if jump % 2 == 0 { 500 } else { 0 };
            continuing.start_at(position);
            reference.start_at(position);
            let (mut l, mut r) = (vec![0.; frames], vec![0.; frames]);
            let start = Instant::now();
            assert_no_alloc(|| continuing.render_into(&mut l, &mut r));
            timings.push(start.elapsed().as_nanos());
            let (mut fl, mut fr) = (vec![0.; frames], vec![0.; frames]);
            assert_no_alloc(|| reference.render_into(&mut fl, &mut fr));
            same_bits(&l, &fl);
            same_bits(&r, &fr);
        }
        timings.sort_unstable();
        let p50 = timings[32];
        let max = *timings.last().unwrap();
        assert!(
            max < 50_000_000,
            "64-frame post-seek callback exceeded a broad 50 ms bound: {max} ns"
        );
        eprintln!(
            "routing_reset_repeated block={block} jumps=64 callback_frames=64 p50_ns={p50} max_ns={max} reference_equal=64 allocation_free=64"
        );
    }
}

struct HugeLatencyProc {
    n: usize,
    bl: Vec<f32>,
    br: Vec<f32>,
    pos: usize,
    priming: usize,
}

impl HugeLatencyProc {
    fn new(n: usize) -> Self {
        Self {
            n,
            bl: vec![0.; n],
            br: vec![0.; n],
            pos: 0,
            priming: n,
        }
    }
}

impl Processor for HugeLatencyProc {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {
        self.reset();
    }
    fn reset(&mut self) {
        self.pos = 0;
        self.priming = self.n;
    }
    fn latency_samples(&self) -> u32 {
        self.n as u32
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], frames: usize, _: &ParamBlock) {
        for i in 0..frames {
            if self.priming == 0 {
                std::mem::swap(&mut self.bl[self.pos], &mut l[i]);
                std::mem::swap(&mut self.br[self.pos], &mut r[i]);
            } else {
                self.bl[self.pos] = l[i];
                self.br[self.pos] = r[i];
                l[i] = 0.;
                r[i] = 0.;
                self.priming -= 1;
            }
            self.pos = (self.pos + 1) % self.n;
        }
    }
}

#[test]
fn maximum_supported_delay_reset_is_bounded_across_repeated_jumps() {
    const DELAY_FRAME_BUDGET: usize = 1 << 23;
    // A single direct latency device reserves 2N device frames plus N position-history frames.
    const MAX_SIMPLE: usize = DELAY_FRAME_BUDGET / 3;
    let block = 64;

    let mut negative = Proj::new();
    let negative_device = builtin(BuiltinKind::GainPan);
    let negative_factory = TestFactory::default().with(negative_device.id(), || {
        Box::new(HugeLatencyProc::new(MAX_SIMPLE + 1))
    });
    let media = pulse(&mut negative);
    negative.add_track(
        hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![Arc::new(negative_device)]),
    );
    let error = rizz_engine::compile(
        &negative.doc,
        &negative.media,
        &negative_factory,
        &TestPlugins::default(),
        cfg(block),
    )
    .unwrap_err();
    assert!(
        error
            .errors
            .iter()
            .any(|e| e.message.contains("64 MiB of delay storage")),
        "{error:?}"
    );

    let mut p = Proj::new();
    let device = builtin(BuiltinKind::GainPan);
    let factory =
        TestFactory::default().with(device.id(), || Box::new(HugeLatencyProc::new(MAX_SIMPLE)));
    let media = pulse(&mut p);
    p.add_track(hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![Arc::new(device)]));
    let plan = || Arc::new(p.compile_with(&factory, block));
    let mut continuing = OfflineRenderer::new(plan(), block).unwrap();
    let mut reference = OfflineRenderer::new(plan(), block).unwrap();
    let (mut pre_l, mut pre_r) = (vec![0.; 64], vec![0.; 64]);
    assert_no_alloc(|| continuing.render_into(&mut pre_l, &mut pre_r));

    let mut timings = Vec::with_capacity(16);
    for jump in 0..16 {
        let position = if jump % 2 == 0 { 500 } else { 0 };
        continuing.start_at(position);
        reference.start_at(position);
        let (mut l, mut r) = (vec![0.; 64], vec![0.; 64]);
        let start = Instant::now();
        assert_no_alloc(|| continuing.render_into(&mut l, &mut r));
        timings.push(start.elapsed().as_nanos());
        let (mut fl, mut fr) = (vec![0.; 64], vec![0.; 64]);
        assert_no_alloc(|| reference.render_into(&mut fl, &mut fr));
        same_bits(&l, &fl);
        same_bits(&r, &fr);
    }
    timings.sort_unstable();
    let p50 = timings[8];
    let max = *timings.last().unwrap();
    assert!(
        max < 50_000_000,
        "maximum-delay post-seek callback exceeded a broad 50 ms bound: {max} ns"
    );
    eprintln!(
        "routing_reset_max_delay budget_frames={DELAY_FRAME_BUDGET} max_supported_delay={MAX_SIMPLE} over_budget_rejected=1 jumps=16 p50_ns={p50} max_ns={max} reference_equal=16 allocation_free=16"
    );
}

struct KeyHold {
    held: bool,
    resets: Arc<AtomicUsize>,
}

impl Processor for KeyHold {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {
        self.reset();
    }
    fn reset(&mut self) {
        self.held = false;
        self.resets.fetch_add(1, Ordering::Relaxed);
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], n: usize, _: &ParamBlock) {
        self.run(l, r, n, None);
    }
    fn process_with_key(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        n: usize,
        _: &ParamBlock,
        key: Option<(&[f32], &[f32])>,
    ) {
        self.run(l, r, n, key);
    }
}

impl KeyHold {
    fn run(&mut self, l: &mut [f32], r: &mut [f32], n: usize, key: Option<(&[f32], &[f32])>) {
        if let Some((kl, kr)) = key
            && kl[..n].iter().chain(&kr[..n]).any(|&x| x != 0.)
        {
            self.held = true;
        }
        let value = if self.held { 0.5 } else { 0. };
        l[..n].fill(value);
        r[..n].fill(value);
    }
}

#[test]
fn zero_latency_keyed_device_is_reset_by_direct_and_queued_seek() {
    for block in [1, 64, 97, 512] {
        for queued in [false, true] {
            let mut p = Proj::new();
            let probe = builtin(BuiltinKind::Compressor);
            let resets = Arc::new(AtomicUsize::new(0));
            let probe_resets = resets.clone();
            let factory = TestFactory::default().with(probe.id(), move || {
                Box::new(KeyHold {
                    held: false,
                    resets: probe_resets.clone(),
                })
            });
            let key_media = p.mono(impulse(24000));
            let key_track = p.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));
            let main_media = p.mono(dc(0., 24000));
            let probe = Arc::new(probe);
            let main = track(vec![clip(main_media, 0, BEAT)]).with_devices(vec![probe.clone()]);
            let patch = Patch {
                device_keys: vec![DeviceKey {
                    device: probe.id(),
                    source: key_track,
                    tap: Tap::PreFader,
                }],
                ..Default::default()
            };
            p.add_track(patch.apply(&main).unwrap());
            let plan = || Arc::new(p.compile_with(&factory, block));
            let mut continuing = OfflineRenderer::new(plan(), block).unwrap();
            let (mut pre_l, mut pre_r) = (vec![0.; 100], vec![0.; 100]);
            assert_no_alloc(|| continuing.render_into(&mut pre_l, &mut pre_r));
            assert!(nonzero(&pre_l).len() > 90);
            let before_seek = resets.load(Ordering::Relaxed);

            if queued {
                continuing
                    .handle_mut()
                    .transport(TransportCmd::Seek(Ticks(20)))
                    .unwrap();
            } else {
                continuing.start_at(500);
            }
            let (mut sought_l, mut sought_r) = (vec![0.; 64], vec![0.; 64]);
            assert_no_alloc(|| continuing.render_into(&mut sought_l, &mut sought_r));
            let reset_calls = resets.load(Ordering::Relaxed);
            let mut fresh = OfflineRenderer::new(plan(), block).unwrap();
            fresh.start_at(500);
            let (mut fresh_l, mut fresh_r) = (vec![0.; 64], vec![0.; 64]);
            assert_no_alloc(|| fresh.render_into(&mut fresh_l, &mut fresh_r));
            same_bits(&sought_l, &fresh_l);
            same_bits(&sought_r, &fresh_r);
            assert!(nonzero(&sought_l).is_empty());
            assert_eq!(reset_calls, before_seek + 1);
            eprintln!(
                "routing_reset_keyed block={block} mode={} reset_calls={reset_calls} post_nonzero=0 reference_equal=1 allocation_free=1",
                if queued { "queued" } else { "direct" }
            );
        }
    }
}

struct LeakyTail {
    memory: f32,
    resets: Arc<AtomicUsize>,
}

impl Processor for LeakyTail {
    fn params(&self) -> &'static [rizz_core::params::ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {
        self.reset();
    }
    fn reset(&mut self) {
        self.memory = 0.;
        self.resets.fetch_add(1, Ordering::Relaxed);
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], n: usize, _: &ParamBlock) {
        for i in 0..n {
            let input = l[i].abs().max(r[i].abs());
            if input != 0. {
                self.memory = input;
            }
            l[i] = self.memory;
            r[i] = self.memory;
            self.memory *= 0.99;
        }
    }
}

#[test]
fn zero_latency_unkeyed_tail_currently_survives_seek() {
    for block in [1, 64, 97, 512] {
        let mut p = Proj::new();
        let device = builtin(BuiltinKind::GainPan);
        let resets = Arc::new(AtomicUsize::new(0));
        let tail_resets = resets.clone();
        let factory = TestFactory::default().with(device.id(), move || {
            Box::new(LeakyTail {
                memory: 0.,
                resets: tail_resets.clone(),
            })
        });
        let media = pulse(&mut p);
        let input =
            hard_left(track(vec![clip(media, 0, BEAT)])).with_devices(vec![Arc::new(device)]);
        p.add_track(input);
        let plan = || Arc::new(p.compile_with(&factory, block));
        let mut continuing = OfflineRenderer::new(plan(), block).unwrap();
        let (mut pre_l, mut pre_r) = (vec![0.; 300], vec![0.; 300]);
        assert_no_alloc(|| continuing.render_into(&mut pre_l, &mut pre_r));
        assert!(!nonzero(&pre_l).is_empty());
        let before_seek = resets.load(Ordering::Relaxed);
        continuing.start_at(500);
        let (mut sought_l, mut sought_r) = (vec![0.; 64], vec![0.; 64]);
        assert_no_alloc(|| continuing.render_into(&mut sought_l, &mut sought_r));
        let reset_calls = resets.load(Ordering::Relaxed);
        let mut fresh = OfflineRenderer::new(plan(), block).unwrap();
        fresh.start_at(500);
        let (mut fresh_l, mut fresh_r) = (vec![0.; 64], vec![0.; 64]);
        assert_no_alloc(|| fresh.render_into(&mut fresh_l, &mut fresh_r));
        assert!(!nonzero(&sought_l).is_empty());
        assert!(nonzero(&fresh_l).is_empty() && nonzero(&fresh_r).is_empty());
        assert_eq!(reset_calls, before_seek);
        eprintln!(
            "routing_reset_zero_latency_tail block={block} tail_nonzero={} fresh_nonzero=0 reset_calls_unchanged=1",
            nonzero(&sought_l).len()
        );
    }
}
