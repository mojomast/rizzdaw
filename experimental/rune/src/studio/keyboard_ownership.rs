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

fn field_text(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("mounted text field {key}"))
}

fn path(rt: &Runtime<Studio>) -> String {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    field_text(rt, "project-path")
}

#[test]
fn arrange_ctrl_d_places_copy_at_next_free_space_and_ctrl_z_restores() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let source = rt.state.selected().expect("first arrangement clip").id();
    assert_eq!(before.tracks()[0].clips().len(), 2);

    press(&mut rt, Key::Command('d'), primary());
    assert!(rt.state.notice.is_empty(), "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    let lane = rt.state.song.doc().tracks()[0].clone();
    assert_eq!(lane.clips().len(), 3);
    let copy = rt.state.selected().expect("duplicated clip selection");
    assert_ne!(copy.id(), source);
    assert_eq!(
        (copy.start(), copy.end()),
        (rizz_core::Ticks(7680), rizz_core::Ticks(11520)),
        "Ctrl+D moves past the occupied adjacent clip"
    );
    assert_eq!(copy.media(), lane.clip(source).unwrap().media());

    press(&mut rt, Key::Command('z'), primary());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!(rt.state.song.doc().tracks()[0].clips().len(), 2);
    Ok(())
}

fn genuine_checkpoint(project: &std::path::Path, tempo: f64) -> anyhow::Result<std::path::PathBuf> {
    use rizzdaw_rune::controller::recovery::Recovery;
    let mut ctl = Controller::open(project, true)?;
    ctl.set_tempo(tempo)?;
    let id = ctl.project().meta().id;
    let needle = format!(".rune_{id}_");
    let mut recovery = Recovery::default();
    anyhow::ensure!(recovery.snapshot(&ctl)?);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        if let Some(message) = recovery.tick(&ctl) {
            anyhow::ensure!(!message.starts_with("Recovery:"), "{message}");
        }
        let mut found = Vec::new();
        for entry in std::fs::read_dir(project.parent().unwrap())? {
            let path = entry?.path();
            if path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().contains(&needle))
            {
                found.push(path);
            }
        }
        found.sort();
        if let Some(path) = found.pop() {
            return Ok(path);
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "checkpoint writer never produced a file"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

fn assert_hidden_arrangement_unchanged(rt: &mut Runtime<Studio>) {
    let before = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    let history = rt.state.song.ctl.undo_stack().undo_len();
    let group = rt.state.edit.group.clone();
    let track = rt.state.track;
    let clip = rt.state.clip;
    let selected = rt.state.selected().expect("selected arrangement clip").id();

    press(rt, Key::Command('d'), primary());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert_eq!(rt.state.edit.group, group);
    assert_eq!((rt.state.track, rt.state.clip), (track, clip));
    assert_eq!(rt.state.selected().unwrap().id(), selected);

    press(rt, Key::Delete, Mods::NONE);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert_eq!(rt.state.edit.group, group);
    assert_eq!((rt.state.track, rt.state.clip), (track, clip));
    assert_eq!(rt.state.selected().unwrap().id(), selected);

    select_all(rt);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert_eq!(rt.state.edit.group, group);
    assert_eq!((rt.state.track, rt.state.clip), (track, clip));
    assert_eq!(rt.state.selected().unwrap().id(), selected);

    press(rt, Key::Command('z'), primary());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history);
    assert_eq!(rt.state.edit.group, group);
    assert_eq!((rt.state.track, rt.state.clip), (track, clip));
    assert_eq!(rt.state.selected().unwrap().id(), selected);
}

#[test]
fn welcome_shortcuts_cannot_edit_hidden_arrangement_document() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    rt.update(|s, _| s.welcome = Some(crate::welcome::State::default()));
    rt.frame(0.016);
    rt.update(|_, tx| tx.focus("welcome-enter", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("welcome-enter"));
    assert_hidden_arrangement_unchanged(&mut rt);
    Ok(())
}

#[test]
fn recovery_modal_shortcuts_cannot_edit_hidden_arrangement_document() -> anyhow::Result<()> {
    let (dir, mut rt) = mount(Page::Arrange)?;
    let source = dir.path().join("Recovered.rizz");
    Controller::create(&source)?;
    genuine_checkpoint(&source, 141.)?;
    let mut start_error = None;
    rt.update(|s, _| {
        let mut welcome = crate::welcome::State::default();
        welcome.start_scan(&[]);
        if let Err(error) = welcome.find_original(source.clone()) {
            start_error = Some(error);
        }
        s.welcome = Some(welcome);
    });
    anyhow::ensure!(start_error.is_none(), "{start_error:?}");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    loop {
        let mut collected = false;
        rt.update(|s, _| {
            collected = s
                .welcome
                .as_mut()
                .is_some_and(|welcome| welcome.collect_scan());
        });
        rt.invalidate();
        rt.frame(0.016);
        if rt.find("welcome-recovery-overlay").is_some() {
            break;
        }
        anyhow::ensure!(
            std::time::Instant::now() < deadline,
            "recovery offer never mounted: collected={collected}, notice={}",
            rt.state.notice
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    rt.update(|_, tx| tx.focus("welcome-recover-open", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("welcome-recover-open"));
    assert_hidden_arrangement_unchanged(&mut rt);
    Ok(())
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

fn replace_focused_path(rt: &mut Runtime<Studio>, field: &str, replacement: &str) {
    rt.click(field);
    let before = rt.state.song.doc().clone();
    let group = rt.state.edit.group.clone();
    let text = |rt: &Runtime<Studio>| {
        assert_eq!(rt.presented_focus_key(), Some(field));
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(field))
            .and_then(|e| e.text)
            .expect("mounted path field")
    };
    rt.paste("Old folder");
    press(rt, Key::End, Mods::NONE);
    assert!(text(rt).contains("Old folder"));
    select_all(rt);
    rt.paste(replacement);
    rt.frame(0.016);
    assert_eq!(text(rt), replacement);
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
}

#[test]
fn browser_select_all_replaces_audio_and_preset_paths() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    rt.update(crate::browser::import::open);
    rt.frame(0.016);
    rt.frame(0.016);
    replace_focused_path(&mut rt, "import-path", "Audio/夜 take.wav");
    rt.click("browser-user-bank");
    replace_focused_path(&mut rt, "user-preset-path", "Presets/夜 bank");
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn welcome_select_all_replaces_study_folder_paths() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Arrange)?;
    rt.update(|s, _| {
        let mut welcome = crate::welcome::State::default();
        welcome.start_scan(&[]);
        s.welcome = Some(welcome);
    });
    rt.frame(0.016);
    rt.click("welcome-examples");
    rt.click("study-tidemarks");
    replace_focused_path(&mut rt, "study-source", "Studies/夜 source");
    replace_focused_path(&mut rt, "study-destination", "Copies/夜 destination");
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
fn export_path_select_all_from_action_button_never_selects_clips() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Output)?;
    let before = rt.state.song.doc().clone();
    let group = rt.state.edit.group.clone();
    rt.click("render-path");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("export-path"));
    assert!(!field_text(&rt, "export-path").is_empty());
    rt.update(|_, tx| tx.focus("confirm-export", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("confirm-export"));

    select_all(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("export-path"));
    press(&mut rt, Key::Text("夜 export".into()), Mods::NONE);
    assert_eq!(field_text(&rt, "export-path"), "夜 export");
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    press(&mut rt, Key::Escape, Mods::NONE);
    rt.frame(0.016);
    assert!(rt.find("export-path").is_none());
    assert_eq!(rt.presented_focus_key(), Some("render-path"));
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn export_path_shortcuts_cannot_edit_hidden_arrangement_document() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Output)?;
    rt.click("render-path");
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("export-path"));
    assert!(!field_text(&rt, "export-path").is_empty());
    rt.update(|_, tx| tx.focus("confirm-export", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("confirm-export"));
    assert_hidden_arrangement_unchanged(&mut rt);
    Ok(())
}

