use super::*;
use rizzdaw_cli::Staging;
use rune::{Cx, Env, Runtime, accesskit};
use std::sync::Arc;

#[path = "../discovery_tests.rs"]
mod first_bass;

fn studio(dir: &Staging) -> anyhow::Result<Studio> {
    let path = crate::Controller::create(&dir.path().join("Discovery.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.paths.local = dir.path().to_owned();
    s.browser = crate::browser::State::new(dir.path());
    s.page = crate::Page::Arrange;
    s.ui_zoom = 1.;
    crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
    Ok(s)
}

fn panel(s: Studio) -> Runtime<Studio> {
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx: &mut Cx<Studio>| {
            let (w, h) = cx.window_size();
            view(s, &Palette::new(s.style, 1280., 720., cx.env().scale), w, h)
        },
        (900., 150.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt
}

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.016);
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn names(rt: &Runtime<Studio>) -> Vec<&'static str> {
    rt.state
        .browser
        .sounds
        .results()
        .iter()
        .map(|row| row.name)
        .collect()
}

#[test]
fn arrangement_favourites_compose_with_bank_and_search_and_survive_reset() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let size = (1280., 720.);
    let mut rt = crate::studio_input(
        crate::AppSpec::without_init("Studio", size, crate::view),
        studio(&dir)?,
    )
    .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.frame(0.016);
    let doc = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    click(&mut rt, "sounds-favourite");
    click(&mut rt, "sounds-auto");
    click(&mut rt, "sounds-bank-lead");
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Text("f".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-thin-line"));
    assert!(rt.state.browser.sounds.recent.is_empty());
    assert!(!rt.state.browser.preview.is_busy());
    click(&mut rt, "sounds-favourites");
    assert_eq!(names(&rt), ["Thin Line"]);
    click(&mut rt, "sounds-bank-all");
    assert_eq!(names(&rt), ["Ballast", "Thin Line"]);
    assert_eq!(rt.state.browser.sounds.current, Some("Thin Line"));
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Text("thin line".into()));
    assert_eq!(names(&rt), ["Thin Line"]);
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Text("/".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-search"));
    click(&mut rt, "sounds-bank-bass");
    assert!(rt.find("sounds-add").is_none());
    click(&mut rt, "sounds-reset");
    assert!(rt.state.browser.sounds.manual);
    assert!(rt.state.browser.search.text.is_empty());
    click(&mut rt, "sounds-favourites");
    assert_eq!(names(&rt), ["Ballast", "Thin Line"]);
    click(&mut rt, "sounds-favourite");
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-thin-line"));
    press(&mut rt, Key::Text("f".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-reset"));
    assert!(rt.state.browser.sounds.current.is_none());
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert!(!rt.state.midiin.input.connected() && !rt.state.midiin.monitor);
    Ok(())
}

#[test]
fn recent_navigation_is_stable_and_refreshes_on_reentry() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    click(&mut rt, "sounds-recent");
    assert!(rt.find("sounds-add").is_none());
    click(&mut rt, "sounds-reset");
    for id in [
        "sounds-bass-0",
        "sounds-bass-1",
        "sounds-bass-2",
        "sounds-bass-0",
    ] {
        click(&mut rt, id);
    }
    click(&mut rt, "sounds-recent");
    assert_eq!(names(&rt), ["Ballast", "Live Wire", "Intake"]);
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("sounds-bass-1"));
    assert_eq!(rt.state.browser.selected_forge, Some("Intake"));
    assert_eq!(names(&rt), ["Ballast", "Live Wire", "Intake"]);
    press(&mut rt, Key::Text("x".into()));
    assert!(rt.state.browser.preview.selected_path().is_none());
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    click(&mut rt, "sounds-recent");
    click(&mut rt, "sounds-recent");
    assert_eq!(names(&rt), ["Intake", "Live Wire", "Ballast"]);
    click(&mut rt, "sounds-bank-lead");
    assert!(names(&rt).is_empty());
    click(&mut rt, "sounds-reset");
    click(&mut rt, "sounds-recent");
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Text("live wire".into()));
    assert_eq!(names(&rt), ["Live Wire"]);
    Ok(())
}

#[test]
fn recent_limit_evicts_the_oldest_distinct_sound() {
    let mut sounds = State::default();
    let rows = sounds.results();
    for row in &rows[..24] {
        sounds.remember(row.name);
    }
    sounds.remember(rows[0].name);
    sounds.remember(rows[24].name);
    assert_eq!(sounds.recent.len(), 24);
    assert_eq!(sounds.recent[..2], [rows[24].name, rows[0].name]);
    assert!(!sounds.recent.contains(&rows[1].name));
}

