use super::{
    Controller, Score, Scratch, Studio, Transition, answer, fs, rename, save_and_continue,
    save_dialog,
};
use crate::session::{Palette, open, project_overlay};
use rune::{Cx, Env, Key, KeyEvent, Mods, Runtime, el};
use std::path::Path;

fn runtime(source: &Path) -> anyhow::Result<Runtime<Studio>> {
    let s = Studio::new(Score::load(source, true)?);
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _cx: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            let tree = el()
                .size(640., 400.)
                .child(s.project_path.footer(&p).absolute(8., 8.));
            // Mount Collect beneath the path dialog, as Studio's root does.
            #[cfg(feature = "workspace-experimental")]
            let tree = match crate::collect::overlay(s, _cx, &p, 640., 400.) {
                Some(review) => tree.child(review),
                None => tree,
            };
            project_overlay(s, &p, 640., 400., tree)
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

#[test]
fn studio_footer_is_one_stop_with_two_named_manual_path_actions() -> anyhow::Result<()> {
    const BAR: &str = "project-path-actions";
    const OPEN: &str = "project-open-path";
    const SAVE: &str = "project-save-path";

    fn press(rt: &mut Runtime<Studio>, key: Key, shift: bool) {
        let mut event = KeyEvent::from(key);
        event.mods.shift = shift;
        rt.key(event.clone());
        rt.key_up(event);
        settle(rt);
    }

    fn selected(rt: &Runtime<Studio>, key: &str) {
        assert_eq!(rt.presented_focus_key(), Some(BAR));
        assert!(!rt.state.project_path.active());
        let tree = rt.accessibility_tree();
        let (_, bar) = tree.nodes.iter().find(|(id, _)| *id == tree.focus).unwrap();
        assert_eq!(bar.author_id(), Some(BAR));
        assert!(
            tree.nodes.iter().any(|(id, n)| {
                Some(*id) == bar.active_descendant() && n.author_id() == Some(key)
            })
        );
    }

    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.layout.bottom_open = true;
    let mut rt = Runtime::new(s, crate::view, (911., 512.), Env::new(true, 1.5));
    settle(&mut rt);
    assert!(rt.find(BAR).is_none() && rt.find(OPEN).is_none() && rt.find(SAVE).is_none());
    rt.update(|_, tx| tx.focus("resize-bottom", true));
    settle(&mut rt);
    press(&mut rt, Key::Tab, false);
    assert_eq!(rt.presented_focus_key(), Some("project-path-toggle"));
    press(&mut rt, Key::Enter, false);
    selected(&rt, OPEN);
    let elements = rt.elements();
    for (key, label, stop) in [
        (BAR, "Project paths", true),
        (OPEN, "Open path…", false),
        (SAVE, "Save as path…", false),
    ] {
        let node = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(node.label.as_deref(), Some(label));
        assert_eq!(node.focusable, stop);
        assert!(!node.disabled && !node.inert);
    }
    rt.update(|_, tx| tx.focus("resize-bottom", true));
    settle(&mut rt);
    press(&mut rt, Key::Tab, false);
    selected(&rt, OPEN);
    press(&mut rt, Key::Right, true);
    selected(&rt, OPEN);
    for (arrow, action, title) in [
        (Key::Right, SAVE, "Save project as"),
        (Key::Left, OPEN, "Open project"),
    ] {
        press(&mut rt, arrow, false);
        selected(&rt, action);
        press(&mut rt, Key::Enter, false);
        assert_eq!(rt.presented_focus_key(), Some("project-path"));
        assert!(rt.file_dialog().is_none());
        assert!(
            rt.elements()
                .iter()
                .any(|e| e.key.as_deref() == Some("project-path-dialog")
                    && e.label.as_deref() == Some(title))
        );
        press(&mut rt, Key::Escape, false);
        selected(&rt, action);
    }
    press(&mut rt, Key::Tab, true);
    assert_eq!(rt.presented_focus_key(), Some("resize-bottom"));
    rt.click("project-path-toggle");
    settle(&mut rt);
    assert!(rt.find(BAR).is_none());
    assert_eq!(rt.presented_focus_key(), Some("project-path-toggle"));
    assert_eq!(rt.state.song.ctl.source(), source);
    Ok(())
}

fn enter(rt: &mut Runtime<Studio>, path: &Path) {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    rt.key(KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    });
    rt.key(KeyEvent::from(Key::Text(path.to_str().unwrap().into())));
    rt.frame(0.016);
    rt.key(KeyEvent::from(Key::Enter));
    settle(rt);
}

