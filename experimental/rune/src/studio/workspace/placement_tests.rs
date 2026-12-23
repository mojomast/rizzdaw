use super::*;
use crate::workspace;
use rune::{AppSpec, Env, KeyEvent, Runtime};

fn mounted(size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.switch(crate::Page::Arrange);
    s.layout = Default::default();
    s.layout.bottom_open = true;
    s.layout.bottom_tab = crate::layout::BottomTab::Editor;
    workspace::open(&mut s);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    assert!(rt.find("arrangement").is_some());
    assert!(rt.find("compose-pane-notes").is_some());
    Ok(rt)
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.settle_all();
    rt.frame(0.016);
}

fn key(rt: &mut Runtime<Studio>, key: Key, alt: bool) {
    let mut event = KeyEvent::from(key);
    event.mods.alt = alt;
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
    settle(rt);
}

fn click(rt: &mut Runtime<Studio>, id: &str) {
    rt.click(id);
    settle(rt);
}

fn rect(rt: &Runtime<Studio>, key: &str) -> [f32; 4] {
    rt.presented(key)
        .unwrap_or_else(|| panic!("missing {key}"))
        .0
}

fn layouts(rt: &mut Runtime<Studio>) {
    click(rt, "wui-menu-compose");
    click(rt, "wui-item-compose-layouts");
    settle(rt);
    assert!(rt.find("compose-layout-popup").is_some());
}

#[test]
fn stale_named_layout_refresh_keeps_typed_name_then_reveals_the_saved_split() -> anyhow::Result<()>
{
    use crate::workspace::recall::library::Library;
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mounted((960., 840.))?;
    rt.state.paths.local = dir.path().to_owned();
    let doc = rt.state.song.doc().clone();
    click(&mut rt, "compose-move");
    click(&mut rt, "compose-drop-3-Right");
    settle(&mut rt);
    layouts(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("wui-ps-layouts-1-search"));
    click(&mut rt, "wui-ps-layouts-1-saveas");
    key(&mut rt, Key::Text("Keys".into()), false);
    click(&mut rt, "wui-ps-layouts-1-saveas-btn");
    settle(&mut rt);
    assert_eq!(
        Library::load(dir.path())?.names().collect::<Vec<_>>(),
        ["Keys"]
    );
    click(&mut rt, "wui-ps-layouts-2-load-Compose");
    rt.update(|s, tx| {
        workspace::sync(s, tx);
    });
    settle(&mut rt);
    assert!(!workspace::mounted(&rt.state, Panel::Automation));

    layouts(&mut rt);
    click(&mut rt, "wui-ps-layouts-3-saveas");
    key(&mut rt, Key::Text("Draft".into()), false);
    Library::load(dir.path())?.rename(dir.path(), "Keys", "Stage".into())?;
    click(&mut rt, "wui-ps-layouts-3-saveas-btn");
    assert!(rt.find("wui-ps-layouts-3-error").is_some());
    click(&mut rt, "compose-layout-refresh");
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("wui-ps-layouts-4-search"));
    assert_eq!(
        crate::workspace_ui::preset_switcher::PresetSwitcherHost::preset_switcher_ui(&rt.state)
            .save_edit
            .text,
        "Draft"
    );
    key(&mut rt, Key::Text("Stage".into()), false);
    click(&mut rt, "wui-ps-layouts-4-load-Stage");
    rt.update(|s, tx| {
        workspace::sync(s, tx);
    });
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    assert!(workspace::mounted(&rt.state, Panel::Automation));
    let (x, _) = rt.find("compose-pane-notes").unwrap();
    assert!((0.0..960.).contains(&x));
    let arrangement = rt.find("arrangement").unwrap();
    for panel in ["automation", "notes"] {
        // The measured strip follows focus. At 960 px, selecting Automation
        // can move Notes into the overflow menu while its pane stays mounted.
        let tab = format!("wui-tab-{panel}");
        if rt.find(&tab).is_some() {
            click(&mut rt, &tab);
        } else {
            click(&mut rt, "wui-overflow");
            click(&mut rt, &format!("wui-of-{panel}"));
        }
        rt.update(|s, tx| {
            workspace::sync(s, tx);
        });
        settle(&mut rt);
        assert!(rt.find(&tab).is_some());
        assert!(rt.find("wui-overflow-list").is_none());
        let (x, _) = rt.find(&format!("compose-pane-{panel}")).unwrap();
        assert!((0.0..960.).contains(&x), "reveal the existing {panel} pane");
        assert_eq!(rt.find("arrangement"), Some(arrangement));
    }
    assert_eq!(
        Library::load(dir.path())?.names().collect::<Vec<_>>(),
        ["Stage"]
    );
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn reopening_song_retires_layout_input_but_keeps_the_live_split() -> anyhow::Result<()> {
    use crate::workspace_ui::preset_switcher::{PresetIntent, PresetSwitcherHost};
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = mounted((1920., 1080.))?;
    rt.state.paths.local = dir.path().to_owned();
    click(&mut rt, "compose-move");
    click(&mut rt, "compose-drop-3-Right");
    let committed = rt.state.workspace.lower.current().clone();
    layouts(&mut rt);
    key(&mut rt, Key::Text("Mix".into()), false);
    let session = rt.state.session_id;
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    rt.update(|s, tx| s.request(crate::Transition::Open(path), tx));
    settle(&mut rt);
    rt.update(|s, tx| {
        workspace::sync(s, tx);
    });
    settle(&mut rt);
    assert_ne!(session, rt.state.session_id);
    assert_eq!(rt.state.workspace.lower.current(), &committed);
    assert!(rt.find("compose-layout-popup").is_none());
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    rt.state.paths.local = dir.path().to_owned();
    layouts(&mut rt);
    rt.update(|s, _| {
        s.emit_preset_switcher(PresetIntent::Load {
            switcher: "layouts-1".into(),
            preset: "Mix".into(),
            gesture_id: 1,
        })
    });
    settle(&mut rt);
    assert_eq!(rt.state.workspace.lower.current(), &committed);
    assert_eq!(rt.presented_focus_key(), Some("wui-ps-layouts-2-search"));
    assert!(rt.state.preset_switcher_ui().search_edit.text.is_empty());
    Ok(())
}

