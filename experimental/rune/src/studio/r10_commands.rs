//! R10 discovery snapshot: the misses describe this pin, not desired behavior.
#![cfg(all(feature = "workspace-experimental", feature = "manifold-experimental"))]

use super::{Key, Page, Studio};
use crate::workspace::{self, Panel};
use rune::{AppSpec, Env, KeyEvent, Runtime};
use std::sync::Arc;

fn session(dir: &rizzdaw_cli::Staging) -> anyhow::Result<Runtime<Studio>> {
    let path = crate::Controller::create(&dir.path().join("Discovery.rizz"))?;
    let mut s = Studio::new(crate::Score::load(&path, true)?);
    s.switch(Page::Arrange);
    s.layout = Default::default();
    s.layout.bottom_open = false;
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", (1920., 1080.), crate::view)
    }
    .with_state(s)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime((1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    Ok(rt)
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn search(rt: &mut Runtime<Studio>, query: &str, expected: &[&str]) {
    press(rt, Key::Command('k'));
    assert!(rt.find("command-search").is_some());
    press(rt, Key::Text(query.into()));
    assert_eq!(rt.state.commands.query.text, query);
    let ids = rt.state.commands.results();
    let tree = rt.accessibility_tree();
    let labels: Vec<_> = ids
        .iter()
        .map(|id| {
            let key = format!("command-{id}");
            tree.nodes
                .iter()
                .find(|(_, node)| node.author_id() == Some(key.as_str()))
                .and_then(|(_, node)| node.label())
                .expect("mounted command option")
        })
        .collect();
    eprintln!("Ctrl+K {query:?} -> {labels:?}");
    assert_eq!(labels, expected, "{query}");
    assert_eq!(rt.find("command-results").is_some(), !expected.is_empty());
}

fn miss(rt: &mut Runtime<Studio>, query: &str) {
    search(rt, query, &[]);
    press(rt, Key::Enter);
    assert!(rt.state.commands.is_open(), "{query}");
    press(rt, Key::Escape);
    assert!(!rt.state.commands.is_open());
}

#[test]
fn strings_opens_without_creating_but_plural_add_queries_miss() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    for query in ["add strings", "plucked strings", "strings track"] {
        miss(&mut rt, query);
    }
    let open = "Open Strings editor";
    let add = "Add Plucked String track";
    search(&mut rt, "string", &[open, add]);
    press(&mut rt, Key::Escape);
    search(&mut rt, "Strings", &[open]);
    press(&mut rt, Key::Enter);
    assert!(workspace::mounted(&rt.state, Panel::Strings));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    search(&mut rt, "add string", &[add]);
    press(&mut rt, Key::Escape);
    search(&mut rt, "Plucked", &[add]);
    press(&mut rt, Key::Enter);
    let tracks = rt.state.song.doc().tracks();
    assert_eq!(tracks.len(), before.tracks().len() + 1);
    let selected = &tracks[rt.state.track];
    assert!(before.track(selected.id()).is_none());
    assert!(crate::typing::native_candidate(selected));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    Ok(())
}

#[test]
fn grains_and_granular_miss_but_compose_exposes_grain_preview() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let mut rt = session(&dir)?;
    let before = rt.state.song.doc().clone();
    for query in ["Grains", "Granular", "grain", "Grain preview"] {
        miss(&mut rt, query);
    }
    assert!(!workspace::active(&rt.state));
    search(&mut rt, "Compose", &["Open Compose workspace"]);
    press(&mut rt, Key::Enter);
    assert!(workspace::active(&rt.state));
    rt.settle_all();
    rt.frame(0.);
    if rt.find("wui-tab-grains").is_some() {
        rt.click("wui-tab-grains");
    } else {
        rt.click("wui-overflow");
        rt.settle_all();
        rt.frame(0.);
        rt.click("wui-of-grains");
    }
    rt.settle_all();
    rt.frame(0.);
    assert!(workspace::mounted(&rt.state, Panel::Grains));
    assert!(rt.find("grain-selected-clip").is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}
