//! Null audio, staged fixture and no output poll. Opening a view must never
//! audition, print, replace the source, or add a document history entry.
use super::*;
use crate::sampler::selected_region;
use ctxmenu::{OPEN_SAMPLE, SLICE_PADS};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::sync::Arc;

fn mounted(size: (f32, f32)) -> anyhow::Result<(rizzdaw_cli::Staging, Runtime<Studio>)> {
    let (dir, song) = crate::forge::staged_afterglow()?;
    let mut s = Studio::new(song);
    s.paths.local = dir.path().join("profile");
    s.ui_zoom = 1.;
    s.select_clip(0, 0);
    let spec = AppSpec::without_init("Studio", size, crate::view);
    let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
    rt.window_focus(true);
    rt.frame(0.);
    rt.settle_all();
    assert!(rt.state.null);
    Ok((dir, rt))
}

fn menu(rt: &mut Runtime<Studio>, index: usize) {
    let clip = rt.state.song.doc().tracks()[0].clips()[index].id();
    let (x, y) = rt.find(&format!("clip-{clip}")).expect("visible clip");
    rt.secondary_down(x, y);
    rt.secondary_up(x, y);
    rt.frame(0.016);
    rt.settle_all();
}

fn press(rt: &mut Runtime<Studio>, key: Key) {
    let ev = KeyEvent::from(key);
    rt.key(ev.clone());
    rt.key_up(ev);
    rt.frame(0.016);
}

fn disabled(rt: &Runtime<Studio>, key: &str) -> bool {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .unwrap_or_else(|| panic!("missing {key}"))
        .disabled
}

#[test]
fn clip_menu_keyboard_and_pointer_share_the_current_cuts_without_printing() -> anyhow::Result<()> {
    let (_dir, mut rt) = mounted((1024., 576.))?;
    let (source, _) = selected_region(&rt.state)?;
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    let a = &mut rt.state.sampler;
    a.pad = 5;
    a.move_cut(source, 5, true);
    a.reverse[5] = true;
    a.place(0);
    let cuts = a.cuts;
    let steps = a.steps;
    menu(&mut rt, 0);
    press(&mut rt, Key::Home);
    for _ in 0..6 {
        if rt.presented_focus_key() == Some(SLICE_PADS) {
            break;
        }
        press(&mut rt, Key::Down);
    }
    assert_eq!(rt.presented_focus_key(), Some(SLICE_PADS));
    press(&mut rt, Key::Enter);
    rt.settle_all();
    assert_eq!(rt.presented_focus_key(), Some("sampler-bank-pad-5"));
    assert!(rt.state.page == Page::Sampler && rt.state.sampler.bank_open);
    rt.state.switch(Page::Arrange);
    rt.frame(0.016);
    rt.settle_all();
    menu(&mut rt, 0);
    rt.click(OPEN_SAMPLE);
    rt.frame(0.016);
    rt.settle_all();
    assert!(rt.state.page == Page::Sampler && !rt.state.sampler.bank_open);
    assert!(rt.find("sampler-wave-5").is_some());
    let a = &rt.state.sampler;
    assert!(a.cuts == cuts && a.steps == steps && a.reverse[5] && a.pad == 5);
    assert!(a.pending.is_none() && a.preview.is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(depth, rt.state.song.ctl.undo_stack().undo_len());
    Ok(())
}

#[test]
fn clip_menu_rejects_same_media_reselection_undo_and_multi_selection() -> anyhow::Result<()> {
    let (_dir, mut rt) = mounted((1440., 900.))?;
    let before = rt.state.song.doc().clone();
    let track = &before.tracks()[0];
    menu(&mut rt, 0);
    assert!(!disabled(&rt, OPEN_SAMPLE));
    rt.state.select_clip(0, 1);
    assert!(ready(&rt.state).is_err());
    // The old enabled row may still be mounted.
    rt.click(OPEN_SAMPLE);
    rt.frame(0.016);
    assert!(rt.state.page == Page::Arrange && rt.state.clip == 1);
    ctxmenu::close(&mut rt.state);
    rt.frame(0.016);
    rt.settle_all();
    menu(&mut rt, 1);
    assert!(!disabled(&rt, SLICE_PADS));
    rt.state.song.ctl.set_track_locked(track.id(), true)?;
    assert!(rt.state.song.ctl.undo()?);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert!(ready(&rt.state).is_err());
    rt.frame(0.016);
    assert!(disabled(&rt, SLICE_PADS));
    press(&mut rt, Key::Escape);
    rt.settle_all();
    rt.state
        .edit
        .group
        .extend(track.clips().iter().map(|c| c.id()));
    menu(&mut rt, 0);
    assert!(disabled(&rt, OPEN_SAMPLE) && disabled(&rt, SLICE_PADS));
    assert_eq!(rt.state.edit.group.len(), 2);
    Ok(())
}

#[test]
fn clip_commands_reject_locked_audio_and_generated_backing_media() -> anyhow::Result<()> {
    let (_dir, mut rt) = mounted((1024., 576.))?;
    let s = &mut rt.state;
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.set_track_locked(track, true)?;
    assert!(ready(s).is_err());
    assert!(s.song.ctl.undo()?);
    assert!(ready(s).is_ok());
    let drums = s.song.ctl.add_drum_track()?;
    let forge = s.song.ctl.add_live_forge_track("Ballast")?;
    let midi = s.song.ctl.append_midi_bars(forge, 1)?;
    s.song.reindex();
    let before = s.song.doc().clone();
    for id in [drums, midi] {
        let lane = before
            .tracks()
            .iter()
            .position(|t| t.clip(id).is_some())
            .unwrap();
        let index = before.tracks()[lane]
            .clips()
            .iter()
            .position(|c| c.id() == id)
            .unwrap();
        rt.state.select_clip(lane, index);
        rt.update(|s, tx| {
            open_selected(s, tx);
            slice_to_pads(s, tx);
        });
        assert!(rt.state.page == Page::Arrange && !timeline_tools::sampler_visible(&rt.state));
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn clip_menu_range_stays_inline_and_detect_keeps_its_owner() -> anyhow::Result<()> {
    let (_dir, mut rt) = mounted((1440., 900.))?;
    let before = rt.state.song.doc().clone();
    let source = before.tracks()[0].clips()[0].id();
    let [x, _, width, _] = rt.presented(&format!("clip-{source}")).unwrap().0;
    let (_, y) = rt.find("ruler").unwrap();
    rt.pointer_down(x + width * 0.25, y);
    rt.pointer_move(x + width * 0.75, y);
    rt.frame(0.016);
    rt.pointer_up(x + width * 0.75, y);
    rt.frame(0.016);
    let span = timeline_tools::selection(&rt.state).expect("ruler selection");
    menu(&mut rt, 0);
    assert!(!disabled(&rt, OPEN_SAMPLE) && disabled(&rt, SLICE_PADS));
    rt.click(OPEN_SAMPLE);
    rt.frame(0.016);
    rt.settle_all();
    assert!(timeline_tools::sampler_visible(&rt.state));
    assert_eq!(timeline_tools::selection(&rt.state), Some(span));
    assert!(selected_region(&rt.state)?.0.frames < 192_000);
    rt.click("inline-sampler-detect");
    rt.frame(0.016);
    assert!(editing_cuts(&rt.state));
    menu(&mut rt, 1);
    assert_eq!(rt.state.selected().unwrap().id(), source);
    assert!(editing_cuts(&rt.state));
    assert!(!rt.state.edit.context.is_open());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}
