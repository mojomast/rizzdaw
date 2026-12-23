use super::*;
use crate::float::Panel as FloatPanel;
use crate::workspace;
use crate::workspace_ui::surface_picker::{
    self as picker, Destination, SurfaceEntry, SurfaceStatus,
};
use rune::{AppSpec, Env, Key, KeyEvent, Mods, Runtime};
use std::sync::Arc;

fn example() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json")
}

fn settle(rt: &mut Runtime<Studio>) {
    rt.settle_all();
    rt.frame(0.016);
}

fn mount_state(mut s: Studio, size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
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
    rt.frame(0.0);
    settle(&mut rt);
    Ok(rt)
}

fn mounted(size: (f32, f32)) -> anyhow::Result<Runtime<Studio>> {
    let s = Studio::new(crate::Score::load(&example(), true)?);
    mount_state(s, size)
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
    settle(rt);
}

fn click(rt: &mut Runtime<Studio>, id: &str) {
    rt.click(id);
    settle(rt);
    settle(rt);
}

fn primary() -> Mods {
    Mods::CMD
        | if cfg!(target_os = "macos") {
            Mods::LOGO
        } else {
            Mods::CTRL
        }
}

fn send_shortcut(rt: &mut Runtime<Studio>) {
    let event = KeyEvent {
        key: Key::Command('p'),
        mods: primary() | Mods::SHIFT,
    };
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt);
    settle(rt);
}

fn picker_key(rt: &Runtime<Studio>) -> String {
    rt.state
        .workspace
        .catalogue
        .open
        .as_ref()
        .expect("panel picker open")
        .model
        .key
        .clone()
}

fn open_with_shortcut(rt: &mut Runtime<Studio>) -> String {
    send_shortcut(rt);
    let key = picker_key(rt);
    let search = format!("wui-sp-{key}-search");
    assert_eq!(rt.presented_focus_key(), Some(search.as_str()));
    search
}

fn open_via_menu(rt: &mut Runtime<Studio>) -> String {
    click(rt, "wui-menu-compose");
    click(rt, "wui-item-compose-panels");
    settle(rt);
    let key = picker_key(rt);
    let search = format!("wui-sp-{key}-search");
    assert_eq!(rt.presented_focus_key(), Some(search.as_str()));
    search
}

fn type_query(rt: &mut Runtime<Studio>, query: &str) {
    rt.paste(query);
    settle(rt);
}

fn entry<'a>(rt: &'a Runtime<Studio>, id: &str) -> &'a SurfaceEntry {
    let open = rt
        .state
        .workspace
        .catalogue
        .open
        .as_ref()
        .expect("panel picker open");
    open.model
        .surfaces
        .iter()
        .find(|entry| entry.surface_id == id)
        .unwrap_or_else(|| panic!("missing surface {id}"))
}

fn confirm(rt: &mut Runtime<Studio>) {
    rt.update(|s, tx| {
        workspace::sync(s, tx);
    });
    settle(rt);
    settle(rt);
    settle(rt);
}

