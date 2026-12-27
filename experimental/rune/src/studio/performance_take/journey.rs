//! Studio input and the real Arrange controls, with the silent driver. Leave
//! Studio polling manual so the first press and queued Play precede telemetry.
use super::{Duration, Instant, Result, Studio, Take, live_midi, poll};
use crate::{AppSpec, Controller, Score, studio_input, typing, view};
use rizzdaw_cli::Staging;
use rizzdaw_rune::controller::takes::TakeVariant;
use rune::{Env, Key, KeyEvent, Runtime};
use std::sync::Arc;

fn click(rt: &mut Runtime<Studio>, control: &str) {
    rt.click(control);
    rt.frame(0.25);
}

fn key(c: char) -> KeyEvent {
    Key::Text(c.to_string()).into()
}

fn sounds() -> Result<(Staging, Runtime<Studio>)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Direct.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.paths.local = dir.path().join("profile");
    s.browser = crate::browser::State::new(dir.path());
    s.ui_zoom = 1.;
    assert!(s.null && !s.recent.enabled());
    let size = (1440., 900.);
    let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    click(&mut rt, "arrange-sounds");
    click(&mut rt, "sounds-add");
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    let track = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(live_midi(track) && track.clips().is_empty());
    Ok((dir, rt))
}

fn take(rt: &Runtime<Studio>) -> &Take {
    rt.state.performance_take.0.as_ref().expect("pending take")
}

fn start(rt: &mut Runtime<Studio>) {
    click(rt, "arrange-midi-take");
    assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
}

#[test]
fn delayed_monitor_packets_respect_recent_opt_in_clear_and_the_next_press() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Injected keys");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    assert!(crate::midiin::monitoring(&rt.state));
    let track = rt.state.song.doc().tracks()[rt.state.track].id();
    let session = rt.state.session_id;
    let drain = |rt: &mut Runtime<Studio>| {
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
        });
        rt.frame(0.016);
    };
    // The injected driver has its own microsecond counter. A constant
    // zero would stamp every short-interval event at the first attack.
    let epoch = Instant::now();
    let mut packet = |message: [u8; 3]| {
        let now = Instant::now();
        writer.receive(now.duration_since(epoch).as_micros() as u64, &message, now);
    };
    for button in ["recent-enable", "recent-clear"] {
        packet([0x90, 60, 85]);
        click(&mut rt, button);
        assert!(rt.state.recent.enabled());
        packet([0x80, 60, 0]);
        drain(&mut rt);
        assert!(rt.state.recent.target(session, track).is_none());
        packet([0x90, 60, 96]);
        packet([0x80, 60, 0]);
        drain(&mut rt);
        let target = rt
            .state
            .recent
            .target(session, track)
            .expect("fresh attack");
        let notes = rt
            .state
            .recent
            .preview(target, Instant::now(), rt.state.song.doc().tempo());
        assert_eq!(notes.len(), 1);
        assert_eq!((notes[0].key, notes[0].velocity), (60, 96));
    }
    assert!(rt.state.song.doc().track(track).unwrap().clips().is_empty());
    Ok(())
}

#[test]
fn explicit_stop_accepts_a_complete_queued_tap_without_a_prior_poll() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Injected keys");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let origin = Instant::now() - Duration::from_millis(500);
    let pending = rt.state.performance_take.0.as_mut().unwrap();
    pending.origin = origin;
    pending.device_edge = origin;
    let ms = |n| origin + Duration::from_millis(n);
    writer.receive(125_000, &[0x90, 60, 85], ms(125));
    writer.receive(250_000, &[0x80, 60, 0], ms(250));
    click(&mut rt, "arrange-midi-stop");
    let review = take(&rt);
    assert!(!review.recording && review.open.is_empty());
    assert_eq!(review.notes.len(), 1);
    let note = &review.notes[0];
    assert_eq!((note.start, note.duration, note.velocity), (240, 240, 85));
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
    });
    assert_eq!(take(&rt).notes.len(), 1);
    Ok(())
}

#[test]
fn stop_dispatch_header_pending_tap() -> Result<()> {
    stop_dispatch("stop", false, false)
}

#[test]
fn stop_dispatch_header_pending_release() -> Result<()> {
    stop_dispatch("stop", false, true)
}

#[test]
fn stop_dispatch_menu_pending_tap() -> Result<()> {
    stop_dispatch("stop", true, false)
}

#[test]
fn stop_dispatch_menu_pending_release() -> Result<()> {
    stop_dispatch("stop", true, true)
}

#[test]
fn stop_dispatch_transport_item_captures_once() -> Result<()> {
    stop_dispatch("menu-play-stop", true, false)?;
    stop_dispatch("menu-play-stop", true, true)
}

#[test]
fn stop_dispatch_explicit_control() -> Result<()> {
    stop_dispatch("arrange-midi-stop", false, false)?;
    stop_dispatch("arrange-midi-stop", false, true)
}

