//! Drive the real output callback by hand. Capture's unit-test opener is a
//! sentinel: reaching it proves admission without ever opening a microphone.
use crate::controller::{
    Controller, MidiNote,
    record::{Capture, Phase},
};
use anyhow::{Context, Result};
use rizz_audio_io::fake::{FakeBackend, FakeDevice};
use rizz_engine::alloc_guard;
use rizzdaw_cli::Staging;

#[track_caller]
fn check_admission(ctl: &mut Controller, take: &mut Capture, blocked: bool) {
    // Check before start() polls telemetry, including on the first idle block.
    assert_eq!(ctl.playback_pending_or_active(), blocked);
    let error = take.start(ctl, false).unwrap_err();
    let expected = if blocked {
        "Stop playback before recording"
    } else {
        "Hardware capture disabled in unit tests"
    };
    assert_eq!(error.to_string(), expected);
    assert!(take.phase() == Phase::Armed);
}

#[test]
fn recording_admission_follows_queued_play_and_the_last_stop_frame() -> Result<()> {
    assert!(alloc_guard::is_installed());
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Admission.rizz"))?;
    let mut ctl = Controller::open(path, true)?;
    ctl.set_tempo(120.)?;
    let track = ctl.project().tracks()[0].id();
    let note = MidiNote {
        start: 240,
        duration: 960,
        key: 69,
        velocity: 100,
    };
    ctl.record_midi(track, 0, vec![note])?;
    let backend = FakeBackend::new();
    backend.add_device(FakeDevice::new("admission", "Admission"));
    backend.set_default(Some("admission"));
    ctl.replace_output(Some(Default::default()), Box::new(backend.clone()))?;
    let cb = backend.callbacks().context("missing output callback")?;
    let render = |frames: usize| {
        let mut out = vec![f32::NAN; frames * 2];
        alloc_guard::assert_no_alloc(|| cb.render(&mut out, 2));
        assert!(out.iter().all(|x| x.is_finite()));
        out
    };
    render(512);
    let mut take = Capture::default();
    take.arm(&mut ctl, track)?;

    // A stopped seek alone is admissible. A later seek must not erase Play
    // while the published head still shows the original stopped position.
    ctl.seek(120)?;
    check_admission(&mut ctl, &mut take, false);
    ctl.play()?;
    check_admission(&mut ctl, &mut take, true);
    ctl.seek(240)?;
    check_admission(&mut ctl, &mut take, true);
    let stale = ctl.telemetry();
    assert!(!stale.status.playing && stale.position_ticks == 0);
    assert!(render(512).iter().any(|x| x.abs() > 1e-5));
    assert_eq!(ctl.telemetry().status.position_samples, 6_512);

    // Stop drains with a seek for a replacement tempo map. At 48 kHz the
    // old plan still owns frame 239 of the 5 ms fade, despite the receipt.
    let old = ctl.audio.plan.generation();
    ctl.stop()?;
    ctl.set_tempo(100.)?;
    ctl.seek(960)?;
    let replacement = ctl.audio.plan.generation();
    assert_ne!(old, replacement);
    let (revision, requested) = ctl.requested_transport();
    assert!(!requested);
    check_admission(&mut ctl, &mut take, true);
    assert!(render(239).iter().any(|x| x.abs() > 1e-5));
    let tail = ctl.telemetry();
    assert_eq!(tail.transport_revision, revision);
    assert!(tail.status.playing && tail.transport_deferred);
    assert_eq!(tail.status.position_samples, 6_751);
    assert_eq!(ctl.audio.handle.installed_generation(), Some(old));
    check_admission(&mut ctl, &mut take, true);

    render(1);
    check_admission(&mut ctl, &mut take, false);
    let halted = ctl.telemetry();
    assert_eq!(halted.transport_revision, revision);
    assert!(!halted.status.playing && !halted.transport_deferred);
    assert_eq!(ctl.audio.handle.installed_generation(), Some(replacement));
    assert_eq!(
        (halted.position_ticks, halted.status.position_samples),
        (960, 28_800)
    );

    // A replacement Play wins even if the entire burst precedes one block.
    ctl.play()?;
    ctl.stop()?;
    ctl.play()?;
    check_admission(&mut ctl, &mut take, true);
    render(512);
    assert_eq!(ctl.telemetry().status.position_samples, 29_312);
    check_admission(&mut ctl, &mut take, true);
    Ok(())
}