#[test]
fn catalogue_searches_aliases_categories_and_reports_honest_statuses() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    open_with_shortcut(&mut rt);
    assert_eq!(entry(&rt, "notes").status, SurfaceStatus::OpenFocused);
    assert_eq!(entry(&rt, "notes").category.as_deref(), Some("Sequencing"));
    assert_eq!(
        entry(&rt, "notes").destinations,
        vec![Destination::ExistingGroup]
    );
    assert_eq!(entry(&rt, "forge").status, SurfaceStatus::OpenUnfocused);
    assert_eq!(entry(&rt, "drums").status, SurfaceStatus::Closed);
    assert_eq!(entry(&rt, "float-mixer").status, SurfaceStatus::Closed);
    assert_eq!(entry(&rt, "float-editor").status, SurfaceStatus::Closed);
    assert!(
        entry(&rt, "float-mixer")
            .destinations
            .contains(&Destination::Float)
    );
    assert!(
        entry(&rt, "float-mixer")
            .aliases
            .iter()
            .any(|alias| alias == "Console")
    );

    type_query(&mut rt, "piano");
    let key = picker_key(&rt);
    assert!(rt.find(&format!("wui-sp-{key}-row-notes")).is_some());
    assert!(rt.find(&format!("wui-sp-{key}-row-drums")).is_none());
    assert!(rt.find(&format!("wui-sp-{key}-dest-notes-0")).is_some());
    let labels: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        labels
            .iter()
            .any(|label| label == "Piano Roll — focused · Sequencing"),
        "{labels:?}"
    );

    press(&mut rt, Key::Escape);
    assert!(rt.find(POPUP).is_none());
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "granular");
    let key = picker_key(&rt);
    assert!(rt.find(&format!("wui-sp-{key}-row-grains")).is_some());
    assert!(rt.find(&format!("wui-sp-{key}-row-notes")).is_none());

    press(&mut rt, Key::Escape);
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "mixing");
    let key = picker_key(&rt);
    for id in ["eq", "routing", "float-mixer", "float-devices"] {
        assert!(
            rt.find(&format!("wui-sp-{key}-row-{id}")).is_some(),
            "missing {id}"
        );
    }
    assert!(rt.find(&format!("wui-sp-{key}-row-notes")).is_none());
    let labels: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("EQ — closed · Mixing")),
        "{labels:?}"
    );

    press(&mut rt, Key::Escape);
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "zzz");
    let key = picker_key(&rt);
    assert!(rt.find(&format!("wui-sp-{key}-empty")).is_some());

    #[cfg(feature = "manifold-experimental")]
    {
        press(&mut rt, Key::Escape);
        open_with_shortcut(&mut rt);
        type_query(&mut rt, "plucked");
        let key = picker_key(&rt);
        assert!(rt.find(&format!("wui-sp-{key}-row-strings")).is_some());
        assert!(rt.find(&format!("wui-sp-{key}-row-notes")).is_none());
    }
    Ok(())
}

#[test]
fn menu_and_shortcut_open_closed_panel_without_touching_document_or_selection() -> anyhow::Result<()>
{
    let mut rt = mounted((1280., 720.))?;
    assert!(
        rt.find("compose-panels").is_none(),
        "narrow toolbar keeps the panel trigger behind the menu"
    );
    let doc = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let selection = (rt.state.track, rt.state.clip);
    let layout = rt.state.workspace.lower.current().clone();

    open_via_menu(&mut rt);
    assert!(rt.find(POPUP).is_some());
    press(&mut rt, Key::Escape);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.presented_focus_key(), Some("wui-menu-compose"));
    assert_eq!(rt.state.workspace.lower.current(), &layout);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));

    open_with_shortcut(&mut rt);
    type_query(&mut rt, "drums");
    press(&mut rt, Key::Down);
    assert_eq!(rt.state.workspace.catalogue.ui.cursor, Some(0));
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.state.workspace.lower.left(), Panel::Drums);
    assert!(workspace::mounted(&rt.state, Panel::Drums));
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-drums"));
    assert_eq!(rt.state.workspace.reveal_pane, None);
    assert_eq!(
        rt.elements()
            .iter()
            .filter(|e| e.key.as_deref() == Some("compose-pane-drums"))
            .count(),
        1,
        "one editor instance only"
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!((rt.state.track, rt.state.clip), selection);
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    Ok(())
}

