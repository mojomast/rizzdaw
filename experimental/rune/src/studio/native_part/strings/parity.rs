use super::*;
use crate::{Controller, Score, native_part};
use anyhow::Result;
use rizzdaw_cli::Staging;
use rune::{Env, Key, KeyEvent, Runtime};

fn studio(dir: &Staging) -> Result<Studio> {
    let path = Controller::create(&dir.path().join("Strings.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    capture_strings(&mut s);
    Ok(s)
}

fn compose(s: Studio) -> Runtime<Studio> {
    let mut rt = Runtime::new(
        s,
        |s, cx| workspace_view(s, cx, 760., 340.),
        (760., 340.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt
}

fn split(dir: &Staging) -> Result<Runtime<Studio>> {
    let mut s = studio(dir)?;
    s.switch(crate::Page::Arrange);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    s.layout.float_editor = false;
    crate::workspace::open(&mut s);
    native_part::open_editor(&mut s);
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx| {
            let p = crate::Palette::new(s.style, 1120., 768., 1.);
            crate::workspace::view(s, cx, &p, 1120., 360.)
        },
        (1120., 360.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.settle_all();
    rt.frame(0.016);
    Ok(rt)
}

#[test]
fn mounted_split_strings_plays_applied_keys_only_with_preview_focus() -> Result<()> {
    use crate::typing;
    use std::time::{Duration, Instant};

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = split(&dir)?;
    assert!(rt.state.page == crate::Page::Arrange);
    let before = rt.state.song.doc().clone();
    let a = KeyEvent::from(Key::Text("a".into()));
    rt.update(|s, tx| assert!(!crate::studio_key_capture(s, &a, tx)));
    let [left, top, width, height] = rt.presented("compose-pane-strings").unwrap().0;
    let [x, y, w, h] = rt.presented("strings-keys").unwrap().0;
    assert!(x >= left && x + w <= left + width && y >= top && y + h <= top + height);
    assert!(label(&rt, "strings-keys-map").contains("A W S E D F T G Y H U J K"));
    assert!(label(&rt, "strings-route").contains("track FX"));
    click(&mut rt, "strings-keys");
    rt.update(|s, tx| {
        assert!(tx.focus_within("strings-keys"));
        let mut chord = a.clone();
        chord.mods.ctrl = true;
        assert!(!crate::studio_key_capture(s, &chord, tx));
        assert!(crate::studio_key_capture(s, &a, tx));
    });
    let until = Instant::now() + Duration::from_secs(15);
    while !typing::ready(&rt.state) {
        assert!(Instant::now() < until, "{}", rt.state.notice);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(label(&rt, "strings-keys-map").contains("held A"));
    for (key, feedback) in [
        (Key::Right, "+1 semitone"),
        (Key::Left, "−1 semitone"),
        (Key::Down, "pitch centered"),
    ] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        assert!(rt.state.notice.contains(feedback));
        assert!(label(&rt, "strings-keys-map").contains("held A"));
        assert!(!draft_pending(&rt.state));
        assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    rt.update(|s, tx| {
        assert!(typing::up(s, &a, tx));
        assert!(!typing::up(s, &a, tx));
    });
    let key = current(&rt.state).unwrap().0.key.clone();
    click(&mut rt, &format!("wui-strings-{key}-presets"));
    click(&mut rt, "strings-preset-3");
    assert!(label(&rt, "strings-route").contains("Apply"));
    assert!(label(&rt, "strings-applied-attack").contains("Pluck"));
    assert!(label(&rt, "strings-draft-attack").contains("Bow"));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    click(&mut rt, "strings-keys");
    rt.update(|s, tx| {
        assert!(crate::studio_key_capture(s, &a, tx));
        tx.focus("strings-pressure", true);
    });
    rt.frame(0.016);
    rt.update(|s, tx| {
        typing::poll(s, tx);
        assert!(!typing::up(s, &a, tx));
        assert!(!crate::studio_key_capture(s, &a, tx));
    });
    assert!(draft_pending(&rt.state));
    Ok(())
}

#[test]
fn held_key_survives_live_brightness_edit_without_apply() -> Result<()> {
    use crate::typing;
    use std::time::{Duration, Instant};

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = split(&dir)?;
    let before = rt.state.song.doc().clone();
    let saved = current(&rt.state).unwrap().2.draft;
    rt.update(|s, _| {
        ui::dispatch(
            s,
            ui::Action::SetExact {
                param: 1,
                value: 0.4,
            },
        );
        workspace_sync(s);
    });
    let staged = current(&rt.state).unwrap().2.draft;
    assert_ne!(staged, saved);
    click(&mut rt, "strings-keys");
    // A failed update on an earlier monitor must not suppress the initial
    // edit on the replacement, even for exactly the same draft.
    rt.state.native.audition = Some((staged, false));
    let a = KeyEvent::from(Key::Text("a".into()));
    rt.update(|s, tx| assert!(crate::studio_key_capture(s, &a, tx)));
    let until = Instant::now() + Duration::from_secs(15);
    while !typing::ready(&rt.state) {
        assert!(Instant::now() < until, "{}", rt.state.notice);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    assert_eq!(rt.state.native.audition, Some((staged, true)));
    let edit = KeyEvent::from(Key::Text("2".into()));
    rt.key(edit.clone());
    rt.key_up(edit);
    rt.frame(0.016);
    let draft = current(&rt.state).unwrap().2.draft;
    assert!(draft[1] > staged[1]);
    assert_eq!(
        rt.state.native.audition,
        Some((draft, true)),
        "{}",
        rt.state.notice
    );
    assert!(label(&rt, "strings-keys-map").contains("held A"));
    assert!(draft_pending(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    let revision = current(&rt.state).unwrap().0.revision;
    rt.update(|s, _| perform(s, revision, ui::Action::Cancel));
    assert_eq!(rt.state.native.audition, None);
    assert_eq!(current(&rt.state).unwrap().2.draft, saved);
    rt.update(|s, tx| assert!(typing::up(s, &a, tx)));
    Ok(())
}

#[test]
fn compact_strings_presets_fit_default_split_and_keyboard_stages_last() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = split(&dir)?;
    let before = rt.state.song.doc().clone();
    let key = current(&rt.state).unwrap().0.key.clone();
    click(&mut rt, &format!("wui-strings-{key}-presets"));
    rt.settle_all();
    rt.frame(0.016);
    let [left, top, width, height] = rt.presented("compose-pane-strings").unwrap().0;
    for i in 0..5 {
        let [x, y, w, h] = rt.presented(&format!("strings-preset-{i}")).unwrap().0;
        assert!(
            x >= left && x + w <= left + width,
            "preset {i} outside pane"
        );
        assert!(y >= top && y + h <= top + height, "preset {i} clipped");
    }
    rt.update(|_, tx| tx.focus("strings-preset-4", true));
    rt.frame(0.016);
    let enter = KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(
        current(&rt.state).unwrap().0.preset.as_deref(),
        Some("Velvet Bow")
    );
    assert!(draft_pending(&rt.state));
    assert!(std::sync::Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn compact_strings_companion_respects_explicit_forge_and_track_selection() -> Result<()> {
    use crate::workspace::{self, Panel};
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = split(&dir)?;
    let owner = rt.state.track;
    assert!(rt.find("part-0-0").is_some());
    assert!(!workspace::mounted(&rt.state, Panel::Notes));
    assert!(
        !rt.elements()
            .iter()
            .any(|e| e.text.as_deref() == Some("No Forge instrument on this track"))
    );
    click(&mut rt, "compose-forge");
    assert!(workspace::maximized(&rt.state));
    assert!(workspace::mounted(&rt.state, Panel::Forge));
    assert!(rt.find("part-0-0").is_none());
    click(&mut rt, "compose-forge");
    assert_eq!(rt.state.track, owner);
    assert!(workspace::mounted(&rt.state, Panel::Strings));
    assert!(rt.find("part-0-0").is_some());
    let values = [3.5, 0.31, 0.6, 0.25, 0.44, 0.86, 0.5];
    draft(&mut rt.state, values);
    rt.update(|s, tx| {
        s.select_track(0);
        workspace::sync(s, tx);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(rt.state.track, 0);
    assert!(rt.find("part-0-0").is_none());
    rt.update(|s, tx| {
        s.select_track(owner);
        workspace::sync(s, tx);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(current(&rt.state).unwrap().2.draft, values);
    Ok(())
}

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.016);
}

fn label(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .iter()
        .find(|el| el.key.as_deref() == Some(key))
        .and_then(|el| el.text.clone())
        .unwrap_or_else(|| panic!("missing {key}"))
}

fn draft(s: &mut Studio, values: [f32; 7]) {
    let model = current(s).unwrap().0.clone();
    for (param, value) in values.into_iter().enumerate() {
        strip::dispatch_strings(
            s,
            strip::StringsAction::Set {
                strings: model.key.clone(),
                revision: model.revision,
                param,
                value,
            },
        );
    }
    assert_eq!(current(s).unwrap().2.draft, values);
}

#[test]
fn seven_real_bindings_and_five_presets_disclose_saved_and_proposed_attack() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compose(studio(&dir)?);
    for (index, adapter) in rizz_manifold_instrument::CONTROL_DESCRIPTORS
        .iter()
        .enumerate()
    {
        let (key, _, min, max, default, _) = strip::STRING_PARAMS[index];
        assert_eq!(adapter.kernel_id as usize, index + 1);
        assert_eq!(
            (key, min, max, default),
            (
                adapter.key,
                adapter.minimum,
                adapter.maximum,
                adapter.default
            )
        );
        assert_eq!(adapter.initially_automatable, index < 2);
    }
    let before = selected(&rt.state).unwrap().1;
    let presets = rizz_manifold_instrument::FACTORY_PRESETS;
    assert_eq!(current(&rt.state).unwrap().1.presets.len(), 5);
    for (i, preset) in presets.iter().enumerate() {
        let model = current(&rt.state).unwrap().0.clone();
        click(&mut rt, &format!("wui-strings-{}-presets", model.key));
        click(&mut rt, &format!("strings-preset-{i}"));
        let (model, _, _) = current(&rt.state).unwrap();
        assert_eq!(model.preset.as_deref(), Some(preset.name));
        assert_eq!(
            model.values,
            ui::descriptor::parse_core_state(preset.state_json).unwrap()
        );
        assert_eq!(label(&rt, "strings-applied-attack"), "Pluck · no bow");
        let expected = if matches!(preset.name, "Glass Bow" | "Velvet Bow") {
            "Bow · velocity controls pressure"
        } else {
            "Pluck · no bow"
        };
        assert_eq!(label(&rt, "strings-draft-attack"), expected);
        if draft_pending(&rt.state) {
            click(&mut rt, "strings-cancel");
        }
        assert_eq!(selected(&rt.state).unwrap().1, before);
    }
    Ok(())
}

#[test]
fn compose_pressure_keys_edit_the_bow_draft_and_disclose_silence() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compose(studio(&dir)?);
    let key = current(&rt.state).unwrap().0.key.clone();
    click(&mut rt, &format!("wui-strings-{key}-presets"));
    click(&mut rt, "strings-preset-3");
    click(&mut rt, "strings-apply");
    let before = selected(&rt.state).unwrap().1;
    assert_eq!(before.attack(), Attack::Bow);
    rt.update(|_, tx| tx.focus("strings-pressure", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("strings-pressure"));
    for (key, fine, expected) in [
        (Key::Delete, false, 0.),
        (Key::Right, false, 0.01),
        (Key::Up, true, 0.011),
        (Key::Backspace, false, 0.),
    ] {
        let mut event = KeyEvent::from(key);
        event.mods.shift = fine;
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        let pressure = current(&rt.state).unwrap().2.draft[4];
        assert!((pressure - expected).abs() < 1e-6);
        assert_eq!(
            label(&rt, "strings-draft-attack").contains("silent"),
            expected == 0.
        );
        assert_eq!(selected(&rt.state).unwrap().1, before);
    }
    click(&mut rt, "strings-apply");
    assert!(label(&rt, "strings-applied-attack").contains("silent"));
    Ok(())
}

#[test]
fn decline_and_refused_apply_preserve_the_full_draft_and_print_guard() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let (track, part) = selected(&s).unwrap();
    s.song.ctl.set_track_locked(track, true)?;
    workspace_sync(&mut s);
    let rev = s.song.ctl.document_revision();
    let values = [3.5, 0.31, 0.6, 0.25, 0.44, 0.86, 0.5];
    draft(&mut s, values);
    let key = current(&s).unwrap().0.key.clone();
    let mut rt = compose(s);
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck + bow");
    click(&mut rt, &format!("wui-strings-{key}-presets"));
    click(&mut rt, "strings-preset-3");
    click(&mut rt, "strings-keep");
    assert_eq!(current(&rt.state).unwrap().2.draft, values);
    click(&mut rt, "strings-apply");
    assert!(rt.state.notice.contains("Unlock"), "{}", rt.state.notice);
    let (_, panel, e) = current(&rt.state).unwrap();
    assert_eq!(e.draft, values);
    assert!(e.dirty(panel.instance(e.instance).unwrap()));
    assert_eq!(selected(&rt.state).unwrap().1, part);
    assert_eq!(rt.state.song.ctl.document_revision(), rev);
    assert!(label(&rt, "strings-print-reason").contains("Apply or cancel"));
    assert!(
        rt.elements()
            .iter()
            .any(|el| el.key.as_deref() == Some("strings-print") && el.disabled)
    );
    click(&mut rt, "strings-print");
    assert!(rt.state.native.job.is_none());
    Ok(())
}

#[test]
fn standalone_refused_apply_keeps_the_preset_and_editor_history() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.switch(crate::Page::Notes);
    let (track, _) = selected(&s).unwrap();
    s.song.ctl.set_track_locked(track, true)?;
    native_part::sync(&mut s);
    let before = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    let bound = s.native.bound;
    // Use the Notes panel path directly, bypassing Compose's perform().
    ui::dispatch(&mut s, ui::Action::SelectPreset(3));
    let panel = s.native.panel.as_ref().unwrap();
    let draft = panel.presets[3].values;
    let handle = panel.editor.as_ref().unwrap().instance;
    let applied = panel.instance(handle).unwrap().applied;
    ui::dispatch(&mut s, ui::Action::Apply);
    assert!(s.notice.contains("Unlock"), "{}", s.notice);
    native_part::sync(&mut s);
    assert!(std::sync::Arc::ptr_eq(&before, s.song.doc()));
    assert_eq!(s.song.ctl.document_revision(), revision);
    assert_eq!(s.native.bound, bound);
    let panel = s.native.panel.as_ref().unwrap();
    let editor = panel.editor.as_ref().unwrap();
    assert_eq!(editor.instance, handle);
    assert_eq!(editor.draft, draft);
    assert_eq!(editor.baseline_revision, revision);
    assert_eq!(panel.instance(handle).unwrap().applied, applied);
    assert!(editor.undo.is_empty() && editor.redo.is_empty());
    assert!(draft_pending(&s));
    let reason = panel.print_status().unwrap_err();
    assert!(reason.contains("Apply or cancel"));
    Ok(())
}

#[test]
fn numeric_entry_loses_focus_without_committing_or_discarding_other_controls() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let before = s.song.ctl.document_revision();
    let values = [4.25, 0.32, 0.35, 0.12, 0.38, 0.77, 1.];
    draft(&mut s, values);
    s.native.tone = true;
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx| {
            if s.native.tone {
                ui::panel::view(s, cx, s.direction().tokens(), false)
            } else {
                workspace_view(s, cx, 1024., 740.)
            }
        },
        (1024., 740.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    rt.update(|_, tx| tx.focus("manifold-param-decay", true));
    rt.frame(0.016);
    for key in [Key::Enter, Key::Text("99".into()), Key::Enter] {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        rt.frame(0.016);
        rt.frame(0.016);
    }
    assert_eq!(rt.presented_focus_key(), Some("manifold-entry-decay"));
    assert!(
        current(&rt.state)
            .unwrap()
            .2
            .entry
            .as_ref()
            .unwrap()
            .error
            .is_some()
    );
    rt.update(|_, tx| tx.focus("manifold-preset-search", true));
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("manifold-preset-search"));
    assert_eq!(current(&rt.state).unwrap().2.draft, values);
    rt.update(|s, _| {
        s.native.tone = false;
        workspace_sync(s);
    });
    rt.frame(0.016);
    click(&mut rt, "strings-resolve");
    assert!(current(&rt.state).unwrap().2.entry.is_none());
    assert_eq!(current(&rt.state).unwrap().2.draft, values);
    assert_eq!(rt.state.song.ctl.document_revision(), before);
    Ok(())
}

#[test]
fn mounted_native_part_status_print_keyboard_restore_and_stale_undo() -> Result<()> {
    use crate::workspace::{self, Panel};
    use crate::workspace_ui::native_part::{NativePartAction, NativePartHost};
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.switch(crate::Page::Arrange);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    s.layout.float_editor = false;
    workspace::open(&mut s);
    native_part::open_editor(&mut s);
    assert!(workspace::mounted(&s, Panel::Strings));
    assert!(!workspace::mounted(&s, Panel::Notes));
    let (track, part) = selected(&s).unwrap();
    let doc = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &doc,
        track,
        part.instance(),
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 60,
            velocity: 96,
            start: 0,
            duration: 960,
        }],
    )?;
    workspace_sync(&mut s);
    let score = selected(&s).unwrap().1;
    let key = format!("strings-{}-{track}-{}", s.session_id, part.instance());
    let root = format!("wui-np-{key}");
    let restore = format!("{root}-restore");
    let mut rt = compose(s);
    assert_eq!(label(&rt, &format!("{root}-identity")), "editable");
    assert_eq!(label(&rt, &format!("{root}-notes")), "1 notes · 1.0 beats");
    for suffix in ["print", "restore", "apply", "discard"] {
        assert!(rt.find(&format!("{root}-{suffix}")).is_none());
    }
    let [x, y, w, h] = rt.presented(&root).unwrap().0;
    assert!(x >= 0. && y >= 0. && x + w <= 494. && y + h <= 340.);
    for action in ["strings-cancel", "strings-apply", "strings-print"] {
        let [x, y, w, h] = rt.presented(action).unwrap().0;
        assert!(x >= 512. && y >= 0. && x + w <= 760. && y + h <= 340.);
    }
    click(&mut rt, "strings-print");
    assert_eq!(label(&rt, &format!("{root}-printstate")), "printing…");
    assert!(rt.find(&restore).is_none());
    let until = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while rt.state.native.job.is_some() {
        assert!(std::time::Instant::now() < until, "{}", rt.state.notice);
        rt.update(|s, tx| {
            native_part::poll(s, tx);
        });
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert_eq!(label(&rt, &format!("{root}-identity")), "printed");
    assert!(label(&rt, "strings-printed-route").contains("track FX"));
    assert!(rt.find("strings-keys").is_none());
    assert!(rt.find("strings-print").is_none());
    assert!(rt.find("part-restore").is_none());
    let printed = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    rt.update(|_, tx| tx.focus(restore.clone(), true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(restore.as_str()));
    let enter = KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert_eq!(rt.state.song.ctl.document_revision(), revision + 1);
    assert_eq!(selected(&rt.state).unwrap().1, score);
    assert!(rt.find("strings-print").is_some());
    assert!(rt.find("strings-keys").is_some());
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());
    rt.state
        .native_part_intent(NativePartAction::Restore { key, revision });
    assert!(std::sync::Arc::ptr_eq(&printed, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    Ok(())
}

#[test]
fn print_refusal_tracks_controller_then_click_uses_the_native_job() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compose(studio(&dir)?);
    let (track, part) = selected(&rt.state).unwrap();
    assert!(label(&rt, "strings-print-reason").contains("Add notes"));
    let old = current(&rt.state).unwrap().0.revision;
    let doc = rt.state.song.doc().clone();
    rt.state.song.ctl.replace_manifold_notes(
        &doc,
        track,
        part.instance(),
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 60,
            velocity: 96,
            start: 0,
            duration: 240,
        }],
    )?;
    rt.state.song.ctl.set_track_locked(track, true)?;
    rt.update(|s, _| {
        workspace_sync(s);
    });
    rt.frame(0.016);
    let error = rt
        .state
        .song
        .ctl
        .prepare_manifold_print(track, part.instance(), 1200)
        .err()
        .unwrap();
    assert_eq!(label(&rt, "strings-print-reason"), error.to_string());
    rt.state.song.ctl.set_track_locked(track, false)?;
    rt.update(|s, _| {
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert!(rt.find("strings-print-reason").is_none());
    request_print(&mut rt.state, old);
    assert!(rt.state.native.job.is_none());
    click(&mut rt, "strings-print");
    assert!(rt.state.native.job.is_some());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while rt.state.native.job.is_some() {
        assert!(std::time::Instant::now() < deadline);
        rt.update(|s, tx| {
            native_part::poll(s, tx);
        });
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(rt.state.song.doc().track(track).unwrap().clips().len(), 1);
    Ok(())
}

#[test]
fn tempo_stale_strings_print_allows_compose_restore_and_reprint_while_trimmed_stays_guarded()
-> Result<()> {
    use crate::workspace::{self, Panel};
    use rizz_engine::automation::{Point, Shape};
    use rizzdaw_rune::controller::manifold::{Attack, Lanes, Values};
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let (track, part) = selected(&s).unwrap();
    let instance = part.instance();
    let mut base = Values::default();
    base.bow_pressure = 0.58;
    let lanes = Lanes {
        decay: vec![Point {
            tick: 0,
            value: 3.0,
            shape: Shape::Linear,
        }],
        brightness: vec![Point {
            tick: 240,
            value: 0.65,
            shape: Shape::Linear,
        }],
    };
    let doc = s.song.doc().clone();
    s.song
        .ctl
        .apply_string_patch(&doc, track, instance, base, Attack::Bow)?;
    let doc = s.song.doc().clone();
    s.song
        .ctl
        .apply_manifold_edit(&doc, track, instance, base, lanes.clone())?;
    let doc = s.song.doc().clone();
    let notes = vec![super::super::Note {
        occurrence: 1,
        channel: 0,
        key: 62,
        velocity: 100,
        start: 0,
        duration: 480,
    }];
    s.song
        .ctl
        .replace_manifold_notes(&doc, track, instance, notes.clone())?;
    let ready = s
        .song
        .ctl
        .prepare_manifold_print(track, instance, 1440)?
        .render_native()?;
    s.song.ctl.commit_manifold_print(ready)?;
    let saved = dir.path().join("StringsTempo.rizz");
    s.song.ctl.save_as(&saved)?;
    drop(s);

    // Cold reopen in Compose Strings with Piano Roll unmounted.
    let mut s = Studio::new(crate::Score::load(&saved, true)?);
    let track_idx = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    s.select_track(track_idx);
    s.switch(crate::Page::Arrange);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    s.layout.float_editor = false;
    workspace::open(&mut s);
    native_part::open_editor(&mut s);
    assert!(workspace::mounted(&s, Panel::Strings));
    assert!(!workspace::mounted(&s, Panel::Notes));

    // Change project tempo: playback is stale, yet Compose Strings MUST keep Restore enabled.
    s.song.ctl.set_tempo(110.)?;
    assert!(s.song.ctl.play().unwrap_err().to_string().contains("Tempo"));
    workspace_sync(&mut s);
    let key = format!("strings-{}-{track}-{instance}", s.session_id);
    let restore = format!("wui-np-{key}-restore");
    let mut rt = compose(s);
    assert!(rt.find(&restore).is_some());
    assert!(rt.find("strings-printed-route").is_none());

    // Restore via the Compose Strings button recalls exact Bow attack, notes, and lanes.
    click(&mut rt, &restore);
    let (_, recalled) = selected(&rt.state).unwrap();
    assert!(!recalled.has_backing());
    assert_eq!(recalled.attack(), Attack::Bow);
    assert_eq!(recalled.base(), base);
    assert_eq!(recalled.lanes(), &lanes);
    assert_eq!(recalled.notes(), notes.as_slice());

    // Reprint at the new tempo and verify playback admission + undo/redo.
    click(&mut rt, "strings-print");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while rt.state.native.job.is_some() {
        assert!(std::time::Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            native_part::poll(s, tx);
        });
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(rt.state.song.ctl.play().is_ok());
    let _ = rt.state.song.ctl.stop();
    let clip = rt.state.song.doc().track(track).unwrap().clips()[0].id();

    // Trim the printed clip: edited backing MUST disable Restore so user edits are never dropped.
    rt.state
        .song
        .ctl
        .trim_clip(clip, rizz_core::edit::TrimEdge::End, -120)?;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_none());
    assert!(label(&rt, "strings-status-hint").contains("Backing changed"));
    Ok(())
}

#[test]
fn restore_blockers_explain_real_predicate_and_valid_restore_keeps_print_and_redo() -> Result<()> {
    use crate::workspace::{self, Panel};
    use crate::workspace_ui::native_part::{NativePartAction, NativePartHost};
    use rizzdaw_rune::controller::manifold::{Attack, Values};

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.switch(crate::Page::Arrange);
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    s.layout.float_editor = false;
    workspace::open(&mut s);
    native_part::open_editor(&mut s);
    assert!(workspace::mounted(&s, Panel::Strings));
    assert!(!workspace::mounted(&s, Panel::Notes));

    let (track, part) = selected(&s).unwrap();
    let instance = part.instance();
    let doc = s.song.doc().clone();
    let mut base = Values::default();
    base.bow_pressure = 0.55;
    s.song
        .ctl
        .apply_string_patch(&doc, track, instance, base, Attack::Bow)?;
    let doc = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &doc,
        track,
        instance,
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 64,
            velocity: 100,
            start: 0,
            duration: 960,
        }],
    )?;
    workspace_sync(&mut s);
    let score = selected(&s).unwrap().1;
    let key = format!("strings-{}-{track}-{instance}", s.session_id);
    let restore = format!("wui-np-{key}-restore");

    let mut rt = compose(s);
    click(&mut rt, "strings-print");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while rt.state.native.job.is_some() {
        assert!(std::time::Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            native_part::poll(s, tx);
        });
        std::thread::sleep(std::time::Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());
    let printed_clip = rt.state.song.doc().track(track).unwrap().clips()[0].id();
    let printed_media = rt.state.song.doc().track(track).unwrap().clips()[0].media();
    let stale_revision = rt.state.song.ctl.document_revision();

    // 1. Locked track blocks restore and explains the lock.
    rt.state.song.ctl.set_track_locked(track, true)?;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_none());
    assert!(label(&rt, "strings-status-hint").contains("Track is locked"));
    let locked_doc = rt.state.song.doc().clone();
    let locked_rev = rt.state.song.ctl.document_revision();
    rt.state.native_part_intent(NativePartAction::Restore {
        key: key.clone(),
        revision: locked_rev,
    });
    assert!(std::sync::Arc::ptr_eq(&locked_doc, rt.state.song.doc()));
    rt.state.song.ctl.set_track_locked(track, false)?;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());

    // 2. Extra clip on the track blocks restore and explains extra clips.
    rt.state.song.ctl.duplicate_clip(printed_clip)?;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_none());
    assert!(label(&rt, "strings-status-hint").contains("extra clips"));
    let extra_doc = rt.state.song.doc().clone();
    let extra_rev = rt.state.song.ctl.document_revision();
    rt.state.native_part_intent(NativePartAction::Restore {
        key: key.clone(),
        revision: extra_rev,
    });
    assert!(std::sync::Arc::ptr_eq(&extra_doc, rt.state.song.doc()));
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());

    // 3. Changed backing (trimmed clip) blocks restore and explains backing change.
    rt.state
        .song
        .ctl
        .trim_clip(printed_clip, rizz_core::edit::TrimEdge::End, -120)?;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_none());
    assert!(label(&rt, "strings-status-hint").contains("Backing changed"));
    let trimmed_doc = rt.state.song.doc().clone();
    let trimmed_rev = rt.state.song.ctl.document_revision();
    rt.state.native_part_intent(NativePartAction::Restore {
        key: key.clone(),
        revision: trimmed_rev,
    });
    assert!(std::sync::Arc::ptr_eq(&trimmed_doc, rt.state.song.doc()));
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());

    // 4. Pending Strings draft on another track blocks restore and explains the draft.
    let doc_for_second = rt.state.song.doc().clone();
    let second_track = rt.state.song.ctl.add_manifold_track(&doc_for_second)?;
    let second_idx = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == second_track)
        .unwrap();
    let first_idx = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    rt.state.track = second_idx;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    draft(&mut rt.state, [0.4, 0.7, 0.25, 0.15, 0.2, 0.5, 0.75]);
    assert!(super::super::draft_pending(&rt.state));
    rt.state.track = first_idx;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_none());
    let hint = label(&rt, "strings-status-hint");
    let owner = rt.state.song.doc().track(second_track).unwrap().name();
    assert!(
        hint.contains(&format!("Pending draft on {owner}")),
        "{hint}"
    );
    assert!(hint.contains("Apply or Discard"), "{hint}");
    let draft_doc = rt.state.song.doc().clone();
    let draft_rev = rt.state.song.ctl.document_revision();
    rt.state.native_part_intent(NativePartAction::Restore {
        key: key.clone(),
        revision: draft_rev,
    });
    assert!(std::sync::Arc::ptr_eq(&draft_doc, rt.state.song.doc()));
    rt.state.track = second_idx;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    click(&mut rt, "strings-cancel");
    assert!(!super::super::draft_pending(&rt.state));
    rt.state.track = first_idx;
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&restore).is_some());

    // 5. Stale revision is rejected without mutating document or redo stack.
    // Undo the second track creation so can_redo() is true, then fire a stale revision.
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    let before_stale = rt.state.song.doc().clone();
    rt.state.native_part_intent(NativePartAction::Restore {
        key: key.clone(),
        revision: stale_revision,
    });
    assert!(std::sync::Arc::ptr_eq(&before_stale, rt.state.song.doc()));
    assert!(rt.state.song.ctl.undo_stack().can_redo());

    // 6. Valid restore recovers exact score, preserves printed media, and supports undo/redo.
    click(&mut rt, &restore);
    let (_, restored) = selected(&rt.state).unwrap();
    assert!(!restored.has_backing());
    assert_eq!(restored, score);
    assert!(
        rt.state.song.doc().media().contains_key(&printed_media),
        "printed WAV media remains in document media table for undo"
    );

    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(selected(&rt.state).unwrap().1.has_backing());
    assert!(rt.state.song.ctl.undo_stack().can_redo());

    rt.update(|s, tx| {
        s.run(|c| c.redo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().1, score);
    assert!(rt.state.song.doc().media().contains_key(&printed_media));
    Ok(())
}

#[test]
fn saved_vs_proposed_pick_bow_silent_bow_apply_discard_and_reopened_sound() -> Result<()> {
    use rizzdaw_rune::controller::manifold::Attack;

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let (track, part) = selected(&s).unwrap();
    let instance = part.instance();
    let doc = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &doc,
        track,
        instance,
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 62,
            velocity: 100,
            start: 0,
            duration: 480,
        }],
    )?;
    workspace_sync(&mut s);

    let mut rt = compose(s);
    let key = current(&rt.state).unwrap().0.key.clone();
    let strip_key = format!("wui-strings-{key}-strip");
    let presets_key = format!("wui-strings-{key}-presets");

    // Initial clean state: saved == proposed, no arrows.
    let initial = label(&rt, "strings-excitation-readout");
    assert!(
        initial.contains("Pick 0.220") && initial.contains("Bow 0.000"),
        "{initial}"
    );
    assert!(!initial.contains("->"), "{initial}");

    // 1. Drag excitation strip (pickPosition) and bow pressure slider -> saved vs proposed exposed.
    let [sx, sy, sw, sh] = rt.presented(&strip_key).unwrap().0;
    rt.pointer_down(sx + sw * 0.75, sy + sh * 0.5);
    rt.pointer_up(sx + sw * 0.75, sy + sh * 0.5);
    rt.frame(0.016);
    let [px, py, pw, ph] = rt.presented("strings-pressure").unwrap().0;
    rt.pointer_down(px + pw * 0.55, py + ph * 0.5);
    rt.pointer_up(px + pw * 0.55, py + ph * 0.5);
    rt.frame(0.016);

    let dragged = label(&rt, "strings-excitation-readout");
    assert!(dragged.contains("Pick 0.220 ->"), "{dragged}");
    assert!(dragged.contains("Bow 0.000 ->"), "{dragged}");
    let strip_label = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some(strip_key.as_str()))
        .and_then(|e| e.label)
        .unwrap_or_default();
    assert!(strip_label.contains("Pick 0.220 ->"), "{strip_label}");
    assert!(
        rt.elements().iter().any(|e| e
            .text
            .as_deref()
            .is_some_and(|t| t.contains("(saved 0.000)"))),
        "bow pressure slider must display saved pressure alongside proposed pressure"
    );

    // Discard restores exact saved pick and bow pressure without mutating the document.
    let before_discard = rt.state.song.doc().clone();
    click(&mut rt, "strings-cancel");
    assert!(std::sync::Arc::ptr_eq(&before_discard, rt.state.song.doc()));
    let after_discard = label(&rt, "strings-excitation-readout");
    assert!(
        after_discard.contains("Pick 0.220")
            && after_discard.contains("Bow 0.000")
            && !after_discard.contains("->"),
        "{after_discard}"
    );

    // 2. Stage a Bow factory preset -> saved Pluck vs proposed Bow + excitation diff, then Apply.
    click(&mut rt, &presets_key);
    let bow_preset = current(&rt.state)
        .unwrap()
        .1
        .presets
        .iter()
        .position(|p| p.values[4] > 0.2)
        .expect("factory bow preset");
    click(&mut rt, &format!("strings-preset-{bow_preset}"));
    assert!(label(&rt, "strings-applied-attack").contains("Pluck"));
    assert!(label(&rt, "strings-draft-attack").contains("Bow"));
    assert!(label(&rt, "strings-excitation-readout").contains("Bow 0.000 ->"));
    click(&mut rt, "strings-apply");
    let (_, applied_bow) = selected(&rt.state).unwrap();
    assert_eq!(applied_bow.attack(), Attack::Bow);
    assert!(applied_bow.base().bow_pressure > 0.2);
    assert!(label(&rt, "strings-applied-attack").contains("Bow · velocity controls pressure"));

    // 3. Reset bow pressure to 0.0 via Delete while in Bow attack -> Silent Bow disclosed.
    rt.update(|_, tx| tx.focus("strings-pressure", true));
    rt.frame(0.016);
    let del = KeyEvent::from(Key::Delete);
    rt.key(del.clone());
    rt.key_up(del);
    rt.frame(0.016);
    let silent_proposed = label(&rt, "strings-excitation-readout");
    assert!(
        silent_proposed.contains("-> 0.000") && silent_proposed.contains("silent Bow"),
        "{silent_proposed}"
    );
    assert!(label(&rt, "strings-draft-attack").contains("Bow · silent at zero pressure"));

    // Apply silent Bow and verify actual rendered audio is silent.
    click(&mut rt, "strings-apply");
    let silent_applied = label(&rt, "strings-excitation-readout");
    assert!(
        silent_applied.contains("Bow 0.000") && silent_applied.contains("silent Bow"),
        "{silent_applied}"
    );
    let (_, silent_part) = selected(&rt.state).unwrap();
    assert_eq!(silent_part.attack(), Attack::Bow);
    assert_eq!(silent_part.base().bow_pressure, 0.0);
    let render_pcm = |ctl: &mut crate::Controller| -> Result<Vec<f32>> {
        let prepared = ctl
            .prepare_manifold_print(track, instance, 1920)?
            .render_native()?;
        let clip = ctl.commit_manifold_print(prepared)?;
        let media = ctl
            .project()
            .track(track)
            .unwrap()
            .clip(clip)
            .unwrap()
            .media();
        let samples = ctl
            .native_audio(media)
            .unwrap()
            .channels()
            .iter()
            .flat_map(|ch| ch.iter().copied())
            .collect();
        ctl.undo()?;
        Ok(samples)
    };
    let silent_samples = render_pcm(&mut rt.state.song.ctl)?;
    let silent_peak = silent_samples
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    assert!(
        silent_peak <= 1e-6,
        "silent Bow must render silence, got peak {silent_peak}"
    );
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);

    // 4. Drag bow pressure + pick position to audible Bow, Apply, Save, Cold Reopen, compare PCM.
    let strip_key = format!("wui-strings-{}-strip", current(&rt.state).unwrap().0.key);
    let [sx, sy, sw, sh] = rt.presented(&strip_key).unwrap().0;
    rt.pointer_down(sx + sw * 0.65, sy + sh * 0.5);
    rt.pointer_up(sx + sw * 0.65, sy + sh * 0.5);
    rt.frame(0.016);
    let [px, py, pw, ph] = rt.presented("strings-pressure").unwrap().0;
    rt.pointer_down(px + pw * 0.60, py + ph * 0.5);
    rt.pointer_up(px + pw * 0.60, py + ph * 0.5);
    rt.frame(0.016);
    click(&mut rt, "strings-apply");
    let (_, audible_part) = selected(&rt.state).unwrap();
    assert_eq!(audible_part.attack(), Attack::Bow);
    assert!(audible_part.base().bow_pressure > 0.4);
    let before_samples = render_pcm(&mut rt.state.song.ctl)?;
    let before_peak = before_samples
        .iter()
        .copied()
        .map(f32::abs)
        .fold(0.0_f32, f32::max);
    assert!(
        before_peak > 0.01,
        "audible Bow must render audio, got peak {before_peak}"
    );

    let project_path = dir.path().join("StringsI4.rizz");
    assert!(rt.state.song.ctl.save_as_verified(&project_path)?.is_some());
    drop(rt);

    // Cold reopen: verify exact pick, bow pressure, attack, and bit-identical rendered sound.
    let mut reopened = Studio::new(crate::Score::load(&project_path, true)?);
    reopened.select_track(
        reopened
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap(),
    );
    workspace_sync(&mut reopened);
    let (_, reopened_part) = selected(&reopened).unwrap();
    assert_eq!(reopened_part, audible_part);
    let after_samples = render_pcm(&mut reopened.song.ctl)?;
    assert_eq!(before_samples, after_samples);
    Ok(())
}

