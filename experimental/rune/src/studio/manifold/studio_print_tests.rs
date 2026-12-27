//! Mount Studio's real Notes page, including the toolbar outside the editor.
use super::*;
use crate::{Controller, Score};
use rizzdaw_cli::Staging;
use rune::{Env, Key, KeyEvent, Pick, Runtime};
use std::time::Instant;

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.016);
}

fn notes(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let path = Controller::create(&dir.path().join("Strings.rizz"))?;
    let mut studio = Studio::new(Score::load(&path, true)?);
    studio.switch(Page::Tracks);
    let mut rt = Runtime::new(
        studio,
        |s: &Studio, cx| {
            #[cfg(feature = "workspace-experimental")]
            if s.page == Page::Arrange {
                return workspace_view(s, cx, 760., 340.);
            }
            crate::view(s, cx)
        },
        (1920., 1080.),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    click(&mut rt, "track-manifold");
    assert!(rt.state.page == Page::Notes);
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
}

fn fitted_instrument(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let path = Controller::create(&dir.path().join("Compact.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.paths.local = dir.path().join("profile");
    s.ui_zoom = 1.;
    s.switch(Page::Tracks);
    let size = (1024., 576.);
    let spec = crate::AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    settle(&mut rt);
    for key in ["track-manifold", "part-tone"] {
        pointer_click(&mut rt, key);
    }
    assert!(rt.state.page == Page::Notes);
    Ok(rt)
}

fn compact_instrument(dir: &Staging) -> anyhow::Result<Runtime<Studio>> {
    let mut rt = fitted_instrument(dir)?;
    // Keep testing keyboard and wheel reveal in the full-size controls.
    pointer_click(&mut rt, "part-density");
    Ok(rt)
}

#[test]
fn compact_fitted_controls_open_visible_and_keep_the_draft_across_density() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = fitted_instrument(&dir)?;
    let revision = rt.state.song.ctl.document_revision();
    let before = draft(&rt.state);
    for param in ui::descriptor::PARAMS {
        hit_center(&mut rt, &format!("manifold-param-{}", param.key));
    }
    assert!(fully_visible(&rt, "manifold-panel"));
    pointer_click(&mut rt, "manifold-preset-1");
    let edited = draft(&rt.state);
    assert_ne!(edited, before);
    hit_center(&mut rt, "manifold-btn-Apply");
    for _ in 0..2 {
        pointer_click(&mut rt, "part-density");
        assert_eq!(draft(&rt.state), edited);
    }
    pointer_click(&mut rt, "manifold-btn-Cancel");
    assert_eq!(draft(&rt.state), before);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    Ok(())
}

// The panel can fit its own contents while the surrounding Notes page clips it.
fn bounds(rt: &Runtime<Studio>, key: &str) -> ([f32; 4], [f32; 4]) {
    let e = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"));
    assert!(e.rect[2] > 0. && e.rect[3] > 0., "{key}: {:?}", e.rect);
    (e.rect, e.visible)
}

fn fully_visible(rt: &Runtime<Studio>, key: &str) -> bool {
    let (r, v) = bounds(rt, key);
    v[2] >= r[2] - 0.5 && v[3] >= r[3] - 0.5
}

fn hit_center(rt: &mut Runtime<Studio>, key: &str) -> (f32, f32) {
    assert!(
        fully_visible(rt, key),
        "clipped {key}: {:?}",
        bounds(rt, key)
    );
    let ([x, y, w, h], _) = bounds(rt, key);
    let point = (x + w * 0.5, y + h * 0.5);
    let hit = rt.element_at_with(point.0, point.1, Pick::new().interactive(true));
    assert_eq!(hit.expect("live control").key(), Some(key));
    point
}

fn pointer_click(rt: &mut Runtime<Studio>, key: &str) {
    let (x, y) = hit_center(rt, key);
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    settle(rt);
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
}

fn tab_to(rt: &mut Runtime<Studio>, key: &str) {
    for _ in 0..16 {
        press(rt, Key::Tab);
        if rt.presented_focus_key() == Some(key) {
            assert!(fully_visible(rt, key), "focused but clipped: {key}");
            return;
        }
    }
    panic!("Tab missed {key}, ended on {:?}", rt.presented_focus_key());
}

fn draft(s: &Studio) -> [f32; 7] {
    let panel = s.native.panel.as_ref().expect("connected instrument");
    panel.editor.as_ref().expect("open editor").draft
}

#[test]
fn compact_wheel_reveals_level_and_applies_drag_once() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compact_instrument(&dir)?;
    let level = "manifold-param-level";
    let apply = "manifold-btn-Apply";
    for key in [level, apply] {
        assert_eq!(bounds(&rt, key).1[3], 0., "expected {key} below Notes");
    }
    let before = draft(&rt.state);
    let revision = rt.state.song.ctl.document_revision();
    let top = bounds(&rt, "manifold-panel").0[1];
    let (x, y) = hit_center(&mut rt, "manifold-param-decay");
    rt.pointer_move(x, y);
    // Runtime::wheel takes points. One Windows notch at three lines is 100 points.
    for _ in 0..3 {
        rt.wheel(x, y, -100.);
        settle(&mut rt);
        if fully_visible(&rt, level) && fully_visible(&rt, apply) {
            break;
        }
    }
    assert!(
        bounds(&rt, "manifold-panel").0[1] < top,
        "Notes did not scroll"
    );
    let (x, y) = hit_center(&mut rt, level);
    assert!(fully_visible(&rt, apply), "wheel did not reveal Apply");
    rt.pointer_down(x, y);
    rt.pointer_move(x + 24., y);
    rt.frame(0.016);
    rt.pointer_up(x + 24., y);
    settle(&mut rt);
    let mut expected = before;
    expected[6] += 0.2;
    assert_eq!(draft(&rt.state), expected);
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    pointer_click(&mut rt, apply);
    assert_eq!(rt.state.song.ctl.document_revision(), revision + 1);
    assert_eq!(array(selected(&rt.state).unwrap().1.base()), expected);
    assert!(!draft_pending(&rt.state));
    Ok(())
}

#[test]
fn compact_page_down_reveals_and_edits_width_and_level() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compact_instrument(&dir)?;
    let mut expected = draft(&rt.state);
    let revision = rt.state.song.ctl.document_revision();
    for key in ["manifold-param-stereoWidth", "manifold-param-level"] {
        assert_eq!(bounds(&rt, key).1[3], 0., "expected {key} below Notes");
    }
    tab_to(&mut rt, "manifold-param-decay");
    for (slot, param) in ui::descriptor::PARAMS.iter().enumerate().skip(1) {
        press(&mut rt, Key::PageDown);
        let key = format!("manifold-param-{}", param.key);
        assert_eq!(rt.presented_focus_key(), Some(key.as_str()));
        assert!(fully_visible(&rt, &key), "focused but clipped: {key}");
        if slot >= 5 {
            press(&mut rt, Key::Right);
            expected[slot] += 0.05;
            assert_eq!(draft(&rt.state), expected);
        }
    }
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    Ok(())
}