#[test]
fn manual_cancels_pending_playback_and_pages_silently_until_explicit_preview() -> anyhow::Result<()>
{
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    // This panel has no Studio poll or output commit. Arm intent only.
    rt.state.null = false;
    rt.state.null_explicit = false;
    click(&mut rt, "sounds-bass-1");
    assert!(rt.state.browser.preview.playback_pending());
    click(&mut rt, "sounds-auto");
    assert!(!rt.state.browser.preview.playback_pending());
    assert!(!rt.state.browser.preview.is_busy());
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    rt.state.null = true;
    rt.state.null_explicit = true;
    click(&mut rt, "sounds-bank-lead");
    click(&mut rt, "sounds-next");
    assert_eq!(rt.state.browser.sounds.current, Some("Market Cry"));
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-market-cry"));
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::PageDown);
    press(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-scoreboard"));
    assert!(rt.state.browser.selected_forge.is_none());
    assert!(!rt.state.browser.preview.is_busy());
    assert_eq!(rt.state.browser.sounds.recent, ["Intake"]);
    press(&mut rt, Key::Enter);
    assert_eq!(rt.state.browser.selected_forge, Some("Scoreboard"));
    press(&mut rt, Key::Home);
    assert!(rt.state.browser.preview.selected_path().is_none());
    click(&mut rt, "sounds-preset-thin-line");
    click(&mut rt, "sounds-preview");
    assert_eq!(rt.state.browser.selected_forge, Some("Thin Line"));
    click(&mut rt, "sounds-stop");
    click(&mut rt, "sounds-key-61");
    assert!(
        rt.state
            .browser
            .preview
            .selected_path()
            .unwrap()
            .ends_with("61")
    );
    click(&mut rt, "sounds-preset-copper-kite");
    assert!(rt.state.browser.selected_forge.is_none());
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    click(&mut rt, "sounds-add");
    assert_eq!(
        rt.state.song.doc().tracks()[rt.state.track].name(),
        "Copper Kite"
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert_eq!(rt.state.browser.sounds.recent[0], "Copper Kite");
    Ok(())
}

#[test]
fn preview_volume_exposes_range_and_leaves_the_song_and_browser_query_alone() -> anyhow::Result<()>
{
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    let before = rt.state.song.doc().clone();
    let saved = rt.state.browser.core.preferences().volume;
    rt.state.browser.row_scroll.set(240.);
    rt.update(|_, tx| tx.focus("sounds-bass-0", true));
    rt.frame(0.016);
    press(&mut rt, Key::Text("m".into()));
    assert!(rt.state.browser.sounds.manual);
    press(&mut rt, Key::Text("v".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-volume"));
    press(&mut rt, Key::Home);
    assert_eq!(rt.state.browser.preview.volume(), 0.);
    press(&mut rt, Key::Right);
    assert!((rt.state.browser.preview.volume() - 0.05).abs() < 1e-6);
    let tree = rt.accessibility_tree();
    let (_, slider) = tree
        .nodes
        .iter()
        .find(|(_, node)| node.author_id() == Some("sounds-volume"))
        .unwrap();
    assert_eq!(slider.role(), accesskit::Role::Slider);
    assert_eq!(slider.numeric_value(), Some(5.));
    press(&mut rt, Key::End);
    assert_eq!(rt.state.browser.preview.volume(), 1.);
    let (x, y) = rt.find("sounds-volume").unwrap();
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!((rt.state.browser.preview.volume() - 0.5).abs() < 0.02);
    assert_eq!(rt.state.browser.core.preferences().volume, saved);
    assert_eq!(rt.state.browser.row_scroll.get(), 240.);
    assert!(!rt.state.browser.preview.playback_pending());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn compact_and_wide_controls_fit_with_a_playable_track_and_synthetic_midi() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    click(&mut rt, "sounds-add");
    let _writer = rt.state.midiin.input.inject("Synthetic keys");
    for (w, h, scale) in [
        (240., 144., 1.),
        (285., 144., 1.),
        (286., 144., 1.),
        (300., 150., 1.),
        (580., 180., 1.),
        (800., 150., 1.),
        (800., 240., 1.),
        (1280., 240., 1.),
        (1440., 300., 1.25),
    ] {
        rt.set_viewport((w, h), scale);
        rt.frame(0.016);
        rt.settle_all();
        for id in [
            "sounds-search",
            "sounds-user-bank",
            "sounds-perform",
            "sounds-monitor",
            "sounds-favourite",
            "sounds-auto",
            "sounds-preview",
            "sounds-volume",
            "sounds-key-37",
        ] {
            assert!(rt.find(id).is_some(), "{id} at {w}");
        }
        let mut controls: Vec<(String, [f32; 4])> = Vec::new();
        for element in rt.elements().into_iter().filter(|e| !e.exiting) {
            let Some(key) = element.key.filter(|k| k.starts_with("sounds-")) else {
                continue;
            };
            let [x, y, width, height] = element.rect;
            assert!(
                x >= -0.5 && y >= -0.5 && x + width <= w + 0.5 && y + height <= h + 0.5,
                "{key} at {w}"
            );
            for (other, [a, b, c, d]) in &controls {
                if key.starts_with("sounds-key-") && other.starts_with("sounds-key-") {
                    continue;
                }
                assert!(
                    x + width <= a + 0.5
                        || y + height <= b + 0.5
                        || a + c <= x + 0.5
                        || b + d <= y + 0.5,
                    "{key} overlaps {other} at {w}"
                );
            }
            controls.push((key, element.rect));
        }
        if w == 240. {
            click(&mut rt, "sounds-favourite");
            click(&mut rt, "sounds-collection");
            assert_eq!(names(&rt), ["Ballast"]);
            click(&mut rt, "sounds-collection");
            assert!(rt.state.browser.sounds.collection == Collection::Recent);
            click(&mut rt, "sounds-collection");
        }
    }
    assert!(!rt.state.midiin.monitor);
    Ok(())
}

fn check_song(s: &Studio) -> impl Fn(&Studio) + use<> {
    let doc = s.song.doc().clone();
    let history = |s: &Studio| {
        let stack = s.song.ctl.undo_stack();
        (
            s.song.ctl.document_revision(),
            stack.undo_len(),
            stack.redo_len(),
            stack.is_dirty(),
        )
    };
    let before = history(s);
    move |s| {
        assert!(Arc::ptr_eq(&doc, s.song.doc()));
        assert_eq!(history(s), before);
    }
}

// Studio constructs its Browser before the panel can supply a test path.
// Redirect the child process before construction, including its temp files.
fn isolated_sounds(
    case: &str,
    check: fn(Runtime<Studio>) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use std::{env, process::Command};
    const ROOT: &str = "RIZZ_TEST_SOUNDS_REVIEW_ROOT";
    let Some(root) = env::var_os(ROOT) else {
        let dir = Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(env::current_exe()?)
            .current_dir(&root)
            .arg("--exact")
            .arg(format!("{module}::{case}"))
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
        anyhow::ensure!(status.success() && root.join("passed").is_file());
        return Ok(());
    };
    let root = std::path::PathBuf::from(root);
    anyhow::ensure!(env::current_dir()? == root && env::temp_dir() == root);
    anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    let dir = Staging::new(&root)?;
    let mut s = studio(&dir)?;
    s.null_explicit = true;
    let mut rt = panel(s);
    assert!(rt.poll.is_none() && rt.state.null && rt.state.song.ctl.telemetry().null_audio);
    rt.set_viewport((1024., 266.), 1.);
    rt.frame(0.016);
    check(rt)?;
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}

fn caption(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("missing {key}"))
}

#[test]
fn tags_browse_silently_and_add_keeps_the_named_destination() -> anyhow::Result<()> {
    isolated_sounds(
        "tags_browse_silently_and_add_keeps_the_named_destination",
        |mut rt| {
            let blank = check_song(&rt.state);
            assert!(
                rt.elements()
                    .iter()
                    .any(|e| e.key.as_deref() == Some("sounds-replace") && e.disabled)
            );
            click(&mut rt, "sounds-auto");
            click(&mut rt, "sounds-tag-character");
            assert!(names(&rt).contains(&"Floor Pillow"));
            click(&mut rt, "sounds-tag-genre");
            assert_eq!(names(&rt), ["Ballast"]);
            assert_eq!(
                rt.state.browser.sounds.search.text,
                "character:sub genre:garage"
            );
            click(&mut rt, "sounds-tag-character");
            assert_eq!(rt.state.browser.sounds.search.text, "genre:garage");
            click(&mut rt, "sounds-clear");
            assert!(rt.state.browser.sounds.search.text.is_empty());
            assert!(rt.state.browser.sounds.recent.is_empty());
            assert_cleared(&mut rt.state);
            blank(&rt.state);
            click(&mut rt, "sounds-add");
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            click(&mut rt, "sounds-bass-1");
            for size in [(1024., 266.), (1440., 420.)] {
                rt.set_viewport(size, 1.);
                rt.frame(0.016);
                assert_eq!(
                    caption(&rt, "sounds-destination"),
                    "Selected track 02 · Ballast"
                );
                assert_eq!(caption(&rt, "sounds-title"), "Intake");
                assert_eq!(
                    caption(&rt, "sounds-preview-state"),
                    "Preset preview · Bass"
                );
            }
            assert_cleared(&mut rt.state);
            click(&mut rt, "sounds-add");
            let after = rt.state.song.doc();
            assert_eq!(after.tracks().len(), before.tracks().len() + 1);
            assert_eq!(after.tracks()[rt.state.track].name(), "Intake");
            assert_eq!(after.tracks()[1], before.tracks()[1]);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert!(!rt.state.midiin.monitor && rt.state.browser.search.text.is_empty());
            Ok(())
        },
    )
}

#[test]
fn replacement_review_is_single_use_and_retains_midi_and_user_name() -> anyhow::Result<()> {
    isolated_sounds(
        "replacement_review_is_single_use_and_retains_midi_and_user_name",
        |mut rt| {
            let id = rt.state.song.ctl.add_forge_track("Wobble 1/8T")?;
            rt.state.song.ctl.rename_track(id, "My bass")?;
            rt.update(|s, _| {
                s.song.reindex();
                s.select_track(1);
            });
            rt.frame(0.016);
            let unchanged = check_song(&rt.state);
            let before = rt.state.song.doc().clone();
            let depth = rt.state.song.ctl.undo_stack().undo_len();
            click(&mut rt, "sounds-auto");
            click(&mut rt, "sounds-bass-1");
            assert_eq!(
                caption(&rt, "sounds-destination"),
                "Selected track 02 · My bass"
            );
            assert_eq!(caption(&rt, "sounds-track-detail"), "Forge: Wobble 1/8T");
            click(&mut rt, "sounds-replace");
            assert_eq!(rt.presented_focus_key(), Some("sounds-replace-cancel"));
            assert_eq!(caption(&rt, "sounds-replace-target"), "Track 02 · My bass");
            assert_eq!(
                caption(&rt, "sounds-replace-change"),
                "Wobble 1/8T → Intake"
            );
            let cancelled = rt.state.browser.sounds.review.get().unwrap();
            click(&mut rt, "sounds-replace-cancel");
            click(&mut rt, "sounds-replace");
            rt.update(|s, tx| cancelled.finish(s, tx, true));
            assert!(rt.state.browser.sounds.review.get().is_some());
            unchanged(&rt.state);
            click(&mut rt, "sounds-replace-confirm");
            let old = before.track(id).unwrap();
            let edited = rt.state.song.doc().track(id).unwrap();
            assert!(!old.clips().is_empty());
            assert_eq!(edited.name(), "My bass");
            assert_eq!(edited.clips(), old.clips());
            assert_eq!(edited.devices(), old.devices());
            assert_eq!(
                edited.native_instrument().unwrap().id,
                old.native_instrument().unwrap().id
            );
            assert_eq!(
                rizzdaw_rune::controller::forge::instrument_name(edited).as_deref(),
                Some("Intake")
            );
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
            assert_eq!(rt.state.song.doc().tracks().len(), before.tracks().len());
            assert_eq!(rt.presented_focus_key(), Some("sounds-bass-1"));
            assert_cleared(&mut rt.state);
            assert!(rt.state.song.ctl.undo()?);
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            Ok(())
        },
    )
}

#[test]
fn stale_or_busy_replacement_never_follows_the_selection() -> anyhow::Result<()> {
    isolated_sounds(
        "stale_or_busy_replacement_never_follows_the_selection",
        |mut rt| {
            click(&mut rt, "sounds-add");
            let id = rt.state.song.doc().tracks()[rt.state.track].id();
            click(&mut rt, "sounds-auto");
            click(&mut rt, "sounds-bass-1");
            let unchanged = check_song(&rt.state);
            click(&mut rt, "sounds-replace");
            let old = rt.state.browser.sounds.review.get().unwrap();
            rt.update(|s, _| s.select_track(0));
            rt.frame(0.016);
            assert!(rt.state.browser.sounds.review.get().is_none());
            rt.update(|s, tx| {
                s.select_track(1);
                old.finish(s, tx, true);
            });
            rt.frame(0.016);
            click(&mut rt, "sounds-replace");
            let old = rt.state.browser.sounds.review.get().unwrap();
            rt.update(|s, tx| {
                s.song.ctl.begin_gesture("Sounds guard");
                old.finish(s, tx, true);
                s.song.ctl.end_gesture();
            });
            rt.frame(0.016);
            unchanged(&rt.state);
            click(&mut rt, "sounds-replace");
            let old = rt.state.browser.sounds.review.get().unwrap();
            rt.state.song.ctl.rename_track(id, "Changed")?;
            assert!(rt.state.song.ctl.undo()?);
            let unchanged = check_song(&rt.state);
            rt.update(|s, tx| old.finish(s, tx, true));
            rt.frame(0.016);
            unchanged(&rt.state);
            rt.update(|s, _| s.song.ctl.set_track_locked(id, true).unwrap());
            rt.frame(0.016);
            assert!(
                rt.elements().iter().any(|e| !e.exiting
                    && e.key.as_deref() == Some("sounds-replace")
                    && e.disabled)
            );
            assert_cleared(&mut rt.state);
            Ok(())
        },
    )
}

fn bank_runtime(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let mut s = studio(dir)?;
    s.null_explicit = true;
    assert!(s.song.ctl.telemetry().null_audio);
    let size = (1280., 720.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.frame(0.016);
    Ok(rt)
}

fn import_saved(rt: &mut Runtime<Studio>, dir: &Staging) -> anyhow::Result<()> {
    let folder = dir.path().join("Saved sounds");
    std::fs::create_dir(&folder)?;
    std::fs::write(
        folder.join("Reed.json"),
        r#"{"version":1,"preset":"Reed","set":{"osc1.pos":0.2,"filter1.cutoff":0.6}}"#,
    )?;
    rt.frame(0.016);
    assert!(rt.state.page == crate::Page::Browser);
    assert_eq!(rt.presented_focus_key(), Some("user-preset-path"));
    rt.paste(folder.to_str().unwrap());
    rt.frame(0.016);
    click(rt, "user-preset-import");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while rt.state.browser.user_presets.busy() {
        assert!(
            std::time::Instant::now() < deadline,
            "preset scan timed out"
        );
        rt.update(|s, tx| {
            crate::browser::poll(s, tx);
        });
        rt.frame(0.016);
        std::thread::yield_now();
    }
    assert!(rt.find("user-preset-pin-0").is_some());
    std::fs::remove_dir_all(folder)?;
    Ok(())
}

#[test]
fn saved_bank_returns_to_sounds_and_applies_only_the_captured_preset() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = bank_runtime(&dir)?;
    let id = rt.state.song.ctl.add_forge_track("Wobble 1/8T")?;
    rt.update(|s, _| {
        s.song.reindex();
        let lane = s
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .unwrap();
        s.select_track(lane);
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let unchanged = check_song(&rt.state);
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Text("intake".into()));
    click(&mut rt, "sounds-favourite");
    click(&mut rt, "sounds-favourites");
    click(&mut rt, "sounds-bass-1");
    click(&mut rt, "sounds-user-bank");
    assert!(rt.state.browser.selected_forge.is_none());
    assert!(!rt.state.browser.preview.playback_pending());
    import_saved(&mut rt, &dir)?;
    click(&mut rt, "user-preset-pin-0");
    click(&mut rt, "user-preset-favourites");
    click(&mut rt, "user-preset-back");
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("sounds-user-bank"));
    assert_eq!(rt.state.browser.sounds.search.text, "intake");
    assert!(rt.state.browser.sounds.collection == Collection::Favourites);
    assert_eq!(names(&rt), ["Intake"]);
    assert_eq!(rt.state.browser.sounds.recent, ["Intake"]);
    press(&mut rt, Key::Enter);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("user-preset-search"));
    assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), id);
    unchanged(&rt.state);
    click(&mut rt, "user-preset-apply-0");
    let track = rt.state.song.doc().track(id).unwrap();
    let slot = track.native_instrument().unwrap();
    let old = before.track(id).unwrap();
    assert_eq!(slot.id, old.native_instrument().unwrap().id);
    assert!(slot.patch_json.contains("Reed"), "{}", rt.state.notice);
    assert_eq!(track.clips(), old.clips());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(rt.state.song.doc(), &before));
    assert!(!rt.state.midiin.input.connected() && !rt.state.midiin.monitor);
    Ok(())
}

