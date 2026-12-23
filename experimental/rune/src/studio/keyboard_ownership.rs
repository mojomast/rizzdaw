//! Exercise Studio's actual capture, focused control and fallback routes.
use crate::{AppSpec, Controller, Page, Score, Studio, studio_input, view};
use rizzdaw_cli::Staging;
use rune::{Env, Ime, Key, KeyEvent, Mods, PhysicalInput, PhysicalKeyCode, Pick, Runtime};
use std::sync::Arc;

fn mount(page: Page) -> anyhow::Result<(Staging, Runtime<Studio>)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let source = Controller::create(&dir.path().join("Draft.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.path().join("profile");
    s.ui_zoom = 1.;
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.append_midi(track)?;
    if page == Page::Arrange {
        s.song.ctl.append_midi(track)?;
    }
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(page);
    let size = (1920., 1200.);
    let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.frame(0.016);
    Ok((dir, rt))
}

fn press(rt: &mut Runtime<Studio>, key: Key, mods: Mods) {
    let event = KeyEvent { key, mods };
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn primary() -> Mods {
    Mods::CMD
        | if cfg!(target_os = "macos") {
            Mods::LOGO
        } else {
            Mods::CTRL
        }
}

fn select_all(rt: &mut Runtime<Studio>) {
    // Pair Rune's logical command with the host's real modifier flags.
    let mods = primary();
    for pressed in [true, false] {
        rt.physical_key_input(
            PhysicalInput::Key {
                key: PhysicalKeyCode::KeyA,
                mods,
                pressed,
                repeat: false,
                text: None,
                consumed_mods: Default::default(),
            },
            KeyEvent {
                key: Key::Command('a'),
                mods,
            },
            Some('a'),
        );
    }
    rt.frame(0.016);
}

fn path(rt: &Runtime<Studio>) -> String {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("project-path"))
        .and_then(|e| e.text)
        .expect("mounted path field")
}

#[test]
fn navigation_chord_is_searchable_but_cannot_escape_the_palette() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    press(&mut rt, Key::Command('k'), primary());
    press(&mut rt, Key::Command('8'), primary());
    assert!(rt.state.commands.is_open() && rt.state.page == Page::Arrange);
    press(&mut rt, Key::Text("Ctrl+8".into()), Mods::NONE);
    press(&mut rt, Key::Enter, Mods::NONE);
    assert!(!rt.state.commands.is_open() && rt.state.page == Page::Output);
    press(&mut rt, Key::Command('1'), primary());
    assert!(rt.state.page == Page::Arrange);
    Ok(())
}

#[test]
fn session_profile_changes_dispatch_and_palette_search_together() -> anyhow::Result<()> {
    fn run(rt: &mut Runtime<Studio>, query: &str) {
        press(rt, Key::Command('k'), primary());
        press(rt, Key::Text(query.into()), Mods::NONE);
        press(rt, Key::Enter, Mods::NONE);
        assert!(!rt.state.commands.is_open());
    }
    let (_dir, mut rt) = mount(Page::Arrange)?;
    run(&mut rt, "profile producer");
    press(&mut rt, Key::Command('5'), primary() | Mods::ALT);
    assert!(rt.state.page == Page::Arrange);
    press(&mut rt, Key::Text("1".into()), Mods::ALT);
    assert!(rt.state.page == Page::Drums);
    run(&mut rt, "Alt+2");
    assert!(rt.state.page == Page::Notes);
    press(&mut rt, Key::Command('6'), primary());
    assert!(rt.state.page == Page::Drums);
    run(&mut rt, "profile factory");
    press(&mut rt, Key::Text("1".into()), Mods::ALT);
    assert!(rt.state.page == Page::Notes);
    Ok(())
}