#[test]
fn compact_tab_reveals_apply_and_cancels_preset_without_commit() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compact_instrument(&dir)?;
    let before = draft(&rt.state);
    let revision = rt.state.song.ctl.document_revision();
    pointer_click(&mut rt, "manifold-preset-1");
    assert!(draft_pending(&rt.state));
    for key in ["manifold-btn-Apply", "manifold-btn-Cancel"] {
        assert_eq!(bounds(&rt, key).1[3], 0., "expected {key} below Notes");
    }
    tab_to(&mut rt, "manifold-btn-Apply");
    press(&mut rt, Key::Tab);
    assert_eq!(rt.presented_focus_key(), Some("manifold-btn-Cancel"));
    assert!(fully_visible(&rt, "manifold-btn-Cancel"));
    press(&mut rt, Key::Enter);
    assert_eq!(draft(&rt.state), before);
    assert!(!draft_pending(&rt.state));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    Ok(())
}

fn assert_print(rt: &Runtime<Studio>, key: &str, reason: Option<&str>) {
    let elements = rt.elements();
    let mut buttons = elements.iter().filter(|e| {
        !e.exiting
            && matches!(
                e.key.as_deref(),
                Some("part-print" | "manifold-btn-Print" | "strings-print")
            )
    });
    let button = buttons.next().expect("one print action");
    assert_eq!(button.key.as_deref(), Some(key));
    assert!(buttons.next().is_none(), "duplicate print action");
    assert_eq!(button.disabled, reason.is_some());
    if let Some(reason) = reason {
        assert_eq!(button.help, Some(format!("Print unavailable: {reason}")));
    }
    let panel = rt.state.native.panel.as_ref().unwrap();
    assert_eq!(panel.print_status().err(), reason);
}