#[test]
fn saved_bank_blocks_busy_navigation_and_ineligible_apply() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = bank_runtime(&dir)?;
    let unchanged = check_song(&rt.state);
    rt.state.song.ctl.begin_gesture("saved bank guard");
    click(&mut rt, "sounds-user-bank");
    assert!(crate::timeline_tools::sounds_visible(&rt.state));
    assert!(!rt.state.browser.user_presets.open);
    rt.state.song.ctl.end_gesture();
    click(&mut rt, "sounds-user-bank");
    import_saved(&mut rt, &dir)?;
    let disabled = |rt: &Runtime<Studio>, reason: &str| {
        assert!(rt.elements().into_iter().any(|e| {
            !e.exiting
                && e.key.as_deref() == Some("user-preset-apply-0")
                && e.disabled
                && e.help.is_some_and(|help| help.contains(reason))
        }));
    };
    disabled(&rt, "editable MIDI");
    unchanged(&rt.state);
    click(&mut rt, "user-preset-back");
    click(&mut rt, "sounds-add");
    let id = rt.state.song.doc().tracks()[rt.state.track].id();
    click(&mut rt, "sounds-user-bank");
    rt.update(|s, _| s.song.ctl.set_track_locked(id, true).unwrap());
    rt.frame(0.016);
    disabled(&rt, "Unlock");
    rt.state.song.ctl.set_track_locked(id, false)?;
    let unchanged = check_song(&rt.state);
    rt.update(|s, _| crate::performance_take::record(s));
    assert!(rt.state.performance_take.active(), "{}", rt.state.notice);
    rt.frame(0.016);
    disabled(&rt, "active take");
    rt.update(|s, _| crate::performance_take::cancel(s));
    rt.frame(0.016);
    assert!(
        rt.elements()
            .into_iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("user-preset-apply-0") && !e.disabled)
    );
    unchanged(&rt.state);
    Ok(())
}