fn stop_dispatch(button: &str, menu: bool, prior_attack: bool) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Stop test");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let origin = Instant::now() - Duration::from_millis(500);
    let pending = rt.state.performance_take.0.as_mut().unwrap();
    pending.origin = origin;
    pending.device_edge = origin;
    let ms = |n| origin + Duration::from_millis(n);
    writer.receive(125_000, &[0x90, 60, 85], ms(125));
    if prior_attack {
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
        });
        assert_eq!(take(&rt).open.len(), 1);
    }
    if menu {
        click(
            &mut rt,
            if button.starts_with("menu-") {
                "menu-transport"
            } else {
                "menu-file"
            },
        );
        assert!(rt.state.menus.is_open());
    }
    let (x, y) = rt.find(button).unwrap();
    assert!(rt.state.performance_take.recording());
    writer.receive(250_000, &[0x80, 60, 0], ms(250));
    if menu {
        // The older pair belongs to the instrument. Dismissing the menu to
        // reach Stop cannot grant ownership of this later attack retroactively.
        let now = Instant::now();
        writer.receive(
            now.duration_since(origin).as_micros() as u64,
            &[0x90, 65, 99],
            now,
        );
    }
    // Simulate an event appended between the timestamp and snapshot.
    writer.receive(10_000_000, &[0x90, 67, 90], ms(10_000));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    if button == "stop" {
        assert!(!rt.state.performance_take.recording());
        assert!(!rt.state.menus.is_open());
    }
    rt.pointer_up(x, y);
    rt.frame(0.25);
    let review = take(&rt);
    assert!(!review.recording && review.open.is_empty());
    let geometry: Vec<_> = review
        .notes
        .iter()
        .map(|n| (n.key, n.start, n.duration, n.velocity))
        .collect();
    assert_eq!(geometry, [(60, 240, 240, 85)]);
    let notes = review.notes.clone();
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
    });
    assert_eq!(take(&rt).notes, notes);
    assert_eq!(crate::midiin::key_state(&rt.state, 67), (false, false));
    rt.state.song.ctl.play()?;
    click(&mut rt, "arrange-midi-keep");
    assert!(
        rt.state.notice.contains("retry Keep"),
        "{}",
        rt.state.notice
    );
    assert_eq!(take(&rt).notes, notes);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    stop_playback(&mut rt.state)?;
    click(&mut rt, "arrange-midi-keep");
    assert_eq!(
        Controller::midi_grid(rt.state.selected().unwrap())?.notes,
        notes
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[test]
fn stop_dispatch_escape_rejects_menu_tap_but_keeps_fresh_reattack() -> Result<()> {
    escape_boundary(false)
}

#[test]
fn stop_dispatch_menu_polls_preserve_pending_and_held_input() -> Result<()> {
    escape_boundary(true)
}

fn escape_boundary(poll_menu: bool) -> Result<()> {
    for held in [false, true] {
        let (_dir, mut rt) = sounds()?;
        let mut writer = rt.state.midiin.input.inject("Escape boundary");
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        click(&mut rt, "sounds-monitor");
        start(&mut rt);
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let origin = Instant::now() - Duration::from_millis(500);
        let pending = rt.state.performance_take.0.as_mut().unwrap();
        pending.origin = origin;
        pending.device_edge = origin;
        let mut send = |at: Instant, data: [u8; 3]| {
            writer.receive(at.duration_since(origin).as_micros() as u64, &data, at);
        };
        send(origin + Duration::from_millis(125), [0x90, 60, 85]);
        if held {
            rt.update(|s, tx| {
                assert!(s.midiin.input.injected());
                crate::midiin::poll(s, tx);
            });
            assert_eq!(take(&rt).open.len(), 1);
        } else {
            send(origin + Duration::from_millis(250), [0x80, 60, 0]);
        }
        let before_menu = Instant::now();
        click(&mut rt, "menu-file");
        let inside = Instant::now();
        assert!(rt.state.menus.is_open());
        if held {
            send(inside, [0x80, 60, 0]);
        }
        send(inside, [0x90, 65, 105]);
        send(Instant::now(), [0x80, 65, 0]);
        if poll_menu {
            for _ in 0..2 {
                rt.update(|s, tx| {
                    assert!(s.midiin.input.injected());
                    crate::midiin::poll(s, tx);
                    typing::poll(s, tx);
                    poll(s, tx);
                    assert!(s.performance_take.recording(), "{}", s.notice);
                    assert_eq!(crate::midiin::key_state(s, 65), (false, false));
                });
                rt.frame(0.016);
                assert_eq!(take(&rt).notes.len(), 1);
            }
        }
        let late = Instant::now().duration_since(origin).as_micros() as u64;
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.016);
        assert!(!rt.state.menus.is_open());
        assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
        // Callback delivery can lag the device clock. Both of these packets
        // belong to the menu despite arriving after its Escape handler.
        writer.receive(late, &[0x90, 68, 77], Instant::now());
        writer.receive(late, &[0x80, 68, 0], Instant::now());
        // No ordinary poll between the menu and Stop. Reuse the menu pitch
        // so a stale owner cannot eat a legitimate new attack.
        for msg in [[0x90, 65, 93], [0x80, 65, 0]] {
            let now = Instant::now();
            writer.receive(now.duration_since(origin).as_micros() as u64, &msg, now);
        }
        click(&mut rt, "stop");
        let review = take(&rt);
        assert!(!review.recording && review.open.is_empty());
        let notes = review.notes.clone();
        assert_eq!(notes.len(), 2, "{notes:?}");
        assert_eq!(
            (notes[0].key, notes[0].start, notes[0].velocity),
            (60, 240, 85)
        );
        if held {
            let end = notes[0].start + notes[0].duration;
            assert!((review.tick(before_menu)..=review.tick(inside)).contains(&end));
        } else {
            assert_eq!(notes[0].duration, 240);
        }
        assert_eq!((notes[1].key, notes[1].velocity), (65, 93));
        assert!(notes[1].start >= review.tick(inside));
        rt.update(|s, tx| {
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            let mut replay = Vec::new();
            crate::midiin::replay(s, &mut replay);
            assert!(replay.is_empty());
        });
        click(&mut rt, "stop");
        assert_eq!(take(&rt).notes, notes);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        click(&mut rt, "arrange-midi-keep");
        assert_eq!(
            Controller::midi_grid(rt.state.selected().unwrap())?.notes,
            notes
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    }
    Ok(())
}

#[test]
fn stop_dispatch_escape_after_ready_typing_release_preserves_the_take() -> Result<()> {
    ready_typing_release(false)
}

#[test]
fn stop_dispatch_menu_polls_preserve_prepared_typing_release() -> Result<()> {
    ready_typing_release(true)
}

fn ready_typing_release(poll_menu: bool) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Typing boundary");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    rt.key(key('a'));
    rt.frame(0.016);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !typing::ready(&rt.state) {
        anyhow::ensure!(Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(take(&rt).open.len(), 1);
    click(&mut rt, "menu-file");
    rt.key_up(key('a'));
    rt.frame(0.016);
    assert!(rt.state.menus.is_open() && rt.state.performance_take.recording());
    if poll_menu {
        // Empty interval: a prepared target alone used to trigger cancellation
        // during the typing poll, even without a MIDI batch.
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            poll(s, tx);
            assert!(s.performance_take.recording(), "{}", s.notice);
            assert!(!typing::ready(s));
        });
    }
    let menu_at = Instant::now();
    writer.receive(0, &[0x90, 61, 79], menu_at);
    writer.receive(0, &[0x80, 61, 0], menu_at);
    if poll_menu {
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            poll(s, tx);
            assert!(s.performance_take.recording(), "{}", s.notice);
        });
    }
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(0.016);
    assert!(rt.state.performance_take.recording());
    assert!(typing::ready(&rt.state));
    assert!(!typing::held_pitch(&rt.state, 60));
    // Ordinary drain must also reject a late menu tap before voice delivery.
    writer.receive(0, &[0x90, 62, 66], Instant::now());
    rt.update(|s, tx| {
        assert!(s.midiin.input.injected());
        crate::midiin::poll(s, tx);
        assert_eq!(crate::midiin::key_state(s, 62), (false, false));
    });
    let fresh = Instant::now();
    writer.receive(
        fresh.duration_since(menu_at).as_micros() as u64,
        &[0x90, 67, 87],
        fresh,
    );
    click(&mut rt, "stop");
    let pitches: Vec<_> = take(&rt)
        .notes
        .iter()
        .map(|n| (n.key, n.velocity))
        .collect();
    assert_eq!(pitches, [(60, 96), (67, 87)]);
    Ok(())
}