#[test]
fn import_path_select_all_from_action_button_never_selects_clips() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Browser)?;
    let before = rt.state.song.doc().clone();
    let group = rt.state.edit.group.clone();
    rt.update(|s, tx| crate::browser::import::open(s, tx));
    rt.frame(0.016);
    rt.frame(0.016);
    if rt.file_dialog().is_some() {
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.frame(0.016);
    }
    assert_eq!(rt.presented_focus_key(), Some("import-path"));
    press(&mut rt, Key::Text("old import".into()), Mods::NONE);
    assert_eq!(field_text(&rt, "import-path"), "old import");
    rt.update(|_, tx| tx.focus("confirm-import", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("confirm-import"));

    select_all(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("import-path"));
    press(&mut rt, Key::Text("夜 import".into()), Mods::NONE);
    assert_eq!(field_text(&rt, "import-path"), "夜 import");
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));

    press(&mut rt, Key::Escape, Mods::NONE);
    assert!(rt.state.page == Page::Arrange);
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    assert_eq!(rt.state.edit.group, group);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn import_path_shortcuts_cannot_edit_hidden_arrangement_document() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount(Page::Browser)?;
    rt.update(|s, tx| crate::browser::import::open(s, tx));
    rt.frame(0.016);
    rt.frame(0.016);
    if rt.file_dialog().is_some() {
        rt.resolve_file_dialog(None).unwrap();
        rt.frame(0.016);
        rt.frame(0.016);
    }
    assert_eq!(rt.presented_focus_key(), Some("import-path"));
    press(&mut rt, Key::Text("old import".into()), Mods::NONE);
    assert_eq!(field_text(&rt, "import-path"), "old import");
    rt.update(|_, tx| tx.focus("confirm-import", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("confirm-import"));
    assert_hidden_arrangement_unchanged(&mut rt);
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

// ---------------------------------------------------------------------------
// UI01-U12: keyboard traversal measurements on the real Studio runtime.
// These tests mount production views and drive real Rune focus/Tab input.
// They intentionally avoid relying on the preview navigation-stop adapter.

fn mount_studio(
    page: Page,
    size: (f32, f32),
    setup: impl FnOnce(&mut Studio),
) -> anyhow::Result<(Staging, Runtime<Studio>)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let source = Controller::create(&dir.path().join("Draft.rizz"))?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.path().join("profile");
    s.ui_zoom = 1.;
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.append_midi(track)?;
    s.song.reindex();
    s.select_clip(0, 0);
    s.switch(page);
    setup(&mut s);
    let mut rt = studio_input(AppSpec::without_init("Studio", size, view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    Ok((dir, rt))
}

fn press_settle(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
}

fn press_shift_tab(rt: &mut Runtime<Studio>) {
    let mut event = KeyEvent::from(Key::Tab);
    event.mods.shift = true;
    rt.key(event.clone());
    rt.key_up(event);
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
}

fn focus_key(rt: &mut Runtime<Studio>, key: &str) {
    let key = key.to_owned();
    rt.update(move |_, tx| tx.focus(key.clone(), true));
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
}

// Reverse traversal starts at the arrangement, whose forward Tab toggles the
// bottom slot by design; Shift+Tab still walks the whole window without that
// command. This measures every real focus stop and catches lost/repeated focus.
fn shift_tab_cycle(rt: &mut Runtime<Studio>, start: &str, limit: usize) -> Vec<String> {
    focus_key(rt, start);
    assert_eq!(rt.presented_focus_key(), Some(start));
    let mut visited = vec![start.to_owned()];
    for _ in 0..limit {
        press_shift_tab(rt);
        let key = rt
            .presented_focus_key()
            .unwrap_or_else(|| panic!("focus lost during Shift+Tab traversal from {start}"))
            .to_owned();
        if key == start {
            return visited;
        }
        assert!(
            !visited.contains(&key),
            "Shift+Tab repeats {key} before returning to {start}: {visited:?}"
        );
        visited.push(key);
    }
    panic!("Shift+Tab traversal from {start} did not return within {limit} presses: {visited:?}");
}

fn active_descendant(rt: &Runtime<Studio>, root_key: &str) -> Option<String> {
    fn find(value: &serde_json::Value, root: &str) -> Option<String> {
        if value.get("key").and_then(|v| v.as_str()) == Some(root) {
            return value
                .get("activeDescendant")
                .and_then(|v| v.as_str())
                .map(str::to_owned);
        }
        value
            .get("children")?
            .as_array()?
            .iter()
            .find_map(|child| find(child, root))
    }
    find(&rt.accessibility_json(), root_key)
}

#[cfg(feature = "workspace-experimental")]
fn compose_strip_stops(rt: &Runtime<Studio>) -> Vec<String> {
    let elements = rt.elements();
    let Some(strip) = elements
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("wui-strip"))
    else {
        return Vec::new();
    };
    let prefix = format!("{}/", strip.path);
    elements
        .iter()
        .filter(|e| !e.exiting && !e.inert && e.focusable && e.path.starts_with(&prefix))
        .map(|e| e.key.clone().unwrap_or_default())
        .collect()
}

#[cfg(feature = "workspace-experimental")]
fn mount_workspace(size: (f32, f32)) -> anyhow::Result<(Staging, Runtime<Studio>)> {
    mount_studio(Page::Arrange, size, |s| {
        s.layout = Default::default();
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Editor;
        crate::workspace::open(s);
    })
}

#[test]
fn forge_dock_is_one_roving_stop_and_tab_leaves_to_neighbour() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount_studio(Page::Arrange, (1280., 720.), |s| {
        crate::tracks::create(s, crate::tracks::Create::Forge);
        crate::forge::open_first_editor(s);
        s.switch(Page::Arrange);
        s.layout = Default::default();
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Devices;
        s.layout
            .set_bottom_tab_height(crate::layout::BottomTab::Devices, 360.);
    })?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let (forge_stops, total, named) = {
        let elements = rt.elements();
        let live: Vec<_> = elements.iter().filter(|e| !e.exiting).collect();
        let root = live
            .iter()
            .find(|e| e.key.as_deref() == Some("forge-editor"))
            .expect("docked Forge editor mounted");
        assert_eq!(root.role, "toolbar");
        assert!(
            root.focusable && !root.inert,
            "Forge dock root is the one stop"
        );
        let stops: Vec<String> = live
            .iter()
            .filter(|e| !e.inert && e.focusable)
            .filter_map(|e| e.key.clone())
            .filter(|k| k.starts_with("forge-"))
            .collect();
        let total = live.iter().filter(|e| !e.inert && e.focusable).count();
        let named: Vec<String> = live
            .iter()
            .filter_map(|e| e.key.clone())
            .filter(|k| {
                matches!(
                    k.as_str(),
                    "forge-tab-Sound" | "forge-tab-Matrix" | "forge-tab-Perform"
                )
            })
            .collect();
        (stops, total, named)
    };
    assert_eq!(
        forge_stops,
        vec!["forge-editor".to_owned()],
        "Forge dock contributes exactly one keyboard stop"
    );
    assert_eq!(
        named.len(),
        3,
        "all Forge page controls stay present by name"
    );
    eprintln!("U12 forge dock 1280x720: forge_stops=1 window_focus_stops={total}");
    assert!(
        total <= 24,
        "window focus budget exceeded: {total} stops (limit 24)"
    );
    let initial_active = active_descendant(&rt, "forge-editor").expect("active descendant");
    focus_key(&mut rt, "forge-editor");
    assert_eq!(rt.presented_focus_key(), Some("forge-editor"));
    press_settle(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("forge-editor"));
    let moved = active_descendant(&rt, "forge-editor").expect("active descendant after Right");
    assert_ne!(
        moved, initial_active,
        "Right roves the dock's active control"
    );
    press_settle(&mut rt, Key::Left);
    assert_eq!(
        active_descendant(&rt, "forge-editor").as_deref(),
        Some(initial_active.as_str()),
        "Left returns to the original control"
    );
    press_settle(&mut rt, Key::Tab);
    let forward = rt.presented_focus_key().map(str::to_owned);
    assert!(
        forward.is_some()
            && forward.as_deref() != Some("forge-editor")
            && !forward.as_deref().unwrap_or_default().starts_with("forge-"),
        "Tab must leave the dock composite to a neighbour: {forward:?}"
    );
    press_shift_tab(&mut rt);
    assert_eq!(
        rt.presented_focus_key(),
        Some("forge-editor"),
        "Shift+Tab returns to the same dock stop"
    );
    assert_eq!(
        active_descendant(&rt, "forge-editor").as_deref(),
        Some(initial_active.as_str())
    );
    let cycle = shift_tab_cycle(&mut rt, "arrangement", 80);
    eprintln!(
        "U12 forge dock 1280x720 Shift+Tab cycle ({}): {:?}",
        cycle.len(),
        cycle
    );
    assert!(
        cycle.iter().any(|k| k == "forge-editor"),
        "Forge dock stays reachable: {cycle:?}"
    );
    assert!(cycle.iter().any(|k| k == "bottom-tabs"));
    assert!(cycle.iter().any(|k| k == "arrangement"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn bottom_tabs_and_actions_are_composite_stops_with_tab_handoff() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount_studio(Page::Arrange, (1280., 720.), |s| {
        s.layout = Default::default();
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Mixer;
        s.layout
            .set_bottom_tab_height(crate::layout::BottomTab::Mixer, 300.);
    })?;
    {
        let elements = rt.elements();
        let live: Vec<_> = elements.iter().filter(|e| !e.exiting).collect();
        let strip = live
            .iter()
            .find(|e| e.key.as_deref() == Some("bottom-tabs"))
            .expect("bottom-tabs mounted");
        assert_eq!(strip.role, "toolbar");
        assert!(strip.focusable && !strip.inert);
        let strip_prefix = format!("{}/", strip.path);
        assert_eq!(
            live.iter()
                .filter(|e| e.path.starts_with(&strip_prefix) && e.focusable && !e.inert)
                .count(),
            0,
            "tab faces are members, never separate keyboard stops"
        );
        for key in [
            "bottom-tab-editor",
            "bottom-tab-mixer",
            "bottom-tab-devices",
        ] {
            let face = live
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(!face.focusable, "{key} must not be a separate stop");
        }
        let actions = live
            .iter()
            .find(|e| e.key.as_deref() == Some("bottom-actions"))
            .expect("bottom-actions mounted on the Mixer tab");
        assert_eq!(actions.role, "toolbar");
        assert!(actions.focusable && !actions.inert);
        let actions_prefix = format!("{}/", actions.path);
        assert_eq!(
            live.iter()
                .filter(|e| e.path.starts_with(&actions_prefix) && e.focusable && !e.inert)
                .count(),
            0,
            "Zoom and Float share the one actions stop"
        );
        for key in ["bottom-zoom", "bottom-float"] {
            let face = live
                .iter()
                .find(|e| e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing {key}"));
            assert!(!face.focusable, "{key} is not a separate stop");
        }
        let total = live.iter().filter(|e| !e.inert && e.focusable).count();
        eprintln!("U12 bottom tabs Mixer 1280x720: window_focus_stops={total}");
    }
    focus_key(&mut rt, "bottom-tabs");
    assert_eq!(rt.presented_focus_key(), Some("bottom-tabs"));
    press_settle(&mut rt, Key::Right);
    assert_eq!(
        rt.state.bottom_tab_cursor,
        Some(crate::layout::BottomTab::Devices)
    );
    assert_eq!(
        rt.state.layout.bottom_tab,
        crate::layout::BottomTab::Mixer,
        "roving never activates the tab"
    );
    assert_eq!(rt.presented_focus_key(), Some("bottom-tabs"));
    press_settle(&mut rt, Key::Left);
    press_settle(&mut rt, Key::Enter);
    assert_eq!(rt.state.layout.bottom_tab, crate::layout::BottomTab::Mixer);
    press_settle(&mut rt, Key::Tab);
    assert_eq!(
        rt.presented_focus_key(),
        Some("bottom-actions"),
        "Tab from bottom-tabs reaches the single actions stop"
    );
    press_settle(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("bottom-actions"));
    let action = active_descendant(&rt, "bottom-actions").expect("actions active descendant");
    assert!(
        action == "bottom-zoom" || action == "bottom-float",
        "unexpected actions active descendant {action}"
    );
    press_settle(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("bottom-close"));
    press_shift_tab(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("bottom-actions"));
    press_shift_tab(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("bottom-tabs"));
    // Switch the dock to Editor from the keyboard and measure the full window.
    press_settle(&mut rt, Key::Left);
    press_settle(&mut rt, Key::Enter);
    assert_eq!(rt.state.layout.bottom_tab, crate::layout::BottomTab::Editor);
    let cycle = shift_tab_cycle(&mut rt, "arrangement", 80);
    eprintln!(
        "U12 bottom Editor 1280x720 Shift+Tab cycle ({}): {:?}",
        cycle.len(),
        cycle
    );
    for key in [
        "arrangement",
        "bottom-tabs",
        "bottom-close",
        "resize-bottom",
    ] {
        assert!(
            cycle.iter().any(|k| k == key),
            "Shift+Tab cycle missing {key}: {cycle:?}"
        );
    }
    assert!(
        !cycle.iter().any(|k| k.starts_with("bottom-tab-")),
        "tab faces never become independent stops: {cycle:?}"
    );
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compose_strip_is_one_roving_stop_and_every_tab_stays_reachable() -> anyhow::Result<()> {
    use crate::workspace_ui::Host;
    let (_dir, mut rt) = mount_workspace((1920., 1080.))?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let tabs: Vec<(String, String)> = rt
        .state
        .workspace_ui()
        .tabs
        .iter()
        .map(|t| (t.key.clone(), t.title.clone()))
        .collect();
    let count = tabs.len();
    assert!(count >= 10, "expected editor tabs, got {count}");
    let active_before = rt.state.workspace_ui().active.clone();
    let focus_start = rt.state.workspace_ui().focus;
    assert!(
        focus_start < count,
        "focus {focus_start} within {count} tabs"
    );
    let expected = |index: usize| format!("wui-tab-{}", tabs[index].0);
    let (visible, hidden) = {
        let elements = rt.elements();
        let live: Vec<_> = elements.iter().filter(|e| !e.exiting).collect();
        let list = live
            .iter()
            .find(|e| e.key.as_deref() == Some("wui-strip"))
            .expect("workspace tablist mounted");
        assert_eq!(list.role, "tablist");
        assert_eq!(list.label.as_deref(), Some("Workspace tabs"));
        let prefix = format!("{}/", list.path);
        let faces: Vec<_> = live
            .iter()
            .filter(|e| e.path.starts_with(&prefix) && e.role == "tab")
            .collect();
        assert!(
            faces.len() >= 2 && faces.len() <= count,
            "mounted faces: {}",
            faces.len()
        );
        for face in &faces {
            assert!(
                face.key
                    .as_deref()
                    .is_some_and(|k| k.starts_with("wui-tab-")),
                "tab face key {:?}",
                face.key
            );
            assert!(
                face.label.as_deref().is_some_and(|l| !l.is_empty()),
                "tab face label {:?}",
                face.key
            );
        }
        (faces.len(), count - faces.len())
    };
    assert!(
        hidden > 0,
        "fixture must exercise overflow: {visible} visible of {count}"
    );
    {
        let trigger = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("wui-overflow"))
            .expect("overflow trigger mounted");
        assert_eq!(trigger.role, "button");
        assert!(trigger.focusable && !trigger.inert);
        let label = trigger.label.clone().unwrap_or_default();
        assert!(
            label.contains(&hidden.to_string()),
            "overflow label {label:?}"
        );
    }
    let stops = compose_strip_stops(&rt);
    eprintln!(
        "U12 compose strip 1920x1080: tabs={count} visible={visible} hidden={hidden} inline_strip_focusables={} {:?}",
        stops.len(),
        stops
    );
    assert_eq!(
        stops,
        vec![expected(focus_start)],
        "the tab strip is one roving keyboard stop, not one per mounted face"
    );
    // Roving focus reaches every tab (including currently overflowed ones)
    // without activating; the focused face is always mounted inline.
    focus_key(&mut rt, &expected(focus_start));
    let mut index = focus_start;
    for _ in 0..count {
        press_settle(&mut rt, Key::Right);
        index = (index + 1) % count;
        assert_eq!(rt.state.workspace_ui().focus, index);
        assert_eq!(
            rt.state.workspace_ui().active.as_deref(),
            active_before.as_deref(),
            "arrows never activate a tab"
        );
        let key = expected(index);
        assert_eq!(
            rt.presented_focus_key(),
            Some(key.as_str()),
            "focus follows roving tab {key}"
        );
        assert_eq!(compose_strip_stops(&rt), vec![key.clone()]);
        assert!(
            rt.elements()
                .iter()
                .any(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()) && e.focusable),
            "roving tab {key} is mounted and focusable"
        );
    }
    let first_key = expected(0);
    press_settle(&mut rt, Key::End);
    let last_key = expected(count - 1);
    assert_eq!(rt.state.workspace_ui().focus, count - 1);
    assert_eq!(rt.presented_focus_key(), Some(last_key.as_str()));
    assert!(
        rt.find(&last_key).is_some(),
        "End reveals the last overflowed tab"
    );
    press_settle(&mut rt, Key::Home);
    assert_eq!(rt.state.workspace_ui().focus, 0);
    assert_eq!(rt.presented_focus_key(), Some(first_key.as_str()));
    press_settle(&mut rt, Key::Right);
    let automation_key = expected(1);
    assert_eq!(rt.presented_focus_key(), Some(automation_key.as_str()));
    press_settle(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.workspace_ui().active.as_deref(),
        Some(tabs[1].0.as_str())
    );
    assert!(crate::workspace::mounted(
        &rt.state,
        crate::workspace::Panel::Automation
    ));
    assert_eq!(
        rt.presented_focus_key(),
        Some(automation_key.as_str()),
        "Enter activates without dropping the roving tab focus"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    // One Tab leaves the single strip stop for the overflow action; Shift+Tab
    // returns to exactly the same roving face.
    press_settle(&mut rt, Key::Home);
    assert_eq!(rt.presented_focus_key(), Some(first_key.as_str()));
    press_settle(&mut rt, Key::Tab);
    let next = rt.presented_focus_key().map(str::to_owned);
    eprintln!("U12 compose strip 1920x1080: Tab from {first_key} -> {next:?}");
    assert_eq!(
        next.as_deref(),
        Some("wui-overflow"),
        "Tab leaves the single tab stop for the overflow action, not the next face"
    );
    press_shift_tab(&mut rt);
    assert_eq!(
        rt.presented_focus_key(),
        Some(first_key.as_str()),
        "Shift+Tab returns to the single roving tab stop"
    );
    // Pointer entry selects and focuses the clicked face; arrows continue from it.
    assert!(
        rt.find(&automation_key).is_some(),
        "automation face visible for pointer entry"
    );
    rt.click(&automation_key);
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(
        rt.state.workspace_ui().active.as_deref(),
        Some(tabs[1].0.as_str())
    );
    assert_eq!(rt.state.workspace_ui().focus, 1);
    assert_eq!(
        rt.presented_focus_key(),
        Some(automation_key.as_str()),
        "pointer click makes the clicked tab the focused roving stop"
    );
    press_settle(&mut rt, Key::Right);
    assert_eq!(rt.state.workspace_ui().focus, 2);
    let third_key = expected(2);
    assert_eq!(rt.presented_focus_key(), Some(third_key.as_str()));
    // Overflow popup: modal list of exactly the hidden tabs, Escape restores
    // the trigger, and choosing a hidden tab focuses the revealed inline face.
    let inline: Vec<String> = tabs
        .iter()
        .filter(|(k, _)| rt.find(&format!("wui-tab-{k}")).is_some())
        .map(|(k, _)| k.clone())
        .collect();
    let hidden_keys: Vec<String> = tabs
        .iter()
        .filter(|(k, _)| !inline.contains(k))
        .map(|(k, _)| k.clone())
        .collect();
    assert!(!hidden_keys.is_empty());
    rt.click("wui-overflow");
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.state.workspace_ui().overflow_open);
    let first_hidden_row = format!("wui-of-{}", hidden_keys[0]);
    assert_eq!(
        rt.presented_focus_key(),
        Some(first_hidden_row.as_str()),
        "overflow opens onto its first hidden row"
    );
    let rows = {
        let elements = rt.elements();
        let live: Vec<_> = elements.iter().filter(|e| !e.exiting).collect();
        let list = live
            .iter()
            .find(|e| e.key.as_deref() == Some("wui-overflow-list"))
            .expect("overflow list mounted");
        assert_eq!(list.role, "menu");
        let prefix = format!("{}/", list.path);
        let rows: Vec<String> = live
            .iter()
            .filter(|e| e.path.starts_with(&prefix) && e.role == "menuitem")
            .filter_map(|e| e.key.clone())
            .filter(|k| k.starts_with("wui-of-"))
            .collect();
        rows
    };
    let expected_rows: Vec<String> = hidden_keys.iter().map(|k| format!("wui-of-{k}")).collect();
    assert_eq!(
        rows, expected_rows,
        "overflow lists exactly the hidden tabs"
    );
    for k in &inline {
        assert!(
            rt.find(&format!("wui-of-{k}")).is_none(),
            "visible tab {k} is not duplicated in overflow"
        );
    }
    let mut covered = inline.clone();
    covered.extend(hidden_keys.clone());
    covered.sort();
    let mut wanted: Vec<String> = tabs.iter().map(|(k, _)| k.clone()).collect();
    wanted.sort();
    assert_eq!(
        covered, wanted,
        "inline faces plus overflow cover every tab exactly once"
    );
    press_settle(&mut rt, Key::Escape);
    assert!(!rt.state.workspace_ui().overflow_open);
    assert!(rt.find("wui-overflow-list").is_none());
    assert_eq!(
        rt.presented_focus_key(),
        Some("wui-overflow"),
        "Escape closes overflow and restores the trigger"
    );
    assert_eq!(
        rt.state.workspace_ui().active.as_deref(),
        Some(tabs[1].0.as_str()),
        "Escape changes no active editor"
    );
    rt.click("wui-overflow");
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.state.workspace_ui().overflow_open);
    press_settle(&mut rt, Key::End);
    let last_hidden = hidden_keys.last().cloned().unwrap();
    let last_hidden_row = format!("wui-of-{last_hidden}");
    assert_eq!(rt.presented_focus_key(), Some(last_hidden_row.as_str()));
    press_settle(&mut rt, Key::Enter);
    assert!(!rt.state.workspace_ui().overflow_open);
    assert!(rt.find("wui-overflow-list").is_none());
    assert_eq!(
        rt.state.workspace_ui().active.as_deref(),
        Some(last_hidden.as_str())
    );
    let panel = crate::workspace::Panel::from_key(&last_hidden).expect("hidden tab panel");
    assert!(crate::workspace::mounted(&rt.state, panel));
    let chosen_key = format!("wui-tab-{last_hidden}");
    assert_eq!(
        rt.presented_focus_key(),
        Some(chosen_key.as_str()),
        "choosing from overflow focuses the revealed inline tab"
    );
    assert!(rt.find(&chosen_key).is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    // Disabled tabs remain discoverable when the roving stop reaches them
    // and never activate.
    rt.update(|s, _| {
        s.workspace_ui_mut().tabs[0].disabled = Some("Unavailable for this test".into());
    });
    rt.settle_all();
    rt.frame(0.016);
    rt.frame(0.016);
    focus_key(&mut rt, &chosen_key);
    press_settle(&mut rt, Key::Home);
    assert_eq!(rt.state.workspace_ui().focus, 0);
    assert_eq!(
        rt.presented_focus_key(),
        Some(first_key.as_str()),
        "roving focus reaches a disabled tab to expose its reason"
    );
    let disabled_face = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(first_key.as_str()))
        .expect("disabled tab face mounted");
    assert!(
        disabled_face.focusable,
        "the roving disabled tab stays focusable while selected"
    );
    let active_for_disabled = rt.state.workspace_ui().active.clone();
    press_settle(&mut rt, Key::Enter);
    assert_eq!(
        rt.state.workspace_ui().active,
        active_for_disabled,
        "disabled tab never activates"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    // Global transport Space still works from a focused tab, and Space never
    // activates the tab. Existing entry/IME protections are unchanged.
    let active_before_space = rt.state.workspace_ui().active.clone();
    rt.state.pending = 0;
    let space = KeyEvent::from(Key::Text(" ".into()));
    rt.key(space.clone());
    rt.key_up(space);
    rt.frame(0.016);
    assert!(
        rt.state.pending > 0,
        "Space still reaches global transport from a focused tab"
    );
    assert_eq!(
        rt.state.workspace_ui().active,
        active_before_space,
        "Space never activates the tab"
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn compose_strip_compact_layout_keeps_one_stop_and_reveals_roving_focus() -> anyhow::Result<()> {
    use crate::workspace_ui::Host;
    let (_dir, mut rt) = mount_workspace((720., 840.))?;
    let tabs: Vec<String> = rt
        .state
        .workspace_ui()
        .tabs
        .iter()
        .map(|t| t.key.clone())
        .collect();
    let count = tabs.len();
    assert!(compose_strip_stops(&rt).len() <= 1);
    let start = rt.state.workspace_ui().focus;
    let start_key = format!("wui-tab-{}", tabs[start]);
    assert!(
        rt.find(&start_key).is_some(),
        "active tab mounted at 720x840"
    );
    assert_eq!(
        compose_strip_stops(&rt),
        vec![start_key.clone()],
        "one roving tab stop at compact width"
    );
    focus_key(&mut rt, &start_key);
    assert_eq!(rt.presented_focus_key(), Some(start_key.as_str()));
    let mut index = start;
    for _ in 0..count {
        press_settle(&mut rt, Key::Right);
        index = (index + 1) % count;
        let key = format!("wui-tab-{}", tabs[index]);
        assert_eq!(rt.state.workspace_ui().focus, index);
        assert_eq!(
            rt.presented_focus_key(),
            Some(key.as_str()),
            "compact roving focus reaches {key}"
        );
        let element = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key.as_str()))
            .unwrap_or_else(|| panic!("focused tab {key} must be mounted"));
        let [x, y, w, h] = element.rect;
        assert!(
            w > 0. && h > 0. && x >= -0.5 && x + w <= 720.5 && y >= -0.5 && y + h <= 840.5,
            "focused tab {key} clipped at 720x840: {x},{y},{w},{h}"
        );
        assert_eq!(
            compose_strip_stops(&rt),
            vec![key.clone()],
            "one roving tab stop at {key}"
        );
    }
    Ok(())
}

// ── FRONTEND W094.1 contract tests (items 2, 5, 7) ─────────────────────────
// Test-only additions. Every assertion below was first measured against the
// real focus path (probe-driven development); nothing here is assumed.

/// Item 2 — the keyboard focus path across dock pages is deliberate: switching
/// pages never strands focus on an unmounted page and never strands it
/// nowhere. Pointer-switching a bottom tab moves focus onto the tab strip
/// (the composite stop that owns the pages); full-page chords land on the
/// target page's own content.
#[test]
fn frontend_dock_page_switch_focus_is_deliberate() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount_studio(Page::Arrange, (1280., 720.), |s| {
        s.layout = Default::default();
        s.layout.bottom_open = true;
        s.layout.bottom_tab = crate::layout::BottomTab::Mixer;
        s.layout
            .set_bottom_tab_height(crate::layout::BottomTab::Mixer, 300.);
    })?;
    focus_key(&mut rt, "mix-bank");
    assert_eq!(rt.presented_focus_key(), Some("mix-bank"));
    rt.click("bottom-tab-devices");
    for _ in 0..4 {
        rt.frame(0.016);
    }
    rt.settle_all();
    rt.frame(0.016);
    assert_eq!(
        rt.presented_focus_key(),
        Some("bottom-tabs"),
        "switching the dock page must fall back to the strip, not strand"
    );
    // Full-page chords from inside dock content land on live page content.
    focus_key(&mut rt, "mix-bank");
    press(&mut rt, Key::Command('2'), primary());
    rt.settle_all();
    rt.frame(0.016);
    let landed = rt
        .presented_focus_key()
        .expect("focus must exist after ctrl+2");
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(landed)),
        "ctrl+2 focus target {landed} must be a live element"
    );
    assert_ne!(landed, "mix-bank", "unmounted dock focus must not persist");
    press(&mut rt, Key::Command('1'), primary());
    rt.settle_all();
    rt.frame(0.016);
    let back = rt
        .presented_focus_key()
        .expect("focus must exist after ctrl+1");
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(back)),
        "ctrl+1 focus target {back} must be a live element"
    );
    Ok(())
}