// Only the Studio mirror grants the gesture. The controller stays on null
// audio and this mounted panel never runs the playback commit.
fn arm_intake(rt: &mut Runtime<Studio>) {
    assert!(rt.poll.is_none() && rt.state.song.ctl.telemetry().null_audio);
    rt.state.null = false;
    rt.state.null_explicit = false;
    click(rt, "sounds-bass-1");
    rt.state.null = true;
    rt.state.null_explicit = true;
    assert_eq!(rt.state.browser.selected_forge, Some("Intake"));
    assert!(rt.state.browser.preview.playback_pending());
    assert!(!rt.state.browser.preview.is_playing());
}

// Force delivery on the chosen side of the action, regardless of when the
// worker finished. The deadline is a failure bound, never an ordering signal.
fn collect_intake(s: &mut Studio) {
    let preview = &mut s.browser.preview;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while preview.is_busy() {
        assert!(
            std::time::Instant::now() < deadline,
            "Intake preview timed out"
        );
        preview.poll();
        std::thread::yield_now();
    }
    assert_eq!(preview.status(), &PreviewStatus::Ready);
    let path = &preview.current().unwrap().key.path;
    assert!(path.starts_with("forge-presets/Intake") && path.ends_with("36"));
    assert!(!preview.is_playing());
}

