use super::*;
use crate::{Controller, Score};
use anyhow::{Result, ensure};
use rune::{Cx, Env, Key, KeyEvent, Runtime};
use std::time::{Duration, Instant};

fn studio(root: &std::path::Path) -> Result<Studio> {
    let project = Controller::create(&root.join("Take.rizz"))?;
    let mut s = Studio::new(Score::load(&project, true)?);
    s.layout = Default::default();
    s.paths.local = root.join("profile");
    s.switch(Page::Record);
    Ok(s)
}

fn press<S: 'static>(rt: &mut Runtime<S>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

#[test]
fn compact_record_setup_recovers_a_missing_input_without_opening_audio() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    s.ui_zoom = 1.;
    let doc = s.song.doc().clone();
    let mut rt = Runtime::new(s, crate::view, (1024., 576.), Env::new(true, 1.));
    rt.frame(0.016);
    let shows = |rt: &Runtime<Studio>, key: &str, fragment: &str| {
        assert!(
            rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some(key)
                    && e.text
                        .as_deref()
                        .is_some_and(|text| text.contains(fragment))
            }),
            "{key} should show {fragment}"
        );
    };
    let visible = |rt: &Runtime<Studio>, key: &str| {
        let [x, y, w, h] = rt.presented(key).expect("mounted setup control").0;
        let [left, top, width, height] = rt.presented("record-scroll").unwrap().0;
        assert!(
            x >= left
                && y >= top
                && w > 0.
                && h > 0.
                && x + w <= left + width
                && y + h <= top + height,
            "{key} outside viewport"
        );
    };
    shows(&rt, "rec-status", "Output offline");
    shows(&rt, "rec-guidance", "Apply output");
    shows(&rt, "rec-input-summary", "System default input · Mono 1");
    visible(&rt, "rec-settings");
    for key in ["rec-arm", "rec-start", "rec-scan"] {
        assert!(rt.find(key).is_none());
    }
    rt.click("rec-settings");
    rt.frame(0.25);
    assert!(rt.state.page == Page::Settings && rt.find("output-apply").is_some());

    // Expose setup to the UI only. Never enumerate devices or change the null controller.
    rt.update(|s, tx| {
        s.switch(Page::Record);
        s.null = false;
        s.record.settings.device = Some("gone".into());
        s.record.devices.push(super::super::InputDevice {
            id: "virtual".into(),
            name: "Virtual interface".into(),
        });
        tx.instant();
    });
    rt.frame(0.25);
    shows(&rt, "rec-guidance", "Input missing");
    assert!(rt.find("rec-arm").is_none() && rt.find("rec-start").is_none());
    for key in ["rec-device", "rec-device", "rec-input-1", "rec-channel-up"] {
        visible(&rt, key);
        rt.click(key);
        rt.frame(0.25);
    }
    shows(&rt, "rec-status", "Ready to arm");
    shows(&rt, "rec-guidance", "Arm locks the track");
    shows(&rt, "rec-monitor", "Input closed · Monitoring off");
    let input = format!("wui-tsp-{}-input", key(&rt.state));
    shows(&rt, &input, "Virtual interface · stereo 2 + 3");
    for id in [
        "rec-target",
        "rec-position",
        "rec-count",
        "rec-length",
        "rec-arm",
    ] {
        visible(&rt, id);
    }
    rt.click("rec-arm");
    rt.frame(0.25);
    assert!(rt.state.notice.contains("live audio device"));
    assert!(rt.find("rec-start").is_none());
    assert!(!rt.state.record.active() && rt.state.record.scan.is_none());
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn keyboard_stop_finishes_held_midi_and_repeated_stop_preserves_commit() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    let mut writer = s.midiin.input.inject("Stage keys");
    let doc = s.song.doc().clone();
    let lane = s.track;
    let mut rt = Runtime::new(s, crate::view, (1440., 1100.), Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt.frame(0.016);
    rt.click("midi-record");
    rt.frame(0.016);
    rt.frame(0.016);
    let capturing = model(&rt.state);
    assert_eq!(capturing.record, RecordState::Capturing);
    assert!(capturing.input_label.unwrap().contains("MIDI recording"));
    assert!(!capturing.supports_count_in && !capturing.supports_punch);
    let stop = format!("wui-tsp-{}-stop", capturing.key);
    assert_eq!(rt.presented_focus_key(), Some(stop.as_str()));
    // No note off and no intervening poll: Stop must drain the callback
    // queue and close the held gate before the pending decision appears.
    writer.receive(0, &[0x90, 64, 93], Instant::now());
    press(&mut rt, Key::Enter);
    assert!(!rt.state.midiin.input.recording());
    assert_eq!(rt.state.midiin.pending_notes(), Some(1));
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    let pending = model(&rt.state);
    assert!(
        matches!(pending.record, RecordState::TakePending { take_label }
        if take_label.contains("MIDI pending"))
    );
    let prefix = format!("wui-tsp-{}", pending.key);
    rt.click(&format!("{prefix}-stop"));
    rt.frame(0.016);
    assert_eq!(rt.state.midiin.pending_notes(), Some(1));
    assert!(rt.state.midiin.active(), "must still block project changes");
    rt.click(&format!("{prefix}-commit"));
    rt.frame(0.016);
    assert!(!rt.state.midiin.active(), "{}", rt.state.notice);
    let clip = &rt.state.song.doc().tracks()[lane].clips()[0];
    let notes = Controller::midi_grid(clip)?.notes;
    assert_eq!(notes.len(), 1);
    assert_eq!((notes[0].key, notes[0].velocity), (64, 93));
    assert!(notes[0].duration > 0);
    Ok(())
}