/// Item 5 — pop-out keyboard return: closing a floating panel whose window
/// holds keyboard focus returns focus to a live element of the main window,
/// never stranding it inside the closed float.
#[test]
fn frontend_popout_close_returns_focus_to_live_main_element() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Pop.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    let size = (1280., 800.);
    let mut rt = AppSpec::without_init("Studio", size, view)
        .with_state(s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    rt.update(|s, tx| crate::float::float(s, crate::float::Panel::Editor, tx));
    rt.frame(0.016);
    let key = crate::float::Panel::Editor.key();
    rt.with_window(key, |w| {
        w.window_focus(true);
        w.frame(0.016);
        w.update(|_, tx| tx.focus("float-dock", true));
        w.frame(0.016);
        assert_eq!(
            w.presented_focus_key(),
            Some("float-dock"),
            "precondition: focus inside the float"
        );
        w.update(|_, tx| tx.close_window());
        w.frame(0.016);
    })
    .ok_or_else(|| anyhow::anyhow!("floating editor window never mounted"))?;
    for _ in 0..4 {
        rt.frame(0.016);
    }
    rt.settle_all();
    rt.frame(0.016);
    assert!(
        !rt.state.layout.float_editor,
        "the panel must be re-docked after close"
    );
    let focus = rt
        .presented_focus_key()
        .expect("main window must hold a focus target after float close");
    assert!(
        rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some(focus)),
        "focus target {focus} must be a live main-window element"
    );
    assert!(
        !focus.starts_with("float-"),
        "focus must not linger inside the closed float: {focus}"
    );
    Ok(())
}