fn assert_cleared(s: &mut Studio) {
    // A subsequent Browser poll must not republish a retired completion.
    crate::browser::poll(s, &mut Tx::default());
    let preview = &s.browser.preview;
    assert_eq!(preview.status(), &PreviewStatus::Idle);
    assert!(preview.current().is_none() && preview.selected_path().is_none());
    assert!(!preview.is_busy() && !preview.playback_pending() && !preview.is_playing());
    assert!(preview.playback_error().is_none() && s.browser.selected_forge.is_none());
    assert!(!s.midiin.input.connected() && !s.midiin.monitor);
}

#[test]
fn mounted_keyboard_audition_stops_and_returns_without_track_edits() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = bank_runtime(&dir)?;
    assert!(rt.poll.is_none() && rt.state.song.ctl.telemetry().null_audio);
    let unchanged = check_song(&rt.state);
    let track = rt.state.track;
    let text = |rt: &Runtime<Studio>, id: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(id))
            .and_then(|e| e.text)
            .unwrap_or_else(|| panic!("missing {id}"))
    };
    rt.update(|_, tx| tx.focus("sounds-bank-bass", true));
    rt.frame(0.016);
    press(&mut rt, Key::Enter);
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("sounds-bass-0"));
    press(&mut rt, Key::Text("m".into()));
    press(&mut rt, Key::Down);
    assert_eq!(rt.presented_focus_key(), Some("sounds-bass-1"));
    assert_eq!(text(&rt, "sounds-title"), "Intake");
    assert_eq!(text(&rt, "sounds-preview-state"), "Preset preview · Bass");
    assert_eq!(
        text(&rt, "sounds-preview-shortcuts"),
        "Enter preview · P piano · X stop"
    );
    assert!(rt.state.browser.sounds.recent.is_empty());
    assert_cleared(&mut rt.state);

    // Grant intent only for Enter. No Studio poll can commit it to a device.
    rt.state.null = false;
    rt.state.null_explicit = false;
    press(&mut rt, Key::Enter);
    rt.state.null = true;
    rt.state.null_explicit = true;
    assert_eq!(text(&rt, "sounds-status"), "Rendering Intake · C2");
    assert_eq!(text(&rt, "sounds-preview-state"), "Preset preview · Bass");
    assert_eq!(rt.state.browser.selected_forge, Some("Intake"));
    collect_intake(&mut rt.state);
    assert!(rt.state.browser.preview.playback_pending());
    unchanged(&rt.state);
    press(&mut rt, Key::Text("x".into()));
    assert_cleared(&mut rt.state);
    assert_eq!(rt.presented_focus_key(), Some("sounds-bass-1"));

    // Reach the accidental between the first two white keys silently.
    press(&mut rt, Key::Text("p".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-key-36"));
    press(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("sounds-key-37"));
    assert_cleared(&mut rt.state);
    press(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.browser.preview.selected_path(),
        Some(std::path::Path::new("forge-presets/Intake/120.000/37"))
    );
    assert_eq!(
        text(&rt, "sounds-status"),
        "Output off · Rendering Intake · C#2"
    );
    assert!(!rt.state.browser.preview.playback_pending());
    press(&mut rt, Key::Text("x".into()));
    assert_cleared(&mut rt.state);
    assert_eq!(rt.presented_focus_key(), Some("sounds-bass-1"));
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    assert_eq!(rt.state.browser.sounds.recent, ["Intake"]);
    assert_eq!(text(&rt, "sounds-status"), controls::OUTPUT_OFF);
    press(&mut rt, Key::Text("/".into()));
    press(&mut rt, Key::Text("x".into()));
    assert_eq!(rt.state.browser.sounds.search.text, "x");
    assert_eq!(rt.state.track, track);
    assert!(activity(&rt.state).is_none() && !rt.state.midiin.input.recording());
    unchanged(&rt.state);
    Ok(())
}

#[test]
fn transport_stop_before_collection_keeps_the_late_render_silent() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    let unchanged = check_song(&rt.state);
    arm_intake(&mut rt);
    assert!(rt.state.browser.preview.is_busy());
    rt.state.stop_transport();
    assert!(!rt.state.browser.preview.playback_pending());
    collect_intake(&mut rt.state);
    crate::browser::poll(&mut rt.state, &mut Tx::default());
    assert!(!rt.state.browser.preview.playback_pending());
    assert!(rt.state.browser.preview.playback_error().is_none());
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    unchanged(&rt.state);
    Ok(())
}

