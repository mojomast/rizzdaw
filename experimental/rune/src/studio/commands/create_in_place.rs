//! Drive the actual Ctrl+K binding, focused search field and submit handler.
use super::*;
use crate::{
    layout::BottomTab,
    workspace::{self, Panel},
};
use rune::{AppSpec, Env, KeyEvent, Runtime};
use std::sync::Arc;

fn session(dir: &rizzdaw_cli::Staging) -> anyhow::Result<Runtime<Studio>> {
    let path = crate::Controller::create(&dir.path().join("Create.rizz"))?;
    arrange(Studio::new(crate::Score::load(&path, true)?))
}

fn arrange(mut s: Studio) -> anyhow::Result<Runtime<Studio>> {
    s.switch(Page::Arrange);
    s.layout.bottom_open = false;
    s.layout.bottom_tab = BottomTab::Mixer;
    s.layout.float_editor = false;
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", (1600., 920.), crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime((1600., 920.), Env::new(true, 1.));
    rt.frame(0.);
    Ok(rt)
}

fn key(rt: &mut Runtime<Studio>, k: Key) {
    let ev = KeyEvent::from(k);
    rt.key(ev.clone());
    rt.key_up(ev);
    rt.frame(0.016);
}

fn command(rt: &mut Runtime<Studio>, query: &str) {
    choose(rt, query, 0, 1);
}

fn choose(rt: &mut Runtime<Studio>, query: &str, row: usize, count: usize) {
    key(rt, Key::Command('k'));
    assert!(rt.find("command-search").is_some());
    for c in query.chars() {
        key(rt, Key::Text(c.to_string()));
    }
    assert_eq!(rt.state.commands.query.text, query);
    assert_eq!(rt.state.commands.results().len(), count, "{query}");
    for _ in 0..row {
        key(rt, Key::Down);
    }
    key(rt, Key::Enter);
    assert!(!rt.state.commands.is_open());
}

fn docked(s: &Studio, panel: Panel) {
    assert!(s.page == Page::Arrange, "{}", s.notice);
    assert!(workspace::mounted(s, panel), "{}", s.notice);
}

fn arrange_choice(rt: &mut Runtime<Studio>, row: &str) {
    rt.click("arrange-add-track");
    assert!(rt.find(row).is_some(), "missing {row}");
    rt.click(row);
    rt.frame(0.016);
    assert!(!rt.state.menus.is_open());
}

fn load_selected_audio(rt: &mut Runtime<Studio>) {
    use std::time::{Duration, Instant};
    docked(&rt.state, Panel::Grains);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-grains"));
    rt.click("grain-selected-clip");
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.find("grain-sources").is_none() {
        rt.update(|s, tx| {
            workspace::sync(s, tx);
        });
        rt.frame(0.016);
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        rt.find("grain-print").is_some(),
        cfg!(feature = "manifold-experimental")
    );
}

#[test]
fn arrange_granular_loads_selected_audio_without_creating_a_track() -> anyhow::Result<()> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.select_clip(0, 0);
    let mut rt = arrange(s)?;
    let before = rt.state.song.doc().clone();
    let clip = rt.state.selected().unwrap().id();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    arrange_choice(&mut rt, "menu-grains");
    load_selected_audio(&mut rt);
    assert_eq!(rt.state.selected().unwrap().id(), clip);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn arrange_adds_owned_instruments_and_opens_editors_without_edits() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    command(&mut rt, "compose");
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let blank = rt.state.song.doc().clone();
    arrange_choice(&mut rt, "menu-add-drums");
    docked(&rt.state, Panel::Drums);
    let drum = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(blank.track(drum.id()).is_none());
    assert!(
        rt.state
            .song
            .ctl
            .drum_rack(rt.state.selected().unwrap().id())
            .is_ok()
    );
    arrange_choice(&mut rt, "menu-add-forge");
    docked(&rt.state, Panel::Notes);
    let forge = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(forge.native_instrument().is_some_and(|slot| slot.enabled));
    assert_eq!(
        crate::Controller::midi_grid(rt.state.selected().unwrap())?.bars,
        4
    );
    #[cfg(feature = "manifold-experimental")]
    {
        arrange_choice(&mut rt, "menu-add-strings");
        docked(&rt.state, Panel::Strings);
        assert!(crate::typing::native_candidate(
            &rt.state.song.doc().tracks()[rt.state.track]
        ));
    }
    let created = rt.state.song.doc().clone();
    let track = rt.state.track;
    let adds = 2 + usize::from(cfg!(feature = "manifold-experimental"));
    assert_eq!(created.tracks().len(), blank.tracks().len() + adds);
    arrange_choice(&mut rt, "notes");
    docked(&rt.state, Panel::Notes);
    arrange_choice(&mut rt, "sampler");
    assert!(rt.state.page == Page::Sampler);
    assert_eq!(rt.state.track, track);
    assert!(Arc::ptr_eq(&created, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + adds);
    Ok(())
}

