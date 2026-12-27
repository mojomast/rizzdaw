//! Mount the real Devices page without polling hardware or loading a user profile.
use super::{BuiltinKind, DeviceKind, DeviceTarget, Studio};
use crate::float::Panel;
use rune::{Env, Key, KeyEvent, Pick, Runtime};
use std::{env, process::Command, sync::Arc};

fn isolated(case: &str, check: impl FnOnce(Studio) -> anyhow::Result<()>) -> anyhow::Result<()> {
    // Studio constructs its browser before a test can replace paths.local.
    // Run just this case in a fresh profile and verify the filter ran it.
    const ROOT: &str = "RIZZ_TEST_COMPACT_CHAIN_ROOT";
    let Some(root) = env::var_os(ROOT) else {
        let dir = rizzdaw_cli::Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let status = Command::new(env::current_exe()?)
            .current_dir(&root)
            .arg("--exact")
            .arg(format!("fx::compact_tests::{case}"))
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
    let path = crate::Controller::create(&root.join("Rack.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    assert!(s.null && s.song.ctl.telemetry().null_audio);
    s.ui_zoom = 1.;
    check(s)?;
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
}

fn hit(rt: &mut Runtime<Studio>, key: &str) -> [f32; 4] {
    let face = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"));
    let [x, y, w, h] = face.rect;
    assert!(w > 0. && h > 0. && !face.disabled, "{key}");
    assert!(
        face.visible[2] >= w - 0.5 && face.visible[3] >= h - 0.5,
        "{key}"
    );
    let found = rt.element_at_with(x + w / 2., y + h / 2., Pick::new().interactive(true));
    assert_eq!(found.unwrap().key(), Some(key));
    face.rect
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
}

fn devices_page(mut s: Studio, size: (f32, f32)) -> Runtime<Studio> {
    s.switch(crate::Page::Devices);
    let spec = crate::AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    settle(&mut rt);
    rt
}

fn search_page(s: Studio) -> Runtime<Studio> {
    let mut rt = devices_page(s, (1024., 576.));
    assert_eq!(rt.presented_focus_key(), Some("fx-track"));
    press(&mut rt, Key::Text("/".into()));
    assert_eq!(rt.presented_focus_key(), Some("fx-library-search"));
    assert!(rt.state.fx.library_search.text.is_empty());
    rt
}

#[test]
fn mounted_library_search_filters_and_adds_once() -> anyhow::Result<()> {
    isolated("mounted_library_search_filters_and_adds_once", |s| {
        let mut rt = search_page(s);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        let viewport = rt.presented("fx-card-library").unwrap().0;
        let (x, y) = rt.find("fx-add-filter").unwrap();
        rt.pointer_move(x, y);
        rt.wheel(x, y, -300.);
        settle(&mut rt);
        hit(&mut rt, "fx-add-formant");
        #[cfg(feature = "workspace-experimental")]
        check_page_geometry(&mut rt, 8);
        for ch in "FiLtEr".chars() {
            press(&mut rt, Key::Text(ch.to_string()));
        }
        assert_eq!(rt.presented_focus_key(), Some("fx-library-search"));
        assert_eq!(rt.presented("fx-card-library").unwrap().0, viewport);
        assert!(rt.find("fx-add-gain_pan").is_none());
        hit(&mut rt, "fx-add-filter");
        hit(&mut rt, "fx-add-auto_filter");
        for (key, focus) in [
            (Key::Down, "fx-add-filter"),
            (Key::End, "fx-add-auto_filter"),
            (Key::Home, "fx-add-filter"),
            (Key::Right, "fx-add-auto_filter"),
            (Key::Up, "fx-library-search"),
        ] {
            press(&mut rt, key);
            assert_eq!(rt.presented_focus_key(), Some(focus));
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        // A held Return crosses from the input to its first tile.
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some("fx-add-filter"));
        rt.repeat_key(enter.clone());
        rt.key_up(enter);
        settle(&mut rt);
        let slots = rt.state.song.doc().tracks()[0].devices();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].kind(), &DeviceKind::Builtin(BuiltinKind::Filter));
        assert_eq!(rt.state.fx.device, Some(slots[0].id()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
        press(&mut rt, Key::Right);
        press(&mut rt, Key::Enter);
        let slots = rt.state.song.doc().tracks()[0].devices();
        assert_eq!(slots.len(), 2);
        assert_eq!(
            slots[1].kind(),
            &DeviceKind::Builtin(BuiltinKind::AutoFilter)
        );
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        rt.update(|s, _| s.undo());
        settle(&mut rt);
        assert_eq!(rt.state.song.doc().tracks()[0].devices().len(), 1);
        rt.update(|s, _| s.redo());
        settle(&mut rt);
        assert_eq!(rt.state.song.doc().tracks()[0].devices().len(), 2);
        assert!(rt.state.song.doc().master().devices().is_empty());
        Ok(())
    })
}

#[test]
fn mounted_library_search_escape_clears_then_returns() -> anyhow::Result<()> {
    isolated("mounted_library_search_escape_clears_then_returns", |s| {
        let mut rt = search_page(s);
        let before = rt.state.song.doc().clone();
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        rt.paste("no such effect");
        settle(&mut rt);
        assert!(rt.find("fx-library-empty").is_some());
        press(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("fx-library-search"));
        press(&mut rt, Key::Escape);
        assert!(rt.state.fx.library_search.text.is_empty());
        assert_eq!(rt.presented_focus_key(), Some("fx-library-search"));
        hit(&mut rt, "fx-add-gain_pan");
        rt.paste("freq_shift");
        settle(&mut rt);
        press(&mut rt, Key::Down);
        assert_eq!(rt.presented_focus_key(), Some("fx-add-freq_shift"));
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("fx-library-search"));
        press(&mut rt, Key::Escape);
        assert!(rt.state.page == crate::Page::Devices);
        assert_eq!(rt.presented_focus_key(), Some("fx-track"));
        press(&mut rt, Key::Escape);
        assert_eq!(rt.presented_focus_key(), Some("arrangement"));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
        Ok(())
    })
}

#[test]
fn mounted_floating_devices_page_returns_focus() -> anyhow::Result<()> {
    isolated("mounted_floating_devices_page_returns_focus", |s| {
        check_floating(s, Panel::Devices)
    })
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_joined_devices_page_redocks_only_devices() -> anyhow::Result<()> {
    isolated("mounted_joined_devices_page_redocks_only_devices", |s| {
        check_floating(s, Panel::Mixer)
    })
}

fn check_floating(mut s: Studio, owner: Panel) -> anyhow::Result<()> {
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Devices;
    let before = s.song.doc().clone();
    let depth = s.song.ctl.undo_stack().undo_len();
    let size = (1280., 800.);
    let spec = crate::AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    settle(&mut rt);
    let racks = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .filter(|e| !e.exiting && e.key.as_deref() == Some("fx-rack"))
            .count()
    };
    assert_eq!(racks(&rt), 1);
    assert!(rt.find("fx-library-search").is_none());
    if owner == Panel::Devices {
        rt.click("bottom-float");
    } else {
        rt.update(|s, tx| crate::float::float(s, owner, tx));
    }
    settle(&mut rt);
    let host = rt.state.float_handles[owner.key()].key().to_owned();
    rt.with_window(&host, |w| {
        w.window_focus(true);
        settle(w);
        if owner == Panel::Mixer {
            w.click("float-add-devices");
        } else {
            w.click("fx-master");
        }
        settle(w);
        assert_eq!(racks(w), 1);
    })
    .unwrap();
    rt.window_focus(true);
    settle(&mut rt);
    assert_eq!(racks(&rt), 0);
    let zoom = |rt: &mut Runtime<Studio>| {
        rt.click("bottom-zoom");
        settle(rt);
        assert!(rt.state.page == crate::Page::Devices);
        assert_eq!(racks(rt), 0);
        assert!(rt.find("fx-library-search").is_none());
        assert_eq!(rt.presented_focus_key(), Some("float-focus"));
        hit(rt, "float-focus");
        hit(rt, "page-redock");
    };
    zoom(&mut rt);
    rt.click("float-focus");
    settle(&mut rt);
    assert_eq!(rt.shared_window_keys(), [host.as_str()]);
    rt.with_window(&host, |w| {
        settle(w);
        assert_eq!(racks(w), 1);
        assert!(w.find("fx-library-search").is_none());
    })
    .unwrap();
    rt.window_focus(true);
    let event = KeyEvent::from(Key::Escape);
    rt.key(event.clone());
    rt.key_up(event);
    settle(&mut rt);
    assert!(rt.state.page == crate::Page::Arrange);
    assert_eq!(rt.presented_focus_key(), Some("arrangement"));
    assert!(Panel::Devices.floated(&rt.state));
    assert_eq!(racks(&rt), 0);

    zoom(&mut rt);
    rt.click("page-redock");
    settle(&mut rt);
    assert!(!Panel::Devices.floated(&rt.state));
    assert!(rt.find("page-redock").is_none());
    assert_eq!(racks(&rt), 1);
    assert!(rt.find("fx-library-search").is_some());
    if owner == Panel::Mixer {
        assert_eq!(rt.presented_focus_key(), Some("fx-track"));
        assert_eq!(rt.shared_window_keys(), [host.as_str()]);
        rt.with_window(&host, |w| {
            settle(w);
            assert!(w.find("mix-bank").is_some());
            assert_eq!(racks(w), 0);
        })
        .unwrap();
    } else {
        assert_eq!(rt.presented_focus_key(), Some("fx-master"));
        assert!(rt.shared_window_keys().is_empty());
    }
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
fn check_page_geometry(rt: &mut Runtime<Studio>, rows: usize) {
    let [x, y, w, h] = rt.presented("fx-board").unwrap().0;
    let [left, top, _, _] = rt.presented("fx-library").unwrap().0;
    assert!(x + w < left && (top - y).abs() < 0.5 && h <= 116.);
    let [_, start, _, height] = rt.presented("fx-card-library").unwrap().0;
    let mut visible = 0;
    for e in rt.elements() {
        if e.exiting || !e.key.as_deref().is_some_and(|k| k.starts_with("fx-add-")) {
            continue;
        }
        let [_, y, _, h] = e.rect;
        if y + h > start && y < start + height {
            assert!(
                y >= start - 0.5 && y + h <= start + height + 0.5,
                "{:?}",
                e.key
            );
            visible += 1;
        }
    }
    assert_eq!(visible, rows * 2);
}

fn check_bypass(rt: &mut Runtime<Studio>, label: &str, value: &str) {
    let [x, y, w, h] = hit(rt, "fx-bypass");
    let [nx, ny, nw, nh] = rt.presented("fx-device-name").unwrap().0;
    assert!((4.0..=12.0).contains(&(x - nx - nw)));
    assert!(ny >= y && ny + nh <= y + h && w >= 100. && h >= 28.);
    let state = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("fx-bypass-state"))
        .unwrap();
    assert_eq!(state.text.as_deref(), Some(value));
    let [sx, sy, sw, sh] = state.rect;
    assert!(sx >= x && sx + sw <= x + w && sy >= y && sy + sh <= y + h);
    let tree = rt.accessibility_json();
    let node = super::tests::a11y_node_by_key(&tree, "fx-bypass").unwrap();
    assert_eq!(node["name"].as_str(), Some(label));
    assert_eq!(node["value"].as_str(), Some(value));
}

#[test]
fn mounted_bypass_tracks_reorder_and_history() -> anyhow::Result<()> {
    isolated("mounted_bypass_tracks_reorder_and_history", |mut s| {
        let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
        let ctl = &mut s.song.ctl;
        let first = ctl.insert_builtin(target, 0, BuiltinKind::Compressor)?;
        let second = ctl.insert_builtin(target, 1, BuiltinKind::Compressor)?;
        s.fx.select(Some(second));
        let mut rt = devices_page(s, (1024., 576.));
        let depth = rt.state.song.ctl.undo_stack().undo_len();
        check_bypass(&mut rt, "Compressor enabled, insert 2", "Active");
        hit(&mut rt, &format!("fx-key-{second}"));
        hit(&mut rt, "fx-up");
        rt.click("fx-up");
        settle(&mut rt);
        hit(&mut rt, "fx-down");
        hit(&mut rt, "fx-remove");
        let label = "Compressor enabled, insert 1";
        check_bypass(&mut rt, label, "Active");
        rt.update(|_, tx| tx.focus("fx-bypass", true));
        settle(&mut rt);
        press(&mut rt, Key::Enter);
        assert_eq!(rt.presented_focus_key(), Some("fx-bypass"));
        check_bypass(&mut rt, label, "Bypassed");
        let slots = rt.state.song.doc().tracks()[0].devices();
        assert_eq!([slots[0].id(), slots[1].id()], [second, first]);
        assert!(!slots[0].enabled() && slots[1].enabled());
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 2);
        rt.update(|s, _| s.undo());
        settle(&mut rt);
        check_bypass(&mut rt, label, "Active");
        rt.update(|s, _| s.redo());
        settle(&mut rt);
        check_bypass(&mut rt, label, "Bypassed");
        rt.click("fx-bypass");
        settle(&mut rt);
        check_bypass(&mut rt, label, "Active");
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 3);
        Ok(())
    })
}