#[test]
fn sounds_stop_and_manual_discard_ready_playback_before_commit() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&dir)?);
    let unchanged = check_song(&rt.state);
    arm_intake(&mut rt);
    assert!(rt.state.browser.preview.is_busy());
    click(&mut rt, "sounds-stop");
    assert_cleared(&mut rt.state);

    arm_intake(&mut rt);
    collect_intake(&mut rt.state);
    let rendered = rt.state.browser.preview.current().unwrap().clone();
    for action in ["sounds-stop", "sounds-auto"] {
        assert!(rt.state.browser.preview.playback_pending());
        assert!(Arc::ptr_eq(
            &rendered,
            rt.state.browser.preview.current().unwrap()
        ));
        click(&mut rt, action);
        assert_cleared(&mut rt.state);
        assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
        assert_eq!(rt.state.browser.sounds.recent, ["Intake"]);
        unchanged(&rt.state);
        if action == "sounds-stop" {
            // Only this explicit gesture may re-arm the same cached result.
            arm_intake(&mut rt);
        }
    }
    assert!(rt.state.browser.sounds.manual);
    click(&mut rt, "sounds-auto");
    assert_cleared(&mut rt.state);
    unchanged(&rt.state);
    Ok(())
}

#[test]
fn late_factory_render_cannot_target_a_newly_selected_track() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let track = s.song.ctl.add_live_forge_track("Copper Kite")?;
    s.song.ctl.rename_track(track, "Temporary")?;
    assert!(s.song.ctl.undo()?);
    s.song.reindex();
    let lane = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    assert_ne!(lane, s.track);
    assert_eq!(s.song.ctl.undo_stack().redo_len(), 1);
    let unchanged = check_song(&s);
    let mut rt = panel(s);
    arm_intake(&mut rt);
    assert!(rt.state.browser.preview.is_busy());
    rt.update(|s, _| s.select_track(lane));
    rt.frame(0.016);
    collect_intake(&mut rt.state);
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    assert_eq!(rt.state.song.doc().tracks()[rt.state.track].id(), track);
    assert!(activity(&rt.state).is_none() && !rt.state.midiin.monitor);
    unchanged(&rt.state);
    click(&mut rt, "sounds-perform");
    assert_cleared(&mut rt.state);
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    assert_eq!(
        rt.state.song.doc().tracks()[rt.state.track].name(),
        "Copper Kite"
    );
    unchanged(&rt.state);
    Ok(())
}