#[test]
fn path_select_all_from_field_and_button_never_selects_clips() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    let before = rt.state.song.doc().clone();
    let group = rt.state.edit.group.clone();
    rt.click("project-save-path");
    rt.frame(0.016);
    assert!(!path(&rt).is_empty());
    // Collapse the initial suggestion selection. A successful replacement
    // now depends on the key, not the initial state of the editor.
    press(&mut rt, Key::End, Mods::NONE);
    select_all(&mut rt);
    rt.paste("夜 take");
    rt.frame(0.016);
    assert_eq!(path(&rt), "夜 take");
    rt.ime(Ime::Preedit("曲".into(), None, vec![]));
    rt.frame(0.016);
    for key in [Key::Escape, Key::Enter] {
        press(&mut rt, key, Mods::NONE);
        assert!(rt.state.project_path.active());
    }
    rt.ime(Ime::Commit("曲".into()));
    rt.frame(0.016);
    assert_eq!(path(&rt), "夜 take曲");
    press(&mut rt, Key::Tab, Mods::NONE);
    assert_ne!(rt.presented_focus_key(), Some("project-path"));
    press(&mut rt, Key::Command('d'), primary());
    press(&mut rt, Key::Delete, Mods::NONE);
    select_all(&mut rt);
    press(&mut rt, Key::Text("new".into()), Mods::NONE);
    assert_eq!(path(&rt), "new");
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(!rt.state.project_path.active());
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    select_all(&mut rt);
    assert_eq!(rt.state.edit.group.len(), 2);
    Ok(())
}

#[test]
fn double_press_bpm_keeps_focus_through_down_and_commits_one_edit() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    let group = rt.state.edit.group.clone();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    let (x, y) = rt.find("tempo-readout").unwrap();
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("tempo-entry"));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("tempo-entry"));
    select_all(&mut rt);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("tempo-entry"));
    press(&mut rt, Key::Text("128".into()), Mods::NONE);
    press(&mut rt, Key::Command('d'), primary());
    press(&mut rt, Key::Command('k'), primary());
    press(&mut rt, Key::Function(12), Mods::NONE);
    select_all(&mut rt);
    press(&mut rt, Key::Text("112.5".into()), Mods::NONE);
    assert_eq!(rt.state.edit.tempo_entry.as_ref().unwrap().text, "112.5");
    assert_eq!(rt.state.edit.group, group);
    assert!(!rt.state.commands.is_open() && !rt.state.dock.modal());
    press(&mut rt, Key::Enter, Mods::NONE);
    assert_eq!(rt.state.song.doc().tempo().get(), 112.5);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
    assert!(rt.state.edit.tempo_entry.is_none());
    Ok(())
}

#[test]
fn only_unmodified_and_shift_space_control_transport_outside_entry() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    // No poll in this harness: clear the page switch's initial wake.
    rt.state.pending = 0;
    let group = rt.state.edit.group.clone();
    let space = || Key::Text(" ".into());
    rt.click("tempo-readout");
    rt.frame(0.016);
    rt.frame(0.016);
    press(&mut rt, space(), Mods::NONE);
    assert_eq!(rt.state.edit.tempo_entry.as_ref().unwrap().text, " ");
    press(&mut rt, Key::Escape, Mods::NONE);
    for mods in [Mods::ALT, Mods::CTRL, Mods::LOGO, primary() | Mods::ALT] {
        press(&mut rt, space(), mods);
    }
    press(&mut rt, Key::Command('a'), primary() | Mods::ALT);
    assert_eq!(rt.state.edit.group, group);
    assert_eq!(rt.state.pending, 0);
    for mods in [Mods::NONE, Mods::SHIFT] {
        rt.state.pending = 0;
        press(&mut rt, space(), mods);
        assert!(rt.state.pending > 0, "transport command not submitted");
    }
    Ok(())
}