#[test]
fn stop_dispatch_access_key_mode_preserves_the_unpolled_tap() -> Result<()> {
    for button in ["stop", "arrange-midi-stop"] {
        menu_boundary_stop(Some(button))?;
    }
    Ok(())
}

#[test]
fn stop_dispatch_popup_rejects_delayed_live_attack_after_stop() -> Result<()> {
    menu_boundary_stop(None)
}

fn menu_boundary_stop(access_button: Option<&str>) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Access mode");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let origin = Instant::now();
    writer.receive(0, &[0x90, 60, 85], origin);
    writer.receive(0, &[0x80, 60, 0], origin);
    if access_button.is_some() {
        rt.key(Key::Function(10).into());
        rt.key_up(Key::Function(10).into());
        rt.frame(0.016);
        assert!(rt.state.menus.access_keys_active() && !rt.state.menus.is_open());
    } else {
        click(&mut rt, "menu-file");
    }
    let inside = origin.elapsed().as_micros() as u64;
    writer.receive(inside, &[0x90, 63, 99], Instant::now());
    click(&mut rt, access_button.unwrap_or("stop"));
    assert!(!rt.state.performance_take.recording());
    assert!(rt.state.performance_take.active(), "{}", rt.state.notice);
    assert_eq!(take(&rt).notes.len(), 1);
    assert_eq!(take(&rt).notes[0].key, 60);
    assert!(rt.state.menus.input_cutoff().is_none());
    writer.receive(inside, &[0x90, 65, 99], Instant::now());
    writer.receive(inside, &[0xb0, 64, 127], Instant::now());
    let fresh = Instant::now();
    writer.receive(
        fresh.duration_since(origin).as_micros() as u64,
        &[0x90, 67, 93],
        fresh,
    );
    rt.update(|s, tx| {
        assert!(s.midiin.input.injected());
        crate::midiin::poll(s, tx);
        assert_eq!(crate::midiin::key_state(s, 65), (false, false));
        assert_eq!(crate::midiin::key_state(s, 67), (true, false));
    });
    writer.receive(
        origin.elapsed().as_micros() as u64,
        &[0x80, 67, 0],
        Instant::now(),
    );
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
        assert_eq!(crate::midiin::key_state(s, 67), (false, false));
    });
    assert_eq!(take(&rt).notes.len(), 1);
    Ok(())
}

#[test]
fn stop_dispatch_first_attack_at_menu_resume_survives_before_helper_returns() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Resume edge");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    click(&mut rt, "menu-file");
    let cutoff = rt.state.menus.input_cutoff().unwrap();
    rt.update(|s, tx| {
        s.menus.close();
        // A real writer can enqueue between reading the UI clock and
        // resetting controller state. First packet anchors to that exact edge.
        super::resume_after_menu_with_clock(s, tx, cutoff, || {
            let edge = Instant::now();
            writer.receive(0, &[0x90, 66, 87], edge);
            writer.receive(0, &[0x80, 66, 0], edge);
            edge
        });
    });
    assert_eq!(Some(take(&rt).device_edge), rt.state.midiin.resumed_at);
    click(&mut rt, "stop");
    assert!(rt.state.performance_take.active(), "{}", rt.state.notice);
    let notes = &take(&rt).notes;
    assert_eq!(notes.len(), 1);
    assert_eq!(
        (notes[0].key, notes[0].velocity, notes[0].duration),
        (66, 87, 1)
    );
    Ok(())
}

#[test]
fn stop_dispatch_menu_pedal_cannot_sustain_a_new_tap() -> Result<()> {
    pedal_gap(false, false)
}

#[test]
fn stop_dispatch_delayed_menu_pedal_cannot_extend_a_tap_at_stop() -> Result<()> {
    pedal_gap(true, false)
}

#[test]
fn stop_dispatch_menu_pedal_cannot_latch_live_keys_after_stop() -> Result<()> {
    pedal_gap(true, true)
}

