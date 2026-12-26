use super::{Engine, EngineConfig, EngineParts, Ticks, TransportCmd};
use crate::{DspProcessorFactory, MediaBuffer, MediaProvider, NoPlugins, alloc_guard, compile};
use rizz_core::document::Blake3Hex;
use rizz_core::engine_api::EngineCommandSink;
use rizz_core::{
    Clip, ClipId, Document, MediaId, MediaRef, ProjectId, ProjectMeta, Rgb, Track, TrackId,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

// A hard-left ramp encodes the source sample in the actual audio, even on
// a plain clip plan that has no internal automation clock.
struct Ramp {
    samples: [f32; 256],
    fault_on_second_read: bool,
    read: AtomicBool,
}

impl MediaBuffer for Ramp {
    fn channel_count(&self) -> usize {
        1
    }

    fn frames(&self) -> usize {
        self.samples.len()
    }

    fn channel(&self, _: usize) -> &[f32] {
        assert!(
            !(self.fault_on_second_read && self.read.swap(true, Ordering::Relaxed)),
            "injected second-chunk render fault"
        );
        &self.samples
    }
}

impl MediaProvider for Arc<Ramp> {
    fn decoded(&self, _: &MediaRef, _: u32) -> Option<Arc<dyn MediaBuffer>> {
        Some(self.clone())
    }
}

fn ramp_score(fault_on_second_read: bool, length: i64) -> (Document, Arc<Ramp>) {
    assert!(alloc_guard::is_installed());
    let media = Arc::new(Ramp {
        samples: std::array::from_fn(|k| k as f32 / 256.0),
        fault_on_second_read,
        read: AtomicBool::new(false),
    });
    let id = MediaId::new();
    let source = MediaRef::new(
        id,
        "ramp.wav",
        Blake3Hex::new("42".repeat(32)).unwrap(),
        1,
        48_000,
        256,
    )
    .unwrap();
    let clip = Clip::new(ClipId::new(), id, Ticks(0), Ticks(length)).unwrap();
    let track = Track::new(TrackId::new(), "ramp", Rgb::new(1, 2, 3))
        .with_pan(-1.0)
        .unwrap()
        .with_clip(Arc::new(clip));
    let doc = Document::new(ProjectMeta::new(
        ProjectId::new(),
        "positions",
        "2026-12-19T00:00:00Z",
        "1",
    ))
    .with_media(Arc::new(source))
    .with_track(Arc::new(track));
    (doc, media)
}

fn submit(parts: &mut EngineParts, length: i64, fault_on_second_read: bool) -> u64 {
    let (doc, media) = ramp_score(fault_on_second_read, length);
    let cfg = parts.engine.config();
    let plan = compile(&doc, &media, &DspProcessorFactory, &NoPlugins, cfg).unwrap();
    let generation = plan.generation();
    parts.handle.submit_plan(Arc::new(plan)).unwrap();
    generation
}

fn fixture(fault_on_second_read: bool) -> EngineParts {
    let mut parts = Engine::create(EngineConfig::new(48_000, 17)).unwrap();
    submit(&mut parts, 10, fault_on_second_read);
    parts
}

fn capture<const N: usize>(p: &mut EngineParts) -> ([f32; N], [i64; N]) {
    let (mut left, mut right, mut positions) = ([1.; N], [1.; N], [77; N]);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut left, &mut right], N, &mut positions);
    });
    assert!(!p.engine.is_faulted());
    assert_eq!(right, [0.; N]);
    (left, positions)
}