#[test]
fn focus_finds_existing_pane_and_split_editor_without_rewriting_layout() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    let layout = rt.state.workspace.lower.current().clone();
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "gold finch");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(
        rt.state.workspace.lower.current(),
        &layout,
        "focus keeps the solved layout"
    );
    assert!(rt.find("compose-pane-forge").is_some());
    assert_eq!(rt.presented_focus_key(), Some("compose-forge"));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));

    rt.update(|s, _| {
        let group = s.workspace.lower.group_of(Panel::Notes).unwrap();
        assert!(s.workspace.lower.activate(Panel::Automation));
        assert!(s.workspace.lower.dock(rizz_workspace_model::DropTarget {
            window: rizz_workspace_model::WindowId::MAIN,
            group,
            kind: rizz_workspace_model::DropZoneKind::Edge(rizz_workspace_model::DropEdge::Right),
        }));
    });
    settle(&mut rt);
    assert!(workspace::mounted(&rt.state, Panel::Automation));
    assert!(workspace::mounted(&rt.state, Panel::Notes));
    assert_eq!(rt.state.workspace.lower.left(), Panel::Automation);
    let split = rt.state.workspace.lower.current().clone();
    open_with_shortcut(&mut rt);
    assert_eq!(entry(&rt, "notes").status, SurfaceStatus::OpenUnfocused);
    assert!(entry(&rt, "notes").focuses_existing);
    type_query(&mut rt, "piano");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.state.workspace.lower.left(), Panel::Notes);
    assert_eq!(
        rt.state.workspace.lower.current().main(),
        split.main(),
        "focus does not duplicate or re-split panes"
    );
    assert!(workspace::mounted(&rt.state, Panel::Automation));
    assert!(workspace::mounted(&rt.state, Panel::Notes));
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn escape_restores_focus_from_shortcut_menu_and_toolbar_and_modal_owns_keys() -> anyhow::Result<()>
{
    let mut rt = mounted((1920., 1080.))?;
    rt.update(|_, tx| tx.focus("wui-tab-notes", true));
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));
    open_with_shortcut(&mut rt);
    let doc = rt.state.song.doc().clone();
    let chord = KeyEvent {
        key: Key::Command('k'),
        mods: primary(),
    };
    rt.key(chord.clone());
    rt.key_up(chord);
    settle(&mut rt);
    assert!(
        !rt.state.commands.is_open(),
        "global palette shortcut is modal-blocked"
    );
    assert!(rt.find(POPUP).is_some());
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    press(&mut rt, Key::Escape);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.presented_focus_key(), Some("wui-tab-notes"));

    open_via_menu(&mut rt);
    assert!(rt.find(POPUP).is_some());
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("wui-menu-compose"));

    assert!(rt.find("compose-panels").is_some());
    click(&mut rt, "compose-panels");
    settle(&mut rt);
    let key = picker_key(&rt);
    let search = format!("wui-sp-{key}-search");
    assert_eq!(rt.presented_focus_key(), Some(search.as_str()));
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("compose-panels"));

    // Confirming the already-focused Piano Roll closes without duplicating it.
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "piano");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.state.workspace.lower.left(), Panel::Notes);
    assert_eq!(rt.presented_focus_key(), Some("compose-panels"));
    Ok(())
}

#[test]
fn chooser_modal_and_text_entry_block_the_catalogue_shortcut() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    click(&mut rt, crate::workspace::ADD_TRIGGER);
    assert!(workspace::menu_open(&rt.state));
    send_shortcut(&mut rt);
    assert!(!rt.state.workspace.catalogue.visible());
    assert!(rt.find(POPUP).is_none());
    press(&mut rt, Key::Escape);
    assert!(!workspace::menu_open(&rt.state));

    if rt.find("wui-tab-sounds").is_none() {
        click(&mut rt, "wui-overflow");
        click(&mut rt, "wui-of-sounds");
    } else {
        click(&mut rt, "wui-tab-sounds");
    }
    rt.update(|s, tx| {
        workspace::sync(s, tx);
    });
    settle(&mut rt);
    settle(&mut rt);
    assert_eq!(rt.presented_focus_key(), Some("discovery-search"));
    send_shortcut(&mut rt);
    assert!(
        !rt.state.workspace.catalogue.visible(),
        "text entry keeps the shortcut"
    );
    assert!(rt.find(POPUP).is_none());
    press(&mut rt, Key::Text("drums".into()));
    assert!(!rt.state.workspace.catalogue.visible());
    assert_eq!(rt.presented_focus_key(), Some("discovery-search"));
    Ok(())
}

