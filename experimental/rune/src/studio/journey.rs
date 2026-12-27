use super::*;
use rune::{Env, Runtime};
use std::{
    fs,
    time::{Duration, Instant},
};

#[path = "journey/beat.rs"]
mod beat;
#[cfg(feature = "workspace-experimental")]
#[path = "journey/compact.rs"]
pub(crate) mod compact;

struct CopyFolder(PathBuf);
impl Drop for CopyFolder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn await_audio(rt: &mut Runtime<Studio>, ready: impl Fn(&Studio) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !ready(&rt.state) {
        assert!(
            Instant::now() < deadline,
            "transport failed: {}",
            rt.state.notice
        );
        std::thread::sleep(Duration::from_millis(10));
        rt.frame(0.01);
    }
}

fn key(rt: &mut Runtime<Studio>, key: rune::Key, shift: bool) {
    let event = rune::KeyEvent {
        key,
        mods: rune::Mods {
            shift,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

/// File-menu actions moved into the menu bar: open the menu, then click the item.
fn file_menu(rt: &mut Runtime<Studio>, key: &str) {
    rt.click("menu-file");
    rt.click(key);
}

/// Workspace pages live in the View menu now.
fn view_menu(rt: &mut Runtime<Studio>, key: &str) {
    rt.click("menu-view");
    rt.click(key);
}

#[test]
fn one_stop_press_rewinds_with_or_without_a_menu() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&path, true)?),
        view,
        (1920., 1080.),
        Env::new(true, 1.),
    );
    rt.poll = Some(poll);
    rt.frame(0.);
    rt.settle_all();
    for menu in [false, true] {
        rt.click("play");
        await_audio(&mut rt, |s| s.playing && s.position > 0);
        let (x, y) = rt.find("stop").expect("stop button");
        if menu {
            rt.click("menu-file");
            rt.frame(0.016);
            assert!(rt.state.menus.is_open());
        }
        rt.pointer_down(x, y);
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(!rt.state.menus.is_open());
        await_audio(&mut rt, |s| !s.playing && s.position == 0);
    }
    Ok(())
}

struct TransportFixture {
    rt: Runtime<Studio>,
    // Drop the runtime before removing its project and relative media.
    cleanup: Option<CopyFolder>,
}