#[test]
fn previous_midi_stop_and_decisions_cannot_follow_a_retake() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    let mut writer = s.midiin.input.inject("Keys");
    let mut rt = Runtime::new(s, crate::view, (1440., 1100.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.click("midi-record");
    rt.frame(0.016);
    let first = model(&rt.state);
    let old_stop = TransportAction::Stop {
        key: first.key,
        session: first.session,
        revision: first.revision,
    };
    writer.receive(0, &[0x90, 60, 85], Instant::now());
    rt.click("midi-stop");
    rt.frame(0.016);
    let pending = model(&rt.state);
    let old_discard = TransportAction::DiscardTake {
        key: pending.key.clone(),
        session: pending.session,
        revision: pending.revision,
    };
    rt.click(&format!("wui-tsp-{}-discard", pending.key));
    rt.frame(0.016);
    assert!(!rt.state.midiin.active());
    rt.click("midi-record");
    rt.frame(0.016);
    writer.receive(0, &[0x90, 67, 92], Instant::now());
    rt.state.transport_intent(old_stop);
    assert!(rt.state.midiin.input.recording());
    rt.click("midi-stop");
    assert_eq!(model(&rt.state).revision, pending.revision);
    rt.state.transport_intent(old_discard);
    rt.state.transport_intent(TransportAction::CommitTake {
        key: pending.key,
        session: pending.session,
        revision: pending.revision,
    });
    assert_eq!(rt.state.midiin.pending_notes(), Some(1));
    assert_eq!(model(&rt.state).revision, pending.revision);
    Ok(())
}

#[test]
fn rearmed_punch_shows_the_original_interval_even_if_the_loop_moves() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    s.record.settings.length = Length::PunchLoop;
    s.song.ctl.set_loop(Some((960, 4800)), true)?;
    s.record.punch = configured_punch(&s);
    assert_eq!(s.record.punch, Some((1., 5.)));
    // Model-only check: exercise the replacement display with no audio stream.
    s.record.previous = Some((Default::default(), s.record.settings.clone()));
    for range in [Some((1920, 4800)), Some((960, 5760)), None] {
        s.song.ctl.set_loop(range, range.is_some())?;
        assert_ne!(configured_punch(&s), s.record.punch);
        assert_eq!(displayed_punch(&s, Phase::Armed), Some((1., 5.)));
    }
    assert!(s.record.restore_review());
    assert_eq!(displayed_punch(&s, Phase::Ready), Some((1., 5.)));
    assert_eq!(displayed_punch(&s, Phase::Armed), None);
    Ok(())
}

