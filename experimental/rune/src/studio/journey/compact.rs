//! Real pointer and focus routes through a small Studio window. A mounted
//! element can still be hidden behind a scroll edge or a stationary footer.
use super::*;
use rune::Key;

pub(crate) const WINDOWS: [((f32, f32), f32); 2] = [((1024., 576.), 1.), ((819.2, 460.8), 1.25)];

pub(crate) fn mount(s: Studio, size: (f32, f32), scale: f32) -> Runtime<Studio> {
    assert!(s.null);
    let spec = crate::AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, scale));
    rt.window_focus(true);
    rt
}

pub(crate) fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.settle_all();
    rt.frame(0.016);
}

pub(crate) fn rect(rt: &Runtime<Studio>, name: &str) -> [f32; 4] {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing {name}"))
        .rect
}

pub(crate) fn visible(rt: &Runtime<Studio>, name: &str) -> (f32, f32) {
    let nodes = rt.elements();
    let item = nodes
        .iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(name))
        .unwrap_or_else(|| panic!("missing {name}"));
    let [x, y, w, h] = item.rect;
    assert!(
        !item.disabled && !item.inert && w > 0. && h > 0.,
        "{name} disabled"
    );
    for parent in &nodes {
        if !parent.exiting
            && (parent.clips || parent.key.as_deref() == Some("studio"))
            && item
                .path
                .strip_prefix(&parent.path)
                .is_some_and(|s| s.starts_with('/'))
        {
            let [a, b, c, d] = parent.rect;
            assert!(
                x >= a - 1. && y >= b - 1. && x + w <= a + c + 1. && y + h <= b + d + 1.,
                "{name} {:?} cropped by {} {:?}",
                item.rect,
                parent.path,
                parent.rect
            );
        }
    }
    (x + w / 2., y + h / 2.)
}

pub(crate) fn wheel(rt: &mut Runtime<Studio>, x: f32, y: f32, dx: f32, dy: f32) {
    rt.pointer_move(x, y);
    rt.wheel_event(rune::WheelEvent::new(dx, dy).at(x, y));
    settle(rt);
}

pub(crate) fn press(rt: &mut Runtime<Studio>, name: &str) {
    let (x, y) = visible(rt, name);
    rt.pointer_down(x, y);
    rt.pointer_up(x, y);
    settle(rt);
}

pub(crate) fn tab(rt: &mut Runtime<Studio>, name: &str) {
    // Forward Tab on Arrangement toggles the dock. Shift+Tab traverses it.
    let reverse = rt.state.page == Page::Arrange;
    let stops = rt
        .elements()
        .iter()
        .filter(|e| e.focusable && !e.inert && !e.exiting)
        .count();
    for _ in 0..=stops {
        if rt.presented_focus_key() == Some(name) {
            settle(rt);
            // The roving toolbar can exceed its viewport. Its active
            // descendant is checked individually before each activation.
            if name != "forge-editor" {
                visible(rt, name);
            }
            return;
        }
        key(rt, Key::Tab, reverse);
    }
    panic!("Tab did not reach {name}: {:?}", rt.presented_focus_key());
}

#[test]
fn saturation_mix_above_operations() -> anyhow::Result<()> {
    for (size, scale) in WINDOWS {
        let mut f = transport_runtime()?;
        let rt = &mut f.rt;
        let track = rt.state.song.doc().tracks()[0].id();
        let target = rizz_core::edit::DeviceTarget::Track(track);
        rt.state
            .song
            .ctl
            .insert_builtin(target, 0, rizz_core::BuiltinKind::Saturation)?;
        rt.state.select_clip(0, 0);
        rt.state.switch(Page::Devices);
        rt.set_viewport(size, scale);
        settle(rt);
        let mix = "fx-param-mix";
        let doc = rt.state.song.doc().clone();
        let history = rt.state.song.ctl.undo_stack().undo_len();
        let remove = rect(rt, "fx-remove");
        // Traverse from the initial scroll position before testing the wheel.
        if scale > 1. {
            visible(rt, "fx-controls-scroll-hint");
        }
        tab(rt, mix);
        visible(rt, "fx-knob-mix");
        key(rt, Key::Enter, false);
        settle(rt);
        visible(rt, "fx-entry-mix");
        key(rt, Key::Text("37".into()), false);
        key(rt, Key::Escape, false);
        settle(rt);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert_eq!(rt.presented_focus_key(), Some(mix));
        if scale > 1. {
            let [x, y, _, h] = rect(rt, "fx-saturation-scroll");
            wheel(rt, x + 4., y + h / 2., 0., 380.);
        }
        let [x, y, _, h] = rect(rt, "fx-param-drive_db");
        wheel(rt, x - 4., y + h / 2., 0., -380.);
        let (x, y) = visible(rt, mix);
        visible(rt, "fx-knob-mix");
        assert_eq!(remove, rect(rt, "fx-remove"));
        if scale > 1. {
            let [_, top, _, height] = rect(rt, "fx-saturation-scroll");
            assert!(top + height <= remove[1]);
        }
        rt.pointer_down(x, y);
        rt.pointer_move(x, y + 15.);
        rt.pointer_up(x, y + 15.);
        settle(rt);
        let changed = |rt: &Runtime<Studio>| {
            let slot = &rt.state.song.doc().tracks()[0].devices()[0];
            assert_eq!(slot.id(), doc.tracks()[0].devices()[0].id());
            assert!(slot.params().get("mix").unwrap() < 100.);
            assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), history + 1);
        };
        changed(rt);
        assert!(rt.state.song.ctl.undo()?);
        settle(rt);
        tab(rt, mix);
        key(rt, Key::Left, false);
        changed(rt);
        assert!(rt.state.song.ctl.undo()?);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    }
    Ok(())
}