#[test]
fn outstanding_save_allows_shortcuts_but_escape_retires_its_reply() -> anyhow::Result<()> {
    let (dir, mut rt) = mount(Page::Arrange)?;
    let before = rt.state.song.doc().clone();
    let source = rt.state.song.ctl.source().to_owned();
    let late = dir.path().join("Too late.rizz");
    press(&mut rt, Key::Command('s'), primary() | Mods::SHIFT);
    assert!(rt.file_dialog().is_some());
    select_all(&mut rt);
    assert_eq!(rt.state.edit.group.len(), 2);
    rt.state.pending = 0;
    press(&mut rt, Key::Text(" ".into()), Mods::NONE);
    assert!(rt.state.pending > 0);
    press(&mut rt, Key::Escape, Mods::NONE);
    rt.resolve_file_dialog(Some(late.clone())).unwrap();
    rt.frame(0.016);
    assert!(!late.exists());
    assert_eq!(rt.state.song.ctl.source(), source);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn floating_select_all_cannot_reselect_the_main_path() -> anyhow::Result<()> {
    use crate::float::{Panel, float};
    let (_dir, mut rt) = mount(Page::Arrange)?;
    let group = rt.state.edit.group.clone();
    rt.update(|s, tx| float(s, Panel::Mixer, tx));
    rt.frame(0.016);
    let mixer = rt.state.float_handles[Panel::Mixer.key()].key().to_owned();
    // A native MIDI picker shields its own window, not this unrelated float.
    rt.update(crate::notes::import);
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some());
    rt.with_window(&mixer, |w| {
        w.window_focus(true);
        w.frame(0.016);
        w.state.pending = 0;
        press(w, Key::Text(" ".into()), Mods::NONE);
        assert!(w.state.pending > 0);
    })
    .unwrap();
    rt.resolve_file_dialog(None).unwrap();
    rt.window_focus(true);
    rt.frame(0.016);
    rt.click("project-save-path");
    rt.frame(0.016);
    press(&mut rt, Key::Text("prefix".into()), Mods::NONE);
    assert_eq!(path(&rt), "prefix");
    rt.with_window(&mixer, |w| {
        w.window_focus(true);
        w.frame(0.016);
        assert!(w.find("project-path").is_none());
        select_all(w);
    })
    .unwrap();
    rt.window_focus(true);
    rt.frame(0.016);
    press(&mut rt, Key::Text("-tail".into()), Mods::NONE);
    assert_eq!(path(&rt), "prefix-tail");
    assert_eq!(rt.state.edit.group, group);
    Ok(())
}

#[test]
fn alt_graph_and_ctrl_alt_j_do_not_dispatch_arrangement_commands() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    let before = rt.state.song.doc().clone();
    let group = rt.state.edit.group.clone();
    rt.state.pending = 0;
    rt.set_key_modifier_state(rune::KeyModifierState::default().with_alt_graph(true));
    select_all(&mut rt);
    press(&mut rt, Key::Text(" ".into()), Mods::NONE);
    press(&mut rt, Key::Command('j'), primary());
    assert_eq!(rt.state.edit.group, group);
    assert_eq!(rt.state.pending, 0);
    rt.set_key_modifier_state(Default::default());
    select_all(&mut rt);
    assert_eq!(rt.state.edit.group.len(), 2);
    press(&mut rt, Key::Command('j'), primary() | Mods::ALT);
    assert_eq!(
        rt.state.pending, 0,
        "even a rejected render would wake Studio"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    press(&mut rt, Key::Command('j'), primary());
    assert!(
        rt.state.pending > 0,
        "plain Consolidate should still dispatch"
    );
    Ok(())
}

#[test]
fn escape_owns_native_midi_request_then_fallback_press_over_the_roll() -> anyhow::Result<()> {
    let (dir, mut rt) = mount(Page::Notes)?;
    rt.click("notes-pitch-in");
    let before = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("notes-import");
    rt.frame(0.016);
    assert!(rt.file_dialog().is_some());
    rt.state.pending = 0;
    press(&mut rt, Key::Text(" ".into()), Mods::NONE);
    assert_eq!(rt.state.pending, 0);
    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.page == Page::Notes);
    rt.update(|s, tx| assert!(!s.project_path.owns_keyboard(tx)));
    let late = dir.path().join("late.mid");
    std::fs::write(&late, b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x0e\x81\x70\x92\x40\x60\x83\x60\x82\x40\0\0\xff\x2f\0")?;
    rt.resolve_file_dialog(Some(late)).unwrap();
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    // An outstanding native picker makes the second chooser fail. Exercise
    // the real error continuation and a held dialog button over a live cell.
    rt.click("notes-import");
    rt.frame(0.016);
    rt.update(crate::notes::import);
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    rt.resolve_file_dialog(None).unwrap();
    rt.frame(0.016);
    let (x, y) = rt.find("project-path-cancel").unwrap();
    let cell = rt
        .elements_at_in("notes-grid", x, y)
        .into_iter()
        .find_map(|e| {
            e.key()
                .filter(|k| k.starts_with("notes-cell-"))
                .map(str::to_owned)
        })
        .expect("a real underlying cell");
    rt.pointer_move(x, y);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(rt.pressing());
    let esc = KeyEvent::from(Key::Escape);
    rt.key(esc.clone());
    rt.frame(0.016);
    assert!(!rt.pressing() && !rt.state.project_path.active());
    rt.repeat_key(esc.clone());
    rt.key_up(esc);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(rt.state.page == Page::Notes);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert!(rt.contains_with(&cell, x, y, Pick::new().interactive(true)));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
    Ok(())
}
