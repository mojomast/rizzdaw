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