#[test]
fn palette_cancel_keeps_the_roving_tab_and_instrument_navigation_moves_it() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    command(&mut rt, "grain");
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-grains"));
    key(&mut rt, Key::Home);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    key(&mut rt, Key::Command('k'));
    key(&mut rt, Key::Text("forge".into()));
    assert_eq!(rt.presented_focus_key(), Some("command-search"));
    key(&mut rt, Key::Escape);
    // Focus and activation need not match: Esc must not activate Notes.
    docked(&rt.state, Panel::Grains);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    key(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-automation"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    command(&mut rt, "drum rack");
    docked(&rt.state, Panel::Drums);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-drums"));
    key(&mut rt, Key::Command('5'));
    docked(&rt.state, Panel::Notes);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[test]
fn ctrl_k_compose_keeps_new_instruments_and_selection_in_place() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    command(&mut rt, "compose");
    command(&mut rt, "compose");
    assert!(workspace::active(&rt.state));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    command(&mut rt, "drum rack");
    docked(&rt.state, Panel::Drums);
    let drum = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(before.track(drum.id()).is_none());
    assert!(
        rt.state
            .song
            .ctl
            .drum_rack(drum.clips()[rt.state.clip].id())
            .is_ok()
    );
    choose(&mut rt, "forge", 1, 2);
    docked(&rt.state, Panel::Notes);
    let forge = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(forge.native_instrument().is_some());
    assert!(crate::Controller::midi_grid(&forge.clips()[rt.state.clip]).is_ok());
    command(&mut rt, "audio track");
    docked(&rt.state, Panel::Notes);
    let audio = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(audio.clips().is_empty() && audio.native_instrument().is_none());
    assert_eq!(
        rt.state.song.doc().tracks().len(),
        before.tracks().len() + 3
    );
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 3);
    Ok(())
}

#[cfg(feature = "manifold-experimental")]
#[test]
fn ctrl_k_strings_opens_and_plucked_creates_one_editable_instrument() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    choose(&mut rt, "strings", 0, 2);
    docked(&rt.state, Panel::Strings);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    command(&mut rt, "Plucked String");
    docked(&rt.state, Panel::Strings);
    let selected = &rt.state.song.doc().tracks()[rt.state.track];
    assert!(before.track(selected.id()).is_none());
    assert!(crate::typing::native_candidate(selected));
    assert!(selected.clips().is_empty());
    assert!(rt.find("strings-workspace").is_some());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[cfg(feature = "manifold-experimental")]
#[test]
fn bow_search_distinguishes_open_from_add_and_undo() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let blank = rt.state.song.doc().clone();
    choose(&mut rt, "bowed", 0, 2);
    docked(&rt.state, Panel::Strings);
    assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));
    assert!(rt.state.notice.contains("Add Strings"));
    choose(&mut rt, "strings", 1, 2);
    let part = rt.state.song.doc().clone();
    let track = rt.state.track;
    assert!(crate::typing::native_candidate(&part.tracks()[track]));
    command(&mut rt, "grain");
    choose(&mut rt, "bow", 0, 2);
    docked(&rt.state, Panel::Strings);
    assert_eq!(rt.state.track, track);
    assert!(Arc::ptr_eq(&part, rt.state.song.doc()));
    command(&mut rt, "undo");
    assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));
    Ok(())
}