#[test]
fn return_seeks_leave_the_audible_fade_intact_until_halt() {
    let mut p = fixture(false);
    p.handle.transport(TransportCmd::Play).unwrap();
    capture::<64>(&mut p);
    let serial = p.engine.transport.seek_serial;
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(0))).unwrap();
    let (a, first) = capture::<32>(&mut p);
    assert_eq!(p.engine.transport.seek_serial, serial);
    p.handle.transport(TransportCmd::Seek(Ticks(7))).unwrap();
    let (b, second) = capture::<40>(&mut p);
    assert!(first.into_iter().chain(second).take(64).eq(64..128));
    for (i, sample) in a.into_iter().chain(b).take(64).enumerate() {
        let gain = (63 - i) as f32 / 240.;
        assert_eq!(sample, (64 + i) as f32 / 256. * gain);
    }
    assert_eq!(second[32..], [-1; 8]);
    assert_eq!(b[31..], [0.; 9]);
    assert_eq!(p.engine.position_samples(), 175);
    assert_eq!(p.engine.transport.seek_serial, serial + 1);
    p.handle.transport(TransportCmd::Play).unwrap();
    assert_eq!(capture::<1>(&mut p).1, [175]);
}

#[test]
fn play_interrupts_the_fade_at_the_seek_or_in_place() {
    for seek in [false, true] {
        let mut p = fixture(false);
        p.engine.start_without_fade();
        capture::<80>(&mut p);
        p.handle.transport(TransportCmd::Stop).unwrap();
        if seek {
            p.handle.transport(TransportCmd::Seek(Ticks(2))).unwrap();
        }
        let next = submit(&mut p, 10, false);
        assert_eq!(capture::<32>(&mut p).1[0], 80);
        assert_ne!(p.handle.installed_generation(), Some(next));
        p.handle.transport(TransportCmd::Play).unwrap();
        let (audio, pos) = capture::<1>(&mut p);
        assert_eq!(p.handle.installed_generation(), Some(next));
        assert_eq!(pos, [if seek { 50 } else { 112 }]);
        assert!(audio[0] > 0.);
    }
}

#[test]
fn plan_prefix_includes_a_rolling_seek_but_excludes_a_later_stop_and_edit() {
    let mut p = fixture(false);
    p.engine.start_without_fade();
    capture::<120>(&mut p);
    // Suspend the consumer at each queue read, with deterministic producer
    // arrivals on either side of the command cut. No timing assumptions.
    let plans = p.engine.plans.slots();
    let rolling = submit(&mut p, 4, false);
    p.handle.transport(TransportCmd::Seek(Ticks(5))).unwrap();
    let commands = p.engine.cmds.slots();
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(0))).unwrap();
    let extended = submit(&mut p, 10, false);
    alloc_guard::assert_no_alloc(|| p.engine.apply_boundary(false, plans, commands));
    assert_eq!(p.engine.active_plan().unwrap().generation(), rolling);
    assert_eq!(p.engine.position_samples(), 125);
    let (a, pos) = capture::<128>(&mut p);
    assert_eq!(p.handle.installed_generation(), Some(rolling));
    assert_eq!(a, [0.; 128]);
    assert!(pos.into_iter().eq(125..253));
    let (b, pos) = capture::<128>(&mut p);
    assert_eq!(b, [0.; 128]);
    assert!(pos[..112].iter().copied().eq(253..365));
    assert_eq!(pos[112..], [-1; 16]);
    assert_eq!(p.engine.position_samples(), 0);
    assert_eq!(p.handle.installed_generation(), Some(extended));
    p.handle.transport(TransportCmd::Play).unwrap();
    assert!(capture::<128>(&mut p).0[125] > 0.);
}