#[test]
fn two_strings_parts_distinguish_pending_draft_across_reorder_lock_history_fork_cancel_and_apply()
-> anyhow::Result<()> {
    use crate::workspace::{self, Panel};
    let score_digest = |s: &Studio, track: rizz_core::TrackId| -> anyhow::Result<String> {
        let super::super::Source::Native(part) = super::super::inspect(s.song.doc(), track, true)?
        else {
            anyhow::bail!("Expected native Strings part on {track}");
        };
        let bytes =
            serde_json::to_vec(&(part.instance(), part.attack(), part.base(), part.notes()))?;
        Ok(blake3::hash(&bytes).to_hex().to_string())
    };
    let track_index = |s: &Studio, id: rizz_core::TrackId| -> usize {
        s.song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .unwrap()
    };

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("TwoParts.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, Panel::Strings);

    // Create Track A and Track B with distinct names and distinct notes.
    let snap = s.song.doc().clone();
    let track_a = s.song.ctl.add_manifold_track(&snap)?;
    s.song.ctl.rename_track(track_a, "Strings A".into())?;
    let snap = s.song.doc().clone();
    let track_b = s.song.ctl.add_manifold_track(&snap)?;
    s.song.ctl.rename_track(track_b, "Strings B".into())?;
    s.song.reindex();

    let super::super::Source::Native(part_a0) = super::super::inspect(s.song.doc(), track_a, true)?
    else {
        unreachable!()
    };
    let super::super::Source::Native(part_b0) = super::super::inspect(s.song.doc(), track_b, true)?
    else {
        unreachable!()
    };
    let dev_a = part_a0.instance();
    let dev_b = part_b0.instance();
    assert_ne!(track_a, track_b);
    assert_ne!(dev_a, dev_b);

    let snap = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &snap,
        track_a,
        dev_a,
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 60,
            velocity: 96,
            start: 0,
            duration: 960,
        }],
    )?;
    let snap = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &snap,
        track_b,
        dev_b,
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 67,
            velocity: 100,
            start: 480,
            duration: 960,
        }],
    )?;
    s.song.reindex();

    let digest_a0 = score_digest(&s, track_a)?;
    let digest_b0 = score_digest(&s, track_b)?;
    assert_ne!(digest_a0, digest_b0);

    // 1. Create a pending draft on Track A in Compose Strings.
    let idx_a = track_index(&s, track_a);
    s.select_track(idx_a);
    workspace_sync(&mut s);
    let mut rt = compose(s);
    let rev_a_before = rt.state.native.strings.model.as_ref().unwrap().revision;
    let model_key = rt.state.native.strings.model.as_ref().unwrap().key.clone();
    click(&mut rt, &format!("wui-strings-{model_key}-presets"));
    click(&mut rt, "strings-preset-1");
    assert!(draft_pending(&rt.state));
    let draft_rev = rt.state.native.strings.model.as_ref().unwrap().revision;
    assert_ne!(draft_rev, rev_a_before);

    // 2. Select Track B: Compose Strings must distinguish pending A from applied B and hide Apply.
    let idx_b = track_index(&rt.state, track_b);
    rt.update(|s, _| {
        s.select_track(idx_b);
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert!(rt.find("strings-apply").is_none());
    let hint_b = label(&rt, "strings-status-hint");
    assert!(
        hint_b.contains("Pending draft on Strings A")
            && hint_b.contains("viewing applied Strings B"),
        "unexpected hint on B: {hint_b}"
    );
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);

    // 3. Track reorder: swap A and B indices; pending owner must still resolve to A by TrackId,
    //    and stale Apply cannot retarget to B.
    let new_idx_for_a = track_index(&rt.state, track_b);
    rt.update(|s, _| {
        s.song.ctl.reorder_track(track_a, new_idx_for_a).unwrap();
        s.song.reindex();
        let b_now = track_index(s, track_b);
        s.select_track(b_now);
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert_ne!(track_index(&rt.state, track_a), idx_a);
    assert!(draft_pending(&rt.state));
    assert!(rt.find("strings-apply").is_none());
    let hint_after_reorder = label(&rt, "strings-status-hint");
    assert!(
        hint_after_reorder.contains("Pending draft on Strings A")
            && hint_after_reorder.contains("viewing applied Strings B"),
        "unexpected hint after reorder: {hint_after_reorder}"
    );
    // Stale Apply while viewing B must be a no-op.
    perform(&mut rt.state, draft_rev, ui::Action::Apply);
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);

    // 4. Return to A (at its new index), reload stale editor, lock A, and verify locked Apply refuses cleanly.
    let a_now = track_index(&rt.state, track_a);
    rt.update(|s, _| {
        s.select_track(a_now);
        workspace_sync(s);
    });
    rt.frame(0.016);
    // Reorder advanced document revision so the old draft is marked stale; resolve/reload then make a fresh draft.
    if rt.find("strings-resolve").is_some() {
        click(&mut rt, "strings-resolve");
    }
    let model_key = rt.state.native.strings.model.as_ref().unwrap().key.clone();
    click(&mut rt, &format!("wui-strings-{model_key}-presets"));
    click(&mut rt, "strings-preset-1");
    assert!(draft_pending(&rt.state));
    rt.state.song.ctl.set_track_locked(track_a, true)?;
    rt.state.song.reindex();
    let rev_locked = rt.state.native.strings.model.as_ref().unwrap().revision;
    perform(&mut rt.state, rev_locked, ui::Action::Apply);
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);
    rt.state.song.ctl.set_track_locked(track_a, false)?;
    rt.state.song.reindex();

    // 5. History fork + Cancel preserves B and controller redo stack.
    rt.update(|s, _| {
        s.song.ctl.set_tempo(128.).unwrap();
        s.song.ctl.undo().unwrap();
        s.song.reindex();
        workspace_sync(s);
    });
    rt.frame(0.016);
    let redo_before_cancel = rt.state.song.ctl.undo_stack().redo_len();
    assert!(redo_before_cancel >= 1);
    if rt.find("strings-resolve").is_some() {
        click(&mut rt, "strings-resolve");
    } else if rt.find("strings-cancel").is_some() {
        click(&mut rt, "strings-cancel");
    }
    assert!(!draft_pending(&rt.state));
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);
    assert_eq!(
        rt.state.song.ctl.undo_stack().redo_len(),
        redo_before_cancel
    );

    // 6. Valid Apply once on A: commits A in 1 undo step, leaves B bit-for-bit identical, stale Apply is a no-op.
    let model_key = rt.state.native.strings.model.as_ref().unwrap().key.clone();
    click(&mut rt, &format!("wui-strings-{model_key}-presets"));
    click(&mut rt, "strings-preset-1");
    assert!(draft_pending(&rt.state));
    let undo_before_apply = rt.state.song.ctl.undo_stack().undo_len();
    let valid_rev = rt.state.native.strings.model.as_ref().unwrap().revision;
    click(&mut rt, "strings-apply");
    assert!(!draft_pending(&rt.state));
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_before_apply + 1
    );
    let digest_a1 = score_digest(&rt.state, track_a)?;
    assert_ne!(digest_a1, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);
    // Second Apply with stale revision cannot re-commit or retarget.
    perform(&mut rt.state, valid_rev, ui::Action::Apply);
    assert_eq!(
        rt.state.song.ctl.undo_stack().undo_len(),
        undo_before_apply + 1
    );
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a1);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);
    Ok(())
}