#[test]
fn simultaneous_captures_wait_for_audio_delivery_before_header_decisions() {
    for phase in [Phase::Opening, Phase::Recording, Phase::Finalizing] {
        assert!(decision(phase, true, None).is_none());
        assert!(decision(phase, false, Some(3)).is_none());
    }
    assert!(decision(Phase::Ready, true, None).is_none());
    assert!(decision(Phase::Unimportable, false, Some(3)).is_none());
    assert_eq!(
        record_state(Phase::Unimportable, 0, 2),
        RecordState::Unimportable
    );
    assert!(matches!(record_state(Phase::Ready, 0, 2),
        RecordState::TakePending { take_label } if take_label == "Audio pending · 2 passes"));
    assert!(matches!(
        decision(Phase::Ready, false, Some(3)),
        Some(Decision::Audio)
    ));
    assert!(matches!(
        decision(Phase::Idle, false, Some(3)),
        Some(Decision::Midi(3))
    ));
}

#[test]
fn compact_record_keyboard_stop_rewinds_real_null_transport() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    s.song.ctl.set_loop(Some((960, 3840)), false)?;
    s.record.settings.length = Length::PunchLoop;
    s.record.settings.count_bars = 2;
    s.record.settings.channel = 2;
    s.record.settings.stereo = true;
    let doc = s.song.doc().clone();
    let prefix = format!("wui-tsp-{}", key(&s));
    let stop = format!("{prefix}-stop");
    s.song.ctl.seek(1920)?;
    let mut rt = Runtime::new(s, crate::view, (640., 400.), Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        rt.frame(0.016);
        if rt
            .state
            .frame
            .as_ref()
            .is_some_and(|f| f.position_ticks == 1920)
        {
            break;
        }
        ensure!(
            Instant::now() < until,
            "transport never reached the requested tick"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    // The actual page mount must hand focus to Stop without a test-only
    // focus request, even with the rest of Studio's chrome present.
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(stop.as_str()));
    let [x, y, w, h] = rt.presented(&stop).unwrap().0;
    assert!(x >= 0. && y >= 0. && w > 0. && h > 0. && x + w <= 640. && y + h <= 400.);
    let elements = rt.elements();
    assert!(elements.iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some(stop.as_str())
            && e.label
                .as_deref()
                .is_some_and(|label| label.contains("stop"))
    }));
    let text = |tag: &str| {
        let k = format!("{prefix}-{tag}");
        elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(k.as_str()))
            .and_then(|e| e.text.as_deref())
            .unwrap()
    };
    assert!(text("driver").contains("Silent driver"));
    assert!(text("input").contains("no measured input"));
    assert!(text("input").contains("stereo 3 + 4"));
    assert!(text("punch").contains("1.0–4.0 beats"));
    assert!(text("countin").contains("2 bars"));
    assert!(text("record").contains("unarmed"));
    let frame = rt.state.frame.as_ref().unwrap();
    let seconds = frame.status.position_samples as f64 / f64::from(frame.status.sample_rate);
    assert_eq!(text("clock"), format!("stopped · {seconds:.1} s"));
    assert!(rt.find("rec-arm").is_none());
    assert!(rt.find(&format!("{prefix}-commit")).is_none());
    press(&mut rt, Key::Enter);
    let until = Instant::now() + Duration::from_secs(5);
    loop {
        rt.frame(0.016);
        let frame = rt.state.frame.as_ref().unwrap();
        if frame.status.position_samples == 0 && frame.position_ticks == 0 && !frame.status.playing
        {
            break;
        }
        ensure!(Instant::now() < until, "Stop did not rewind the transport");
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn stale_stop_and_unready_decisions_leave_the_session_alone() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut s = studio(dir.path())?;
    s.frame = None;
    let m = model(&s);
    assert_eq!(m.seconds, None);
    assert_eq!(m.clock, ClockState::Unavailable);
    let stop = TransportAction::Stop {
        key: m.key.clone(),
        session: m.session,
        revision: m.revision,
    };
    s.pending = 0;
    s.notice = "untouched".into();
    for action in [
        TransportAction::Stop {
            key: m.key.clone(),
            session: m.session ^ 1,
            revision: m.revision,
        },
        TransportAction::CommitTake {
            key: m.key.clone(),
            session: m.session,
            revision: m.revision,
        },
        TransportAction::DiscardTake {
            key: m.key.clone(),
            session: m.session,
            revision: m.revision,
        },
    ] {
        s.transport_intent(action);
        assert_eq!(s.pending, 0);
        assert_eq!(s.notice, "untouched");
    }
    s.switch(Page::Arrange);
    s.pending = 0;
    s.transport_intent(stop.clone());
    assert_eq!(s.pending, 0, "hidden Record page accepted Stop");
    s.switch(Page::Record);
    s.pending = 0;
    s.record.generation += 1;
    s.transport_intent(stop);
    assert_eq!(s.pending, 0, "previous arm stopped a new take");
    let fresh = model(&s);
    s.song.ctl.set_tempo(171.)?;
    s.transport_intent(TransportAction::Stop {
        key: fresh.key,
        session: fresh.session,
        revision: fresh.revision,
    });
    assert_eq!(s.pending, 0, "old document action was accepted");
    Ok(())
}