#[test]
fn new_path_retries_before_the_dirty_prompt_and_retires_old_requests() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let original = fs::read(&source)?;
    let target = scratch.0.join("Next.rizz");
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "Not saved")?;
    rt.state.pending_template = crate::templates::by_id("electronic");
    rt.update(|s, tx| save_dialog(s, tx, true));
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert!(rt.state.prompt.is_none() && !rt.state.project_path.active());
    assert!(rt.state.pending_template.is_none());

    // Even if the portal reported Cancel, a blank project can be named
    // explicitly. The abandoned template must not follow this request.
    rt.click("project-open-path");
    settle(&mut rt);
    rt.click("project-new-path");
    settle(&mut rt);
    assert!(rt.file_dialog().is_none());
    for invalid in [
        source.clone(),
        scratch.0.join("Next.wav"),
        scratch.0.join("missing/Next.rizz"),
        scratch.0.join("Rune Backup Next.rizz"),
    ] {
        enter(&mut rt, &invalid);
        assert!(rt.state.project_path.active() && rt.state.prompt.is_none());
    }
    enter(&mut rt, &target);
    assert!(matches!(&rt.state.prompt, Some(Transition::New(p, None)) if p == &target));
    assert!(!target.exists());
    rt.click("cancel-discard");
    settle(&mut rt);
    assert!(rt.state.prompt.is_none() && rt.state.dirty());

    // A native answer must not survive edit + undo in another window.
    rt.update(|s, tx| save_dialog(s, tx, true));
    rename(&mut rt.state, "Transient")?;
    assert!(rt.state.song.ctl.undo()?);
    answer(&mut rt, &target);
    assert!(rt.state.prompt.is_none() && rt.state.notice.contains("retry New"));
    assert!(!target.exists());
    assert_eq!(fs::read(source)?, original);
    Ok(())
}

#[test]
fn collect_names_the_actual_copy_and_save_still_updates_the_original() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let original = fs::read(&source)?;
    let parent = scratch.0.join("Portable");
    fs::create_dir_all(parent.join("Original Collected"))?;
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "Snapshot")?;
    rt.update(crate::collect::start_path);
    settle(&mut rt);
    #[cfg(feature = "workspace-experimental")]
    {
        assert!(rt.find("wui-collect-choosedest").is_some());
        rt.click("wui-collect-choosedest");
        settle(&mut rt);
    }
    enter(&mut rt, &parent);
    let copy = rizz_persist::paths::canonical_path(&parent)?
        .join("Original Collected 2")
        .join("Original.rizz");
    let snapshot = fs::read(&copy)?;
    assert!(
        rt.state
            .notice
            .starts_with("Collected copy · Original Collected 2")
    );
    assert!(rt.state.notice.contains("unsaved"));
    assert!(rt.state.notice.contains(copy.to_str().unwrap()));
    assert!(rt.state.dirty());
    assert_eq!(fs::read(&source)?, original);
    rename(&mut rt.state, "Later edit")?;
    rt.update(Studio::save_current);
    crate::session::settle_save(&mut rt);
    assert!(!rt.state.dirty(), "{}", rt.state.notice);
    assert_eq!(fs::read(&copy)?, snapshot);
    assert_eq!(
        Controller::open_preserving(&copy, true)?.project().tracks()[0].name(),
        "Snapshot"
    );
    assert_eq!(
        Controller::open_preserving(&source, true)?
            .project()
            .tracks()[0]
            .name(),
        "Later edit"
    );
    Ok(())
}

