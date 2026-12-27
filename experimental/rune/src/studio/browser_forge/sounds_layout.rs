//! Mounted Sounds geometry and keyboard ownership on a disposable null-audio song.

use super::{Palette, Studio, view};
use crate::{AppSpec, Controller, Score, studio_input};
use rizzdaw_cli::Staging;
use rune::{Cx, Env, Key, KeyEvent, Pick, Runtime};
use std::{sync::Arc, time::Instant};

fn blank() -> anyhow::Result<(Staging, Studio)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Layout.rizz"))?;
    let mut s = Studio::new(Score::load(&path, true)?);
    s.paths.local = dir.path().join("profile");
    s.browser = crate::browser::State::new(&s.paths.local);
    s.ui_zoom = 1.;
    Ok((dir, s))
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.settle_all();
    // Measure the unpressed controls after the release animation ends.
    rt.frame(0.25);
    rt.settle_all();
}

fn click(rt: &mut Runtime<Studio>, key: &str) {
    let (x, y) = rt.find(key).unwrap_or_else(|| panic!("missing {key}"));
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    settle(rt);
}

fn mount(s: Studio, size: (f32, f32), scale: f32) -> Runtime<Studio> {
    let mut rt = studio_input(AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, scale));
    rt.window_focus(true);
    settle(&mut rt);
    click(&mut rt, "arrange-sounds");
    assert!(crate::timeline_tools::sounds_visible(&rt.state));
    rt
}

// The child panel has its own 240 × 144 contract below Studio's window floor.
fn panel(mut s: Studio) -> Runtime<Studio> {
    crate::timeline_tools::show(&mut s, crate::timeline_tools::Tool::Sounds);
    let mut rt = Runtime::new(
        s,
        |s: &Studio, cx: &mut Cx<Studio>| {
            let (w, h) = cx.window_size();
            view(s, &Palette::new(s.style, w, h, cx.env().scale), w, h)
        },
        (240., 144.),
        Env::new(true, 1.),
    );
    settle(&mut rt);
    rt
}

fn rect(rt: &Runtime<Studio>, key: &str) -> [f32; 4] {
    let (r, opacity) = rt.presented(key).unwrap_or_else(|| panic!("missing {key}"));
    assert!(opacity > 0. && r[2] > 0. && r[3] > 0., "{key}: {r:?}");
    r
}

fn check_panel(rt: &mut Runtime<Studio>, added: bool) {
    let [left, top, width, height] = rect(rt, "sounds");
    let controls = rt
        .elements()
        .into_iter()
        .filter(|e| !e.exiting)
        .filter_map(|e| {
            let key = e.key?;
            (key.starts_with("sounds-") && (e.focusable || e.disabled || key == "sounds-status"))
                .then_some((key, e.rect))
        })
        .collect::<Vec<_>>();
    let has = |id: &str| controls.iter().any(|(key, _)| key == id);
    for id in [
        "sounds-search",
        "sounds-stop",
        "sounds-add",
        "sounds-next",
        "sounds-favourite",
        "sounds-auto",
        "sounds-preview",
        "sounds-volume",
    ] {
        assert!(has(id), "missing {id} at {width}×{height}");
    }
    // At the minimum width the footer prioritizes playback and volume.
    // The first 76-point status slot fits at 322 points.
    assert_eq!(has("sounds-status"), width >= 322., "status at {width}");
    assert_eq!(has("sounds-perform"), added, "{width}×{height}");
    assert_eq!(
        has("sounds-monitor"),
        added && rt.state.midiin.input.connected(),
        "{width}×{height}"
    );
    let piano = |id: &str| id.starts_with("sounds-key-");
    assert!(controls.iter().any(|(key, _)| piano(key)));
    for (i, (key, bounds)) in controls.iter().enumerate() {
        let [x, y, w, h] = *bounds;
        assert!(
            w > 0.
                && h > 0.
                && x >= left - 0.5
                && y >= top - 0.5
                && x + w <= left + width + 0.5
                && y + h <= top + height + 0.5,
            "{key} ({x}, {y}, {w}, {h}) outside Sounds at {width}×{height}"
        );
        for (other, r) in &controls[..i] {
            // Accidentals intentionally cover part of the neighbouring whites.
            if piano(key) && piano(other) {
                continue;
            }
            assert!(
                x + w <= r[0] || y + h <= r[1] || r[0] + r[2] <= x || r[1] + r[3] <= y,
                "{key} overlaps {other} at {width}×{height}"
            );
        }
        if piano(key) || matches!(key.as_str(), "sounds-monitor" | "sounds-perform") {
            let hit_y = y + h * if piano(key) { 0.8 } else { 0.5 };
            let hit = rt.element_at_with(x + w * 0.5, hit_y, Pick::new().interactive(true));
            assert_eq!(
                hit.expect("live hit target").key(),
                Some(key.as_str()),
                "{width}×{height}"
            );
        }
    }
}