#[test]
fn replacing_the_session_drops_a_ready_preview_and_its_play_intent() -> anyhow::Result<()> {
    let first = Staging::new(&std::env::temp_dir())?;
    let second = Staging::new(&std::env::temp_dir())?;
    let mut rt = panel(studio(&first)?);
    let old = rt.state.session_id;
    let unchanged = check_song(&rt.state);
    arm_intake(&mut rt);
    collect_intake(&mut rt.state);
    assert!(rt.state.browser.preview.playback_pending());
    let retired = Arc::downgrade(rt.state.browser.preview.current().unwrap());
    unchanged(&rt.state);

    // Replace the entire Studio as session::proceed does, keeping both
    // profiles isolated and avoiding the application preference flush.
    let replacement = studio(&second)?;
    let replacement_unchanged = check_song(&replacement);
    rt.state = replacement;
    rt.frame(0.016);
    assert_ne!(rt.state.session_id, old);
    assert!(retired.upgrade().is_none());
    assert_cleared(&mut rt.state);
    assert!(rt.state.browser.sounds.recent.is_empty());
    assert!(rt.state.browser.sounds.current.is_none());
    replacement_unchanged(&rt.state);
    Ok(())
}

/// One sample per process. Measure when Sounds can consume the rendered PCM;
/// the null controller never commits an audition to a playback device.
#[test]
fn factory_preview_ready_timings() -> anyhow::Result<()> {
    use std::time::{Duration, Instant};

    fn collect_uncached(s: &mut Studio, start: Instant) -> Instant {
        let preview = &mut s.browser.preview;
        assert!(preview.is_busy() && preview.current().is_none());
        let deadline = start + Duration::from_secs(15);
        loop {
            if preview.poll() {
                let ready = Instant::now();
                assert_eq!(preview.status(), &PreviewStatus::Ready);
                return ready;
            }
            assert!(Instant::now() < deadline, "factory preview timed out");
            std::thread::yield_now();
        }
    }

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.null_explicit = true;
    assert!(s.null && s.song.ctl.telemetry().null_audio);
    assert_eq!(s.song.doc().tempo().get(), 120.);
    let unchanged = check_song(&s);
    let track = s.track;
    let verify = |s: &Studio, name: &str, pitch: u8| {
        unchanged(s);
        assert_eq!(s.track, track);
        assert!(!crate::preview_allowed(s));
        assert!(!s.midiin.input.connected() && !s.midiin.monitor && !s.midiin.input.recording());
        assert!(s.browser.selected_path.is_none());
        assert_eq!(s.browser.selected_forge, Some(name));
        assert_eq!(s.browser.sounds.current, Some(name));
        let preview = &s.browser.preview;
        assert_eq!(preview.status(), &PreviewStatus::Ready);
        assert!(!preview.is_busy() && !preview.playback_pending() && !preview.is_playing());
        assert!(preview.playback_error().is_none());
        let data = preview.current().expect("ready factory PCM");
        assert_eq!(
            data.key.path,
            std::path::PathBuf::from(format!("forge-presets/{name}/120.000/{pitch}"))
        );
        assert!(Arc::ptr_eq(&data.audio, &data.playback));
        assert_eq!(data.audio.sample_rate(), 48_000);
        assert_eq!(data.audio.num_channels(), 2);
        assert_eq!(data.audio.frames(), 192_000);
        assert_eq!(data.expected_frames, Some(192_000));
        assert!(!data.truncated);
        for channel in data.audio.channels() {
            assert!(channel.iter().all(|v| v.is_finite()));
            assert!(channel.iter().any(|v| v.abs() > 0.001));
        }
    };

    // Resolve the same ten requests as the rapid-switch regression before timing.
    let rows = [
        "Ballast",
        "Copper Kite",
        "Live Wire",
        "Arc Lamp",
        "Cloud Map",
        "Floor Pillow",
        "Intake",
        "Thin Line",
        "Old Radio",
        "Paper Halo",
    ]
    .map(|name| rizz_dsp::forge::presets::find(name).unwrap());
    let ballast = rows[0];
    let cold_start = Instant::now();
    audition(&mut s, ballast);
    let cold_us = collect_uncached(&mut s, cold_start)
        .duration_since(cold_start)
        .as_micros();
    verify(&s, "Ballast", 36);
    let cold = s.browser.preview.current().unwrap().clone();
    stop(&mut s);
    assert!(s.browser.preview.current().is_none());

    // A cache hit is ready synchronously, without even one worker poll.
    let cached_start = Instant::now();
    audition(&mut s, ballast);
    let cached_us = cached_start.elapsed().as_micros();
    assert!(Arc::ptr_eq(&cold, s.browser.preview.current().unwrap()));
    verify(&s, "Ballast", 36);
    drop(cold);

    // Start with an empty preview cache, including Ballast. Don't collect
    // intermediate results; both intervals end at the same successful poll.
    s.browser = crate::browser::State::new(dir.path());
    let (&last, first_nine) = rows.split_last().unwrap();
    let burst_start = Instant::now();
    for &row in first_nine {
        audition(&mut s, row);
        assert!(s.browser.preview.is_busy() && !s.browser.preview.playback_pending());
        assert_eq!(s.browser.selected_forge, Some(row.name));
    }
    let last_start = Instant::now();
    audition(&mut s, last);
    let ready = collect_uncached(&mut s, burst_start);
    let burst_us = ready.duration_since(burst_start).as_micros();
    let last_request_to_ready_us = ready.duration_since(last_start).as_micros();
    verify(&s, "Paper Halo", 60);
    assert!(
        s.browser
            .sounds
            .recent
            .iter()
            .copied()
            .eq(rows.iter().rev().map(|row| row.name))
    );
    assert!(s.song.ctl.telemetry().null_audio);
    println!(
        "SOUNDS_PREVIEW cold_us={cold_us} cached_us={cached_us} burst_us={burst_us} last_request_to_ready_us={last_request_to_ready_us}"
    );
    Ok(())
}