fn pedal_gap(delayed: bool, stop_in_menu: bool) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Menu pedal");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let drain = |rt: &mut Runtime<Studio>| {
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            poll(s, tx);
        });
    };
    let origin = Instant::now();
    writer.receive(0, &[0x90, 60, 85], origin);
    writer.receive(0, &[0x80, 60, 0], origin);
    click(&mut rt, "menu-file");
    assert!(rt.state.menus.is_open());
    let inside = origin.elapsed().as_micros() as u64;
    if !delayed {
        writer.receive(inside, &[0xb0, 64, 127], Instant::now());
        drain(&mut rt);
    }
    if stop_in_menu {
        click(&mut rt, "stop");
    } else {
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.016);
    }
    assert_eq!(rt.state.performance_take.recording(), !stop_in_menu);
    if delayed {
        writer.receive(inside, &[0xb0, 64, 127], Instant::now());
    }
    let tap = origin.elapsed().as_micros() as u64;
    writer.receive(tap, &[0x90, 65, 93], Instant::now());
    writer.receive(tap, &[0x80, 65, 0], Instant::now());
    let mut send = |bytes: [u8; 3]| {
        let now = Instant::now();
        writer.receive(now.duration_since(origin).as_micros() as u64, &bytes, now);
    };
    if delayed && !stop_in_menu {
        // Leave a measurable rest before Stop with no intervening drain.
        std::thread::sleep(Duration::from_millis(30));
        click(&mut rt, "stop");
        assert_eq!(take(&rt).notes.len(), 2);
        assert_eq!(take(&rt).notes[1].duration, 1);
    } else {
        drain(&mut rt);
        assert_eq!(crate::midiin::key_state(&rt.state, 65), (false, false));
        assert!(take(&rt).open.is_empty());
    }
    // A legitimate pedal gesture after the gap must still defer its release.
    send([0xb0, 64, 127]);
    send([0x90, 67, 89]);
    send([0x80, 67, 0]);
    drain(&mut rt);
    assert_eq!(crate::midiin::key_state(&rt.state, 67), (false, true));
    send([0xb0, 64, 0]);
    drain(&mut rt);
    assert_eq!(crate::midiin::key_state(&rt.state, 67), (false, false));
    assert!(take(&rt).open.is_empty());
    assert_eq!(
        take(&rt).notes.len(),
        if stop_in_menu {
            1
        } else if delayed {
            2
        } else {
            3
        }
    );
    Ok(())
}

#[test]
fn stop_dispatch_menu_polls_do_not_follow_disconnect_or_track_change() -> Result<()> {
    for disconnect in [false, true] {
        let (_dir, mut rt) = sounds()?;
        let owner = rt.state.track;
        let other = rt.state.song.ctl.add_live_forge_track("Ballast")?;
        rt.state.song.reindex();
        let lane = rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == other)
            .unwrap();
        assert_ne!(owner, lane);
        let mut writer = rt.state.midiin.input.inject("Monitor loss");
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        click(&mut rt, "sounds-monitor");
        start(&mut rt);
        writer.receive(0, &[0x90, 60, 91], Instant::now());
        click(&mut rt, "menu-file");
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            assert!(s.performance_take.recording());
        });
        let before = rt.state.song.doc().clone();
        let cutoff = rt.state.menus.input_cutoff().unwrap();
        if disconnect {
            rt.state.midiin.input.disconnect("MIDI input lost");
        } else {
            rt.state.select_track(lane);
            assert_eq!(rt.state.track, lane);
        }
        rt.update(|s, tx| {
            assert!(!s.midiin.input.connected() || s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            poll(s, tx);
        });
        let review = take(&rt);
        assert!(!review.recording && review.open.is_empty());
        assert_eq!(review.target.track, before.tracks()[owner].id());
        assert_eq!(review.notes.len(), 1);
        let note = &review.notes[0];
        assert_eq!(note.duration, (review.tick(cutoff) - note.start).max(1));
        assert!(!rt.state.midiin.monitor);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn stop_dispatch_menu_pedal_clears_after_projection_overflow() -> Result<()> {
    interrupted_pedal(Interruption::DismissOverflow)
}

#[test]
fn stop_dispatch_menu_pedal_clears_after_blur() -> Result<()> {
    interrupted_pedal(Interruption::Blur)
}

#[test]
fn stop_dispatch_menu_limit_keeps_queued_tap_without_dismissing_menu() -> Result<()> {
    for prior_attack in [false, true] {
        for ordinary_poll in [false, true] {
            menu_expiry(prior_attack, ordinary_poll)?;
        }
    }
    Ok(())
}

fn menu_expiry(prior_attack: bool, ordinary_poll: bool) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Menu expiry");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let pending = rt.state.performance_take.0.as_mut().unwrap();
    let length = pending.remaining(pending.origin);
    let origin = pending.origin - length - Duration::from_millis(250);
    pending.origin = origin;
    pending.device_edge = origin;
    pending.last = origin;
    let attack = origin + Duration::from_millis(125);
    if prior_attack {
        writer.receive(125_000, &[0x90, 60, 85], attack);
    }
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
        typing::poll(s, tx);
    });
    assert_eq!(take(&rt).open.len(), usize::from(prior_attack));
    click(&mut rt, "menu-file");
    // The last MIDI poll has already returned. Delivery can lag the
    // effective time, including for a complete tap before the menu.
    if !prior_attack {
        writer.receive(125_000, &[0x90, 60, 85], attack);
    }
    writer.receive(250_000, &[0x80, 60, 0], origin + Duration::from_millis(250));
    let late = length + Duration::from_millis(50);
    writer.receive(late.as_micros() as u64, &[0x90, 64, 99], origin + late);
    let now = Instant::now();
    writer.receive(
        now.duration_since(origin).as_micros() as u64,
        &[0x90, 65, 99],
        now,
    );
    rt.update(|s, tx| {
        if ordinary_poll {
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
        }
        assert!(poll(s, tx));
    });
    assert!(rt.state.menus.is_open());
    assert!(!rt.state.performance_take.recording());
    assert!(
        !rt.state.notice.contains("interrupted"),
        "{}",
        rt.state.notice
    );
    let notes = &take(&rt).notes;
    assert_eq!(notes.len(), 1);
    let n = &notes[0];
    assert_eq!((n.key, n.start, n.duration, n.velocity), (60, 240, 240, 85));
    let expected = notes.clone();
    rt.key(Key::Escape.into());
    rt.key_up(Key::Escape.into());
    rt.frame(0.016);
    assert!(!rt.state.menus.is_open());
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
        typing::poll(s, tx);
    });
    assert_eq!(take(&rt).notes, expected);
    for pitch in [60, 64, 65] {
        assert_eq!(crate::midiin::key_state(&rt.state, pitch), (false, false));
    }
    Ok(())
}

