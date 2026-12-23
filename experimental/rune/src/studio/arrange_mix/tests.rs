use super::*;
use crate::{Page, Score, layout::BottomTab, workspace};
use rizz_core::TrackId;
use rizzdaw_cli::Staging;
use rune::{Env, Runtime};
use std::sync::Arc;

fn settle(rt: &mut Runtime<Studio>) {
    rt.settle_all();
    rt.frame(1. / 60.);
}

fn assert_status(rt: &Runtime<Studio>, id: TrackId, expected: Option<&str>) {
    assert!(rt.find("arrangement").is_some());
    assert!(rt.find("notes-grid").is_some());
    let elements = rt.elements();
    let row = format!("arrange-mix-{id}");
    for key in [row.as_str(), "compose-notes-mix"] {
        let element = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key));
        if let Some(expected) = expected {
            let element = element.unwrap_or_else(|| panic!("missing {key}"));
            let label = element.label.as_deref().unwrap();
            assert!(
                label.contains("Gold Finch") && label.contains(expected),
                "{label}"
            );
            assert!(element.rect[2] > 0. && element.rect[3] > 0.);
            assert_eq!(element.role, "status");
        } else {
            assert!(element.is_none(), "stale {key}");
        }
    }
}

#[test]
fn reopened_muted_gold_finch_follows_menu_undo_solo_and_instrument() -> anyhow::Result<()> {
    let root = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&root.path().join("Song.rizz"))?;
    let mut ctl = Controller::open(path, true)?;
    let other = ctl.project().tracks()[0].id();
    let id = ctl.add_forge_track("Gold Finch")?;
    let phrase = ctl.project().track(id).unwrap().clips()[0].clone();
    ctl.insert_note(&phrase, 0, 60, 240, 100)?;
    ctl.set_mute(id, true)?;
    let saved = ctl.save_copy()?;
    drop(ctl);

    let mut s = Studio::new(Score::load(&saved, true)?);
    s.switch(Page::Arrange);
    s.layout = Default::default();
    s.layout.bottom_open = true;
    s.layout.bottom_tab = BottomTab::Editor;
    s.layout.set_bottom_tab_height(BottomTab::Editor, 506.);
    s.select_clip(1, 0);
    workspace::open(&mut s);
    let before = s.song.doc().clone();
    let revision = s.song.ctl.document_revision();
    let mut rt = Runtime::new(s, crate::view, (1920., 1080.), Env::new(true, 1.));
    rt.frame(0.);
    settle(&mut rt);
    assert_status(&rt, id, Some("Track muted"));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());

    // Use the real Arrangement context menu. The cue must not take over the
    // row's hit area or unmute the track as a side effect of selection.
    let key = format!("track-{id}");
    let [x, y, w, h] = rt
        .elements()
        .iter()
        .find(|e| e.key.as_deref() == Some(key.as_str()))
        .unwrap()
        .rect;
    rt.secondary_down(x + w * 0.5, y + h * 0.5);
    rt.secondary_up(x + w * 0.5, y + h * 0.5);
    settle(&mut rt);
    assert!(rt.find("ctx-track-mute").is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.click("ctx-track-mute");
    settle(&mut rt);
    assert!(!rt.state.song.doc().track(id).unwrap().mute());
    assert_status(&rt, id, None);
    rt.update(|s, tx| {
        assert!(s.song.ctl.undo().unwrap());
        tx.instant();
    });
    settle(&mut rt);
    assert_status(&rt, id, Some("Track muted"));
    rt.update(|s, _| {
        assert!(s.song.ctl.redo().unwrap());
        s.run(|ctl| ctl.set_solo(other, true));
    });
    settle(&mut rt);
    assert_status(&rt, id, Some("Excluded by solo"));
    rt.update(|s, _| {
        s.run(|ctl| ctl.set_solo(other, false));
        s.run(|ctl| ctl.set_forge_enabled(id, false));
    });
    settle(&mut rt);
    assert!(rt.state.notice.contains("PRINT unavailable"));
    assert_status(&rt, id, None);
    let track = rt.state.song.doc().track(id).unwrap();
    assert_eq!(track.clips(), before.track(id).unwrap().clips());
    Ok(())
}

#[test]
fn solo_keeps_routed_inputs_and_keys_but_not_siblings_of_a_downstream_group() -> anyhow::Result<()>
{
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Bus.rizz"))?;
    let mut ctl = Controller::open(path, true)?;
    let voice = ctl.project().tracks()[0].id();
    let sibling = ctl.add_track("Sibling")?;
    let key = ctl.add_track("Key")?;
    let bus = ctl.add_mix_bus(rizz_engine::mix::Role::Group)?;
    ctl.set_mix_output(voice, Some(bus))?;
    ctl.set_mix_output(sibling, Some(bus))?;
    ctl.set_mix_duck(voice, Some(key), 6.)?;
    ctl.set_solo(voice, true)?;
    let mix = Mix::new(&ctl);
    let status = |id| mix.status(ctl.project().track(id).unwrap()).map(|s| s.0);
    assert_eq!(status(voice), Some("Solo"));
    assert_eq!(status(sibling), Some("Outside solo"));
    assert_eq!(status(key), None);
    assert_eq!(status(bus), None);
    ctl.set_solo(bus, true)?;
    assert!(
        Mix::new(&ctl)
            .status(ctl.project().track(sibling).unwrap())
            .is_none()
    );
    Ok(())
}