#[test]
fn focused_inactive_tab_previews_cancels_then_splits_below_forge() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let arrangement = rt.find("arrangement").unwrap();
    let original = rt.state.workspace.lower.current().clone();
    click(&mut rt, "wui-tab-notes");
    key(&mut rt, Key::Right, false);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-automation"));
    assert_eq!(rt.state.workspace.lower.left(), Panel::Notes);
    key(&mut rt, Key::Enter, true);
    assert_eq!(rt.presented_focus_key(), Some("compose-drop-2-Below"));
    assert!(rt.find("compose-drop-3-Tab").is_none());
    key(&mut rt, Key::Down, false);
    assert_eq!(rt.presented_focus_key(), Some("compose-drop-3-Below"));
    key(&mut rt, Key::Left, false);
    assert_eq!(rt.presented_focus_key(), Some("compose-drop-3-Above"));
    assert!(
        rt.find("compose-preview-automation").unwrap().1
            < rt.find("compose-preview-forge").unwrap().1
    );
    assert!(rt.find("compose-pane-automation").is_none());
    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-automation"));
    assert_eq!(rt.state.workspace.lower.current(), &original);
    assert!(!workspace::menu_open(&rt.state));

    key(&mut rt, Key::Enter, true);
    key(&mut rt, Key::Down, false);
    assert!(
        rt.find("compose-preview-automation").unwrap().1
            > rt.find("compose-preview-forge").unwrap().1
    );
    key(&mut rt, Key::Enter, false);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-automation"));
    assert!(rt.find("compose-placement").is_none());
    let (fx, fy) = rt.find("compose-pane-forge").unwrap();
    let (ax, ay) = rt.find("compose-pane-automation").unwrap();
    assert!(ay > fy && (ax - fx).abs() < 1.);
    assert!(rt.find("compose-pane-notes").unwrap().0 < ax);
    assert_eq!(
        rt.state.workspace.lower.current().revision(),
        original.revision() + 1
    );
    assert_eq!(rt.find("arrangement"), Some(arrangement));
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn menu_cancel_preserves_maximized_editor_and_returns_to_menu_button() -> anyhow::Result<()> {
    let mut rt = mounted((1280., 900.))?;
    click(&mut rt, "compose-left");
    assert!(workspace::maximized(&rt.state));
    let original = rt.state.workspace.lower.current().clone();
    click(&mut rt, "wui-menu-compose");
    click(&mut rt, "wui-item-compose-move");
    key(&mut rt, Key::End, false);
    assert_eq!(rt.presented_focus_key(), Some("compose-drop-3-Right"));
    click(&mut rt, "compose-move-cancel");
    assert_eq!(rt.presented_focus_key(), Some("wui-menu-compose"));
    assert!(workspace::maximized(&rt.state));
    assert_eq!(rt.state.workspace.lower.current(), &original);
    assert!(rt.find("compose-pane-forge").is_none());
    click(&mut rt, "compose-left");
    assert!(rt.find("arrangement").is_some());
    assert!(rt.find("compose-pane-forge").is_some());
    Ok(())
}