#[test]
fn arrangement_and_sounds_share_the_window_before_and_after_add() -> anyhow::Result<()> {
    for (size, scale) in [
        ((1280., 720.), 1.),
        ((1440., 900.), 1.),
        ((960., 640.), 1.5),
        (crate::fit::DESIGN_MIN, 1.),
    ] {
        let (_dir, s) = blank()?;
        let mut rt = mount(s, size, scale);
        check_panel(&mut rt, false);
        click(&mut rt, "sounds-add");
        assert_eq!(rt.presented_focus_key(), Some("sounds-perform"), "{size:?}");
        check_panel(&mut rt, true);
        let [_, tools_y, _, tools_h] = rect(&rt, "arrange-tools");
        let [_, y, _, h] = rect(&rt, "arrangement");
        let [x, top, width, height] = rect(&rt, "sounds");
        assert!(
            tools_y + tools_h <= y + 0.5 && y + h <= top + 0.5,
            "{size:?}"
        );
        assert!(x >= -0.5 && x + width <= size.0 + 0.5, "{size:?}");
        assert!(
            top + height <= rect(&rt, "footer-message")[1] + 0.5,
            "{size:?}"
        );
        let track = rt.state.song.doc().tracks()[rt.state.track].id();
        let [_, row, _, row_h] = rect(&rt, &format!("track-{track}"));
        assert!((y..top).contains(&(row + row_h * 0.5)), "{size:?}");
        let [_, edge, _, strip] = rect(&rt, "resize-bottom");
        assert!(
            edge + strip <= rect(&rt, "sounds-search")[1] + 0.5,
            "{size:?}"
        );
    }
    Ok(())
}

