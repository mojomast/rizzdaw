//! E14: unequal-latency parallel return tails across solo transitions and key-bleed rejection.
mod common;

use common::*;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::params::ParamDesc;
use rizz_core::processor::{ParamBlock, Processor};
use rizz_core::{BuiltinKind, Track};
use rizz_engine::OfflineRenderer;
use rizz_engine::mix::v2::{DeviceKey, Patch, Role, Send, Tap};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

struct KeyedLatencyProc {
    n: usize,
    bl: Vec<f32>,
    br: Vec<f32>,
    pos: usize,
    key_callbacks: Arc<AtomicUsize>,
}

impl KeyedLatencyProc {
    fn new(n: usize, key_callbacks: Arc<AtomicUsize>) -> Self {
        Self {
            n,
            bl: vec![0.; n],
            br: vec![0.; n],
            pos: 0,
            key_callbacks,
        }
    }
}

impl Processor for KeyedLatencyProc {
    fn params(&self) -> &'static [ParamDesc] {
        &[]
    }
    fn set_sample_rate(&mut self, _: u32, _: usize) {
        self.reset();
    }
    fn reset(&mut self) {
        self.bl.fill(0.);
        self.br.fill(0.);
        self.pos = 0;
    }
    fn latency_samples(&self) -> u32 {
        self.n as u32
    }
    fn process(&mut self, l: &mut [f32], r: &mut [f32], frames: usize, params: &ParamBlock) {
        self.process_with_key(l, r, frames, params, None);
    }
    fn process_with_key(
        &mut self,
        l: &mut [f32],
        r: &mut [f32],
        frames: usize,
        _: &ParamBlock,
        key: Option<(&[f32], &[f32])>,
    ) {
        if key.is_some_and(|(kl, kr)| kl[..frames].iter().chain(&kr[..frames]).any(|&x| x != 0.)) {
            self.key_callbacks.fetch_add(1, Ordering::Relaxed);
        }
        for i in 0..frames {
            std::mem::swap(&mut self.bl[self.pos], &mut l[i]);
            std::mem::swap(&mut self.br[self.pos], &mut r[i]);
            self.pos = (self.pos + 1) % self.n;
        }
    }
}

fn bus() -> Track {
    Patch {
        role: Role::Return,
        ..Default::default()
    }
    .apply(&track(vec![]))
    .unwrap()
}

struct Rig {
    p: Proj,
    factory: TestFactory,
    return_a: rizz_core::TrackId,
    return_b: rizz_core::TrackId,
    key_callbacks: Arc<AtomicUsize>,
}

fn build(solo_a: bool, solo_b: bool) -> Rig {
    let mut p = Proj::new();
    let a_device = builtin(BuiltinKind::Compressor);
    let b_device = builtin(BuiltinKind::GainPan);
    let key_callbacks = Arc::new(AtomicUsize::new(0));
    let key_for_factory = key_callbacks.clone();
    let factory = TestFactory::default()
        .with(a_device.id(), move || {
            Box::new(KeyedLatencyProc::new(37, key_for_factory.clone()))
        })
        .with(b_device.id(), || Box::new(LatencyProc::new(21)));
    let mut key_samples = vec![0.; 24000];
    key_samples[12] = 0.8;
    let key_media = p.mono(key_samples);
    let key_track = p.add_track(track(vec![clip(key_media, 0, BEAT)]).with_mute(true));

    let mut at = bus().with_devices(vec![Arc::new(a_device)]);
    let mut bt = bus().with_devices(vec![Arc::new(b_device)]);
    at = Patch {
        role: Role::Return,
        device_keys: vec![DeviceKey {
            device: at.devices()[0].id(),
            source: key_track,
            tap: Tap::PreFader,
        }],
        ..Default::default()
    }
    .apply(&at)
    .unwrap();
    if solo_a {
        at = at.with_solo(true);
    }
    if solo_b {
        bt = bt.with_solo(true);
    }
    let return_a = p.add_track(at);
    let return_b = p.add_track(bt);

    let mut source_samples = impulse(24000);
    source_samples[0] = 0.25;
    let source_media = p.mono(source_samples);
    let source = hard_left(track(vec![clip(source_media, 0, BEAT)]));
    let patch = Patch {
        sends: vec![
            Send {
                target: return_a,
                db: 0.,
                tap: Tap::PostFader,
            },
            Send {
                target: return_b,
                db: 0.,
                tap: Tap::PostFader,
            },
        ],
        ..Default::default()
    };
    p.add_track(patch.apply(&source).unwrap());
    p.set_loop(0, 1);
    Rig {
        p,
        factory,
        return_a,
        return_b,
        key_callbacks,
    }
}

