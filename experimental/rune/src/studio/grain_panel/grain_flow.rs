//! One mounted Studio session, including both sides of the print/import handoff.
use super::{Performance, Recipe, Span, crop_bounds, ready, write_fixture_audio};
use crate::{Page, Studio, browser, grain_panel, workspace};
use anyhow::{Context, Result, ensure};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime, Tx};
use std::{
    env,
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
    time::{Duration, Instant},
};

#[test]
fn mounted_arrangement_grain_print_save_reopen() -> Result<()> {
    // Studio constructs the browser before paths.local can be replaced, and
    // Open constructs Studio again and flushes recents. Isolate both builds.
    const ROOT: &str = "RIZZ_TEST_GRAIN_FLOW_ROOT";
    let Some(root) = env::var_os(ROOT) else {
        let dir = rizzdaw_cli::Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(env::current_exe()?)
            .current_dir(&root)
            .args(["--exact", "--nocapture"])
            .arg(format!(
                "{module}::mounted_arrangement_grain_print_save_reopen"
            ))
            .env("RIZZ_AUDIO", "0")
            .envs(
                [
                    ROOT,
                    "HOME",
                    "USERPROFILE",
                    "LOCALAPPDATA",
                    "APPDATA",
                    "XDG_DATA_HOME",
                    "XDG_CONFIG_HOME",
                    "TMPDIR",
                    "TEMP",
                    "TMP",
                ]
                .map(|key| (key, &root)),
            )
            .status()?;
        ensure!(
            status.success() && root.join("passed").is_file(),
            "grain flow child: {status}"
        );
        return Ok(());
    };
    let root = PathBuf::from(root);
    ensure!(env::current_dir()? == root && env::temp_dir() == root);
    ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    journey(&root)?;
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
}

// Service only the requested worker. In particular, never consume the browser
// result in the frame that publishes the WAV, even if decoding is very fast.
fn drain(
    rt: &mut Runtime<Studio>,
    stage: &str,
    pending: fn(&Studio) -> bool,
    service: fn(&mut Studio, &mut Tx) -> bool,
) {
    assert!(
        pending(&rt.state),
        "{stage} never started: {}",
        rt.state.notice
    );
    let until = Instant::now() + Duration::from_secs(20);
    while pending(&rt.state) {
        assert!(Instant::now() < until, "{stage}: {}", rt.state.notice);
        rt.update(|s, tx| {
            service(s, tx);
        });
        rt.frame(0.016);
        if pending(&rt.state) {
            std::thread::sleep(Duration::from_millis(4));
        }
    }
    settle(rt);
    eprintln!(
        "{stage} finished: focus={:?}, {}",
        rt.presented_focus_key(),
        rt.state.notice
    );
}