#[test]
fn full_wrapped_commands_and_held_plans_do_not_displace_the_fading_source() {
    let mut cfg = EngineConfig::new(48_000, 17);
    cfg.retire_queue_capacity = 1;
    cfg.command_queue_capacity = 2;
    let mut p = Engine::create(cfg).unwrap();
    let old = submit(&mut p, 4, false);
    p.engine.start_without_fade();
    p.handle.transport(TransportCmd::Seek(Ticks(4))).unwrap();
    capture::<20>(&mut p);
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(2))).unwrap();
    assert!(p.handle.transport(TransportCmd::Play).is_err());
    for _ in 0..3 {
        submit(&mut p, 10, false);
    }
    let winner = submit(&mut p, 10, false);
    let (audio, pos) = capture::<256>(&mut p);
    assert_eq!(audio, [0.; 256]);
    assert!(pos[..240].iter().copied().eq(120..360));
    assert_eq!(p.engine.position_samples(), 50);
    assert_eq!(p.handle.installed_generation(), Some(old));
    assert!(p.engine.has_held_plan());
    p.handle.transport(TransportCmd::Play).unwrap();
    assert_eq!(p.retired.drain(), 1);
    assert_eq!(capture::<1>(&mut p).1, [-1]);
    assert_eq!(p.retired.drain(), 1);
    assert_eq!(capture::<1>(&mut p).1, [50]);
    assert_eq!(p.handle.installed_generation(), Some(winner));
}

#[test]
fn direct_seek_after_halt_supersedes_the_retained_return_target() {
    let mut cfg = EngineConfig::new(48_000, 17);
    cfg.retire_queue_capacity = 1;
    cfg.command_queue_capacity = 2;
    let mut p = Engine::create(cfg).unwrap();
    let old = submit(&mut p, 4, false);
    p.engine.start_without_fade();
    p.handle.transport(TransportCmd::Seek(Ticks(4))).unwrap();
    capture::<20>(&mut p);
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(2))).unwrap();
    assert!(p.handle.transport(TransportCmd::Play).is_err());
    for _ in 0..3 {
        submit(&mut p, 10, false);
    }
    let winner = submit(&mut p, 10, false);
    let (audio, pos) = capture::<256>(&mut p);
    assert_eq!(audio, [0.; 256]);
    assert!(pos[..240].iter().copied().eq(120..360));
    assert_eq!(p.engine.position_samples(), 50);
    assert_eq!(p.handle.installed_generation(), Some(old));
    assert!(p.engine.has_held_plan());
    p.engine.set_position_samples(175);
    assert_eq!(p.engine.position_samples(), 175);
    p.handle.transport(TransportCmd::Play).unwrap();
    assert_eq!(p.retired.drain(), 1);
    assert_eq!(capture::<1>(&mut p).1, [-1]);
    assert_eq!(p.retired.drain(), 1);
    assert_eq!(capture::<1>(&mut p).1, [175]);
    assert_eq!(p.handle.installed_generation(), Some(winner));
}

#[test]
fn split_stop_preserves_the_old_loop_and_the_last_seek_across_a_rate_change() {
    let mut p = fixture(false);
    p.engine.start_without_fade();
    p.handle
        .transport(TransportCmd::SetLoop(Some((Ticks(2), Ticks(4))), true))
        .unwrap();
    capture::<90>(&mut p);
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(0))).unwrap();
    capture::<5>(&mut p);
    p.handle
        .transport(TransportCmd::SetLoop(None, false))
        .unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(7))).unwrap();
    let (_, pos) = capture::<10>(&mut p);
    assert!(pos.into_iter().eq((95..100).chain(50..55)));
    p.handle.transport(TransportCmd::Play).unwrap();
    let mut replacement = Engine::create(EngineConfig::new(96_000, 17)).unwrap();
    assert_eq!(
        p.engine.into_rate_change_transport(&mut replacement.engine),
        (Ticks(7), true)
    );
}

#[test]
fn queued_prepared_playback_cannot_revive_a_stopped_source() {
    let mut p = fixture(false);
    p.engine.start_without_fade();
    capture::<256>(&mut p);
    let (doc, media) = ramp_score(false, 10);
    let ready = p
        .handle
        .request_playback(Arc::new(doc), 1, 50)
        .prepare(&media)
        .unwrap();
    let receipt = ready.receipt();
    p.handle.submit_prepared(ready, 1).unwrap();
    p.handle.transport(TransportCmd::Stop).unwrap();
    p.handle.transport(TransportCmd::Seek(Ticks(1))).unwrap();
    let (audio, pos) = capture::<256>(&mut p);
    assert_eq!(audio, [0.; 256]);
    assert!(pos[..240].iter().copied().eq(256..496));
    assert_eq!(p.engine.position_samples(), 25);
    assert!(!receipt.pending());
    assert!(receipt.settle().is_none());
}