#[test]
fn floating_panel_opens_once_and_focus_finds_existing_window() -> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "console");
    let key = picker_key(&rt);
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-0"))
            .is_some()
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-1"))
            .is_some()
    );
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Right);
    assert_eq!(rt.state.workspace.catalogue.ui.dest_cursor, 1);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert!(FloatPanel::Mixer.floated(&rt.state));
    let handle = rt
        .state
        .float_handles
        .get(FloatPanel::Mixer.key())
        .map(|h| h.key().to_owned());
    assert!(handle.is_some());
    assert_eq!(rt.state.float_handles.len(), 1);
    assert!(
        workspace::active(&rt.state),
        "floating Mixer keeps Compose active"
    );
    assert_eq!(rt.state.workspace.lower.left(), Panel::Notes);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));

    open_with_shortcut(&mut rt);
    type_query(&mut rt, "console");
    let key = picker_key(&rt);
    let labels: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        labels
            .iter()
            .any(|label| label.starts_with("Mixer — open") && label.contains("focuses open window")),
        "{labels:?}"
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-0"))
            .is_some()
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-1"))
            .is_none()
    );
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert!(FloatPanel::Mixer.floated(&rt.state));
    assert_eq!(
        rt.state.float_handles.len(),
        1,
        "focus never duplicates the host window"
    );
    assert_eq!(
        rt.state
            .float_handles
            .get(FloatPanel::Mixer.key())
            .map(|h| h.key().to_owned()),
        handle
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn docked_browser_focus_keeps_the_dock_and_editor_dock_returns_to_single_editor()
-> anyhow::Result<()> {
    let mut rt = mounted((1920., 1080.))?;
    let doc = rt.state.song.doc().clone();
    let selection = (rt.state.track, rt.state.clip);
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "project browser");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert!(rt.state.layout.browser_open && !rt.state.layout.float_browser);
    assert_eq!(rt.presented_focus_key(), Some("browser-search"));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));

    assert!(rt.find("compose-panels").is_some());
    click(&mut rt, "compose-panels");
    settle(&mut rt);
    let key = picker_key(&rt);
    assert_eq!(
        entry(&rt, "float-browser").status,
        SurfaceStatus::OpenUnfocused
    );
    assert_eq!(
        entry(&rt, "float-browser").destinations,
        vec![Destination::ExistingGroup]
    );
    type_query(&mut rt, "project browser");
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-browser-0"))
            .is_some()
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-browser-1"))
            .is_none()
    );
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(
        rt.state.layout.browser_open && !rt.state.layout.float_browser,
        "focusing an open Browser never detaches it"
    );
    assert_eq!(rt.presented_focus_key(), Some("browser-search"));

    click(&mut rt, "compose-panels");
    settle(&mut rt);
    type_query(&mut rt, "single editor");
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(rt.find(POPUP).is_none());
    assert!(!workspace::active(&rt.state));
    assert!(!rt.state.workspace.enabled);
    assert_eq!(rt.presented_focus_key(), Some("bottom-tabs"));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    assert_eq!((rt.state.track, rt.state.clip), selection);
    Ok(())
}

#[test]
fn automation_pass_explains_unavailable_surfaces_and_supported_destinations() -> anyhow::Result<()>
{
    use rizz_core::{BuiltinKind, edit::DeviceTarget};
    use rizz_engine::automation::{Point, Shape};

    let mut song = crate::Score::load(&example(), true)?;
    let track = song.doc().tracks()[0].id();
    let fx = song
        .ctl
        .insert_builtin(DeviceTarget::Track(track), 0, BuiltinKind::Filter)?;
    song.ctl.edit_automation(
        DeviceTarget::Track(track),
        fx,
        "freq_hz",
        None,
        Some(Point {
            tick: 0,
            value: 500.,
            shape: Shape::Linear,
        }),
    )?;
    let (_, desc) =
        rizz_core::params::find_param(rizz_dsp::builtin_params(BuiltinKind::Filter), "freq_hz")
            .expect("filter cutoff descriptor");
    let mut s = Studio::new(song);
    s.automation.open_effect(track, fx, desc);
    let mut rt = mount_state(s, (1920., 1080.))?;

    click(&mut rt, "wui-tab-automation");
    settle(&mut rt);
    assert!(workspace::mounted(&rt.state, Panel::Automation));
    click(&mut rt, "auto-write");
    settle(&mut rt);
    assert!(rt.state.automation.active(), "automation pass is armed");

    open_with_shortcut(&mut rt);
    assert_eq!(
        entry(&rt, "notes").status,
        SurfaceStatus::Disabled(BUSY.to_owned())
    );
    assert_eq!(
        entry(&rt, "float-editor").status,
        SurfaceStatus::Disabled(BUSY.to_owned())
    );
    assert_eq!(
        entry(&rt, "float-mixer").destinations,
        vec![Destination::Float]
    );
    assert_eq!(entry(&rt, "float-browser").status, SurfaceStatus::Closed);
    assert!(!matches!(
        &entry(&rt, "automation").status,
        SurfaceStatus::Disabled(_)
    ));

    type_query(&mut rt, "piano");
    let key = picker_key(&rt);
    let labels: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        labels.iter().any(|label| {
            label.starts_with(
                "Piano Roll — unavailable: Finish or discard the automation pass first",
            ) && label.contains("Sequencing")
        }),
        "{labels:?}"
    );
    assert!(rt.find(&format!("wui-sp-{key}-dest-notes-0")).is_none());
    press(&mut rt, Key::Down);
    press(&mut rt, Key::Enter);
    confirm(&mut rt);
    assert!(
        rt.find(POPUP).is_some(),
        "disabled surface refuses in place"
    );
    assert!(!workspace::mounted(&rt.state, Panel::Notes));
    assert!(rt.state.automation.active());

    press(&mut rt, Key::Escape);
    assert!(rt.find(POPUP).is_none());
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "single editor");
    let key = picker_key(&rt);
    let labels: Vec<String> = rt
        .elements()
        .iter()
        .filter_map(|e| e.text.clone())
        .collect();
    assert!(
        labels.iter().any(|label| {
            label.starts_with(
                "Editor dock — unavailable: Finish or discard the automation pass first",
            ) && label.contains("Editing")
        }),
        "{labels:?}"
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-editor-0"))
            .is_none()
    );

    press(&mut rt, Key::Escape);
    open_with_shortcut(&mut rt);
    type_query(&mut rt, "console");
    let key = picker_key(&rt);
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-0"))
            .is_some()
    );
    assert!(
        rt.find(&format!("wui-sp-{key}-dest-float-mixer-1"))
            .is_none()
    );
    Ok(())
}