#[test]
fn dense_grid_preserves_filtered_preview_and_keyboard_navigation() -> anyhow::Result<()> {
    let (_dir, mut s) = blank()?;
    s.null_explicit = true;
    let before = s.song.doc().clone();
    let mut rt = panel(s);
    rt.set_viewport((900., 150.), 1.);
    settle(&mut rt);
    let press = |rt: &mut Runtime<Studio>, key: Key| {
        let event = KeyEvent::from(key);
        rt.key(event.clone());
        rt.key_up(event);
        settle(rt);
    };
    click(&mut rt, "sounds-auto");
    click(&mut rt, "sounds-search");
    press(&mut rt, Key::Text("bank:lead".into()));
    assert!(rt.find("sounds-preset-market-cry").is_none());
    click(&mut rt, "sounds-next");
    assert_eq!(rt.state.browser.sounds.current, Some("Market Cry"));
    click(&mut rt, "sounds-key-61");
    click(&mut rt, "sounds-dense");
    check_panel(&mut rt, false);
    // Seventh of eight now fits on page one. Keep the non-default pitch.
    assert!(rt.find("sounds-preset-copper-kite").is_some());
    assert!(rt.find("sounds-preset-scoreboard").is_some());
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-market-cry"));
    assert_eq!(rt.state.browser.sounds.search.text, "bank:lead");
    assert_eq!(rt.state.browser.selected_forge, Some("Market Cry"));
    assert!(
        rt.state
            .browser
            .preview
            .selected_path()
            .unwrap()
            .ends_with("61")
    );
    press(&mut rt, Key::Right);
    press(&mut rt, Key::Right);
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-slalom"));
    assert!(rt.state.browser.selected_forge.is_none());
    press(&mut rt, Key::Enter);
    click(&mut rt, "sounds-dense");
    assert!(!rt.state.browser.sounds.dense);
    assert_eq!(rt.presented_focus_key(), Some("sounds-preset-slalom"));
    assert_eq!(rt.state.browser.selected_forge, Some("Slalom"));
    press(&mut rt, Key::Text("/".into()));
    assert_eq!(rt.presented_focus_key(), Some("sounds-search"));
    assert!(!rt.state.browser.preview.playback_pending());
    assert!(!rt.state.midiin.monitor && !rt.state.midiin.input.connected());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn minimum_panel_keeps_the_live_controls_clear_across_breakpoints() -> anyhow::Result<()> {
    let (_dir, s) = blank()?;
    let mut rt = panel(s);
    check_panel(&mut rt, false);
    click(&mut rt, "sounds-add");
    for dense in [false, true] {
        if dense {
            // The first pass ends at 800 points, with the switch visible.
            click(&mut rt, "sounds-dense");
        }
        for w in [
            240., 315., 316., 321., 322., 349., 350., 399., 400., 799., 800.,
        ] {
            rt.set_viewport((w, 144.), 1.);
            settle(&mut rt);
            assert_eq!(rect(&rt, "sounds"), [0., 0., w, 144.]);
            assert_eq!(rt.find("sounds-dense").is_some(), w >= 316.);
            check_panel(&mut rt, true);
        }
    }
    rt.set_viewport((316., 169.), 1.);
    settle(&mut rt);
    check_panel(&mut rt, true);
    assert_eq!(rect(&rt, "sounds-key-36")[3], 24.);
    Ok(())
}

#[test]
fn injected_monitor_fits_between_paging_and_play_without_arming() -> anyhow::Result<()> {
    let (_dir, mut s) = blank()?;
    let _writer = s.midiin.input.inject("Layout keys");
    let mut rt = panel(s);
    assert!(rt.state.midiin.input.injected());
    check_panel(&mut rt, false);
    click(&mut rt, "sounds-add");
    for w in [
        240., 299., 300., 349., 350., 377., 378., 437., 438., 487., 488., 579., 580., 605., 606.,
        799., 800., 960.,
    ] {
        rt.set_viewport((w, 144.), 1.);
        settle(&mut rt);
        assert_eq!(rect(&rt, "sounds"), [0., 0., w, 144.]);
        check_panel(&mut rt, true);
        let [next, y, next_w, _] = rect(&rt, "sounds-next");
        let [monitor, my, mw, mh] = rect(&rt, "sounds-monitor");
        let [play, py, pw, ph] = rect(&rt, "sounds-perform");
        assert_eq!(py, y, "paging row at {w}");
        if w < 300. {
            let [add, ay, _, _] = rect(&rt, "sounds-add");
            assert_eq!(my, ay, "monitor belongs on the search row at {w}");
            assert!(monitor + mw + 4. <= add && next + next_w <= play, "{w}");
        } else {
            assert_eq!(my, y, "monitor belongs on the paging row at {w}");
            assert!(next + next_w <= monitor && monitor + mw + 4. <= play, "{w}");
        }
        assert!(mh >= 24. && ph >= 24., "{w}");
        assert!(mw >= if w < 350. { 38. } else { 70. }, "{w}");
        assert!(pw >= if w < 488. { 40. } else { 120. }, "{w}");
        // Expanding the category filters at 580 temporarily displaces the
        // counter. Whenever present, check its actual bounds against Monitor.
        let counter = rt.elements().into_iter().find(|e| {
            !e.exiting
                && e.text
                    .as_deref()
                    .is_some_and(|t| t.starts_with('1') && t.contains('/'))
        });
        assert_eq!(
            counter.is_some(),
            (378.0..580.0).contains(&w) || w >= 606.,
            "page counter at {w}"
        );
        if let Some(counter) = counter {
            let [x, _, width, _] = counter.rect;
            assert!(x >= next + next_w && x + width <= monitor, "{w}");
        }
        assert!(!rt.state.midiin.monitor && !rt.state.midiin.input.recording());
    }
    Ok(())
}

fn completed(s: &Studio) -> Vec<u8> {
    let track = s.song.doc().tracks()[s.track].id();
    let owner = s
        .recent
        .target(s.session_id, track)
        .expect("played selected track");
    s.recent
        .preview(owner, Instant::now(), s.song.doc().tempo())
        .into_iter()
        .map(|note| note.key)
        .collect()
}

#[test]
fn scaled_short_dock_hands_letters_between_search_and_the_added_track() -> anyhow::Result<()> {
    let (_dir, mut s) = blank()?;
    s.layout.bottom_height_editor = 150.;
    let mut rt = mount(s, (960., 640.), 1.5);
    rt.poll = Some(crate::poll);
    click(&mut rt, "recent-enable");
    assert!(rt.state.recent.enabled());
    click(&mut rt, "sounds-dense");
    assert!(rt.state.browser.sounds.dense);
    click(&mut rt, "sounds-search");
    assert_eq!(rt.presented_focus_key(), Some("sounds-search"));
    let letter = |k: &str| KeyEvent::from(Key::Text(k.into()));
    rt.key(letter("a"));
    rt.key_up(letter("a"));
    rt.frame(0.016);
    assert_eq!(rt.state.browser.sounds.search.text, "a");
    rt.key(KeyEvent::from(Key::Backspace));
    rt.key_up(KeyEvent::from(Key::Backspace));
    rt.frame(0.016);
    assert!(rt.state.browser.sounds.search.text.is_empty());
    click(&mut rt, "sounds-add");
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    let added = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    rt.key(letter("a"));
    rt.frame(0.016);
    assert!(completed(&rt.state).is_empty());
    rt.key_up(letter("a"));
    rt.frame(0.016);
    assert_eq!(completed(&rt.state), [60]);

    rt.key(letter("w"));
    rt.frame(0.016);
    assert!(crate::typing::held_pitch(&rt.state, 61));
    click(&mut rt, "sounds-search");
    // Moving focus must close W before its delayed key-up reaches Search.
    assert!(!crate::typing::held_pitch(&rt.state, 61));
    assert_eq!(completed(&rt.state), [60, 61]);
    rt.key_up(letter("w"));
    rt.frame(0.016);
    rt.key(letter("s"));
    rt.key_up(letter("s"));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("sounds-search"));
    assert_eq!(rt.state.browser.sounds.search.text, "s");
    assert_eq!(completed(&rt.state), [60, 61]);
    click(&mut rt, "sounds-perform");
    rt.key(letter("k"));
    rt.key_up(letter("k"));
    rt.frame(0.016);
    assert_eq!(completed(&rt.state), [60, 61, 72]);
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}