// A knob can still be clickable when both lines below it are clipped.
fn check_control(rt: &mut Runtime<Studio>, viewport: &str, key: &str) {
    let [left, top, width, height] = rt.presented(viewport).unwrap().0;
    let [x, y, w, h] = ["fx-knob", "fx-toggle", "fx-choice-strip"]
        .iter()
        .find_map(|prefix| rt.presented(&format!("{prefix}-{key}")))
        .unwrap_or_else(|| panic!("missing wrapper for {key}"))
        .0;
    assert!(
        x >= left - 0.5
            && y >= top - 0.5
            && x + w <= left + width + 0.5
            && y + h <= top + height + 0.5,
        "{key} escapes {viewport}: {x},{y} {w}×{h}"
    );
    if matches!(key, "key" | "curve") {
        hit(rt, &format!("fx-choice-{key}-0"));
    } else {
        hit(rt, &format!("fx-param-{key}"));
    }
}

#[cfg(feature = "workspace-experimental")]
fn check_controls(rt: &mut Runtime<Studio>, kind: BuiltinKind, viewport: &str) {
    let selector = match kind {
        BuiltinKind::Multiband => Some("fx-mb-band"),
        BuiltinKind::Squash => Some("fx-squash-band"),
        _ => None,
    };
    let mut checked = std::collections::BTreeSet::new();
    for i in 0..3 {
        if let Some(prefix) = selector {
            let key = format!("{prefix}-{i}");
            hit(rt, &key);
            rt.click(&key);
            settle(rt);
        }
        for desc in rizz_dsp::builtin_params(kind) {
            if rt.find(&format!("fx-param-{}", desc.key)).is_some() {
                check_control(rt, viewport, desc.key);
                checked.insert(desc.key);
            }
        }
        if selector.is_none() {
            break;
        }
    }
    for desc in rizz_dsp::builtin_params(kind) {
        assert!(checked.contains(desc.key), "{kind:?}: {}", desc.key);
    }
    hit(rt, "fx-bypass");
    hit(rt, "fx-library-search");
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_multiband_900_fits_all_bands() -> anyhow::Result<()> {
    isolated("mounted_multiband_900_fits_all_bands", |mut s| {
        let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
        let id = s
            .song
            .ctl
            .insert_builtin(target, 0, BuiltinKind::Multiband)?;
        s.fx.select(Some(id));
        let mut rt = devices_page(s, (1440., 900.));
        let before = rt.state.song.doc().clone();
        hit(&mut rt, &format!("wui-mb-mb-{id}-surface"));
        check_controls(&mut rt, BuiltinKind::Multiband, "fx-multiband-scroll");
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    })
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_compact_effects_fit_all_controls() -> anyhow::Result<()> {
    isolated("mounted_compact_effects_fit_all_controls", |mut s| {
        let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
        let cases = [
            (BuiltinKind::AutoFilter, "fx-auto-filter-scroll"),
            (BuiltinKind::Squash, "fx-squash-scroll"),
            (BuiltinKind::Shaper, "fx-shaper-scroll"),
        ];
        let mut devices = Vec::new();
        for (i, (kind, viewport)) in cases.into_iter().enumerate() {
            let id = s.song.ctl.insert_builtin(target, i, kind)?;
            devices.push((id, kind, viewport));
        }
        let mut rt = devices_page(s, (1024., 576.));
        let before = rt.state.song.doc().clone();
        for (id, kind, viewport) in devices {
            rt.click(&format!("board-node-{id}"));
            settle(&mut rt);
            check_controls(&mut rt, kind, viewport);
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    })
}

#[test]
fn mounted_shallow_rack_scroll_keeps_switch_fixed() -> anyhow::Result<()> {
    isolated("mounted_shallow_rack_scroll_keeps_switch_fixed", |mut s| {
        let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
        let id = s
            .song
            .ctl
            .insert_builtin(target, 0, BuiltinKind::AutoFilter)?;
        s.fx.select(Some(id));
        let mut rt = Runtime::new(
            s,
            |s, _| super::view(s, 1440., 240.),
            (1440., 240.),
            Env::new(true, 1.),
        );
        settle(&mut rt);
        let before = rt.state.song.doc().clone();
        let switch = hit(&mut rt, "fx-bypass");
        let viewport = "fx-auto-filter-scroll";
        let [left, top, _, height] = rt.presented(viewport).unwrap().0;
        assert!(rt.find("fx-controls-scroll-hint").is_some());
        check_control(&mut rt, viewport, "cutoff_hz");
        for (delta, key) in [(-300., "follower_release_ms"), (300., "cutoff_hz")] {
            let (x, y) = (left + 8., top + height / 2.);
            rt.pointer_move(x, y);
            rt.wheel(x, y, delta);
            settle(&mut rt);
            check_control(&mut rt, viewport, key);
            assert_eq!(hit(&mut rt, "fx-bypass"), switch);
        }
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        Ok(())
    })
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_large_editor_controls_and_complete_library() -> anyhow::Result<()> {
    isolated(
        "mounted_large_editor_controls_and_complete_library",
        |mut s| {
            let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
            let drive = s
                .song
                .ctl
                .insert_builtin(target, 0, BuiltinKind::Saturation)?;
            let filter = s.song.ctl.insert_builtin(target, 1, BuiltinKind::Filter)?;
            s.fx.select(Some(drive));
            let mut rt = devices_page(s, (1440., 900.));
            check_page_geometry(&mut rt, 12);
            hit(&mut rt, "fx-add-formant");
            let before = rt.state.song.doc().clone();
            for (id, keys) in [
                (drive, ["mode", "tone", "drive_db", "output_db", "mix"]),
                (filter, ["mode", "slope", "freq_hz", "q", "gain_db"]),
            ] {
                rt.click(&format!("board-node-{id}"));
                settle(&mut rt);
                let [a, b, main, c, d] = keys.map(|key| hit(&mut rt, &format!("fx-param-{key}")));
                assert!(main[2] >= 128. && main[2] > b[2]);
                assert!(a[1] + a[3] < b[1] && c[1] + c[3] < d[1]);
                assert!(b[0] + b[2] < main[0] && main[0] + main[2] < c[0]);
                hit(&mut rt, "fx-bypass");
            }
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
            rt.click("fx-bypass");
            settle(&mut rt);
            let slots = rt.state.song.doc().tracks()[0].devices();
            assert!(slots[0].enabled() && !slots[1].enabled());
            assert!(rt.find(&format!("board-node-off-{filter}")).is_some());
            check_bypass(&mut rt, "Filter enabled, insert 2", "Bypassed");
            Ok(())
        },
    )
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn mounted_compact_chain_names_bypass_and_navigation() -> anyhow::Result<()> {
    isolated(
        "mounted_compact_chain_names_bypass_and_navigation",
        check_chain,
    )
}

#[cfg(feature = "workspace-experimental")]
fn check_chain(mut s: Studio) -> anyhow::Result<()> {
    let target = DeviceTarget::Track(s.song.doc().tracks()[0].id());
    let ctl = &mut s.song.ctl;
    let first = ctl.insert_builtin(target, 0, BuiltinKind::Saturation)?;
    let second = ctl.insert_builtin(target, 1, BuiltinKind::Compressor)?;
    let third = ctl.insert_builtin(target, 2, BuiltinKind::Filter)?;
    s.fx.select(Some(first));
    let mut rt = devices_page(s, (1024., 576.));

    check_page_geometry(&mut rt, 8);
    let mut right = 0.;
    for key in ["mode", "tone", "drive_db", "output_db", "mix"] {
        let [x, _, w, _] = hit(&mut rt, &format!("fx-param-{key}"));
        assert!(x > right && w >= if key == "drive_db" { 88. } else { 48. });
        right = x + w;
    }
    let [left, top, width, height] = rt.presented("fx-board-strip").unwrap().0;
    let mut edge = left;
    for (id, name) in [
        (first, "Saturation"),
        (second, "Compressor"),
        (third, "Filter"),
    ] {
        let [x, y, w, h] = hit(&mut rt, &format!("board-node-{id}"));
        assert!(x >= edge && x + w <= left + width && y >= top && y + h <= top + height);
        edge = x + w;
        assert!(rt.elements().iter().any(|e| {
            !e.exiting
                && e.text.as_deref() == Some(name)
                && e.rect[0] >= x
                && e.rect[0] + e.rect[2] <= edge
                && e.rect[1] >= y
                && e.rect[1] + e.rect[3] <= y + h
        }));
        hit(&mut rt, &format!("board-toggle-{id}"));
    }
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.click(&format!("board-node-{second}"));
    settle(&mut rt);
    for (key, name) in [
        ("fx-before", "Saturation"),
        ("fx-current-name", "Compressor"),
        ("fx-after", "Filter"),
    ] {
        let caption = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap();
        assert_eq!(caption.text.as_deref(), Some(name));
        assert!(caption.visible[2] >= caption.rect[2] - 0.5);
        assert!(caption.visible[3] >= caption.rect[3] - 0.5);
    }
    let [_, y, _, h] = hit(&mut rt, "fx-current");
    let [_, top, _, height] = rt.presented("fx-current-name").unwrap().0;
    assert!((top + height / 2. - y - h / 2.).abs() <= 1.);
    check_bypass(&mut rt, "Compressor enabled, insert 2", "Active");
    rt.click(&format!("board-toggle-{third}"));
    settle(&mut rt);
    let slots = rt.state.song.doc().tracks()[0].devices();
    assert!(slots[0].enabled() && slots[1].enabled() && !slots[2].enabled());
    assert_eq!(rt.state.fx.device, Some(second));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    assert!(rt.find(&format!("board-node-off-{third}")).is_some());
    rt.click("fx-current");
    settle(&mut rt);
    let node = format!("board-node-{second}");
    assert_eq!(rt.presented_focus_key(), Some(node.as_str()));

    // Overflow still belongs to the original scroll strip. Appending with
    // Enter reveals the new node without taking focus from the library.
    let tile = "fx-add-filter";
    rt.update(|_, tx| tx.focus(tile, true));
    settle(&mut rt);
    for _ in 0..3 {
        let enter = KeyEvent::from(Key::Enter);
        rt.key(enter.clone());
        rt.key_up(enter);
        settle(&mut rt);
        assert_eq!(rt.presented_focus_key(), Some(tile));
        hit(&mut rt, tile);
    }
    let doc = rt.state.song.doc().clone();
    let slots = doc.tracks()[0].devices();
    assert_eq!(slots.len(), 6);
    hit(&mut rt, &format!("board-toggle-{}", slots[5].id()));
    rt.click("board-prev");
    settle(&mut rt);
    assert_eq!(rt.state.fx.device, Some(slots[4].id()));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}
