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