impl Drop for TransportFixture {
    fn drop(&mut self) {
        // Loop edits can queue a checkpoint behind a previous write. Harvest
        // both discovery and writes, bypassing the normal autosave delay.
        let s = &mut self.rt.state;
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut failure = None;
        loop {
            if let Err(e) = s.recovery.tick_result(&s.song.ctl) {
                failure = Some(e);
            }
            if s.recovery.next_wake().is_none() {
                break;
            }
            if Instant::now() >= deadline {
                // Never remove a directory still owned by a worker.
                std::mem::forget(self.cleanup.take());
                failure = Some(anyhow::anyhow!("transport recovery timed out"));
                break;
            }
            if let Err(e) = s.recovery.snapshot(&s.song.ctl) {
                failure = Some(e);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if let Some(e) = failure
            && !std::thread::panicking()
        {
            panic!("transport recovery: {e:#}");
        }
    }
}

fn transport_runtime() -> anyhow::Result<TransportFixture> {
    let demo = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    let root = std::env::temp_dir().join(format!("rune-transport-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&root)?;
    let cleanup = CopyFolder(root.clone());
    let source = root.join("Afterglow-Mix.rizz.json");
    fs::copy(demo.join("Afterglow-Mix.rizz.json"), &source)?;
    for wav in ["break.wav", "chords.wav", "glass.wav", "sub.wav"] {
        fs::copy(demo.join(wav), root.join(wav))?;
    }
    let path = Controller::open(&source, true)?.save_copy_to(root.join("Transport.rizz"))?;
    let rt = studio_input(
        rune::AppSpec::without_init("Studio", (1920., 1080.), view),
        Studio::new(Score::load(&path, true)?),
    )
    .headless_runtime((1920., 1080.), Env::new(true, 1.));
    let mut fixture = TransportFixture {
        rt,
        cleanup: Some(cleanup),
    };
    let rt = &mut fixture.rt;
    rt.state.paths.local = root.join("config");
    rt.poll = Some(poll);
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.state.null);
    if rt.state.song.doc().loop_enabled() {
        rt.click("menu-transport");
        rt.click("menu-loop");
        rt.frame(0.016);
    }
    Ok(fixture)
}

fn await_stopped(rt: &mut Runtime<Studio>, tick: i64) {
    await_audio(rt, |s| {
        !s.playing
            && s.pending == 0
            && s.position == tick
            && s.frame.as_ref().is_some_and(|f| {
                f.null_audio
                    && !f.device_lost
                    && !f.status.fault_reset
                    && !f.status.playing
                    && f.position_ticks == tick
            })
    });
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
}

fn repeat_then_repress(rt: &mut Runtime<Studio>, event: rune::KeyEvent, focus: Option<&str>) {
    // After audio has acknowledged Stop, freeze polling so even a transient
    // dispatch (including a rejected command) would leave Studio::run pending.
    rt.poll = None;
    for _ in 0..2 {
        if let Some(target) = focus {
            assert!(rt.state.menus.is_open());
            assert_eq!(rt.presented_focus_key(), Some(target));
        }
        rt.repeat_key(event.clone());
        rt.frame(0.016);
        assert_eq!(rt.state.pending, 0, "repeat dispatched {event:?}");
    }
    rt.key_up(event.clone());
    rt.frame(0.016);
    assert_eq!(rt.state.pending, 0, "release dispatched {event:?}");
    assert_eq!(rt.state.menus.is_open(), focus.is_some());
    if let Some(target) = focus {
        assert_eq!(rt.presented_focus_key(), Some(target));
    }
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    assert!(!rt.state.menus.is_open());
    assert!(rt.state.pending > 0);
    rt.poll = Some(poll);
    await_audio(rt, |s| {
        s.playing && s.stopped_seek.is_none() && s.position > 120
    });
}

#[test]
fn held_space_survives_shift_down_and_up_until_a_fresh_press() -> anyhow::Result<()> {
    use rune::{Key, KeyEvent, Mods, PhysicalInput};
    let mut fixture = transport_runtime()?;
    let rt = &mut fixture.rt;
    let space = |mods| KeyEvent {
        key: Key::Text(" ".into()),
        mods,
    };
    rt.key(space(Mods::NONE));
    await_audio(rt, |s| s.playing && s.position > 120 && s.pending == 0);
    rt.click("stop");
    await_stopped(rt, 0);
    rt.poll = None;
    for mods in [Mods::SHIFT, Mods::NONE] {
        rt.physical_input(PhysicalInput::Modifiers(mods));
        rt.frame(0.016);
        assert_eq!(rt.state.pending, 0, "modifier dispatched {mods:?}");
        rt.repeat_key(space(mods));
        rt.frame(0.016);
        assert_eq!(rt.state.pending, 0, "repeat dispatched {mods:?}");
        assert!(!rt.state.song.ctl.playback_pending_or_active());
    }
    repeat_then_repress(rt, space(Mods::NONE), None);
    rt.click("stop");
    await_stopped(rt, 0);
    Ok(())
}

#[test]
fn held_space_cannot_restart_after_header_stop_or_keyboard_stop_or_pause() -> anyhow::Result<()> {
    let mut fixture = transport_runtime()?;
    let rt = &mut fixture.rt;
    for mods in [rune::Mods::NONE, rune::Mods::SHIFT] {
        let event = rune::KeyEvent {
            key: rune::Key::Text(" ".into()),
            mods,
        };
        rt.key(event.clone());
        await_audio(rt, |s| s.playing && s.position > 120 && s.pending == 0);
        rt.repeat_key(event.clone());
        rt.frame(0.016);
        assert_eq!(rt.state.pending, 0, "repeat stopped playback");
        rt.click("stop");
        await_stopped(rt, 0);
        repeat_then_repress(rt, event.clone(), None);

        // Plain Space rewinds to play start; Shift+Space pauses at display time.
        rt.poll = None;
        let displayed = rt.state.position;
        rt.key(event.clone());
        rt.frame(0.016);
        let pause = mods.shift.then_some(displayed);
        assert_eq!(rt.state.stopped_seek, pause);
        rt.poll = Some(poll);
        await_stopped(rt, pause.unwrap_or(0));
        repeat_then_repress(rt, event, None);
        rt.click("stop");
        await_stopped(rt, 0);
    }
    Ok(())
}

fn focus_transport(rt: &mut Runtime<Studio>, target: &str) {
    // The setup click leaves the pointer over Loop. Reopening under it gives
    // hover the roving focus, so Down would step from Loop to Increase tempo.
    rt.pointer_move(-1., -1.);
    rt.frame(0.016);
    let open = rune::KeyEvent {
        key: rune::Key::Text("t".into()),
        mods: rune::Mods::ALT,
    };
    rt.key(open.clone());
    rt.key_up(open);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("menu-transport"));
    let down = rune::KeyEvent {
        key: rune::Key::Down,
        mods: rune::Mods::NONE,
    };
    rt.key(down.clone());
    rt.frame(0.016);
    // Navigation still repeats, including across the two playback actions.
    for row in ["menu-play-stop", "menu-play-pause", "menu-return"] {
        assert_eq!(rt.presented_focus_key(), Some(row));
        if row == target {
            break;
        }
        rt.repeat_key(down.clone());
        rt.frame(0.016);
    }
    rt.key_up(down);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(target));
}

#[test]
fn held_keys_cannot_restart_playback_through_the_transport_menu() -> anyhow::Result<()> {
    use rune::{Key, Mods};
    let mut fixture = transport_runtime()?;
    let rt = &mut fixture.rt;
    for (item, mnemonic) in [("menu-play-stop", "p"), ("menu-play-pause", "a")] {
        for (key, mods, focus) in [
            (Key::Enter, Mods::NONE, item),
            (Key::Text(" ".into()), Mods::NONE, item),
            (Key::Text(" ".into()), Mods::SHIFT, item),
            // Mnemonics must resolve by action, not by the focused row.
            (Key::Text(mnemonic.into()), Mods::NONE, "menu-return"),
        ] {
            let event = rune::KeyEvent { key, mods };
            if !matches!(&event.key, Key::Text(k) if k == " ") {
                focus_transport(rt, focus);
            }
            // Hold the original activation across header Stop and Alt+T.
            rt.key(event.clone());
            await_audio(rt, |s| s.playing && s.position > 120);
            rt.click("stop");
            await_stopped(rt, 0);
            focus_transport(rt, focus);
            repeat_then_repress(rt, event, Some(focus));
            rt.click("stop");
            await_stopped(rt, 0);
        }
    }
    // A different mnemonic still works even when a playback row has focus.
    focus_transport(rt, "menu-play-stop");
    let toggle_loop = rune::KeyEvent {
        key: Key::Text("l".into()),
        mods: Mods::NONE,
    };
    rt.repeat_key(toggle_loop.clone());
    rt.key_up(toggle_loop);
    rt.frame(0.016);
    assert!(!rt.state.menus.is_open());
    assert!(rt.state.song.doc().loop_enabled());
    Ok(())
}

#[test]
fn wheel_accumulates_without_rebuilding_and_preserves_the_tick_under_the_pointer()
-> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&path, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    let commits = rt.stats.commits;
    rt.wheel_event(rune::WheelEvent::new(0., -1.).at(730., 230.).precise(true));
    rt.frame(0.016);
    assert!(rt.state.scroll_remainder > 0. && rt.state.scroll_remainder < 1.);
    assert_eq!(
        rt.stats.commits, commits,
        "sub-row input must not rebuild the arrangement"
    );
    let tick_at_pointer = |s: &Studio| {
        let (left, ppt, _) = s.viewport.get();
        left + (730. - 192.) / ppt
    };
    let tick = tick_at_pointer(&rt.state);
    rt.wheel_event(
        rune::WheelEvent::new(0., 40.)
            .at(730., 230.)
            .mods(rune::Mods {
                ctrl: true,
                ..Default::default()
            }),
    );
    rt.frame(0.016);
    assert_eq!(rt.state.zoom, 2);
    assert!((tick_at_pointer(&rt.state) - tick).abs() < 0.01);
    rt.wheel_xy(730., 230., -100000., 0.);
    rt.frame(0.016);
    assert_eq!(rt.state.left, rt.state.song.end / 2.);
    let edge_commits = rt.stats.commits;
    rt.wheel_xy(730., 230., -100., 0.);
    rt.frame(0.016);
    assert_eq!(
        rt.stats.commits, edge_commits,
        "pan beyond end must be a no-op"
    );
    Ok(())
}