#[derive(Debug)]
enum Action<'a> {
    Click(&'a str),
    Press(Key),
    Paste(&'a str),
}

fn journey(root: &Path) -> Result<()> {
    use Action::*;
    let path = crate::Controller::create(&root.join("Song.rizz"))?;
    let wav = root.join("Source.wav");
    write_fixture_audio(&wav, |i| [if i < 24_000 { 0 } else { 8192 }])?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.null_explicit = true;
    s.ui_zoom = 1.;
    let size = (1920., 1080.);
    let spec = AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    settle(&mut rt);
    assert!(rt.state.null && rt.state.target.is_some());
    assert!(rt.state.page == Page::Arrange && rt.state.song.clips == 0);
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));

    // One click, keystroke/chord or paste per action. Inject the two native
    // file choices separately; all control focus and selection come from UI.
    let mut actions = 0;
    let mut act = |rt: &mut Runtime<Studio>, action: Action<'_>| {
        actions += 1;
        eprintln!("{actions}: {action:?} from {:?}", rt.presented_focus_key());
        match action {
            Click(key) => {
                rt.click(key);
            }
            Press(key) => {
                let event = KeyEvent::from(key);
                rt.key(event.clone());
                rt.key_up(event);
            }
            Paste(text) => {
                rt.paste(text);
            }
        }
        settle(rt);
    };
    act(&mut rt, Press(Key::Command('i')));
    #[cfg(target_os = "linux")]
    act(&mut rt, Click("import-native"));
    rt.resolve_file_dialog(Some(wav)).unwrap();
    #[cfg(target_os = "linux")]
    drain(
        &mut rt,
        "source import",
        |s| s.song.ctl.browser_import_active(),
        browser::poll,
    );
    settle(&mut rt);
    assert!(rt.state.page == Page::Arrange && rt.state.song.clips == 1);
    let source = rt
        .state
        .selected()
        .context("Import did not select audio")?
        .id();
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    act(&mut rt, Click(&format!("clip-{source}")));
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    act(&mut rt, Click("arrange-add-track"));
    act(&mut rt, Click("menu-grains"));
    assert!(workspace::mounted(&rt.state, workspace::Panel::Grains));
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-grains"));
    assert!(rt.state.grain_panel.capture.is_none());
    act(&mut rt, Click("grain-selected-clip"));
    drain(
        &mut rt,
        "load selected",
        |s| s.grain_panel.loader.waiting(),
        grain_panel::sync,
    );
    let full = Span {
        start: 0,
        end: 48_000,
    };
    assert_eq!(crop_bounds(&rt.state), (full, full));
    act(&mut rt, Click("grain-value-start"));
    assert_eq!(rt.presented_focus_key(), Some("grain-entry-start"));
    act(&mut rt, Paste("24000"));
    assert_eq!(crop_bounds(&rt.state).1, full);
    act(&mut rt, Press(Key::Enter));
    act(&mut rt, Click("grain-preset-vocal"));
    assert_eq!(
        crop_bounds(&rt.state).1,
        Span {
            start: 24_000,
            ..full
        }
    );
    let capture = rt.state.grain_panel.capture.as_ref().unwrap();
    assert_eq!(
        (capture.preview.position, capture.preview.spray),
        (0.45, 0.12)
    );
    assert!(rt.state.grain_preview_edited() && !ready(&rt.state));
    act(&mut rt, Click("grain-prepare"));
    drain(
        &mut rt,
        "prepare",
        |s| s.grain_panel.instrument.busy(),
        grain_panel::sync,
    );
    assert!(ready(&rt.state), "{}", rt.state.notice);
    for pitch in [60, 67] {
        act(&mut rt, Click(&format!("grain-note-{pitch}")));
        assert_eq!(
            rt.state.grain_panel.instrument.gate.map(|g| g.0),
            Some(pitch)
        );
    }
    // Taps audition on the null monitor. Author a distinct offline phrase.
    assert!(rt.state.grain_panel.instrument.phrase.text.is_empty());
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("grain-print") && e.disabled)
    );
    const PHRASE: &str = "64:96 - 69";
    act(&mut rt, Click("grain-phrase"));
    assert_eq!(rt.presented_focus_key(), Some("grain-phrase"));
    act(&mut rt, Paste(PHRASE));
    assert_eq!(rt.state.grain_panel.instrument.phrase.text, PHRASE);
    assert!(!rt.state.playing && Arc::ptr_eq(&before, rt.state.song.doc()));
    let tick = rt.state.position;
    act(&mut rt, Click("grain-print"));
    assert!(rt.state.grain_panel.instrument.printing());
    drain(
        &mut rt,
        "print",
        |s| s.grain_panel.instrument.busy(),
        grain_panel::sync,
    );
    assert!(
        rt.state.song.ctl.grain_import_active(),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    drain(
        &mut rt,
        "print import",
        |s| s.song.ctl.browser_import_active(),
        browser::poll,
    );
    assert!(!grain_panel::print_pending(&rt.state));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let printed = rt.state.song.doc().clone();
    assert_eq!(printed.tracks().len(), before.tracks().len() + 1);
    let track = printed.tracks()[rt.state.track].id();
    assert!(before.track(track).is_none());
    let clip = rt.state.selected().context("Missing selected print")?;
    let (take, media) = (clip.id(), clip.media());
    assert_ne!(take, source);
    assert_eq!(clip.start().get(), tick);
    let pcm = rt
        .state
        .song
        .ctl
        .native_audio(media)
        .context("Offline print")?;
    assert!(pcm.channel(0).iter().any(|v| v.abs() > 0.001));

    // Granular is docked on Arrange. Return focus to the actual new clip,
    // then use Arrangement's Tab binding to close the lower editor.
    assert!(workspace::mounted(&rt.state, workspace::Panel::Grains));
    act(&mut rt, Click(&format!("clip-{take}")));
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    act(&mut rt, Press(Key::Tab));
    assert!(!workspace::active(&rt.state) && rt.find("grain-panel").is_none());
    assert_eq!(rt.state.selected().unwrap().id(), take);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    act(&mut rt, Press(Key::Command('s')));
    assert!(rt.state.saving.is_some(), "{}", rt.state.notice);
    crate::session::settle_save(&mut rt);
    settle(&mut rt);
    assert!(
        !rt.state.song.ctl.undo_stack().is_dirty(),
        "{}",
        rt.state.notice
    );
    let session = rt.state.session_id;
    act(&mut rt, Press(Key::Command('o')));
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    settle(&mut rt);
    assert_ne!(rt.state.session_id, session, "{}", rt.state.notice);
    assert!(rt.state.null && rt.state.null_explicit && rt.poll.is_none());
    assert_eq!(rt.state.song.ctl.source(), path);
    assert!(rt.state.page == Page::Arrange && rt.state.song.clips == 2);
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    for id in [source, take] {
        assert!(
            rt.find(&format!("clip-{id}")).is_some(),
            "Missing {id} in Arrangement"
        );
    }
    let doc = rt.state.song.doc();
    let clip = doc
        .track(track)
        .and_then(|t| t.clip(take))
        .context("Missing reopened take")?;
    assert_eq!((clip.media(), clip.start().get()), (media, tick));
    let recipe = Recipe::recall(doc, clip)?;
    assert_eq!(recipe.source_clip, source);
    assert_eq!(recipe.bounds, 0..48_000);
    assert_eq!(recipe.source.region(), 24_000..48_000);
    assert_eq!((recipe.position, recipe.spray), (0.45, 0.12));
    assert_eq!((recipe.size_ms, recipe.density), (110., 18.));
    assert!(matches!(recipe.performance, Performance::Phrase(text) if text == PHRASE));
    let saved = rt
        .state
        .song
        .ctl
        .native_audio(media)
        .context("Offline reopened print")?;
    assert!(
        saved.channels() == pcm.channels(),
        "Saved print PCM changed"
    );
    assert_eq!(actions, 19 + i32::from(cfg!(target_os = "linux")));
    eprintln!(
        "{actions} mounted actions, two injected file choices; null output, no listening check"
    );
    Ok(())
}
