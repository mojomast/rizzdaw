use super::{Controller, Score, Scratch, Studio};
use rune::{Env, Key, KeyEvent, Mods, Runtime};

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

#[test]
fn path_select_all_capture_owns_field_button_and_stale_arrange_focus() -> anyhow::Result<()> {
    let scratch = Scratch::new()?;
    let source = Controller::create(&scratch.0.join("Original.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = scratch.0.join("profile");
    s.ui_zoom = 1.;
    s.layout = Default::default();
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.append_midi(track)?;
    s.song.ctl.append_midi(track)?;
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(crate::Page::Arrange);
    let before = s.song.doc().clone();
    let group = s.edit.group.clone();
    let history = s.song.ctl.undo_stack().undo_len();
    let size = (1280., 800.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    settle(&mut rt);
    rt.click("project-path-toggle");
    settle(&mut rt);
    rt.click("project-save-path");
    settle(&mut rt);
    let event = KeyEvent {
        key: Key::Command('a'),
        mods: Mods::CMD
            | if cfg!(target_os = "macos") {
                Mods::LOGO
            } else {
                Mods::CTRL
            },
    };
    for focus in ["project-path", "project-path-confirm", "arrangement"] {
        rt.update(|_, tx| tx.focus(focus, true));
        settle(&mut rt);
        if focus == "project-path" {
            let end = KeyEvent::from(Key::End);
            rt.key(end.clone());
            rt.key_up(end);
            settle(&mut rt);
        }
        rt.update(|s, tx| assert!(s.capture_path_key(&event, tx)));
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("project-path"));
        rt.paste("夜 replacement.rizz");
        settle(&mut rt);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("project-path"))
                .and_then(|e| e.text.as_deref()),
            Some("夜 replacement.rizz")
        );
        rt.key(event.clone());
        rt.key_up(event.clone());
        rt.paste("Second.rizz");
        settle(&mut rt);
        assert_eq!(
            rt.elements()
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some("project-path"))
                .and_then(|e| e.text.as_deref()),
            Some("Second.rizz")
        );
        assert!(rt.state.project_path.active());
        assert_eq!(rt.state.edit.group, group);
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    let escape = KeyEvent::from(Key::Escape);
    rt.key(escape.clone());
    rt.key_up(escape);
    settle(&mut rt);
    assert!(!rt.state.project_path.active());
    rt.update(|_, tx| tx.focus("arrangement", true));
    settle(&mut rt);
    rt.key(event.clone());
    rt.key_up(event);
    settle(&mut rt);
    assert_eq!(rt.state.edit.group.len(), 2);
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}