#[test]
fn stop_dispatch_menu_pedal_clears_after_automatic_limit() -> Result<()> {
    interrupted_pedal(Interruption::Limit)
}

#[test]
fn stop_dispatch_menu_pedal_clears_after_poll_overflow_and_rearm() -> Result<()> {
    interrupted_pedal(Interruption::PollOverflow)
}

#[derive(Clone, Copy, PartialEq)]
enum Interruption {
    Blur,
    Limit,
    DismissOverflow,
    PollOverflow,
}

fn interrupted_pedal(reason: Interruption) -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Interrupted pedal");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    let origin = Instant::now();
    writer.receive(0, &[0x90, 60, 91], origin);
    writer.receive(0, &[0x80, 60, 0], origin);
    rt.update(|s, tx| {
        assert!(s.midiin.input.injected());
        crate::midiin::poll(s, tx);
    });
    assert_eq!(take(&rt).notes.len(), 1);
    click(&mut rt, "menu-file");
    let inside = origin.elapsed().as_micros() as u64;
    writer.receive(inside, &[0xb0, 64, 127], Instant::now());
    if matches!(reason, Interruption::Blur | Interruption::Limit) {
        rt.update(|s, tx| {
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
        });
        if reason == Interruption::Limit {
            rt.update(|s, tx| {
                let take = s.performance_take.0.as_mut().unwrap();
                take.origin -= take.remaining(take.origin);
                assert!(poll(s, tx));
                assert!(!s.performance_take.recording() && s.menus.is_open());
            });
        } else {
            rt.window_focus(false);
            rt.frame(0.016);
            rt.window_focus(true);
            rt.frame(0.016);
        }
    } else {
        // Overflow the monitor projection, not the device queue.
        for _ in 0..129 {
            writer.receive(inside, &[0xe0, 0, 96], Instant::now());
        }
        if reason == Interruption::PollOverflow {
            rt.update(|s, tx| {
                crate::midiin::poll(s, tx);
                assert!(!s.midiin.monitor && s.menus.is_open());
            });
        }
    }
    if rt.state.menus.is_open() {
        rt.key(Key::Escape.into());
        rt.key_up(Key::Escape.into());
        rt.frame(0.016);
    }
    assert!(!take(&rt).recording);
    if matches!(
        reason,
        Interruption::DismissOverflow | Interruption::PollOverflow
    ) {
        assert!(rt.state.notice.contains("overflow"), "{}", rt.state.notice);
    }
    if reason == Interruption::PollOverflow {
        rt.update(|s, _| crate::midiin::toggle_monitor(s));
        assert!(crate::midiin::monitoring(&rt.state), "{}", rt.state.notice);
    }
    let mut send =
        |data: &[u8]| writer.receive(origin.elapsed().as_micros() as u64, data, Instant::now());
    send(&[0x90, 65, 89]);
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
    });
    assert_eq!(crate::midiin::key_state(&rt.state, 65), (true, false));
    send(&[0x80, 65, 0]);
    rt.update(|s, tx| {
        crate::midiin::poll(s, tx);
    });
    assert_eq!(crate::midiin::key_state(&rt.state, 65), (false, false));
    assert_eq!(take(&rt).notes.len(), 1);
    Ok(())
}

#[test]
fn stop_dispatch_menu_polls_do_not_mask_reset_or_blur() -> Result<()> {
    for reset in [false, true] {
        let (_dir, mut rt) = sounds()?;
        let mut writer = rt.state.midiin.input.inject("Menu interruption");
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        click(&mut rt, "sounds-monitor");
        start(&mut rt);
        writer.receive(0, &[0x90, 60, 92], Instant::now());
        click(&mut rt, "menu-file");
        rt.update(|s, tx| {
            assert!(s.midiin.input.injected());
            crate::midiin::poll(s, tx);
            typing::poll(s, tx);
            assert!(s.performance_take.recording());
        });
        let cutoff = rt.state.menus.input_cutoff().unwrap();
        assert_eq!(take(&rt).open.len(), 1);
        if reset {
            writer.receive(1, &[0xff], Instant::now());
            rt.update(|s, tx| {
                crate::midiin::poll(s, tx);
                typing::poll(s, tx);
            });
            assert!(rt.state.notice.contains("reset"), "{}", rt.state.notice);
        } else {
            rt.window_focus(false);
            rt.frame(0.016);
        }
        let review = take(&rt);
        assert!(!review.recording && review.open.is_empty());
        assert_eq!(review.notes.len(), 1);
        let note = &review.notes[0];
        assert_eq!(note.duration, (review.tick(cutoff) - note.start).max(1));
    }
    Ok(())
}