#[test]
fn failed_picker_retries_open_and_ignores_superseded_reply() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let chosen = Controller::create(&scratch.0.join("夜 Mix.rizz"))?;
    let mut rt = runtime(&source)?;
    rt.update(open);
    rt.frame(0.016);
    rt.resolve_file_dialog(None).unwrap();
    settle(&mut rt);
    assert!(
        !rt.state.project_path.active(),
        "Cancel is not a chooser failure"
    );

    // Rune returns a genuine Err to the second request while the first
    // chooser is outstanding. This exercises the same callback as no portal.
    rt.update(|s, tx| save_dialog(s, tx, false));
    rt.frame(0.016);
    rt.update(open);
    settle(&mut rt);
    assert!(rt.state.project_path.active());
    let late = scratch.0.join("Late.rizz");
    answer(&mut rt, &late);
    assert!(!late.exists());
    let broken = scratch.0.join("Bad.rizz");
    fs::write(&broken, b"not a project")?;
    enter(&mut rt, &broken);
    assert_eq!(rt.state.song.ctl.source(), source);
    assert!(rt.state.project_path.active());
    enter(&mut rt, &chosen);
    assert_eq!(rt.state.song.ctl.source(), chosen);
    assert!(!rt.state.project_path.active());
    Ok(())
}

#[test]
fn failed_save_picker_escape_and_manual_retry_keep_the_original_open_decision() -> anyhow::Result<()>
{
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Rune Backup keep.rizz"))?;
    let other = Controller::create(&scratch.0.join("Other.rizz"))?;
    let before = (fs::read(&source)?, fs::read(&other)?);
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "My edit")?;
    rt.click("project-open-path");
    settle(&mut rt);
    assert!(rt.file_dialog().is_none());
    enter(&mut rt, &other);
    assert!(rt.state.target.is_none());
    for _ in 0..2 {
        rt.update(save_and_continue);
        settle(&mut rt);
    }
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    rt.key(KeyEvent::from(Key::Escape));
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    let late = scratch.0.join("Late.rizz");
    answer(&mut rt, &late);
    assert!(!late.exists());
    rt.click("save-path-continue");
    settle(&mut rt);
    enter(&mut rt, &other);
    assert!(rt.state.project_path.active() && rt.state.dirty());
    assert!(matches!(&rt.state.prompt, Some(Transition::Open(p)) if p == &other));
    assert_eq!(rt.state.song.ctl.source(), source);
    let mine = scratch.0.join("My take 曲");
    enter(&mut rt, &mine);
    assert_eq!(rt.state.song.ctl.source(), other);
    assert!(rt.state.prompt.is_none() && !rt.state.project_path.active());
    assert_eq!((fs::read(&source)?, fs::read(&other)?), before);
    let saved = Controller::open_preserving(&mine.with_extension("rizz"), true)?;
    assert_eq!(saved.project().tracks()[0].name(), "My edit");
    Ok(())
}

#[test]
fn explicit_save_rejects_stale_edit_undo_and_out_of_folder_then_adopts_verified_sibling()
-> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Source.rizz"))?;
    let original = fs::read(&source)?;
    let target = source.with_file_name("Take.rizz");
    let mut rt = runtime(&source)?;
    rename(&mut rt.state, "Keep")?;
    rt.click("project-save-path");
    settle(&mut rt);
    assert!(rt.file_dialog().is_none());
    rename(&mut rt.state, "Transient")?;
    assert!(rt.state.song.ctl.undo()?);
    enter(&mut rt, &target);
    assert!(rt.state.notice.contains("retry Save"));
    assert!(!target.exists() && rt.state.dirty());
    rt.click("project-save-path");
    settle(&mut rt);
    let foreign = scratch.0.join("sub");
    fs::create_dir(&foreign)?;
    for invalid in [
        Path::new("Relative").to_owned(),
        foreign.join("Bad.rizz"),
        source.with_file_name("Bad.wav"),
    ] {
        enter(&mut rt, &invalid);
        assert!(rt.state.project_path.active() && rt.state.dirty());
        assert_eq!(rt.state.song.ctl.source(), source);
    }
    assert_eq!(fs::read_dir(foreign)?.count(), 0);
    enter(&mut rt, &target);
    assert_eq!(rt.state.song.ctl.source(), target);
    assert!(!rt.state.dirty());
    #[cfg(any(unix, windows))]
    assert!(rt.state.target.is_some());
    assert_eq!(fs::read(source)?, original);
    Ok(())
}