/// Item 7 — modal focus after resize: the dirty-project modal survives a
/// viewport resize (including a scale change) with keyboard focus stable on
/// the same control and the dialog fully inside the viewport.
#[test]
fn frontend_dirty_modal_focus_survives_resize() -> anyhow::Result<()> {
    let (_dir, mut rt) = mount_studio(Page::Arrange, (1280., 720.), |s| {
        s.layout = Default::default();
    })?;
    rt.state
        .song
        .ctl
        .append_midi(rt.state.song.doc().tracks()[0].id())?;
    rt.update(|s, tx| s.request(crate::session::Transition::Quit, tx));
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.find("unsaved").is_some(), "precondition: modal up");
    assert_eq!(rt.presented_focus_key(), Some("save-and-continue"));
    for (size, scale) in [
        ((911., 512.), 1.5f32),
        ((400., 300.), 1.),
        ((1280., 720.), 1.),
    ] {
        rt.set_viewport(size, scale);
        rt.frame(0.016);
        rt.frame(0.016);
        assert!(
            rt.find("unsaved").is_some(),
            "modal lost at {size:?}@{scale}"
        );
        assert_eq!(
            rt.presented_focus_key(),
            Some("save-and-continue"),
            "focus moved at {size:?}@{scale}"
        );
        let all = rt.elements();
        let dialog = all
            .iter()
            .find(|e| e.key.as_deref() == Some("unsaved"))
            .expect("dialog element");
        let (w, h) = (size.0 * 1., size.1);
        assert!(
            dialog.rect[0] >= 0.
                && dialog.rect[1] >= 0.
                && dialog.rect[0] + dialog.rect[2] <= w + 1.
                && dialog.rect[1] + dialog.rect[3] <= h + 1.,
            "dialog out of viewport at {size:?}@{scale}: {:?}",
            dialog.rect
        );
        // Every action button must be fully inside the dialog and viewport —
        // clipped buttons are unreachable buttons.
        for key in ["save-and-continue", "discard", "cancel-discard"] {
            if let Some(b) = all
                .iter()
                .find(|e| e.key.as_deref() == Some(key) && !e.exiting)
            {
                assert!(
                    b.rect[0] >= dialog.rect[0] - 1.
                        && b.rect[1] >= dialog.rect[1] - 1.
                        && b.rect[0] + b.rect[2] <= dialog.rect[0] + dialog.rect[2] + 1.
                        && b.rect[1] + b.rect[3] <= dialog.rect[1] + dialog.rect[3] + 1.,
                    "{key} clipped at {size:?}@{scale}: {:?} vs dialog {:?}",
                    b.rect,
                    dialog.rect
                );
                assert!(
                    b.rect[0] >= -1. && b.rect[0] + b.rect[2] <= w + 1.,
                    "{key} outside viewport at {size:?}@{scale}: {:?}",
                    b.rect
                );
            }
        }
    }
    Ok(())
}