#[test]
fn stop_dispatch_interrupted_snapshot_preserves_prior_notes_and_reports_loss() -> Result<()> {
    for reconnect in [false, true] {
        let (_dir, mut rt) = sounds()?;
        let mut writer = rt.state.midiin.input.inject("Stop loss");
        rt.update(|_, tx| tx.instant());
        rt.frame(0.016);
        click(&mut rt, "sounds-monitor");
        start(&mut rt);
        rt.key(key('a'));
        rt.frame(0.016);
        rt.key_up(key('a'));
        rt.frame(0.016);
        let original = take(&rt).notes.clone();
        assert_eq!(original.len(), 1);
        if reconnect {
            writer = rt.state.midiin.input.inject("Stop loss");
        }
        writer.receive(0, &[0x90, 62, 91], Instant::now());
        if !reconnect {
            writer.receive(1, &[0xff], Instant::now());
        }
        click(&mut rt, "stop");
        assert!(
            rt.state.notice.contains("MIDI interrupted"),
            "{}",
            rt.state.notice
        );
        assert!(!take(&rt).recording);
        assert_eq!(take(&rt).notes, original);
        click(&mut rt, "arrange-midi-keep");
        assert_eq!(
            Controller::midi_grid(rt.state.selected().unwrap())?.notes,
            original
        );
    }
    Ok(())
}

#[test]
fn queued_play_cannot_backdate_a_held_key_to_a_refused_device_packet() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    start(&mut rt);
    let origin = Instant::now() - Duration::from_millis(500);
    let pending = rt.state.performance_take.0.as_mut().unwrap();
    pending.origin = origin;
    pending.last = origin;
    pending.ui_edge = origin;
    pending.push(origin, &[super::tests::on(0, 0x10000, 96)])?;
    let track = pending.target.track;
    rt.state.song.ctl.play()?;
    super::accept(
        &mut rt.state,
        track,
        origin + Duration::from_millis(125),
        &[super::tests::on(0, 0x2003c, 85)],
    );
    let review = take(&rt);
    assert!(!review.recording && review.open.is_empty());
    assert_eq!(review.notes.len(), 1);
    assert!(review.notes[0].duration >= 960);
    stop_playback(&mut rt.state)
}

#[test]
fn queued_chord_and_pedal_keep_callback_edges_through_one_monitor_drain() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let mut writer = rt.state.midiin.input.inject("Injected keys");
    rt.update(|_, tx| tx.instant());
    rt.frame(0.016);
    click(&mut rt, "sounds-monitor");
    start(&mut rt);
    assert!(crate::midiin::monitoring(&rt.state));
    let origin = take(&rt).origin;
    let ms = |n| origin + Duration::from_millis(n);
    writer.receive(125_000, &[0x90, 60, 85], ms(125));
    writer.receive(125_000, &[0x91, 60, 70], ms(125));
    writer.receive(200_000, &[0xb0, 64, 127], ms(200));
    writer.receive(250_000, &[0x80, 60, 0], ms(250));
    writer.receive(250_000, &[0x81, 60, 0], ms(250));
    writer.receive(375_000, &[0xb0, 64, 0], ms(375));
    rt.update(|s, tx| {
        assert!(s.midiin.input.injected());
        crate::midiin::poll(s, tx);
    });
    assert!(take(&rt).open.is_empty());
    let edges: Vec<_> = take(&rt)
        .notes
        .iter()
        .map(|n| (n.start, n.duration, n.velocity))
        .collect();
    assert_eq!(edges, [(240, 480, 85), (240, 240, 70)]);
    click(&mut rt, "arrange-midi-stop");
    assert_eq!(take(&rt).notes.len(), 2);
    Ok(())
}

#[test]
fn take_keyboard_has_no_preview_and_pointer_release_preserves_typing() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    start(&mut rt);
    assert!(rt.find("sounds-add").is_none() && rt.find("sounds-preview").is_none());
    assert!(rt.find("transport-take-beat").is_some());
    let caption = |rt: &Runtime<Studio>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text)
            .unwrap()
    };
    assert!(caption(&rt, "transport-position").starts_with("Take "));
    assert_eq!(caption(&rt, "arrange-midi-clock-label"), "Elapsed");
    rt.key(key('a'));
    rt.frame(0.016);
    let (x, y) = rt.find("take-key-60").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert_eq!(take(&rt).open.len(), 2);
    assert_eq!(typing::pointer_pitch(&rt.state), Some(60));
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(typing::held_pitch(&rt.state, 60));
    assert!(typing::pointer_pitch(&rt.state).is_none());
    assert_eq!(take(&rt).open.len(), 1);
    assert!(rt.find("take-held-60").is_some());
    rt.key_up(key('a'));
    rt.frame(0.016);
    assert!(rt.find("take-held-60").is_none());
    click(&mut rt, "arrange-midi-stop");
    assert_eq!(take(&rt).notes.len(), 2);
    assert_eq!(rt.presented_focus_key(), Some("arrange-midi-keep"));
    assert!(rt.find("take-review-notes").is_some());
    assert!(rt.find("transport-take-beat").is_none());
    assert!(caption(&rt, "transport-position").starts_with("Project "));
    assert_eq!(caption(&rt, "arrange-midi-clock-label"), "Length");
    assert!(rt.find("take-review-end").is_some());
    assert!(rt.find("arrange-midi-footprint").is_some());
    assert!(rt.find("sounds-key-36").is_none());
    Ok(())
}