#[test]
fn notes_print_follows_the_editor_and_submits_only_one_native_job() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = notes(&dir)?;
    assert_print(&rt, "part-print", Some("Add notes before printing"));
    click(&mut rt, "part-12-0");
    assert_print(&rt, "part-print", None);
    click(&mut rt, "part-tone");
    assert!(rt.find("manifold-panel").is_some());
    assert_print(&rt, "part-print", None);
    let before = print_target(&rt.state).unwrap();
    click(&mut rt, "manifold-preset-1");
    assert_print(
        &rt,
        "part-print",
        Some("Apply or cancel the instrument draft before printing"),
    );
    click(&mut rt, "part-print");
    assert!(rt.state.native.job.is_none());
    click(&mut rt, "manifold-btn-Apply");
    assert_print(&rt, "part-print", None);
    let current = print_target(&rt.state).unwrap();
    assert_eq!(current.revision, before.revision + 1);
    // The same editor handle survives Apply. Reject both delayed toolbar
    // callbacks and delayed typed intents even when only the revision changed.
    assert_eq!(before.instance, current.instance);
    request_print(&mut rt.state, before);
    let emit = |s: &mut Studio, target: PrintTarget| {
        ui::Host::emit_batch(
            s,
            vec![ui::Intent::PrintRequested {
                instance: target.instance,
                revision: target.revision,
            }],
        );
    };
    emit(&mut rt.state, before);
    emit(
        &mut rt.state,
        PrintTarget {
            instance: ui::InstanceId(0),
            ..current
        },
    );
    assert!(rt.state.native.job.is_none());
    click(&mut rt, "part-print");
    assert!(rt.state.native.job.is_some(), "{}", rt.state.notice);
    assert_print(&rt, "part-print", Some("Printing Strings…"));
    rt.state.notice = "first job retained".into();
    request_print(&mut rt.state, current);
    emit(&mut rt.state, current);
    assert_eq!(rt.state.notice, "first job retained");
    let deadline = Instant::now() + Duration::from_secs(15);
    while rt.state.native.job.is_some() {
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        rt.update(|s, tx| {
            poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.frame(0.016);
    assert_eq!(
        rt.state
            .song
            .doc()
            .track(current.track)
            .unwrap()
            .clips()
            .len(),
        1
    );
    assert!(rt.find("part-restore").is_some());
    assert!(rt.find("part-print").is_none());
    assert!(rt.find("manifold-btn-Print").is_none());
    click(&mut rt, "part-restore");
    assert_print(&rt, "part-print", None);
    request_print(&mut rt.state, current);
    assert!(rt.state.native.job.is_none());
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn notes_and_strings_share_the_controller_refusal_and_editor() -> anyhow::Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = notes(&dir)?;
    click(&mut rt, "part-12-0");
    let old = print_target(&rt.state).unwrap();
    rt.state.song.ctl.set_track_locked(old.track, true)?;
    let reason = rt
        .state
        .song
        .ctl
        .check_manifold_print(old.track, old.owner, 1200)
        .unwrap_err()
        .to_string();
    rt.update(|s, _| {
        sync(s);
    });
    rt.frame(0.016);
    click(&mut rt, "part-tone");
    assert_print(&rt, "part-print", Some(&reason));
    let locked = print_target(&rt.state).unwrap();
    rt.update(|s, _| {
        s.switch(Page::Arrange);
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert_eq!(print_target(&rt.state).unwrap().instance, locked.instance);
    assert_print(&rt, "strings-print", Some(&reason));
    rt.state.song.ctl.set_track_locked(old.track, false)?;
    rt.update(|s, _| {
        workspace_sync(s);
    });
    rt.frame(0.016);
    assert_print(&rt, "strings-print", None);
    request_print(&mut rt.state, old);
    assert!(rt.state.native.job.is_none());
    Ok(())
}