#[test]
fn queued_seek_and_two_wraps_match_audio_across_chunks() {
    let mut p = fixture(false);
    p.engine.start_without_fade();
    // 25 samples/tick. Start at 75 in [50, 100); neither wrap is on
    // a 17-frame chunk boundary.
    p.handle.transport(TransportCmd::Seek(Ticks(3))).unwrap();
    p.handle
        .transport(TransportCmd::SetLoop(Some((Ticks(2), Ticks(4))), true))
        .unwrap();
    let (mut left, mut right, mut positions) = ([0.; 86], [0.; 86], [-9; 86]);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut left, &mut right], 86, &mut positions);
    });
    for (i, expected) in (75..100).chain(50..100).chain(50..61).enumerate() {
        assert_eq!(positions[i], expected, "frame {i}");
        assert_eq!(left[i], expected as f32 / 256.0, "frame {i}");
    }
    assert_eq!(p.engine.position_samples(), 61);
}

#[test]
fn stop_during_start_fade_reports_the_last_fade_sample_then_clears() {
    let mut p = fixture(false);
    let (mut out, mut positions) = ([1.; 40], [77; 40]);
    p.handle.transport(TransportCmd::Play).unwrap();
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut out], 32, &mut positions);
    });
    assert!(positions[..32].iter().copied().eq(0..32));
    assert_eq!(positions[32..], [-1; 8]);

    p.handle.transport(TransportCmd::Stop).unwrap();
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut out], 40, &mut positions);
    });
    assert!(positions[..32].iter().copied().eq(32..64));
    assert_eq!(positions[32..], [-1; 8]);
    assert!(out[30] > 0.0);
    assert_eq!(out[31..], [0.; 9]);
    assert_eq!(p.engine.position_samples(), 0);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut out], 40, &mut positions);
    });
    assert_eq!(positions, [-1; 40]);
}

#[test]
fn scratch_length_does_not_limit_audio_and_unrendered_slots_are_invalid() {
    let mut p = fixture(false);
    p.engine.start_without_fade();
    let (mut left, mut right, mut positions) = ([0.; 40], [0.; 40], [77; 20]);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut left, &mut right], 40, &mut positions);
    });
    assert!(positions.iter().copied().eq(0..20));
    assert_eq!(left[39], 39.0 / 256.0);
    alloc_guard::assert_no_alloc(|| {
        p.engine.process_block_with_positions(
            &mut [&mut left, &mut right[..3]],
            usize::MAX,
            &mut positions,
        );
    });
    assert_eq!(positions[..3], [40, 41, 42]);
    assert_eq!(positions[3..], [-1; 17]);
    p.engine.set_position_samples(i64::MAX - 1);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut left], 40, &mut positions);
    });
    assert_eq!(positions[0], i64::MAX - 1);
    assert_eq!(positions[1..], [-1; 19]);
    assert!(!p.engine.is_faulted());
}

#[test]
fn fault_discards_even_completed_chunks_and_clears_reused_scratch() {
    let mut p = fixture(true);
    p.engine.start_without_fade();
    let (mut out, mut positions) = ([1.; 40], [77; 40]);
    // Deliberate unwind outside the guard; the following fallback is guarded.
    p.engine
        .process_block_with_positions(&mut [&mut out], 40, &mut positions);
    assert!(p.engine.is_faulted());
    assert_eq!(out, [0.; 40]);
    assert_eq!(positions, [-1; 40]);
    positions.fill(77);
    out.fill(1.);
    alloc_guard::assert_no_alloc(|| {
        p.engine
            .process_block_with_positions(&mut [&mut out], 40, &mut positions);
    });
    assert_eq!(positions, [-1; 40]);
    assert_eq!(out, [0.; 40]);
}