#[test]
fn two_identically_named_strings_tracks_distinguish_pending_draft_owner_across_selection_reorder_and_apply()
-> Result<()> {
    use crate::workspace::{self, Panel};
    let track_index = |s: &Studio, id: rizz_core::TrackId| {
        s.song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == id)
            .unwrap()
    };
    let score_digest = |s: &Studio, id: rizz_core::TrackId| -> Result<String> {
        let super::super::Source::Native(part) = super::super::inspect(s.song.doc(), id, true)?
        else {
            anyhow::bail!("expected native part");
        };
        Ok(format!("{:?}|{:?}", part.base(), part.attack()))
    };

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("DuplicateStringsNames.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    workspace::open(&mut s);
    workspace::activate_editor(&mut s, Panel::Strings);

    let snap = s.song.doc().clone();
    let track_a = s.song.ctl.add_manifold_track(&snap)?;
    s.song.ctl.rename_track(track_a, "Strings".into())?;
    let snap = s.song.doc().clone();
    let track_b = s.song.ctl.add_manifold_track(&snap)?;
    s.song.ctl.rename_track(track_b, "Strings".into())?;
    s.song.reindex();

    let idx_a = track_index(&s, track_a);
    let idx_b = track_index(&s, track_b);
    let pos_a = idx_a + 1;
    let pos_b = idx_b + 1;
    s.select_track(idx_a);
    workspace_sync(&mut s);
    let digest_a0 = score_digest(&s, track_a)?;
    let digest_b0 = score_digest(&s, track_b)?;

    let mut rt = compose(s);
    let model_key = rt.state.native.strings.model.as_ref().unwrap().key.clone();
    click(&mut rt, &format!("wui-strings-{model_key}-presets"));
    click(&mut rt, "strings-preset-1");
    assert!(draft_pending(&rt.state));

    // Selecting the second identically named "Strings" track must disambiguate owner vs viewed track by 1-based Track #.
    rt.update(|s, _| {
        s.select_track(idx_b);
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert!(rt.find("strings-apply").is_none());
    let hint_b = label(&rt, "strings-status-hint");
    assert!(
        hint_b.contains(&format!("Pending draft on Strings (Track {pos_a})"))
            && hint_b.contains(&format!("viewing applied Strings (Track {pos_b})")),
        "expected disambiguated duplicate-name hint, got: {hint_b}"
    );

    // Returning to the true owner TrackId enables Apply and commits ONLY to track_a, leaving track_b untouched.
    rt.update(|s, _| {
        s.select_track(idx_a);
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert!(rt.find("strings-apply").is_some());
    click(&mut rt, "strings-apply");
    assert!(!draft_pending(&rt.state));
    let digest_a1 = score_digest(&rt.state, track_a)?;
    assert_ne!(digest_a1, digest_a0);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);

    // Reordering the two identically named tracks while a new draft is pending updates the 1-based Track # labels dynamically.
    let model_key = rt.state.native.strings.model.as_ref().unwrap().key.clone();
    click(&mut rt, &format!("wui-strings-{model_key}-presets"));
    click(&mut rt, "strings-preset-2");
    assert!(draft_pending(&rt.state));
    let new_idx_for_a = track_index(&rt.state, track_b);
    rt.update(|s, _| {
        s.song.ctl.reorder_track(track_a, new_idx_for_a).unwrap();
        s.song.reindex();
        let b_now = track_index(s, track_b);
        s.select_track(b_now);
        workspace_sync(s);
    });
    rt.frame(0.016);
    let new_pos_a = track_index(&rt.state, track_a) + 1;
    let new_pos_b = track_index(&rt.state, track_b) + 1;
    assert_ne!(new_pos_a, pos_a);
    let hint_reordered = label(&rt, "strings-status-hint");
    assert!(
        hint_reordered.contains(&format!("Pending draft on Strings (Track {new_pos_a})"))
            && hint_reordered.contains(&format!("viewing applied Strings (Track {new_pos_b})")),
        "expected updated disambiguated hint after reorder, got: {hint_reordered}"
    );
    assert_eq!(score_digest(&rt.state, track_a)?, digest_a1);
    assert_eq!(score_digest(&rt.state, track_b)?, digest_b0);
    Ok(())
}

#[test]
fn strings_performance_retrigger_release_lanes_reopen_pcm_and_preview_focus_loss()
-> anyhow::Result<()> {
    use crate::typing;
    use rizz_engine::automation::{Point, Shape};
    use rizzdaw_rune::controller::manifold::{Lanes, Values};
    use std::time::{Duration, Instant};

    let render_pcm = |s: &mut Studio,
                      track: rizz_core::TrackId,
                      dev: rizz_core::DeviceId|
     -> anyhow::Result<Vec<f32>> {
        let req = s.song.ctl.prepare_manifold_print(track, dev, 2880)?;
        let prepared = req.render_native()?;
        let clip_id = s.song.ctl.commit_manifold_print(prepared)?;
        let clip = s
            .song
            .doc()
            .track(track)
            .unwrap()
            .clips()
            .iter()
            .find(|c| c.id() == clip_id)
            .unwrap();
        let media = s.song.doc().media().get(&clip.media()).unwrap();
        let mut wav = hound::WavReader::open(media.path_absolute())?;
        let pcm: Vec<f32> = wav
            .samples::<f32>()
            .collect::<std::result::Result<_, _>>()?;
        assert!(s.song.ctl.undo()?);
        s.song.reindex();
        Ok(pcm)
    };
    let slice_peak_rms = |pcm: &[f32], start_frame: usize, end_frame: usize| -> (f32, f32) {
        let lo = (start_frame * 2).min(pcm.len());
        let hi = (end_frame * 2).min(pcm.len());
        let seg = &pcm[lo..hi];
        if seg.is_empty() {
            return (0., 0.);
        }
        let mut peak = 0.0_f32;
        let mut sum_sq = 0.0_f64;
        for &v in seg {
            peak = peak.max(v.abs());
            sum_sq += f64::from(v) * f64::from(v);
        }
        (peak, (sum_sq / seg.len() as f64).sqrt() as f32)
    };
    let diff_rms = |a: &[f32], b: &[f32]| -> f32 {
        let n = a.len().min(b.len()).max(1);
        let sum_sq: f64 = a
            .iter()
            .zip(b.iter())
            .map(|(&x, &y)| {
                let d = f64::from(x - y);
                d * d
            })
            .sum();
        (sum_sq / n as f64).sqrt() as f32
    };

    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = crate::Controller::create(&dir.path().join("StringsPerf.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.song.ctl.set_tempo(120.)?;
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    crate::workspace::open(&mut s);
    crate::workspace::activate_editor(&mut s, crate::workspace::Panel::Strings);

    let snap = s.song.doc().clone();
    let track = s.song.ctl.add_manifold_track(&snap)?;
    s.song.reindex();
    let ti = s
        .song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    s.select_track(ti);
    let (_, part0) = selected(&s).unwrap();
    let dev = part0.instance();

    let manual_base = Values {
        decay: 2.5,
        brightness: 0.55,
        pick_position: 0.28,
        stiffness: 0.18,
        bow_pressure: 0.0,
        stereo_width: 0.4,
        level: 0.75,
    };
    let snap = s.song.doc().clone();
    s.song
        .ctl
        .apply_string_patch(&snap, track, dev, manual_base, Attack::Pluck)?;

    // 1. Soft vs hard retrigger + release (lanes OFF).
    let make_notes = |vel: u8| {
        vec![
            super::super::Note {
                occurrence: 1,
                channel: 0,
                key: 60,
                velocity: vel,
                start: 0,
                duration: 480,
            },
            super::super::Note {
                occurrence: 2,
                channel: 0,
                key: 60,
                velocity: vel,
                start: 480,
                duration: 480,
            },
        ]
    };
    let snap = s.song.doc().clone();
    s.song
        .ctl
        .replace_manifold_notes(&snap, track, dev, make_notes(32))?;
    let soft_pcm = render_pcm(&mut s, track, dev)?;
    let (soft_atk1, _) = slice_peak_rms(&soft_pcm, 0, 12_000);
    let (soft_retrig, _) = slice_peak_rms(&soft_pcm, 12_000, 24_000);
    let (_, soft_tail_rms) = slice_peak_rms(&soft_pcm, 24_000, soft_pcm.len() / 2);

    let snap = s.song.doc().clone();
    s.song
        .ctl
        .replace_manifold_notes(&snap, track, dev, make_notes(120))?;
    let hard_off_pcm = render_pcm(&mut s, track, dev)?;
    let (hard_atk1, _) = slice_peak_rms(&hard_off_pcm, 0, 12_000);
    let (hard_retrig, _) = slice_peak_rms(&hard_off_pcm, 12_000, 24_000);
    let (_, hard_off_tail_rms) = slice_peak_rms(&hard_off_pcm, 24_000, hard_off_pcm.len() / 2);

    assert!(
        hard_atk1 > soft_atk1 * 1.5,
        "hard={hard_atk1} soft={soft_atk1}"
    );
    assert!(
        hard_retrig > soft_retrig * 1.5,
        "retrig hard={hard_retrig} soft={soft_retrig}"
    );
    assert!(hard_off_tail_rms > 1e-4 && soft_tail_rms > 1e-5);

    // 2. Enable decay + brightness lanes while verifying stored manual base is preserved.
    let lanes = Lanes {
        decay: vec![
            Point {
                tick: 0,
                value: 0.25,
                shape: Shape::Linear,
            },
            Point {
                tick: 480,
                value: 8.0,
                shape: Shape::Linear,
            },
        ],
        brightness: vec![
            Point {
                tick: 0,
                value: 0.12,
                shape: Shape::Linear,
            },
            Point {
                tick: 480,
                value: 1.0,
                shape: Shape::Linear,
            },
        ],
    };
    let snap = s.song.doc().clone();
    s.song
        .ctl
        .apply_manifold_edit(&snap, track, dev, manual_base, lanes)?;
    s.song.reindex();
    let (_, with_lanes) = selected(&s).unwrap();
    assert_eq!(with_lanes.base(), manual_base);
    assert_eq!(with_lanes.lanes().decay.len(), 2);
    assert_eq!(with_lanes.lanes().brightness.len(), 2);

    let hard_on_pcm = render_pcm(&mut s, track, dev)?;
    let (_, hard_on_tail_rms) = slice_peak_rms(&hard_on_pcm, 24_000, hard_on_pcm.len() / 2);
    let lane_delta = diff_rms(&hard_off_pcm, &hard_on_pcm);
    eprintln!(
        "I13_PERF frames_off={} frames_on={} soft_atk={soft_atk1:.5} hard_atk={hard_atk1:.5} soft_retrig={soft_retrig:.5} hard_retrig={hard_retrig:.5} tail_off_rms={hard_off_tail_rms:.5} tail_on_rms={hard_on_tail_rms:.5} lane_delta_rms={lane_delta:.5}",
        hard_off_pcm.len() / 2,
        hard_on_pcm.len() / 2
    );
    assert!(lane_delta > 1e-3, "lane delta too small: {lane_delta}");
    assert!(
        hard_on_tail_rms > hard_off_tail_rms,
        "longer decay lane at retrigger should increase tail RMS: on={hard_on_tail_rms} off={hard_off_tail_rms}"
    );

    // 3. Cold reopen preserves manual base, lanes, and exact rendered PCM.
    let saved_path = dir.path().join("StringsPerfSaved.rizz");
    s.song.ctl.save_as(&saved_path)?;
    let mut reopened = Studio::new(crate::Score::load(&saved_path, true)?);
    let super::super::Source::Native(reopened_part) =
        super::super::inspect(reopened.song.doc(), track, true)?
    else {
        anyhow::bail!("reopened track missing Strings instrument");
    };
    assert_eq!(reopened_part, with_lanes);
    let reopened_pcm = render_pcm(&mut reopened, track, dev)?;
    assert_eq!(reopened_pcm, hard_on_pcm);

    // 4. Loss of preview focus prevents stuck or stray notes.
    workspace_sync(&mut s);
    let mut rt = compose(s);
    let a = KeyEvent::from(Key::Text("a".into()));
    click(&mut rt, "strings-keys");
    rt.update(|s, tx| {
        assert!(tx.focus_within("strings-keys"));
        assert!(crate::studio_key_capture(s, &a, tx));
    });
    let until = Instant::now() + Duration::from_secs(15);
    while !typing::ready(&rt.state) {
        assert!(Instant::now() < until, "{}", rt.state.notice);
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert!(label(&rt, "strings-keys-map").contains("held A"));
    // Lose preview focus while key A is still held.
    rt.update(|_, tx| {
        tx.focus("strings-pressure", true);
    });
    rt.frame(0.016);
    rt.update(|s, tx| {
        typing::poll(s, tx);
        assert!(
            !typing::up(s, &a, tx),
            "held note must retire on focus loss"
        );
        assert!(
            !crate::studio_key_capture(s, &a, tx),
            "stray key after focus loss must not sound"
        );
    });
    rt.frame(0.016);
    assert!(!label(&rt, "strings-keys-map").contains("held A"));
    Ok(())
}

#[test]
fn draft_pick_bow_and_applied_articulation_across_save_undo_redo_and_cold_reopen_both_channels()
-> Result<()> {
    use rizzdaw_rune::controller::manifold::Attack;

    let render_stereo = |ctl: &mut crate::Controller,
                         track: rizz_core::TrackId,
                         instance: rizz_core::DeviceId|
     -> Result<(Vec<f32>, Vec<f32>)> {
        let prepared = ctl
            .prepare_manifold_print(track, instance, 1920)?
            .render_native()?;
        let clip = ctl.commit_manifold_print(prepared)?;
        let media = ctl
            .project()
            .track(track)
            .unwrap()
            .clip(clip)
            .unwrap()
            .media();
        let audio = ctl.native_audio(media).unwrap();
        let channels = audio.channels();
        assert_eq!(channels.len(), 2, "Strings print must be stereo");
        let left = channels[0].to_vec();
        let right = channels[1].to_vec();
        assert!(!left.is_empty());
        assert_eq!(left.len(), right.len());
        assert!(
            left.iter().all(|s| s.is_finite()),
            "left channel non-finite"
        );
        assert!(
            right.iter().all(|s| s.is_finite()),
            "right channel non-finite"
        );
        ctl.undo()?;
        Ok((left, right))
    };
    let render_stereo_from_file = |path: &std::path::Path,
                                   track: rizz_core::TrackId,
                                   instance: rizz_core::DeviceId|
     -> Result<(Vec<f32>, Vec<f32>)> {
        let mut score = crate::Score::load(path, true)?;
        render_stereo(&mut score.ctl, track, instance)
    };
    let channel_stats = |samples: &[f32]| -> (f32, f32) {
        let peak = samples
            .iter()
            .copied()
            .map(f32::abs)
            .fold(0.0_f32, f32::max);
        let rms = (samples.iter().map(|s| (*s as f64).powi(2)).sum::<f64>()
            / samples.len().max(1) as f64)
            .sqrt() as f32;
        (peak, rms)
    };
    let max_abs_diff = |a: &[f32], b: &[f32]| -> f32 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b.iter())
            .map(|(x, y)| (x - y).abs())
            .fold(0.0_f32, f32::max)
    };

    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let (track, part) = selected(&s).unwrap();
    let instance = part.instance();
    let doc = s.song.doc().clone();
    s.song.ctl.replace_manifold_notes(
        &doc,
        track,
        instance,
        vec![super::super::Note {
            occurrence: 1,
            channel: 0,
            key: 62,
            velocity: 100,
            start: 0,
            duration: 480,
        }],
    )?;
    workspace_sync(&mut s);

    let mut rt = compose(s);

    // 0. Baseline applied Pluck: verify UI and both stereo channels (active, finite, distinct L/R).
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck · no bow");
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck · no bow");
    let pluck_readout = label(&rt, "strings-excitation-readout");
    assert!(
        pluck_readout.contains("Pick 0.220")
            && pluck_readout.contains("Bow 0.000")
            && !pluck_readout.contains("->"),
        "{pluck_readout}"
    );
    let (l_pluck, r_pluck) = render_stereo(&mut rt.state.song.ctl, track, instance)?;
    let (pl_peak, pl_rms) = channel_stats(&l_pluck);
    let (pr_peak, pr_rms) = channel_stats(&r_pluck);
    assert!(
        pl_peak > 0.01 && pl_rms > 0.001,
        "pluck L: {pl_peak}/{pl_rms}"
    );
    assert!(
        pr_peak > 0.01 && pr_rms > 0.001,
        "pluck R: {pr_peak}/{pr_rms}"
    );
    assert!(
        max_abs_diff(&l_pluck, &r_pluck) > 1e-4,
        "pluck stereo channels must be distinct at default stereoWidth 0.35"
    );
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);

    // 1. Draft pick/bow into Hybrid (Pluck + bow), verify saved-vs-proposed UI, then Apply.
    let strip_key = format!("wui-strings-{}-strip", current(&rt.state).unwrap().0.key);
    let [sx, sy, sw, sh] = rt.presented(&strip_key).unwrap().0;
    rt.pointer_down(sx + sw * 0.72, sy + sh * 0.5);
    rt.pointer_up(sx + sw * 0.72, sy + sh * 0.5);
    rt.frame(0.016);
    let [px, py, pw, ph] = rt.presented("strings-pressure").unwrap().0;
    rt.pointer_down(px + pw * 0.42, py + ph * 0.5);
    rt.pointer_up(px + pw * 0.42, py + ph * 0.5);
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck · no bow");
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck + bow");
    let hybrid_draft = label(&rt, "strings-excitation-readout");
    assert!(
        hybrid_draft.contains("Pick 0.220 ->") && hybrid_draft.contains("Bow 0.000 ->"),
        "{hybrid_draft}"
    );
    click(&mut rt, "strings-apply");
    let (_, hybrid_part) = selected(&rt.state).unwrap();
    assert_eq!(hybrid_part.attack(), Attack::Pluck);
    assert!(hybrid_part.base().pick_position > 0.5);
    assert!(hybrid_part.base().bow_pressure > 0.3);
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck + bow");
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck + bow");
    assert!(!label(&rt, "strings-excitation-readout").contains("->"));
    let (l_hybrid, r_hybrid) = render_stereo(&mut rt.state.song.ctl, track, instance)?;
    let (hl_peak, hl_rms) = channel_stats(&l_hybrid);
    let (hr_peak, hr_rms) = channel_stats(&r_hybrid);
    assert!(
        hl_peak > 0.01 && hl_rms > 0.001,
        "hybrid L: {hl_peak}/{hl_rms}"
    );
    assert!(
        hr_peak > 0.01 && hr_rms > 0.001,
        "hybrid R: {hr_peak}/{hr_rms}"
    );
    assert!(max_abs_diff(&l_hybrid, &r_hybrid) > 1e-4);
    assert!(max_abs_diff(&l_hybrid, &l_pluck) > 1e-3);
    assert!(max_abs_diff(&r_hybrid, &r_pluck) > 1e-3);
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);

    // 2. Apply factory Bow preset, then drag custom pick/bow and Apply -> audible Bow.
    let presets_key = format!("wui-strings-{}-presets", current(&rt.state).unwrap().0.key);
    click(&mut rt, &presets_key);
    let bow_preset = current(&rt.state)
        .unwrap()
        .1
        .presets
        .iter()
        .position(|p| p.values[4] > 0.2)
        .expect("factory bow preset");
    click(&mut rt, &format!("strings-preset-{bow_preset}"));
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck + bow");
    assert_eq!(
        label(&rt, "strings-draft-attack"),
        "Bow · velocity controls pressure"
    );
    click(&mut rt, "strings-apply");
    let (_, factory_bow_part) = selected(&rt.state).unwrap();
    assert_eq!(factory_bow_part.attack(), Attack::Bow);

    let strip_key = format!("wui-strings-{}-strip", current(&rt.state).unwrap().0.key);
    let [sx, sy, sw, sh] = rt.presented(&strip_key).unwrap().0;
    rt.pointer_down(sx + sw * 0.68, sy + sh * 0.5);
    rt.pointer_up(sx + sw * 0.68, sy + sh * 0.5);
    rt.frame(0.016);
    let [px, py, pw, ph] = rt.presented("strings-pressure").unwrap().0;
    rt.pointer_down(px + pw * 0.62, py + ph * 0.5);
    rt.pointer_up(px + pw * 0.62, py + ph * 0.5);
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert!(label(&rt, "strings-excitation-readout").contains("->"));
    click(&mut rt, "strings-apply");
    let (_, bow_part) = selected(&rt.state).unwrap();
    assert_eq!(bow_part.attack(), Attack::Bow);
    assert!(bow_part.base().bow_pressure > 0.45);
    assert_eq!(
        label(&rt, "strings-applied-attack"),
        "Bow · velocity controls pressure"
    );
    assert_eq!(
        label(&rt, "strings-draft-attack"),
        "Bow · velocity controls pressure"
    );
    let (l_bow, r_bow) = render_stereo(&mut rt.state.song.ctl, track, instance)?;
    let (bl_peak, bl_rms) = channel_stats(&l_bow);
    let (br_peak, br_rms) = channel_stats(&r_bow);
    assert!(
        bl_peak > 0.01 && bl_rms > 0.001,
        "bow L: {bl_peak}/{bl_rms}"
    );
    assert!(
        br_peak > 0.01 && br_rms > 0.001,
        "bow R: {br_peak}/{br_rms}"
    );
    assert!(max_abs_diff(&l_bow, &r_bow) > 1e-4);
    assert!(max_abs_diff(&l_bow, &l_pluck) > 1e-3);
    assert!(max_abs_diff(&r_bow, &r_pluck) > 1e-3);
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);

    // 3. Create an unapplied draft pick/bow and Save: live UI keeps the draft, while cold reopen
    //    loads ONLY the applied Bow articulation and bit-identical L/R audio with no pending draft.
    let strip_key = format!("wui-strings-{}-strip", current(&rt.state).unwrap().0.key);
    let [sx, sy, sw, sh] = rt.presented(&strip_key).unwrap().0;
    rt.pointer_down(sx + sw * 0.30, sy + sh * 0.5);
    rt.pointer_up(sx + sw * 0.30, sy + sh * 0.5);
    rt.frame(0.016);
    let [px, py, pw, ph] = rt.presented("strings-pressure").unwrap().0;
    rt.pointer_down(px + pw * 0.18, py + ph * 0.5);
    rt.pointer_up(px + pw * 0.18, py + ph * 0.5);
    rt.frame(0.016);
    assert!(draft_pending(&rt.state));
    assert!(label(&rt, "strings-excitation-readout").contains("->"));
    assert!(label(&rt, "strings-route").contains("Apply to hear the draft"));

    let draft_save_path = dir.path().join("StringsI19DraftSave.rizz");
    assert!(
        rt.state
            .song
            .ctl
            .save_as_verified(&draft_save_path)?
            .is_some()
    );
    assert!(
        draft_pending(&rt.state),
        "saving must not silently discard the live pending draft"
    );
    assert!(label(&rt, "strings-excitation-readout").contains("->"));

    {
        let mut reopened = Studio::new(crate::Score::load(&draft_save_path, true)?);
        let idx = reopened
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        reopened.select_track(idx);
        workspace_sync(&mut reopened);
        let reopened_rt = compose(reopened);
        assert!(!draft_pending(&reopened_rt.state));
        assert_eq!(selected(&reopened_rt.state).unwrap().1, bow_part);
        assert_eq!(
            label(&reopened_rt, "strings-applied-attack"),
            "Bow · velocity controls pressure"
        );
        assert_eq!(
            label(&reopened_rt, "strings-draft-attack"),
            "Bow · velocity controls pressure"
        );
        let reopened_readout = label(&reopened_rt, "strings-excitation-readout");
        assert!(
            reopened_readout.contains(&format!("Pick {:.3}", bow_part.base().pick_position))
                && reopened_readout.contains(&format!("Bow {:.3}", bow_part.base().bow_pressure))
                && !reopened_readout.contains("->"),
            "{reopened_readout}"
        );
        assert!(label(&reopened_rt, "strings-route").contains("Print for playback + track FX"));
        let (l_reopen, r_reopen) = render_stereo_from_file(&draft_save_path, track, instance)?;
        assert_eq!(l_reopen, l_bow);
        assert_eq!(r_reopen, r_bow);
    }

    // 4. Undo while the draft is still pending -> editor becomes stale, Apply is hidden, and Reload
    //    clears the stale draft to the undone applied state without destroying the redo stack.
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find("strings-resolve").is_some());
    assert!(rt.find("strings-apply").is_none());
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    click(&mut rt, "strings-resolve");
    assert!(!draft_pending(&rt.state));
    assert_eq!(selected(&rt.state).unwrap().1, factory_bow_part);
    assert!(rt.state.song.ctl.undo_stack().can_redo());
    assert!(!label(&rt, "strings-excitation-readout").contains("->"));

    // 5. Undo back through Hybrid (Pluck + bow) to initial Pluck, verifying UI and both channels
    //    via non-destructive saved snapshots so the redo stack stays intact.
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().1, hybrid_part);
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck + bow");
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck + bow");
    assert!(!label(&rt, "strings-excitation-readout").contains("->"));
    let redo_depth = rt.state.song.ctl.undo_stack().redo_len();
    let undo_hybrid_path = dir.path().join("StringsI19UndoHybrid.rizz");
    assert!(
        rt.state
            .song
            .ctl
            .save_as_verified(&undo_hybrid_path)?
            .is_some()
    );
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), redo_depth);
    let (l_undo_hybrid, r_undo_hybrid) =
        render_stereo_from_file(&undo_hybrid_path, track, instance)?;
    assert_eq!(l_undo_hybrid, l_hybrid);
    assert_eq!(r_undo_hybrid, r_hybrid);

    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(label(&rt, "strings-applied-attack"), "Pluck · no bow");
    assert_eq!(label(&rt, "strings-draft-attack"), "Pluck · no bow");
    let undo_pluck_readout = label(&rt, "strings-excitation-readout");
    assert!(
        undo_pluck_readout.contains("Pick 0.220")
            && undo_pluck_readout.contains("Bow 0.000")
            && !undo_pluck_readout.contains("->"),
        "{undo_pluck_readout}"
    );
    let undo_pluck_path = dir.path().join("StringsI19UndoPluck.rizz");
    assert!(
        rt.state
            .song
            .ctl
            .save_as_verified(&undo_pluck_path)?
            .is_some()
    );
    let (l_undo_pluck, r_undo_pluck) = render_stereo_from_file(&undo_pluck_path, track, instance)?;
    assert_eq!(l_undo_pluck, l_pluck);
    assert_eq!(r_undo_pluck, r_pluck);

    // Redo all three steps back to custom audible Bow and verify UI + exact L/R parity.
    for _ in 0..3 {
        rt.update(|s, tx| {
            s.run(|c| c.redo().map(drop));
            workspace_sync(s);
            tx.instant();
        });
        rt.frame(0.016);
    }
    assert_eq!(selected(&rt.state).unwrap().1, bow_part);
    assert_eq!(
        label(&rt, "strings-applied-attack"),
        "Bow · velocity controls pressure"
    );
    assert_eq!(
        label(&rt, "strings-draft-attack"),
        "Bow · velocity controls pressure"
    );
    let redo_readout = label(&rt, "strings-excitation-readout");
    assert!(
        redo_readout.contains(&format!("Pick {:.3}", bow_part.base().pick_position))
            && redo_readout.contains(&format!("Bow {:.3}", bow_part.base().bow_pressure))
            && !redo_readout.contains("->"),
        "{redo_readout}"
    );
    let (l_redo_bow, r_redo_bow) = render_stereo(&mut rt.state.song.ctl, track, instance)?;
    assert_eq!(l_redo_bow, l_bow);
    assert_eq!(r_redo_bow, r_bow);
    rt.update(|s, tx| {
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);

    // 6. Silent Bow (zero pressure while in Bow attack) across Apply, Save, Cold Reopen, Undo, Redo:
    //    both L and R channels must be silent (<= 1e-6) in Silent Bow and recover exact (l_bow, r_bow) on Undo.
    rt.update(|_, tx| tx.focus("strings-pressure", true));
    rt.frame(0.016);
    let del = KeyEvent::from(Key::Delete);
    rt.key(del.clone());
    rt.key_up(del);
    rt.frame(0.016);
    assert!(label(&rt, "strings-draft-attack").contains("silent at zero pressure"));
    assert!(label(&rt, "strings-excitation-readout").contains("silent Bow"));
    click(&mut rt, "strings-apply");
    let (_, silent_part) = selected(&rt.state).unwrap();
    assert_eq!(silent_part.attack(), Attack::Bow);
    assert_eq!(silent_part.base().bow_pressure, 0.0);
    assert_eq!(
        label(&rt, "strings-applied-attack"),
        "Bow · silent at zero pressure"
    );

    let silent_save_path = dir.path().join("StringsI19SilentBow.rizz");
    assert!(
        rt.state
            .song
            .ctl
            .save_as_verified(&silent_save_path)?
            .is_some()
    );
    {
        let mut reopened = Studio::new(crate::Score::load(&silent_save_path, true)?);
        let idx = reopened
            .song
            .doc()
            .tracks()
            .iter()
            .position(|t| t.id() == track)
            .unwrap();
        reopened.select_track(idx);
        workspace_sync(&mut reopened);
        let reopened_rt = compose(reopened);
        assert_eq!(selected(&reopened_rt.state).unwrap().1, silent_part);
        assert_eq!(
            label(&reopened_rt, "strings-applied-attack"),
            "Bow · silent at zero pressure"
        );
        assert_eq!(
            label(&reopened_rt, "strings-draft-attack"),
            "Bow · silent at zero pressure"
        );
        assert!(label(&reopened_rt, "strings-excitation-readout").contains("silent Bow"));
        assert!(label(&reopened_rt, "strings-route").contains("Silent bow"));
        let (l_silent, r_silent) = render_stereo_from_file(&silent_save_path, track, instance)?;
        let (sl_peak, _) = channel_stats(&l_silent);
        let (sr_peak, _) = channel_stats(&r_silent);
        assert!(sl_peak <= 1e-6, "silent Bow L peak {sl_peak}");
        assert!(sr_peak <= 1e-6, "silent Bow R peak {sr_peak}");
    }

    // Undo Silent Bow -> back to audible Bow (both channels match bit-for-bit).
    rt.update(|s, tx| {
        s.run(|c| c.undo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().1, bow_part);
    assert_eq!(
        label(&rt, "strings-applied-attack"),
        "Bow · velocity controls pressure"
    );
    assert!(!label(&rt, "strings-excitation-readout").contains("silent"));
    let undo_silent_path = dir.path().join("StringsI19UndoSilent.rizz");
    assert!(
        rt.state
            .song
            .ctl
            .save_as_verified(&undo_silent_path)?
            .is_some()
    );
    let (l_undo_silent, r_undo_silent) =
        render_stereo_from_file(&undo_silent_path, track, instance)?;
    assert_eq!(l_undo_silent, l_bow);
    assert_eq!(r_undo_silent, r_bow);

    // Redo Silent Bow -> silent again on both L and R channels.
    rt.update(|s, tx| {
        s.run(|c| c.redo().map(drop));
        workspace_sync(s);
        tx.instant();
    });
    rt.frame(0.016);
    assert_eq!(selected(&rt.state).unwrap().1, silent_part);
    assert_eq!(
        label(&rt, "strings-applied-attack"),
        "Bow · silent at zero pressure"
    );
    let (l_redo_silent, r_redo_silent) = render_stereo(&mut rt.state.song.ctl, track, instance)?;
    let (rsl_peak, _) = channel_stats(&l_redo_silent);
    let (rsr_peak, _) = channel_stats(&r_redo_silent);
    assert!(rsl_peak <= 1e-6, "redo silent Bow L peak {rsl_peak}");
    assert!(rsr_peak <= 1e-6, "redo silent Bow R peak {rsr_peak}");
    Ok(())
}