struct HeaderFixture {
    tokens: crate::design::Tokens,
    model: TransportModel<Option<f64>>,
}

impl TransportHeaderHost for HeaderFixture {}

#[test]
fn pending_header_tabs_to_stop_first_and_only_ready_offers_decisions() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let s = studio(dir.path())?;
    let mut m = model(&s);
    m.record = record_state(Phase::Ready, 0, 2);
    let prefix = format!("wui-tsp-{}", m.key);
    let stop = format!("{prefix}-stop");
    let commit = format!("{prefix}-commit");
    let discard = format!("{prefix}-discard");
    let mut rt = Runtime::new(
        HeaderFixture {
            tokens: s.direction().tokens(),
            model: m,
        },
        |state, _: &mut Cx<HeaderFixture>| {
            transport_header::header(state, state.tokens, &state.model, 300.)
        },
        (300., 200.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    let clock = format!("{prefix}-clock");
    assert!(rt.elements().iter().any(|e| {
        e.key.as_deref() == Some(clock.as_str())
            && e.text.as_deref() == Some("transport unavailable")
    }));
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some(stop.as_str()));
    for k in [&stop, &commit, &discard] {
        let [x, _, w, _] = rt.presented(k).unwrap().0;
        assert!(x >= 0. && x + w <= 300.);
    }
    for phase in [
        Phase::Opening,
        Phase::Recording,
        Phase::Finalizing,
        Phase::Unimportable,
    ] {
        rt.update(|state, tx| {
            state.model.record = record_state(phase, 2, 1);
            tx.instant();
        });
        rt.frame(0.016);
        assert!(rt.find(&stop).is_some());
        assert!(rt.find(&commit).is_none() && rt.find(&discard).is_none());
    }
    let input = format!("{prefix}-input");
    for (linear, label) in [
        (0., "last bin: measured silence"),
        (0.5, "last bin: -6.0 dBFS"),
        (1., "last bin: ≥0 dBFS"),
        (f32::NAN, "no measured input"),
    ] {
        rt.update(|state, tx| {
            state.model.record = RecordState::Capturing;
            state.model.input_signal = InputSignal::Trace { linear };
            tx.instant();
        });
        rt.frame(0.016);
        assert!(
            rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some(input.as_str())
                    && e.text.as_deref().is_some_and(|t| t.starts_with(label))
            }),
            "{label}"
        );
    }
    Ok(())
}