/// Item 8 — command/menu equivalence: the same operation reached through the
/// command palette and through the menu bar must produce identical outcomes.
/// The two surfaces are hand-mirrored dispatchers (not structurally shared),
/// so this twin-session comparison is the drift guard.
#[test]
fn frontend_command_menu_equivalence() -> anyhow::Result<()> {
    use crate::commands;
    let fixture = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow-Mix.rizz.json");

    let boot = || -> anyhow::Result<Runtime<Studio>> {
        let mut rt = Runtime::new(
            Studio::new(Score::load(&fixture, true)?),
            crate::view,
            (1280., 1080.),
            Env::new(true, 1.),
        );
        rt.frame(0.);
        Ok(rt)
    };
    let key = |rt: &mut Runtime<Studio>, k: Key| {
        let event = KeyEvent::from(k);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
    };
    let type_text = |rt: &mut Runtime<Studio>, text: &str| {
        for ch in text.chars() {
            key(rt, Key::Text(ch.to_string()));
        }
    };

    // (palette query, menu key, state comparison)
    // Zoom in.
    let mut a = boot()?;
    let mut b = boot()?;
    a.update(|s, _| commands::open(s));
    a.frame(0.016);
    type_text(&mut a, "zoom in");
    key(&mut a, Key::Enter);
    a.frame(0.016);
    b.click("menu-view");
    b.frame(0.016);
    b.click("menu-zoom-in");
    b.frame(0.016);
    assert_eq!(a.state.zoom, b.state.zoom, "zoom-in diverged");
    assert!(a.state.zoom > 1, "zoom-in must zoom in");

    // Reset zoom / fit.
    for rt in [&mut a, &mut b] {
        rt.frame(0.016);
    }
    a.update(|s, _| commands::open(s));
    a.frame(0.016);
    type_text(&mut a, "fit song");
    key(&mut a, Key::Enter);
    a.frame(0.016);
    b.click("menu-view");
    b.frame(0.016);
    b.click("menu-zoom-fit");
    b.frame(0.016);
    assert_eq!(a.state.zoom, b.state.zoom, "zoom-fit diverged");
    assert_eq!(a.state.left, b.state.left, "zoom-fit scroll diverged");

    // Toggle follow playhead (twice — off then on).
    for round in 0..2 {
        a.update(|s, _| commands::open(s));
        a.frame(0.016);
        type_text(&mut a, "follow playhead");
        key(&mut a, Key::Enter);
        a.frame(0.016);
        b.click("menu-view");
        b.frame(0.016);
        assert!(
            b.find("menu-popup").is_some(),
            "view menu must open before follow round {round}"
        );
        if b.find("menu-follow").is_none() {
            let keys: Vec<_> = b
                .elements()
                .iter()
                .filter(|e| !e.exiting)
                .filter_map(|e| e.key.clone())
                .filter(|k| k.starts_with("menu-"))
                .collect();
            panic!("menu-follow missing round {round}; menu keys present: {keys:?}");
        }
        b.click("menu-follow");
        b.frame(0.016);
        assert_eq!(
            a.state.follow, b.state.follow,
            "follow diverged on round {round}"
        );
    }

    // Add audio track — document mutation must match exactly.
    let mut a = boot()?;
    let mut b = boot()?;
    a.update(|s, _| commands::open(s));
    a.frame(0.016);
    type_text(&mut a, "add audio");
    key(&mut a, Key::Enter);
    a.frame(0.016);
    b.state.switch(crate::session::Page::Arrange);
    b.frame(0.016);
    b.click("arrange-add-track");
    b.frame(0.016);
    b.click("menu-add-audio");
    b.frame(0.016);
    assert_eq!(
        a.state.song.doc().tracks().len(),
        b.state.song.doc().tracks().len(),
        "add-audio track count diverged"
    );
    assert_eq!(
        a.state.song.ctl.undo_stack().undo_len(),
        b.state.song.ctl.undo_stack().undo_len(),
        "add-audio undo depth diverged"
    );
    let names_a: Vec<_> = a
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.name().to_owned())
        .collect();
    let names_b: Vec<_> = b
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.name().to_owned())
        .collect();
    assert_eq!(names_a, names_b, "add-audio track naming diverged");
    Ok(())
}