#[test]
fn compact_move_reveals_last_destination_and_returns_to_a_live_trigger() -> anyhow::Result<()> {
    let mut rt = mounted((960., 840.))?;
    rt.update(|s, _| {
        s.layout
            .set_bottom_tab_height(crate::layout::BottomTab::Editor, 150.);
    });
    settle(&mut rt);
    let original = rt.state.workspace.lower.current().clone();
    click(&mut rt, "compose-move");
    // Shrink past the toolbar breakpoint while the dialog owns keyboard focus.
    rt.set_viewport((640., 840.), 1.);
    settle(&mut rt);
    settle(&mut rt);
    assert!(rt.find("compose-move").is_none());
    key(&mut rt, Key::End, false);
    assert_eq!(rt.presented_focus_key(), Some("compose-drop-3-Right"));
    let elements = rt.elements();
    let bounds = |key: &str| {
        elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    };
    let [_, top, _, height] = bounds("bottom-slot");
    let [_, y, _, h] = bounds(DIALOG);
    assert!(y >= top + 54. && y + h <= top + height);
    let [_, list_y, _, list_h] = bounds("compose-destinations");
    let [_, row_y, _, row_h] = bounds("compose-drop-3-Right");
    assert!(row_h > 0. && row_y >= list_y && row_y + row_h <= list_y + list_h);

    key(&mut rt, Key::Escape, false);
    assert_eq!(rt.presented_focus_key(), Some("wui-menu-compose"));
    assert_eq!(rt.state.workspace.lower.current(), &original);
    key(&mut rt, Key::Enter, false);
    assert!(rt.find("wui-item-compose-move").is_some());
    Ok(())
}

#[test]
fn pointer_can_split_and_rejoin_beyond_the_visible_surface() -> anyhow::Result<()> {
    let mut rt = mounted((960., 840.))?;
    let first = rt.state.workspace.lower.current().clone();
    let (x, y) = rt.find("compose-left").unwrap();
    click(&mut rt, "compose-move");
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.pointer_up(x, y);
    settle(&mut rt);
    assert!(!workspace::maximized(&rt.state));
    assert_eq!(rt.presented_focus_key(), Some("compose-move"));
    assert_eq!(rt.state.workspace.lower.current(), &first);

    click(&mut rt, "compose-move");
    click(&mut rt, "compose-drop-3-Right");
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    let (x, _) = rt.find("compose-pane-notes").unwrap();
    assert!(
        (0.0..960.).contains(&x),
        "reveal the newly split Piano Roll"
    );
    assert!(workspace::mounted(&rt.state, Panel::Forge));
    assert!(workspace::mounted(&rt.state, Panel::Automation));
    assert!(workspace::mounted(&rt.state, Panel::Notes));
    assert_ne!(
        rt.state.workspace.lower.group_of(Panel::Notes),
        rt.state.workspace.lower.group_of(Panel::Automation)
    );
    click(&mut rt, "compose-move");
    click(&mut rt, "compose-drop-2-Tab");
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    assert_eq!(
        rt.state.workspace.lower.group_of(Panel::Notes),
        rt.state.workspace.lower.group_of(Panel::Automation)
    );
    assert!(!workspace::mounted(&rt.state, Panel::Automation));
    assert!(rt.find("arrangement").is_some());
    assert!(rt.find("compose-pane-notes").is_some());
    assert!(rt.find("compose-pane-forge").is_some());
    Ok(())
}