#[test]
fn overview_pans_without_moving_selection_or_playhead() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&path, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    assert!(rt.find("song-overview").is_none());
    let anchor = rt.state.anchor;
    rt.click("zoom-in");
    rt.update(|_, tx| tx.focus("song-overview", true));
    let (x, y) = rt.find("song-overview").unwrap();
    key(&mut rt, rune::Key::Home, false);
    assert_eq!(rt.state.left, 0.);
    key(&mut rt, rune::Key::Right, false);
    assert!(rt.state.left > 0.);
    key(&mut rt, rune::Key::End, false);
    assert_eq!(rt.state.left, rt.state.song.end / 2.);
    // The navigator's width follows the strip layout, so drag well past the
    // edge: clamping at the song start, not the pixel distance, decides.
    rt.pointer_down(x + 40., y);
    rt.pointer_move(x - 2000., y);
    rt.frame(0.016);
    assert_eq!(rt.state.left, 0.);
    rt.pointer_up(x - 2000., y);
    rt.frame(0.016);
    assert_eq!(rt.state.zoom, 2);
    assert_eq!(rt.state.anchor, anchor);
    assert_eq!(rt.state.position, 0);
    assert!(!rt.state.song.ctl.undo_stack().can_undo());
    Ok(())
}

#[test]
fn save_as_records_the_new_project_in_recents() -> anyhow::Result<()> {
    // QA journey C finding: Save As wrote a valid project but the new path
    // never entered recent-project memory, so the musician's own project was
    // invisible at the next launch.
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    // Not the system temp dir: recent-project memory deliberately excludes
    // temp-tree paths as test fixtures.
    let root = manifest
        .join("target")
        .join(format!("saveas-recents-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    fs::create_dir_all(&root)?;
    // Save-as targets must be siblings of the source (the relative-media
    // integrity constraint), so the session starts from a scratch copy with
    // the whole demo folder alongside — its media resolves relatively.
    let session = root.join("Session.rizz.json");
    fs::copy(&source, &session)?;
    for entry in fs::read_dir(source.parent().unwrap())? {
        let entry = entry?;
        let name = entry.file_name();
        let target = root.join(&name);
        if entry.file_type()?.is_file() && !target.exists() {
            fs::copy(entry.path(), target)?;
        }
    }
    let saved = root.join("My Own Mix.rizz");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&session, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(Some(saved.clone())).unwrap();
    rt.frame(0.016);
    assert!(
        saved.exists(),
        "save-as wrote the project: {}",
        rt.state.notice
    );
    assert!(
        rt.state
            .layout
            .recents
            .entries
            .iter()
            .any(|e| e.path == saved || e.path.ends_with("My Own Mix.rizz")),
        "the saved-as path must enter recent-project memory: {:?}",
        rt.state
            .layout
            .recents
            .entries
            .iter()
            .map(|e| &e.path)
            .collect::<Vec<_>>()
    );
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

/// Scratch copy of the demo project with its media alongside — save-as
/// targets must be siblings of the source for relative media resolution.
fn scratch_demo(name: &str) -> anyhow::Result<(PathBuf, PathBuf)> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let root = manifest
        .join("target")
        .join(format!("{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root)?;
    let session = root.join("Session.rizz.json");
    fs::copy(&source, &session)?;
    for entry in fs::read_dir(source.parent().unwrap())? {
        let entry = entry?;
        let target = root.join(entry.file_name());
        if entry.file_type()?.is_file() && !target.exists() {
            fs::copy(entry.path(), target)?;
        }
    }
    Ok((root, session))
}

#[test]
fn immediate_close_after_save_as_persists_recents() -> anyhow::Result<()> {
    // Linux's close-teardown risk: layout saves throttle to one per 1.5s, so
    // a musician who saves and immediately closes inside the window would
    // silently lose the recents update. The close path must flush regardless.
    let (root, session) = scratch_demo("close-flush")?;
    let saved = root.join("Rushed Mix.rizz");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&session, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    // Layout state is app-scoped: point it at scratch so the test never
    // touches the musician's real preferences.
    rt.state.paths.local = root.join("config");
    rt.frame(0.);
    // The prior routine flush: recents are clean on disk before the save.
    rt.state.layout.recents.record(&session);
    rt.state.layout.mark();
    rt.state.layout.save(&root.join("config"));
    assert!(
        root.join("config").join("layout.json").exists(),
        "the baseline flush landed"
    );
    // Save As well inside the throttle window, then close immediately.
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(Some(saved.clone())).unwrap();
    rt.frame(0.016);
    assert!(saved.exists(), "save-as wrote the project");
    let mut decision = None;
    rt.update(|s, tx| decision = Some(session::close_request(s, tx)));
    assert!(
        matches!(decision, Some(rune::CloseResponse::Close)),
        "a clean session closes immediately: {decision:?}"
    );
    // The teardown flush must have persisted the new recents entry even
    // though the baseline flush happened moments earlier.
    let on_disk = fs::read_to_string(root.join("config").join("layout.json"))?;
    assert!(
        on_disk.contains("Rushed Mix.rizz"),
        "the immediate close persisted the save-as recents entry: {on_disk}"
    );
    // Quit is the same last-chance path.
    let dirty_again = {
        rt.state.layout.recents.record(&root.join("Second.rizz"));
        rt.state.layout.mark();
        rt.state.layout.save(&root.join("config"));
        rt.state.layout.recents.record(&root.join("Third.rizz"));
        rt.state.layout.mark();
        rt.update(|s, tx| {
            let _ = session::quit_request(s, tx);
        });
        fs::read_to_string(root.join("config").join("layout.json"))?
    };
    assert!(
        dirty_again.contains("Third.rizz"),
        "the immediate quit persisted the final recents entry: {dirty_again}"
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn cancelled_save_as_preserves_recents() -> anyhow::Result<()> {
    // The coordinator's constraint: cancel mutates nothing — no file, no
    // recents entry, no adopted target.
    let (root, session) = scratch_demo("cancel-save-as")?;
    let mut rt = Runtime::new(
        Studio::new(Score::load(&session, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let before: Vec<PathBuf> = rt
        .state
        .layout
        .recents
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(None).unwrap();
    rt.frame(0.016);
    let after: Vec<PathBuf> = rt
        .state
        .layout
        .recents
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(before, after, "cancelling save-as never touches recents");
    assert!(
        rt.state.target.is_none(),
        "cancelling never adopts a save target"
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn failed_save_as_preserves_recents() -> anyhow::Result<()> {
    // Failure mutates nothing either: a target that cannot be written must
    // not enter recents memory — only successful saves are remembered.
    let (root, session) = scratch_demo("failed-save-as")?;
    let mut rt = Runtime::new(
        Studio::new(Score::load(&session, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    let before: Vec<PathBuf> = rt
        .state
        .layout
        .recents
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    // A path inside a file can never be written, on any platform: the save
    // dialog may append .rizz but the parent stays unwritable either way.
    let impossible = session.join("impossible.rizz");
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(Some(impossible.clone())).unwrap();
    rt.frame(0.016);
    rt.frame(0.032);
    let after: Vec<PathBuf> = rt
        .state
        .layout
        .recents
        .entries
        .iter()
        .map(|e| e.path.clone())
        .collect();
    assert_eq!(
        before, after,
        "a failed save-as never enters recents: {}",
        rt.state.notice
    );
    let _ = fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn new_import_save_and_reopen_through_rune_dialogs() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let folder = std::env::temp_dir().join(format!("rune-ingest-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&folder)?;
    let _cleanup = CopyFolder(folder.clone());
    let song = folder.join("Studio test.rizz");
    let saved = folder.join("Studio mix.rizz");
    let wav = folder.join("beat.wav");
    fs::copy(path.with_file_name("break.wav"), &wav)?;
    let mut rt = Runtime::new(
        Studio::new(Score::load(&path, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    file_menu(&mut rt, "new-project");
    rt.resolve_file_dialog(Some(song.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(rt.state.song.clips, 0, "{}", rt.state.notice);
    let original = fs::read(&song)?;
    file_menu(&mut rt, "import");
    #[cfg(target_os = "linux")]
    {
        // Linux offers a portal-independent path first. Exercise its real
        // System… button before answering the native chooser.
        rt.frame(0.016);
        assert!(rt.find("import-path").is_some(), "{}", rt.state.notice);
        rt.click("import-native");
        rt.poll = Some(poll);
    }
    rt.resolve_file_dialog(Some(wav)).unwrap();
    rt.frame(0.016);
    #[cfg(target_os = "linux")]
    {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while rt.state.song.ctl.browser_import_active() {
            anyhow::ensure!(
                std::time::Instant::now() < deadline,
                "import timed out: {}",
                rt.state.notice
            );
            std::thread::sleep(std::time::Duration::from_millis(2));
            rt.frame(0.016);
        }
        rt.frame(0.016);
        assert!(rt.find("import-audio").is_none(), "{}", rt.state.notice);
    }
    assert_eq!(rt.state.song.clips, 1, "{}", rt.state.notice);
    assert_eq!(rt.state.song.peaks.len(), 1);
    let imported = rt.state.selected().expect("import selects the new clip");
    let (clip_id, media_id) = (imported.id(), imported.media());
    assert!(rt.state.song.peaks.contains_key(&media_id));
    rt.click("Undo");
    assert_eq!(rt.state.song.clips, 0);
    rt.click("Redo");
    assert_eq!(rt.state.song.clips, 1);
    assert_eq!(rt.state.song.doc().tracks()[0].clips()[0].id(), clip_id);
    file_menu(&mut rt, "open-project");
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    rt.frame(0.016);
    rt.click("cancel-discard");
    assert_eq!(rt.state.song.clips, 1);
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(Some(saved.clone())).unwrap();
    rt.frame(0.016);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );
    // A failed Open leaves the saved session on screen with identical clips.
    // Prove replacement as well as the persisted clip/media association.
    let session = rt.state.session_id;
    file_menu(&mut rt, "open-project");
    rt.resolve_file_dialog(Some(saved.clone())).unwrap();
    rt.frame(0.016);
    assert_ne!(rt.state.session_id, session, "{}", rt.state.notice);
    assert_eq!(
        rt.state.song.ctl.source().canonicalize()?,
        saved.canonicalize()?
    );
    assert_eq!(rt.state.song.clips, 1);
    let reopened = &rt.state.song.doc().tracks()[0].clips()[0];
    assert_eq!((reopened.id(), reopened.media()), (clip_id, media_id));
    assert_eq!(rt.state.song.doc().tracks()[0].clips()[0].name(), "beat");
    rt.poll = Some(poll);
    view_menu(&mut rt, "edit");
    rt.click("right");
    assert_eq!(
        rt.state.selected().unwrap().start().get(),
        rizz_core::PPQ / 4,
        "{}",
        rt.state.notice
    );
    rt.click("copy");
    rt.click("track-add");
    rt.click("paste");
    assert_eq!(rt.state.track, 1);
    assert_eq!(rt.state.song.clips, 2, "{}", rt.state.notice);
    rt.click("loop-1");
    assert!(rt.state.song.doc().loop_enabled());
    rt.click("tempo-up");
    assert_eq!(rt.state.song.doc().tempo().get(), 121.);
    let channel = rt.state.song.doc().tracks()[1].id();
    view_menu(&mut rt, "mixer");
    rt.click(&format!("mix-mute-{channel}"));
    assert!(rt.state.song.doc().tracks()[1].mute());
    view_menu(&mut rt, "devices");
    rt.click("fx-add-filter");
    assert_eq!(rt.state.song.doc().tracks()[1].devices().len(), 1);
    file_menu(&mut rt, "export");
    rt.click("depth-1");
    rt.click("range-loop");
    rt.click("render");
    let output = folder.join("Loop take.wav");
    rt.resolve_file_dialog(Some(output.clone())).unwrap();
    rt.frame(0.016);
    await_audio(&mut rt, |s| !s.output.busy());
    let bytes = fs::read(output)?;
    assert_eq!(&bytes[..4], b"RIFF");
    assert_eq!(&bytes[34..36], &24u16.to_le_bytes());
    assert!(bytes[100..].iter().any(|b| *b > 2 && *b < 253));
    let final_copy = folder.join("Final mix.rizz");
    file_menu(&mut rt, "save-as");
    rt.resolve_file_dialog(Some(final_copy.clone())).unwrap();
    rt.frame(0.016);
    let reopened = Score::load(&final_copy, true)?;
    assert_eq!(reopened.clips, 2);
    assert_eq!(reopened.doc().tracks()[1].devices().len(), 1);
    assert!(reopened.doc().tracks()[1].mute());
    assert_eq!(reopened.doc().tempo().get(), 121.);
    assert_eq!(fs::read(song)?, original);
    Ok(())
}

#[test]
fn drag_to_another_lane_can_be_cancelled_then_committed_as_one_edit() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let score = Score::load(&path, true)?;
    let clip = score.doc().tracks()[2].clips()[0].id();
    let mut rt = Runtime::new(Studio::new(score), view, (1280., 720.), Env::new(true, 1.));
    rt.frame(0.);
    rt.settle_all();
    let (x, y) = rt.find(&format!("clip-{clip}")).unwrap();
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40., y + 39.);
    rt.frame(0.016);
    assert!(rt.state.edit.ghost.is_some());
    rt.cancel_pointer();
    rt.frame(0.016);
    assert!(rt.state.edit.ghost.is_none());
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    rt.pointer_down(x, y);
    rt.pointer_move(x + 40., y + 39.);
    rt.pointer_up(x + 40., y + 39.);
    rt.frame(0.016);
    assert_eq!(rt.state.track, 3, "{}", rt.state.notice);
    assert_eq!(rt.state.selected().unwrap().id(), clip);
    assert!(rt.state.selected().unwrap().start().get() > 0);
    rt.click("Undo");
    assert!(rt.state.song.doc().tracks()[2].clip(clip).is_some());
    assert_eq!(rt.state.selected().unwrap().id(), clip);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    Ok(())
}

#[test]
fn showcase_mix_roundtrips_keep_sources_and_clip_recipes() -> anyhow::Result<()> {
    for example in [
        "afterglow/Afterglow-Mix.rizz.json",
        "showcase/gravity/Gravity.rizz.json",
        "showcase/neon-cathedral/Neon Cathedral.rizz.json",
        "showcase/paper-lanterns/Paper Lanterns.rizz.json",
    ] {
        let original = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples")
            .join(example);
        let dir =
            std::env::temp_dir().join(format!("rune-project-test-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&dir)?;
        let _cleanup = CopyFolder(dir.clone());
        for entry in fs::read_dir(original.parent().unwrap())? {
            let entry = entry?;
            if entry.path().is_file() {
                fs::copy(entry.path(), dir.join(entry.file_name()))?;
            }
        }
        let source = dir.join(original.file_name().unwrap());
        let before = fs::read(&source)?;
        let score = Score::load(&source, true)?;
        let id = score.doc().tracks()[0].id();
        let mute = !score.doc().tracks()[0].mute();
        let mut rt = Runtime::new(Studio::new(score), view, (1280., 720.), Env::new(true, 1.));
        rt.frame(0.);
        view_menu(&mut rt, "mixer");
        rt.click(&format!("mix-mute-{id}"));
        assert_eq!(
            rt.state.song.doc().tracks()[0].mute(),
            mute,
            "{example}: {}",
            rt.state.notice
        );
        rt.click("Undo");
        assert!(!rt.state.song.ctl.undo_stack().is_dirty());
        rt.click("Redo");
        let saved = dir.join("Mix.rizz");
        file_menu(&mut rt, "save-as");
        rt.resolve_file_dialog(Some(saved.clone())).unwrap();
        rt.frame(0.016);
        assert!(saved.is_file(), "{example}: {}", rt.state.notice);
        let reopened = Score::load(&saved, true)?;
        assert_eq!(reopened.doc().tracks()[0].mute(), mute);
        assert_eq!(reopened.clips, rt.state.song.clips);
        for (a, b) in rt
            .state
            .song
            .doc()
            .tracks()
            .iter()
            .zip(reopened.doc().tracks())
        {
            assert_eq!(a.id(), b.id());
            assert_eq!(a.clips(), b.clips(), "{example}: {}", a.name());
        }
        assert_eq!(before, fs::read(source)?);
    }
    Ok(())
}

#[test]
fn stale_file_chooser_cannot_replace_a_newer_session() -> anyhow::Result<()> {
    let source = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&source, true)?),
        view,
        (1100., 620.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    file_menu(&mut rt, "save-as");
    // Even reopening the very same file has to invalidate the dialog token.
    rt.state = Studio::new(Score::load(&source, true)?);
    let id = rt.state.session_id;
    let file = source.with_file_name(format!("Stale-{}.rizz", rizz_core::ProjectId::new()));
    // The contract is that resolving the stale dialog changes nothing:
    // compare against the session's own source captured beforehand rather
    // than a recomputed canonical path — platforms diverge on whether
    // `..` components are normalized, and verbatim retention is intended.
    let before = rt.state.song.ctl.source().to_path_buf();
    rt.resolve_file_dialog(Some(file.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(id, rt.state.session_id);
    assert_eq!(rt.state.song.ctl.source(), before);
    assert!(!file.exists());
    Ok(())
}

#[test]
fn grouped_edits_travel_through_one_undo_step() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/night-market/Night Market.rizz.json");
    let mut s = Studio::new(Score::load(&path, true)?);
    let count = s.song.clips;
    s.apply_action("select-all");
    assert_eq!(s.edit.group.len(), count);
    s.apply_action("duplicate");
    assert_eq!(s.song.clips, 2 * count, "{}", s.notice);
    s.run(|c| c.undo().map(drop));
    assert_eq!(s.song.clips, count);
    assert!(!s.song.ctl.undo_stack().is_dirty());
    s.apply_action("select-all");
    s.apply_action("cut");
    assert_eq!(s.song.clips, 0, "{}", s.notice);
    s.apply_action("paste");
    assert_eq!(s.song.clips, count, "{}", s.notice);
    assert_eq!(s.song.doc().tracks()[s.track].clips().len(), count);
    Ok(())
}

#[test]
fn night_market_from_click_to_reopen() -> anyhow::Result<()> {
    let original = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/night-market");
    let temp = std::env::temp_dir().join(format!("rune-studio-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&temp)?;
    let _cleanup = CopyFolder(temp.clone());
    for entry in fs::read_dir(original)? {
        let entry = entry?;
        if entry.path().is_file() {
            fs::copy(entry.path(), temp.join(entry.file_name()))?;
        }
    }
    let source = temp.join("Night Market.rizz.json");
    let baseline = fs::read(&source)?;
    let score = Score::load(&source, true)?;
    let glass = score.doc().tracks()[2].clips()[0].id();
    let mut rt = Runtime::new(Studio::new(score), view, (1280., 720.), Env::new(true, 1.));
    rt.poll = Some(poll);
    rt.frame(0.);
    use rune::Key;
    key(&mut rt, Key::Down, false);
    assert_eq!(rt.state.track, 1);
    let selected = &rt.state.song.doc().tracks()[1].clips()[rt.state.clip];
    assert_eq!(selected.name(), "Arcade");
    assert_eq!(selected.start().get(), 15360);
    for _ in 0..7 {
        key(&mut rt, Key::Down, false);
    }
    assert_eq!(rt.state.track, 8);
    for _ in 0..7 {
        key(&mut rt, Key::Up, false);
    }
    assert_eq!(rt.state.anchor, 15360);
    key(&mut rt, Key::Enter, false);
    await_audio(&mut rt, |s| s.position == 15360);
    rt.click(&format!("clip-{glass}"));
    assert_eq!((rt.state.track, rt.state.clip), (2, 0));
    key(&mut rt, Key::Enter, false);
    await_audio(&mut rt, |s| s.position == 0);
    rt.click("bar-4");
    await_audio(&mut rt, |s| s.position == 15360);
    rt.click("play");
    await_audio(&mut rt, |s| s.playing && s.position > 15360);
    rt.click("play");
    await_audio(&mut rt, |s| !s.playing && s.position > 15360);
    rt.click("play");
    await_audio(&mut rt, |s| s.playing);
    rt.click("stop");
    await_audio(&mut rt, |s| !s.playing && s.position == 0);
    rt.click("gain-0");
    assert_eq!(
        rt.state.song.doc().tracks()[2].clips()[0].gain_db().get(),
        -3.
    );
    rt.click("volume-1");
    assert_eq!(rt.state.song.doc().tracks()[2].volume_db().get(), -9.);
    rt.click("Undo");
    assert_eq!(rt.state.song.doc().tracks()[2].volume_db().get(), -10.);
    rt.click("Redo");
    rt.update(|_, tx| tx.focus("volume", true));
    key(&mut rt, Key::Up, true);
    assert_eq!(rt.state.song.doc().tracks()[2].volume_db().get(), -8.9);
    key(&mut rt, Key::Down, true);
    key(&mut rt, Key::Escape, false);
    key(&mut rt, Key::Down, false);
    assert_eq!(rt.state.track, 3);
    file_menu(&mut rt, "save-copy");
    // Select the actual save-copy output by name. Any local autosave
    // checkpoints (`*.rune_*.rizz`) sitting in the example directory get
    // copied into the temp dir with everything else, and directory order is
    // unspecified — a plain `.rizz` extension match can reopen one of those
    // stale pre-edit snapshots instead of the copy just written.
    let copies: Vec<_> = fs::read_dir(&temp)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "rizz"))
        .filter(|p| {
            p.file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with("Rune Copy "))
        })
        .collect();
    assert_eq!(copies.len(), 1, "expected exactly one save-copy output");
    let copy = &copies[0];
    drop(rt);
    let reopened = Score::load(copy, true)?;
    assert_eq!(reopened.doc().tracks()[2].volume_db().get(), -9.);
    assert_eq!(reopened.doc().tracks()[2].clips()[0].gain_db().get(), -3.);
    assert_eq!(baseline, fs::read(source)?);
    Ok(())
}

/// Journey B — the returning-user round trip: open a project through File →
/// Open Recent, edit, Ctrl+S saves in place (backup sibling written), close,
/// reopen, changes confirmed. This is the workflow the owner personally hit.
#[test]
fn open_recent_edit_ctrls_reopen_roundtrip() -> anyhow::Result<()> {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("journey-b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root)?;
    let target = root.join("My Song.rizz");
    // Seed a real project on disk first.
    {
        // Controller::create writes the project to disk at creation time.
        let _ctl = Controller::create(&target)?;
    }

    let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = manifest.join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let mut studio = Studio::new(Score::load(&source, true)?);
    studio.layout.recents.record(&target);
    let mut rt = Runtime::new(studio, view, (1280., 720.), Env::new(true, 1.));
    rt.frame(0.);

    // Open through the actual File → Open Recent menu path.
    rt.click("menu-file");
    rt.frame(0.016);
    assert!(rt.find("open-recent-0").is_some(), "recents in File menu");
    rt.click("open-recent-0");
    rt.frame(0.016);
    rt.frame(0.1);
    assert!(
        rt.state.song.ctl.source().ends_with("My Song.rizz"),
        "menu open switches sessions: {:?}",
        rt.state.song.ctl.source()
    );

    // Edit, then Ctrl+S — the keystroke a musician actually presses.
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state
        .run(|c| c.rename_track(track, "Lead vocal").map(drop));
    rt.frame(0.016);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    let before = std::fs::read(&target)?;
    // File → Save — the same `save_current` entry Ctrl+S dispatches to. The
    // key-chord dispatch itself is covered by desktop/VM verification (the
    // owner exercised it on rc2); what this journey proves is the round-trip
    // semantics: in-place save, backup sibling, reopen persistence.
    file_menu(&mut rt, "menu-save");
    crate::session::settle_save(&mut rt);
    rt.frame(0.1);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "saving clears the dirty state in place — no dialog, no duplicate"
    );
    let after = std::fs::read(&target)?;
    assert_ne!(before, after, "the same file was updated in place");
    // The automatic backup sibling exists beside the project.
    let backups: Vec<_> = std::fs::read_dir(&root)?
        .filter_map(Result::ok)
        .filter(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
        .collect();
    assert!(!backups.is_empty(), "timestamped backup sibling written");

    // Reopen and confirm the edit persisted.
    let reopened = Controller::open_preserving(&target, true)?;
    assert_eq!(reopened.project().tracks()[0].name(), "Lead vocal");
    let _ = std::fs::remove_dir_all(root);
    Ok(())
}

#[test]
fn track_move_undo_below_fold_reveals_the_selected_header() -> anyhow::Result<()> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");
    let mut rt = Runtime::new(
        Studio::new(Score::load(&path, true)?),
        view,
        (1280., 720.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    view_menu(&mut rt, "edit");
    let visible = rt.state.visible_rows.get();
    assert!(visible >= 2, "the test needs at least two visible rows");
    // Add tracks until a fold exists well below the visible window.
    while rt.state.song.doc().tracks().len() < visible + 3 {
        rt.click("track-add");
    }
    // Select the first track and move it below the fold, one step at a time.
    rt.update(|s, _| s.select_track(0));
    rt.frame(0.016);
    let len = rt.state.song.doc().tracks().len();
    for _ in 0..len - 1 {
        rt.click("track-down");
    }
    assert_eq!(
        rt.state.track,
        len - 1,
        "the selection follows the moved track"
    );
    let visible_now = rt.state.visible_rows.get();
    assert!(
        rt.state.first <= rt.state.track && rt.state.track < rt.state.first + visible_now,
        "the move path itself reveals the selection"
    );
    assert!(
        rt.state.first > 0,
        "the fold must travel during the move phase for this test to mean anything"
    );
    // Undo every move: the track returns to the top lane and the selection
    // follows it by identity. The header must stay aligned with the inspector
    // — the fold follows the selection back above the fold.
    for _ in 0..len - 1 {
        rt.click("Undo");
    }
    assert_eq!(
        rt.state.track, 0,
        "undo returns the selection to the top lane"
    );
    assert_eq!(
        rt.state.song.doc().tracks().len(),
        len,
        "only the moves were undone, never the adds"
    );
    let visible_after = rt.state.visible_rows.get();
    assert!(
        rt.state.first <= rt.state.track && rt.state.track < rt.state.first + visible_after,
        "selected header must stay visible after undo: first={} track={} visible={}",
        rt.state.first,
        rt.state.track,
        visible_after
    );
    // Redo one move: the selection travels down again and the fold follows.
    rt.click("Redo");
    assert_eq!(rt.state.track, 1);
    let visible_redo = rt.state.visible_rows.get();
    assert!(
        rt.state.first <= rt.state.track && rt.state.track < rt.state.first + visible_redo,
        "redo keeps the selection visible"
    );
    Ok(())
}