#[test]
fn grain_aliases_show_audio_guidance_and_preserve_forge_selection() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    command(&mut rt, "grain");
    assert!(rt.elements().iter().any(|e| {
        e.text
            .as_deref()
            .is_some_and(|t| t.contains("audio clip") && t.contains("Selected clip"))
    }));
    command(&mut rt, "add forge");
    let before = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip, rt.state.edit.group.clone());
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    for query in ["grains", "Granular"] {
        command(&mut rt, query);
        docked(&rt.state, Panel::Grains);
        assert!(rt.find("grain-selected-clip").is_some());
        assert!(rt.find("grain-prepare").is_none());
    }
    rt.click("compose-left");
    rt.settle_all();
    assert!(!workspace::mounted(&rt.state, Panel::Forge));
    choose(&mut rt, "forge", 0, 2);
    docked(&rt.state, Panel::Forge);
    docked(&rt.state, Panel::Grains);
    assert_eq!(rt.presented_focus_key(), Some("compose-forge"));
    assert!(rt.find("forge-edit").is_some());
    assert!(!crate::forge::editing(&rt.state));
    choose(&mut rt, "sample", 0, 2);
    assert!(rt.state.page == Page::Sampler);
    choose(&mut rt, "sample", 1, 2);
    docked(&rt.state, Panel::Grains);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    assert_eq!(
        (rt.state.track, rt.state.clip, rt.state.edit.group.clone()),
        selection
    );
    Ok(())
}