#[test]
fn pointer_grip_drop_commits_solved_split_and_focuses_moved_tab() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let selection = (rt.state.track, rt.state.clip);
    let arrangement = rt.find("arrangement").unwrap();
    let original = rt.state.workspace.lower.current().clone();
    let editors = rt.state.workspace.lower.group_of(Panel::Notes);
    let forge_group = rt.state.workspace.lower.group_of(Panel::Forge);
    let [gx, gy, gw, gh] = rect(&rt, "compose-grip");
    let [fx, fy, fw, fh] = rect(&rt, "compose-pane-forge");
    let (px, py) = (fx + fw * 0.875, fy + fh * 0.5);
    rt.pointer_down(gx + gw * 0.5, gy + gh * 0.5);
    rt.pointer_move(px, py);
    rt.frame(0.016);
    assert!(rt.find("compose-snap").is_some());
    rt.pointer_up(px, py);
    settle(&mut rt);
    settle(&mut rt);

    assert!(rt.find("compose-snap").is_none());
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    assert!(rt.state.workspace.dragging.is_none());
    let notes = rt.state.workspace.lower.group_of(Panel::Notes).unwrap();
    assert_ne!(Some(notes), editors);
    assert_ne!(Some(notes), forge_group);
    assert_eq!(rt.state.workspace.lower.group_of(Panel::Forge), forge_group);
    assert!(workspace::mounted(&rt.state, Panel::Notes));
    assert!(workspace::mounted(&rt.state, Panel::Forge));
    let [fx, _, _, _] = rect(&rt, "compose-pane-forge");
    let [nx, _, _, _] = rect(&rt, "compose-pane-notes");
    assert!(fx < nx, "the pointer drop lands to the right of Forge");
    assert_eq!(
        rt.state.workspace.lower.current().revision(),
        original.revision() + 1
    );
    assert_eq!(rt.find("arrangement"), Some(arrangement));
    assert_eq!((rt.state.track, rt.state.clip), selection);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    let solution = rt.state.workspace.lower.solution(1920., 420.).unwrap().0;
    assert_eq!(solution.panels.len(), Panel::EDITORS.len() + 1);
    assert_eq!(
        solution.panels.iter().filter(|pane| pane.active).count(),
        3,
        "one pane per live stack; no duplicate or orphan panes"
    );
    let encoded = rt.state.workspace.lower.encode().unwrap();
    let mut restored = crate::workspace::compose::Compose::default();
    assert!(restored.restore(&encoded, Panel::Notes));
    assert_eq!(
        restored.solution(1920., 420.).unwrap(),
        rt.state.workspace.lower.solution(1920., 420.).unwrap()
    );
    Ok(())
}

#[test]
fn escape_during_pointer_drag_restores_move_trigger_and_keeps_layout() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let original = rt.state.workspace.lower.current().clone();
    let encoded = rt.state.workspace.lower.encode();
    let [gx, gy, gw, gh] = rect(&rt, "compose-grip");
    let [fx, fy, fw, fh] = rect(&rt, "compose-pane-forge");
    let (px, py) = (fx + fw * 0.875, fy + fh * 0.5);
    rt.pointer_down(gx + gw * 0.5, gy + gh * 0.5);
    rt.pointer_move(px, py);
    rt.frame(0.016);
    assert!(rt.find("compose-snap").is_some());

    key(&mut rt, Key::Escape, false);
    settle(&mut rt);
    settle(&mut rt);
    assert!(rt.find("compose-snap").is_none());
    assert_eq!(rt.presented_focus_key(), Some("compose-move"));
    assert!(rt.state.workspace.dragging.is_none());
    assert_eq!(rt.state.workspace.lower.current(), &original);
    assert_eq!(rt.state.workspace.lower.encode(), encoded);
    assert!(rt.find("compose-placement").is_none());
    assert!(rt.find("compose-pane-notes").is_some());
    Ok(())
}

#[test]
fn move_chooser_refuses_a_destination_after_the_solved_layout_changes() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let selection = (rt.state.track, rt.state.clip);
    click(&mut rt, "compose-move");
    assert!(rt.find("compose-placement").is_some());
    rt.update(|s, _| s.workspace.lower.resize(0.62, true));
    let revised = rt.state.workspace.lower.current().clone();
    key(&mut rt, Key::Enter, false);
    assert!(rt.find("compose-placement").is_none());
    assert!(rt.state.notice.contains("Layout changed"));
    assert_eq!(rt.state.workspace.lower.current(), &revised);
    assert_eq!(rt.state.workspace.lower.ratio_bp(), 6200);
    assert_eq!(
        rt.state.workspace.lower.group_of(Panel::Notes),
        rt.state.workspace.lower.group_of(Panel::Automation)
    );
    assert_eq!(rt.presented_focus_key(), Some("compose-move"));
    assert_eq!((rt.state.track, rt.state.clip), selection);
    assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}