#[test]
fn arrange_four_bar_cold_chord_keep_record_again_and_reopen() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let before = rt.state.song.doc().clone();
    let track = before.tracks()[rt.state.track].id();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    start(&mut rt);
    assert!(!typing::ready(&rt.state));
    rt.key(key('a'));
    rt.key(key('d'));
    rt.repeat_key(key('d'));
    rt.key_up(key('a'));
    // Deliver queued Rune events without polling the monitor worker.
    rt.frame(0.016);
    assert!(typing::warming(&rt.state));
    assert_eq!(take(&rt).open.len(), 1);
    let deadline = Instant::now() + Duration::from_secs(15);
    while !typing::ready(&rt.state) {
        anyhow::ensure!(Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(take(&rt).notes.len(), 2, "cold replay recorded twice");

    // Skip the wait between gestures. Only advance this fixture's elapsed
    // time into bar four; Rune still supplies every attack, release and Stop.
    assert_eq!(before.tempo().get(), 120.);
    rt.state.performance_take.0.as_mut().unwrap().origin =
        Instant::now() - Duration::from_millis(6250);
    rt.key(key('g'));
    rt.frame(0.016);
    click(&mut rt, "arrange-midi-stop");
    assert!(!take(&rt).recording && take(&rt).open.is_empty());
    let notes = take(&rt).notes.clone();
    assert_eq!(
        notes.iter().map(|n| n.key).collect::<Vec<_>>(),
        [60, 64, 67]
    );
    assert!(notes.iter().all(|n| n.velocity == 96 && n.duration >= 1));
    assert!((12_000..15_360).contains(&notes[2].start));
    let stopped = notes[1].start + notes[1].duration;
    assert!(stopped >= notes[2].start);
    assert_eq!(notes[2].duration, (stopped - notes[2].start).max(1));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    rt.key_up(key('d'));
    rt.frame(0.016);
    assert_eq!(take(&rt).notes, notes);
    click(&mut rt, "arrange-midi-keep");
    assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
    let first = rt.state.song.doc().clone();
    let clip = rt.state.selected().unwrap();
    assert_eq!((clip.start().get(), clip.end().get()), (0, 15_360));
    assert_eq!(Controller::midi_grid(clip)?.notes, notes);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);

    // No typing poll between Keep and Record: the old track snapshot is
    // still installed. The next genuine attack must survive its replacement.
    start(&mut rt);
    assert_eq!(take(&rt).target.start, 15_360);
    rt.repeat_key(key('g'));
    rt.key(key('k'));
    rt.frame(0.016);
    assert!(rt.state.performance_take.recording(), "{}", rt.state.notice);
    rt.key_up(key('g')); // delayed release from the previous pass
    rt.frame(0.016);
    assert_eq!(take(&rt).open.len(), 1);
    rt.key_up(key('k'));
    rt.frame(0.016);
    click(&mut rt, "arrange-midi-stop");
    let second = take(&rt).notes.clone();
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].key, 72);
    click(&mut rt, "arrange-midi-keep");
    assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
    let saved = rt.state.song.ctl.save_copy()?;
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&first, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    drop(rt);

    let reopened = Controller::open(saved, true)?;
    let lane = reopened.project().track(track).unwrap();
    assert!(live_midi(lane));
    let clips = lane.clips();
    assert_eq!(clips.len(), 2);
    assert_eq!(clips[1].start().get(), 15_360);
    assert_eq!(
        Controller::editable_midi_grid(lane, &clips[0])?.notes,
        notes
    );
    assert_eq!(
        Controller::editable_midi_grid(lane, &clips[1])?.notes,
        second
    );
    Ok(())
}