#[cfg(feature = "manifold-experimental")]
#[test]
fn ctrl_k_grain_selection_round_trip_returns_to_the_source_before_replacing_it()
-> anyhow::Result<()> {
    let (dir, song) = crate::forge::staged_afterglow()?;
    let mut s = Studio::new(song);
    s.paths.local = dir.path().join("profile");
    let mut rt = arrange(s)?;
    command(&mut rt, "add forge");
    let forge = rt.state.track;
    command(&mut rt, "add strings");
    let strings = rt.state.track;
    assert_ne!(strings, forge);
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.update(|s, _| s.select_clip(0, 0));
    command(&mut rt, "grain");
    load_selected_audio(&mut rt);
    rt.click("grain-start-more");
    rt.frame(0.016);
    assert!(rt.state.grain_preview_edited());
    for (track, command_name) in [(forge, "forge"), (strings, "strings")] {
        rt.update(|s, tx| {
            s.select_track(track);
            workspace::sync(s, tx);
        });
        rt.frame(0.016);
        choose(&mut rt, command_name, 0, 2);
        command(&mut rt, "grain");
        rt.update(|s, tx| {
            workspace::sync(s, tx);
        });
        rt.frame(0.016);
        assert_eq!(rt.state.track, track);
        assert!(rt.find("grain-return").is_some());
        assert!(rt.find("grain-print").is_none());
        command(&mut rt, "add forge");
        assert!(rt.state.notice.contains("Grains"), "{}", rt.state.notice);
        assert_eq!(rt.state.track, track);
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        rt.click("grain-return");
        rt.frame(0.016);
        assert_eq!((rt.state.track, rt.state.clip), (0, 0));
        assert!(rt.state.grain_preview_edited());
        assert!(rt.find("grain-phrase").is_some());
    }
    rt.update(|s, tx| {
        s.select_track(forge);
        workspace::sync(s, tx);
    });
    rt.frame(0.016);
    rt.click("grain-discard-paused");
    rt.frame(0.016);
    assert_eq!(rt.state.track, forge);
    assert!(!rt.state.grain_preview_edited());
    assert!(rt.find("grain-selected-clip").is_some());
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[cfg(feature = "manifold-experimental")]
#[test]
fn ctrl_k_grain_forge_strings_round_trip_keeps_owner_drafts_and_history() -> anyhow::Result<()> {
    use crate::{manifold::Host, native_part};

    let (dir, song) = crate::forge::staged_afterglow()?;
    let mut s = Studio::new(song);
    s.paths.local = dir.path().join("profile");
    let mut rt = arrange(s)?;
    let original = rt.state.song.doc().clone();
    command(&mut rt, "open forge");
    docked(&rt.state, Panel::Forge);
    assert!(Arc::ptr_eq(&original, rt.state.song.doc()));
    command(&mut rt, "add strings");
    docked(&rt.state, Panel::Strings);
    native_part::discovery::stage(&mut rt.state, "Glass Bow").unwrap();
    let strings = |s: &Studio| {
        let editor = s.manifold().editor.as_ref().unwrap();
        (editor.instance, editor.baseline_revision, editor.draft)
    };
    let draft = strings(&rt.state);
    assert!(native_part::draft_pending(&rt.state));

    // Select audio once, before loading Grain. The Strings draft still
    // belongs to its own part. Never prepare keys or start playback.
    rt.update(|s, _| s.select_clip(0, 0));
    command(&mut rt, "grain");
    load_selected_audio(&mut rt);
    rt.update(|_, tx| tx.focus("grain-phrase", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("grain-phrase"));
    rt.paste("64 - 67");
    rt.frame(0.016);
    assert!(rt.state.grain_preview_edited());
    rt.update(|_, tx| tx.focus("wui-tab-grains", true));
    rt.frame(0.016);

    let doc = rt.state.song.doc().clone();
    let owner = doc.tracks()[rt.state.track].id();
    let clip = rt.state.selected().unwrap().id();
    rt.state.edit.group.insert(clip);
    let group = rt.state.edit.group.clone();
    let history = |s: &Studio| {
        let stack = s.song.ctl.undo_stack();
        (
            s.song.ctl.document_revision(),
            stack.undo_len(),
            stack.redo_len(),
        )
    };
    let before = history(&rt.state);
    for (query, count, panel, focus, body) in [
        (
            "forge",
            2,
            Panel::Forge,
            "compose-forge",
            "compose-source-title",
        ),
        (
            "strings",
            2,
            Panel::Strings,
            "wui-tab-strings",
            "strings-status-hint",
        ),
        ("grain", 1, Panel::Grains, "wui-tab-grains", "grain-phrase"),
    ] {
        choose(&mut rt, query, 0, count);
        rt.update(|s, tx| {
            workspace::sync(s, tx);
        });
        rt.frame(0.016);
        docked(&rt.state, panel);
        assert_eq!(rt.presented_focus_key(), Some(focus));
        assert!(rt.find(body).is_some(), "missing {body}");
        assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(history(&rt.state), before);
        assert_eq!(doc.tracks()[rt.state.track].id(), owner);
        assert_eq!(rt.state.selected().unwrap().id(), clip);
        assert_eq!(rt.state.edit.group, group);
        assert_eq!(strings(&rt.state), draft);
        assert!(native_part::draft_pending(&rt.state));
        assert!(rt.state.grain_preview_edited());
        assert!(!crate::forge::editing(&rt.state));
        assert!(!crate::grain_panel::print_pending(&rt.state));
    }
    assert!(rt.find("grain-use-phrase").is_none());
    Ok(())
}

#[cfg(feature = "manifold-experimental")]
#[test]
fn menu_mnemonics_add_strings_and_reopen_both_tools() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click("menu-edit");
    key(&mut rt, Key::Text("p".into()));
    assert!(rt.state.page == Page::Notes);
    assert_eq!(rt.presented_focus_key(), Some("part-score"));
    let track = rt.state.track;
    assert!(crate::typing::native_candidate(
        &rt.state.song.doc().tracks()[track]
    ));
    for (letter, panel) in [("l", Panel::Grains), ("w", Panel::Strings)] {
        rt.click("menu-view");
        key(&mut rt, Key::Text(letter.into()));
        assert!(!rt.state.menus.is_open());
        docked(&rt.state, panel);
        let tab = format!("wui-tab-{}", panel.key());
        assert_eq!(rt.presented_focus_key(), Some(tab.as_str()));
        assert_eq!(rt.state.track, track);
    }
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[test]
fn chooser_preserves_standalone_pages_and_respects_floating_editor() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    rt.state.layout.float_editor = true;
    let before = rt.state.song.doc().clone();
    command(&mut rt, "open forge");
    assert!(rt.state.notice.contains("Dock the floating Editor"));
    assert!(rt.state.layout.float_editor && !workspace::active(&rt.state));
    command(&mut rt, "compose");
    assert!(rt.state.layout.float_editor && !workspace::active(&rt.state));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.state.layout.float_editor = false;
    tracks::create(&mut rt.state, Create::Forge);
    assert!(rt.state.page == Page::Notes);
    tracks::create(&mut rt.state, Create::Drums);
    assert!(rt.state.page == Page::Drums);
    #[cfg(feature = "manifold-experimental")]
    {
        tracks::create(&mut rt.state, Create::Strings);
        assert!(rt.state.page == Page::Notes);
    }
    Ok(())
}