#[test]
fn picker_fits_narrow_and_wide_layouts_and_windows_long_lists() -> anyhow::Result<()> {
    let mut rt = mounted((1280., 720.))?;
    assert!(rt.find("compose-panels").is_none());
    let layout = rt.state.workspace.lower.current().clone();
    open_via_menu(&mut rt);
    let key = picker_key(&rt);
    let row_prefix = format!("wui-sp-{key}-row-");
    let rows = rt
        .elements()
        .iter()
        .filter(|e| {
            e.key
                .as_deref()
                .is_some_and(|row| row.starts_with(&row_prefix))
        })
        .count();
    assert_eq!(rows, picker::MAX_VISIBLE_ROWS);
    assert!(rt.find(&format!("wui-sp-{key}-below")).is_some());
    assert!(rt.find(&format!("wui-sp-{key}-above")).is_none());
    let [rx, ry, rw, rh] = rt.presented("bottom-slot").unwrap().0;
    let [px, py, pw, ph] = rt.presented(POPUP).unwrap().0;
    assert!(pw > 0. && ph > 0.);
    assert!(
        px >= rx - 1. && px + pw <= rx + rw + 1.,
        "popup horizontal bounds"
    );
    assert!(
        py >= ry - 1. && py + ph <= ry + rh + 1.,
        "popup vertical bounds"
    );

    for _ in 0..11 {
        press(&mut rt, Key::Down);
    }
    let cursor = rt.state.workspace.catalogue.ui.cursor.expect("cursor set");
    assert_eq!(cursor, 10);
    let surfaces = &rt
        .state
        .workspace
        .catalogue
        .open
        .as_ref()
        .unwrap()
        .model
        .surfaces;
    let id = surfaces[10].surface_id.clone();
    let first = surfaces[0].surface_id.clone();
    assert!(rt.find(&format!("wui-sp-{key}-row-{id}")).is_some());
    assert!(rt.find(&format!("wui-sp-{key}-row-{first}")).is_none());
    assert!(rt.find(&format!("wui-sp-{key}-above")).is_some());
    assert_eq!(rt.state.workspace.lower.current(), &layout);
    press(&mut rt, Key::Escape);
    assert!(rt.find(POPUP).is_none());
    assert_eq!(rt.presented_focus_key(), Some("wui-menu-compose"));

    let mut rt = mounted((1920., 1080.))?;
    assert!(rt.find("compose-panels").is_some());
    let [pnx, _, pnw, _] = rt.presented("compose-panels").unwrap().0;
    let [mx, _, _, _] = rt.presented("compose-mixer").unwrap().0;
    assert!(
        pnw > 0. && pnx + pnw <= mx + 0.5,
        "wide toolbar controls overlap"
    );
    click(&mut rt, "compose-panels");
    settle(&mut rt);
    assert!(rt.find(POPUP).is_some());
    let [_, _, pw, ph] = rt.presented(POPUP).unwrap().0;
    assert!(pw >= 240. && ph > 100.);
    press(&mut rt, Key::Escape);
    assert_eq!(rt.presented_focus_key(), Some("compose-panels"));
    Ok(())
}