fn set_solos(rig: &mut Rig, a: bool, b: bool) {
    rig.p.replace_track(rig.p.track(rig.return_a).with_solo(a));
    rig.p.replace_track(rig.p.track(rig.return_b).with_solo(b));
}

fn mismatch_positions(
    got: &[f32],
    reference: &[f32],
    start: usize,
    end: usize,
) -> Vec<(usize, f32, f32)> {
    (start..end)
        .filter(|&i| got[i].to_bits() != reference[i].to_bits())
        .map(|i| (i, got[i], reference[i]))
        .collect()
}

#[test]
fn unequal_parallel_return_tails_end_after_solo_transitions_and_key_does_not_bleed() {
    let frames = 1300;
    let mut rig = build(false, false);
    let plan = |rig: &Rig| Arc::new(rig.p.compile_with(&rig.factory, 97));
    let mut continuing = OfflineRenderer::new(plan(&rig), 97).unwrap();
    let (mut l, mut r) = (vec![0.; frames], vec![0.; frames]);
    assert_no_alloc(|| continuing.render_into(&mut l[..400], &mut r[..400]));
    set_solos(&mut rig, true, false);
    continuing.handle_mut().submit_plan(plan(&rig)).unwrap();
    assert_no_alloc(|| continuing.render_into(&mut l[400..700], &mut r[400..700]));
    set_solos(&mut rig, false, true);
    continuing.handle_mut().submit_plan(plan(&rig)).unwrap();
    assert_no_alloc(|| continuing.render_into(&mut l[700..], &mut r[700..]));

    let solo_a_rig = build(true, false);
    let a_plan = Arc::new(solo_a_rig.p.compile_with(&solo_a_rig.factory, 97));
    let (al, ar) = render_with(OfflineRenderer::new(a_plan, 97).unwrap(), frames);
    let solo_b_rig = build(false, true);
    let b_plan = Arc::new(solo_b_rig.p.compile_with(&solo_b_rig.factory, 97));
    let (bl, br) = render_with(OfflineRenderer::new(b_plan, 97).unwrap(), frames);

    let first = mismatch_positions(&l, &al, 400, 700);
    let second = mismatch_positions(&l, &bl, 700, frames);
    let first_last = first.last().map(|x| x.0);
    let second_last = second.last().map(|x| x.0);
    assert!(
        first_last.is_some_and(|x| x < 660),
        "solo-A return tail did not end: last {first_last:?}"
    );
    assert!(
        second_last.is_some_and(|x| x < 980),
        "solo-B return tail did not end: last {second_last:?}"
    );
    assert!(
        r.iter().all(|&x| x == 0.) && ar.iter().all(|&x| x == 0.) && br.iter().all(|&x| x == 0.),
        "right-channel bleed"
    );
    let positions = nonzero(&l);
    let key_bleed_positions: Vec<_> = positions
        .iter()
        .copied()
        .filter(|&x| (x + 25 - 49) % 25 == 0)
        .collect();
    assert!(
        key_bleed_positions.is_empty(),
        "key signal bled into audio at {key_bleed_positions:?}; positions {positions:?}"
    );
    assert!(
        rig.key_callbacks.load(Ordering::Relaxed) > 0,
        "keyed probe never received detector input"
    );
    eprintln!(
        "return_tails first_transition_mismatches={} first_last={first_last:?} second_transition_mismatches={} second_last={second_last:?} first_values={:?} second_values={:?} key_callbacks={} key_bleed=0 positions={positions:?}",
        first.len(),
        second.len(),
        first,
        second,
        rig.key_callbacks.load(Ordering::Relaxed),
    );
}

fn render_with(mut renderer: OfflineRenderer, frames: usize) -> (Vec<f32>, Vec<f32>) {
    let (mut l, mut r) = (vec![0.; frames], vec![0.; frames]);
    assert_no_alloc(|| renderer.render_into(&mut l, &mut r));
    (l, r)
}