#[test]
fn retake_checks_playback_and_reuses_the_original_start_without_editing() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    start(&mut rt);
    rt.key(key('a'));
    rt.key_up(key('a'));
    rt.frame(0.016);
    click(&mut rt, "arrange-midi-stop");
    let notes = take(&rt).notes.clone();
    let target = take(&rt).target;
    rt.state.playing = true;
    click(&mut rt, "arrange-midi-retake");
    assert!(rt.state.notice.contains("Stop playback"));
    assert_eq!(take(&rt).notes, notes);
    rt.state.playing = false;
    rt.state.seek(3840);
    click(&mut rt, "arrange-midi-retake");
    let progress = rt.state.performance_take.progress().unwrap();
    assert!(progress.recording);
    assert_eq!(
        (progress.track, progress.start, progress.notes),
        (target.track, target.start, 0)
    );
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    rt.key(key('d'));
    rt.key_up(key('d'));
    rt.frame(0.016);
    click(&mut rt, "arrange-midi-stop");
    assert_eq!(take(&rt).notes.len(), 1);
    assert_eq!(take(&rt).notes[0].key, 64);
    click(&mut rt, "take-cancel");
    assert!(!rt.state.performance_take.active());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn pending_audio_import_finishes_before_direct_recording_can_start() -> Result<()> {
    let (dir, mut rt) = sounds()?;
    let lane = rt.state.track;
    let before = rt.state.song.doc().clone();
    let path = dir.path().join("New lane.wav");
    let mut wav = hound::WavWriter::create(
        &path,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..4800 {
        wav.write_sample(if i == 0 { 1200_i16 } else { 0 })?;
    }
    wav.finalize()?;
    rt.state
        .song
        .ctl
        .start_browser_import(&path, None, 0, None)?;
    click(&mut rt, "arrange-midi-take");
    assert!(!rt.state.performance_take.active());
    assert!(
        rt.state.notice.contains("audio import"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    let deadline = Instant::now() + Duration::from_secs(10);
    while rt.state.song.ctl.browser_import_active() {
        assert!(Instant::now() < deadline);
        rt.update(|s, tx| {
            crate::browser::poll(s, tx);
        });
        rt.frame(0.016);
    }
    assert_eq!(
        rt.state.song.doc().tracks().len(),
        before.tracks().len() + 1,
        "{}",
        rt.state.notice
    );
    rt.update(|s, _| s.select_track(lane));
    rt.frame(0.25);
    start(&mut rt);
    Ok(())
}

#[test]
fn history_cannot_invalidate_a_take_and_both_stop_routes_restore_review_focus() -> Result<()> {
    for via_space in [true, false] {
        let (_dir, mut rt) = sounds()?;
        let doc = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let rev = rt.state.song.ctl.document_revision();
        assert!(rt.state.song.ctl.undo_stack().can_undo());
        start(&mut rt);
        rt.key(key('a'));
        rt.frame(0.016);
        for recording in [true, false] {
            assert_eq!(rt.state.performance_take.recording(), recording);
            assert!(rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some("Undo")
                    && e.label
                        .as_deref()
                        .is_some_and(|label| label.contains("MIDI take"))
            }));
            for command in ['z', 'y'] {
                let event = KeyEvent {
                    key: Key::Command(command),
                    mods: rune::Mods::CMD
                        | if cfg!(target_os = "macos") {
                            rune::Mods::LOGO
                        } else {
                            rune::Mods::CTRL
                        },
                };
                rt.key(event.clone());
                rt.key_up(event);
                rt.frame(0.016);
                assert_eq!(rt.state.song.ctl.document_revision(), rev);
                assert_eq!(rt.state.performance_take.recording(), recording);
            }
            rt.state.undo();
            rt.state.redo();
            rt.state
                .run(|_| panic!("a document command escaped take protection"));
            assert_eq!(rt.state.song.ctl.document_revision(), rev);
            assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
            if recording {
                if via_space {
                    rt.key(key(' '));
                    rt.repeat_key(key(' '));
                    rt.key_up(key(' '));
                } else {
                    click(&mut rt, "stop");
                }
                rt.key_up(key('a'));
                rt.frame(0.25);
                rt.settle_all();
                assert_eq!(rt.presented_focus_key(), Some("arrange-midi-keep"));
                assert!(!rt.state.song.ctl.playback_pending_or_active());
            }
        }
        click(&mut rt, "arrange-midi-keep");
        assert!(!rt.state.performance_take.active(), "{}", rt.state.notice);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        rt.state.undo();
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn queued_play_blocks_record_continuation_and_keep() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.state.song.ctl.play()?;
    assert!(!rt.state.playing && rt.state.song.ctl.playback_pending_or_active());
    click(&mut rt, "arrange-midi-take");
    assert!(!rt.state.performance_take.active());
    assert!(rt.state.notice.contains("Stop playback"));
    stop_playback(&mut rt.state)?;
    // A stale displayed playing frame independently blocks a new take.
    rt.state.playing = true;
    click(&mut rt, "arrange-midi-take");
    assert!(!rt.state.performance_take.active());
    rt.state.playing = false;

    start(&mut rt);
    rt.key(key('a'));
    rt.frame(0.016);
    rt.state.song.ctl.play()?;
    assert!(!rt.state.playing);
    rt.key(key('d')); // the input path can observe Play before the next poll
    rt.frame(0.016);
    assert!(!take(&rt).recording && take(&rt).open.is_empty());
    assert!(rt.state.notice.contains("Playback interrupted"));
    let notes = take(&rt).notes.clone();
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0].key, 60);
    rt.key_up(key('a'));
    rt.key_up(key('d'));
    rt.frame(0.016);
    click(&mut rt, "arrange-midi-keep");
    assert!(rt.state.notice.contains("Stop playback"));
    assert!(rt.state.notice.contains("retry Keep"));
    assert_eq!(take(&rt).notes, notes);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    stop_playback(&mut rt.state)?;
    rt.state.seek(3840);
    click(&mut rt, "arrange-midi-keep");
    let clip = rt.state.selected().unwrap();
    assert_eq!(clip.start().get(), 0);
    assert_eq!(Controller::midi_grid(clip)?.notes, notes);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

fn stop_playback(s: &mut Studio) -> Result<()> {
    s.song.ctl.stop()?;
    let (stop, _) = s.song.ctl.requested_transport();
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let frame = s.song.ctl.telemetry();
        if frame.transport_revision == stop && !s.song.ctl.playback_pending_or_active() {
            return Ok(());
        }
        anyhow::ensure!(Instant::now() < deadline, "silent driver did not stop");
        std::thread::sleep(Duration::from_millis(4));
    }
}

#[test]
fn idle_poll_stops_held_take_on_play_before_telemetry() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    let before = rt.state.song.doc().clone();
    rt.key(key('d')); // pre-roll, while the matching voice is preparing
    rt.frame(0.016);
    assert!(typing::warming(&rt.state));
    start(&mut rt);
    assert!(typing::warming(&rt.state));
    rt.key_up(key('d'));
    rt.frame(0.016);
    assert!(take(&rt).notes.is_empty());
    rt.key(key('a'));
    rt.frame(0.016);
    rt.state.song.ctl.play()?;
    assert!(!rt.state.playing);
    rt.update(|s, tx| assert!(poll(s, tx)));
    assert!(!take(&rt).recording && take(&rt).open.is_empty());
    assert_eq!(take(&rt).notes.len(), 1);
    rt.key_up(key('a'));
    rt.frame(0.016);
    click(&mut rt, "take-cancel");
    assert!(!rt.state.performance_take.active());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn kept_take_supports_alternates_without_mutating_source() -> Result<()> {
    let (_dir, mut rt) = sounds()?;
    start(&mut rt);
    rt.key(key('a'));
    rt.key_up(key('a'));
    click(&mut rt, "arrange-midi-stop");
    click(&mut rt, "arrange-midi-keep");
    let original = rt.state.song.doc().clone();
    let lane = rt.state.track;
    let clip = &original.tracks()[lane].clips()[0];
    let ctl = &mut rt.state.song.ctl;
    let depth = ctl.undo_stack().undo_len();
    let mut alternate = ctl.preview_alternate_takes(clip)?;
    alternate.choose(TakeVariant::Octave)?;
    assert_eq!(alternate.notes(TakeVariant::Octave).unwrap()[0].key, 72);
    assert_eq!(Controller::midi_grid(clip)?.notes[0].key, 60);
    assert!(Arc::ptr_eq(&original, ctl.project()));
    assert_eq!(ctl.undo_stack().undo_len(), depth);
    ctl.apply_alternate_take(&alternate)?;
    assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
    let applied = &ctl.project().tracks()[lane].clips()[0];
    assert_eq!(Controller::midi_grid(applied)?.notes[0].key, 72);
    assert!(ctl.undo()?);
    assert!(Arc::ptr_eq(&original, ctl.project()));
    assert!(ctl.apply_alternate_take(&alternate).is_err());
    assert!(ctl.undo_stack().can_redo());
    Ok(())
}