/// Item 9 — offline missing-label inventory: every interactive element on the
/// core surfaces must carry an accessible name (label or computed name).
/// Interactive = focusable, or a control role. The inventory is exact output,
/// written to a file for the receipt; the assertion fails on any unnamed
/// interactive element inside FRONTEND-owned surfaces (welcome/dialogs).
#[test]
fn frontend_missing_label_inventory() -> anyhow::Result<()> {
    let mut report = String::new();
    let interactive = |e: &rune::ElementInfo| {
        !e.exiting
            && !e.inert
            && (e.focusable
                || matches!(
                    e.role,
                    "button"
                        | "checkbox"
                        | "radio"
                        | "tab"
                        | "menuitem"
                        | "slider"
                        | "spinbutton"
                        | "textbox"
                        | "link"
                        | "switch"
                ))
    };
    let unnamed = |e: &rune::ElementInfo| e.label.is_none() && e.accessible_name.is_none();

    let mut owned_missing: Vec<String> = Vec::new();
    let mut scan = |name: &str, rt: &Runtime<Studio>, report: &mut String, owned: bool| {
        let elements = rt.elements();
        let mut total = 0usize;
        let mut missing: Vec<String> = Vec::new();
        for e in elements.iter().filter(|e| interactive(e)) {
            total += 1;
            if unnamed(e) {
                missing.push(format!("  key={:?} role={} path={}", e.key, e.role, e.path));
            }
        }
        report.push_str(&format!(
            "{name}: {total} interactive, {} missing names\n",
            missing.len()
        ));
        for line in missing.iter().take(12) {
            report.push_str(line);
            report.push('\n');
        }
        if missing.len() > 12 {
            report.push_str(&format!("  … and {} more\n", missing.len() - 12));
        }
        if owned {
            owned_missing.extend(missing.iter().map(|m| format!("{name}{m}")));
        }
    };

    let (_dir, mut rt) = mount_studio(Page::Arrange, (1280., 720.), |s| {
        s.layout = Default::default();
        s.layout.bottom_open = true;
    })?;
    scan("arrange+bottom", &rt, &mut report, false);
    press(&mut rt, Key::Command('2'), primary());
    rt.settle_all();
    rt.frame(0.016);
    scan("mixer page", &rt, &mut report, false);
    press(&mut rt, Key::Command('1'), primary());
    rt.settle_all();
    rt.frame(0.016);
    // Dirty dialog up.
    rt.state
        .song
        .ctl
        .append_midi(rt.state.song.doc().tracks()[0].id())?;
    rt.update(|s, tx| s.request(crate::session::Transition::Quit, tx));
    rt.frame(0.016);
    rt.frame(0.016);
    scan("dirty dialog", &rt, &mut report, true);

    // Welcome screen (FRONTEND-owned) at both sizes.
    let seed_dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let seed = Controller::create(&seed_dir.path().join("Welcome.rizz"))?;
    for (label, size) in [
        ("welcome 1280x720", (1280., 720.)),
        ("welcome compact 560x360", (560., 360.)),
    ] {
        let mut ws = Studio::new(Score::load(&seed, true)?);
        ws.layout = Default::default();
        ws.welcome = Some(crate::welcome::State::default());
        let mut wrt = Runtime::new(ws, crate::view, size, Env::new(true, 1.));
        wrt.frame(0.);
        wrt.frame(0.016);
        scan(label, &wrt, &mut report, true);
    }
    std::fs::write("/tmp/label-inventory.txt", &report)?;
    eprintln!("{report}");
    assert!(
        owned_missing.is_empty(),
        "unnamed interactive elements in FRONTEND-owned surfaces: {owned_missing:?}"
    );
    Ok(())
}
