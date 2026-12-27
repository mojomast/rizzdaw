//! Mounted Arrange sampler with an actual trimmed stereo import and null audio.
use super::{Palette, Studio, selected_region};
use crate::{Controller, Score, timeline_tools};
use anyhow::Result;
use rizz_core::edit::TrimEdge;
use rizzdaw_cli::Staging;
use rune::{Cx, Env, Key, KeyEvent, Runtime};
use std::sync::Arc;

pub fn fixture() -> Result<(Staging, Studio)> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let path = Controller::create(&dir.path().join("Chop.rizz"))?;
    let mut song = Score::load(&path, true)?;
    let wav = dir.path().join("uneven.wav");
    let mut out = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 2,
            sample_rate: 32_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    // Right-only attacks against a sustained left channel. The first one
    // precedes the trim and must not participate in the cut analysis.
    for i in 0..32_000 {
        out.write_sample(0.5_f32)?;
        out.write_sample(if [100, 7903, 14579, 23801].contains(&i) {
            -0.75_f32
        } else {
            0.
        })?;
    }
    out.finalize()?;
    let track = song.doc().tracks()[0].id();
    let clip = song.ctl.import_audio(&wav, track, 0)?;
    song.ctl.trim_clip(clip, TrimEdge::Start, 192)?;
    song.reindex();
    let mut s = Studio::new(song);
    s.ui_zoom = 1.;
    s.select_clip(0, 0);
    Ok((dir, s))
}

pub fn mounted<const W: usize, const H: usize>() -> Result<(Staging, Runtime<Studio>)> {
    let (dir, mut s) = fixture()?;
    timeline_tools::show(&mut s, timeline_tools::Tool::Sampler);
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 1280., 720., 1.);
            timeline_tools::panel(s, &p, W as f32, H as f32).unwrap()
        },
        (W as f32, H as f32),
        Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok((dir, rt))
}

fn click(rt: &mut Runtime<Studio>, key: &str) {
    rt.click(key);
    rt.frame(0.016);
}

fn arrow(rt: &mut Runtime<Studio>, key: Key, shift: bool) {
    let mut event = KeyEvent::from(key);
    event.mods.shift = shift;
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
}

fn focus(rt: &mut Runtime<Studio>, key: &'static str) {
    rt.update(|_, tx| tx.focus(key, true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some(key));
}

fn caption(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("missing sampler caption: {key}"))
}

#[test]
fn arrange_keyboard_selection_review_kit_and_place_use_the_same_slice_at_both_sizes() -> Result<()>
{
    for size in [(1024., 576.), (1440., 900.)] {
        let (_dir, mut s) = fixture()?;
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let (source, _) = selected_region(&s)?;
        s.position = 3840;
        let spec = rune::AppSpec::without_init("Studio", size, crate::view);
        let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.settle_all();
        click(&mut rt, "arrange-slice");
        rt.settle_all();
        assert!(rt.state.null && timeline_tools::sampler_visible(&rt.state));
        assert!(caption(&rt, "inline-sampler-persistence").contains("aren’t saved"));
        let [sx, _, sw, _] = rt.presented("inline-sampler-persistence").unwrap().0;
        let [mx, _, mw, _] = rt.presented("sampler-midi-result").unwrap().0;
        assert!(mx + mw <= sx && sx + sw <= rt.presented("inline-sampler-audio").unwrap().0[0]);

        focus(&mut rt, "inline-sampler-pad-4");
        for (key, index) in [(Key::End, 15), (Key::Home, 0), (Key::Right, 1)] {
            arrow(&mut rt, key, false);
            assert_eq!(rt.state.sampler.pad, index);
            assert!(rt.state.sampler.pending.is_none());
        }
        assert_eq!(rt.presented_focus_key(), Some("inline-sampler-pad-1"));
        arrow(&mut rt, Key::Enter, false);
        assert_eq!(rt.state.sampler.pending.as_ref().unwrap().frames(), 1800);
        focus(&mut rt, "inline-sampler-start");
        arrow(&mut rt, Key::Right, true);
        arrow(&mut rt, Key::Right, false);
        let mut manual = source.even();
        manual[1] = 1929;
        assert_eq!(rt.state.sampler.boundaries(source), manual);
        assert!(rt.state.sampler.pending.is_none());
        rt.settle_all();
        assert_eq!(caption(&rt, "inline-sampler-wave-pad"), "Pad 02");
        let [x, _, width, _] = rt.presented("inline-sampler-wave").unwrap().0;
        let [tag, _, tw, _] = rt.presented("inline-sampler-wave-pad").unwrap().0;
        let mid = x + width * (1929. + 3600.) / (2. * 28_800.);
        assert!(
            (tag + tw / 2. - mid).abs() < 2.,
            "view {size:?}, wave {x}+{width}, slice midpoint {mid}, label {tag}+{tw}, badge {:?}",
            rt.presented("inline-sampler-wave-tag")
        );

        focus(&mut rt, "inline-sampler-detect");
        arrow(&mut rt, Key::Enter, false);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some("inline-sampler-cancel"));
        arrow(&mut rt, Key::Enter, false);
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some("inline-sampler-detect"));
        assert_eq!(rt.state.sampler.boundaries(source), manual);
        click(&mut rt, "inline-sampler-detect");
        let summary = caption(&rt, "inline-sampler-count");
        assert!(
            summary.contains("pads play current cuts")
                && summary.contains("Undo cut restores edits")
        );
        let [x, y, w, h] = rt.presented("inline-sampler-loop").unwrap().0;
        let (lx, ly) = (x + w / 2., y + h / 2.);
        rt.pointer_down(lx, ly);
        rt.pointer_up(lx, ly);
        rt.frame(0.016);
        assert!(rt.find("inline-sampler-cancel").is_some());
        click(&mut rt, "inline-sampler-kit");
        assert!(timeline_tools::sampler_visible(&rt.state));
        focus(&mut rt, "inline-sampler-apply");
        arrow(&mut rt, Key::Enter, false);
        rt.settle_all();
        assert!(rt.state.sampler.boundaries(source).contains(&4703));
        focus(&mut rt, "inline-sampler-undo");
        arrow(&mut rt, Key::Enter, false);
        assert_eq!(rt.state.sampler.boundaries(source), manual);

        click(&mut rt, "inline-sampler-kit");
        rt.settle_all();
        assert_eq!(rt.presented_focus_key(), Some("sampler-bank-pad-1"));
        assert!(caption(&rt, "sampler-kit-result").contains("aren’t saved"));
        click(&mut rt, "sampler-snap");
        assert_eq!(rt.state.sampler.boundaries(source), manual);
        focus(&mut rt, "sampler-end");
        arrow(&mut rt, Key::Right, true);
        assert_eq!(rt.state.sampler.boundaries(source)[2], 3728);
        click(&mut rt, "sampler-even");
        assert!(rt.state.sampler.cuts.is_none());
        click(&mut rt, "sampler-undo");
        assert_eq!(rt.state.sampler.boundaries(source)[2], 3728);
        click(&mut rt, "sampler-midi-setup");
        rt.settle_all();
        click(&mut rt, "inline-sampler-undo");
        assert_eq!(rt.state.sampler.boundaries(source), manual);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

        focus(&mut rt, "inline-sampler-print");
        arrow(&mut rt, Key::Enter, false);
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            depth + 1,
            "{}",
            rt.state.notice
        );
        let printed = &rt.state.song.doc().tracks()[0].clips()[1];
        assert_eq!(printed.start().get(), 3840);
        assert_eq!(
            rt.state
                .song
                .ctl
                .native_audio(printed.media())
                .unwrap()
                .frames(),
            1671
        );
        click(&mut rt, "menu-edit");
        rt.settle_all();
        click(&mut rt, "edit-undo");
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    Ok(())
}

#[test]
fn mounted_frame_drag_shares_one_undo_across_strip_and_kit() -> Result<()> {
    for size in [(1024., 576.), (1440., 900.)] {
        let (_dir, mut s) = fixture()?;
        let (source, _) = selected_region(&s)?;
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        s.sampler.pad = 5;
        let spec = rune::AppSpec::without_init("Studio", size, crate::view);
        let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        click(&mut rt, "arrange-slice");
        rt.settle_all();
        let (x, y) = rt.find("inline-sampler-start").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(rt.state.sampler.cuts.is_none());
        for dx in [18., 36.] {
            rt.pointer_move(x + dx, y);
            rt.frame(0.016);
        }
        // Pad 06 starts at 9000. The legal travel is 7201..=10799.
        assert_eq!(rt.state.sampler.boundaries(source)[5], 9720);
        assert_eq!(
            caption(&rt, "sampler-live-cut-text"),
            "Start 06 · 303.750 ms · 9720 frames"
        );
        rt.pointer_up(x + 36., y);
        rt.frame(0.016);
        click(&mut rt, "inline-sampler-kit");
        rt.settle_all();
        assert_eq!(caption(&rt, "sampler-cut-frames-0"), "9720 frames");
        let tree = rt.accessibility_tree();
        let start = tree
            .nodes
            .iter()
            .find(|(_, n)| n.author_id() == Some("sampler-start"))
            .map(|(_, n)| n)
            .expect("keyboard-editable start");
        assert_eq!(start.numeric_value(), Some(9720.));
        assert!(start.description().unwrap().contains("Shift-drag"));
        let (x, y) = rt.find("sampler-start").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_move(x, y - 180.);
        rt.frame(0.016);
        assert_eq!(caption(&rt, "sampler-cut-frames-0"), "10799 frames");
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source)[5], 9720);
        click(&mut rt, "sampler-undo");
        assert!(rt.state.sampler.cuts.is_none());
        assert_eq!(caption(&rt, "sampler-cut-time-0"), "Start 281.250 ms");
        focus(&mut rt, "sampler-end");
        arrow(&mut rt, Key::Left, false);
        assert_eq!(caption(&rt, "sampler-cut-frames-1"), "10799 frames");
        arrow(&mut rt, Key::Home, false);
        assert_eq!(rt.state.sampler.boundaries(source)[6], 9001);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    Ok(())
}

#[test]
fn opposite_wave_tabs_separate_a_one_frame_pad_and_ignore_vertical_motion() -> Result<()> {
    let (_dir, mut rt) = mounted::<960, 280>()?;
    let (source, _) = selected_region(&rt.state)?;
    let mut narrow = source.even();
    narrow[5] = 7201;
    rt.update(|s, _| {
        s.sampler.pad = 4;
        s.sampler.cuts = Some((source, narrow));
    });
    rt.frame(0.016);
    rt.settle_all();
    let [x, y, w, h] = rt.presented("inline-sampler-wave").unwrap().0;
    let x = x + w / 4.;
    for (edge, press, delta, expected) in
        [(4, y + 3., -w / 32., 6300), (5, y + h - 3., w / 32., 8101)]
    {
        rt.pointer_down(x, press);
        rt.pointer_move(x, y + h * 0.5);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.wave.edge(), Some(edge));
        assert_eq!(rt.state.sampler.boundaries(source), narrow);
        rt.pointer_move(x + delta, y + h * 0.5);
        rt.frame(0.016);
        let mut moved = narrow;
        moved[edge] = expected;
        assert_eq!(rt.state.sampler.boundaries(source), moved);
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source), narrow);
        assert!(rt.state.sampler.wave.history.is_none());
    }
    Ok(())
}

#[test]
fn mounted_selected_pad_rails_keep_steps_cancel_and_reject_rebound_drags() -> Result<()> {
    for size in [(1024., 576.), (1440., 900.)] {
        let (_dir, mut s) = fixture()?;
        s.switch(crate::Page::Sampler);
        s.sampler.pad = 5;
        let before = s.song.doc().clone();
        let depth = s.song.ctl.undo_stack().undo_len();
        let spec = rune::AppSpec::without_init("Studio", size, crate::view);
        let mut rt = crate::studio_input(spec, s).headless_runtime(size, Env::new(true, 1.));
        rt.window_focus(true);
        rt.frame(0.);
        rt.settle_all();
        for (index, key, expected) in [
            (0, "sampler-slider-0", "Pitch +1 st"),
            (1, "sampler-slider-1", "Gain +1 dB"),
            (2, "sampler-slider-2", "Decay 25 ms"),
            (3, "sampler-slider-3", "Bar swing 5%"),
            (4, "sampler-slider-4", "Attack 5 ms"),
        ] {
            assert!(rt.find(&format!("sampler-adjust-{index}-1")).is_none());
            focus(&mut rt, key);
            arrow(&mut rt, Key::Right, false);
            assert_eq!(caption(&rt, &format!("sampler-value-{index}")), expected);
        }
        let rack = rt.state.sampler.rack()?;
        let pad = &rack.pads[5];
        assert_eq!(
            (
                pad.pitch,
                pad.gain_db,
                pad.decay_ms,
                pad.attack_ms,
                rack.swing
            ),
            (1, 1., 25, 5, 5)
        );
        assert_eq!(rack.pads[4].attack_ms, 0);
        let [left, top, width, height] = rt.presented("sampler-value-2").unwrap().0;
        let (x, y) = (left + width * 0.5, top + height * 0.5);
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 25, "no jump on the readout");
        rt.pointer_move(x + 45., y);
        rt.frame(0.016);
        assert_eq!(caption(&rt, "sampler-value-2"), "Decay 525 ms");
        rt.cancel_pointer();
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 25);
        let [x, y, w, h] = rt.presented("sampler-slider-2").unwrap().0;
        let y = y + h * 0.75;
        rt.pointer_down(x + w * 0.5, y);
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.decay[5], 1000);
        rt.update(|s, _| s.sampler.pad = 6);
        rt.frame(0.016);
        rt.pointer_up(x + w * 0.75, y);
        rt.frame(0.016);
        assert_eq!(&rt.state.sampler.decay[5..=6], &[25, 0]);
        assert!(!super::edits::busy(&rt.state));
        assert_eq!(caption(&rt, "sampler-value-3"), "Bar swing 5%");
        assert!(rt.state.sampler.wave.history.is_none());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);
    }
    Ok(())
}

#[test]
fn stale_inline_pad_and_kit_reset_releases_cannot_change_the_draft() -> Result<()> {
    let (_dir, s) = fixture()?;
    let mut rt = Runtime::new(s, crate::view, (1024., 576.), Env::new(true, 1.));
    rt.frame(0.);
    click(&mut rt, "arrange-slice");
    rt.settle_all();
    let (source, _) = selected_region(&rt.state)?;
    let before = rt.state.song.doc().clone();
    click(&mut rt, "inline-sampler-cut-0-true");
    let manual = rt.state.sampler.boundaries(source);
    let (x, y) = rt.find("inline-sampler-pad-5").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    rt.state.prompt = Some(crate::session::Transition::Close);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.sampler.pad, 0);
    assert!(rt.state.sampler.pending.is_none());
    rt.state.prompt = None;
    rt.frame(0.016);
    rt.settle_all();
    click(&mut rt, "inline-sampler-kit");
    rt.settle_all();
    let (x, y) = rt.find("sampler-even").unwrap();
    assert_eq!(rt.state.sampler.boundaries(source), manual, "opening kit");
    rt.pointer_down(x, y);
    // Dispatch Down with the original owner before changing the session.
    rt.frame(0.016);
    assert!(rt.state.sampler.wave.grid_down.is_some());
    assert_eq!(rt.state.sampler.boundaries(source), manual, "holding reset");
    rt.state.session_id = rizz_core::ProjectId::new();
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert_eq!(rt.state.sampler.boundaries(source), manual);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn missing_selection_exposes_no_pad_kit_or_placement_actions() -> Result<()> {
    let (_dir, mut rt) = mounted::<960, 280>()?;
    let before = rt.state.song.doc().clone();
    rt.update(|s, _| s.clip = s.song.doc().tracks()[s.track].clips().len());
    rt.frame(0.016);
    rt.settle_all();
    assert!(caption(&rt, "inline-sampler-source-error").contains("Select an audio clip"));
    for key in [
        "inline-sampler-pad-0",
        "inline-sampler-kit",
        "inline-sampler-print",
        "sampler-midi-groove",
    ] {
        assert!(rt.find(key).is_none(), "{key}");
    }
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn detected_cuts_reveal_the_reused_forge_clip_and_refused_retry_keeps_slice_open() -> Result<()> {
    let (_dir, mut s) = fixture()?;
    let source = s.selected().unwrap().id();
    s.lane_height = crate::art::LaneHeight::Tall;
    for _ in 0..6 {
        s.song.ctl.add_track("Audio")?;
    }
    let target = s.song.ctl.add_live_forge_track("Ballast")?;
    s.song.ctl.append_midi_bars(target, 4)?;
    let starter = s.song.ctl.append_midi_bars(target, 1)?;
    s.song.ctl.append_midi_bars(target, 1)?;
    s.song.reindex();
    s.position = 15_360;
    #[cfg(feature = "workspace-experimental")]
    {
        crate::workspace::open(&mut s);
        crate::workspace::activate_editor(&mut s, crate::workspace::Panel::Drums);
    }
    let mut rt = Runtime::new(s, crate::view, (1440., 900.), Env::new(true, 1.));
    rt.frame(0.);
    let before = rt.state.song.doc().clone();
    let depth = rt.state.song.ctl.undo_stack().undo_len();
    click(&mut rt, "arrange-slice");
    rt.settle_all();
    click(&mut rt, "inline-sampler-detect");
    click(&mut rt, "inline-sampler-apply");
    let cuts = rt.state.sampler.cuts.expect("accepted cuts");
    assert!(cuts.1.contains(&4703));
    click(&mut rt, "inline-sampler-pad-1");
    assert!(rt.state.sampler.pending.is_some());
    click(&mut rt, "sampler-midi-groove");
    rt.settle_all();
    let s = &rt.state;
    assert!(s.page == crate::Page::Arrange && rt.find("arrangement").is_some());
    assert_eq!(s.selected().unwrap().id(), starter, "{}", s.notice);
    assert!(s.first > 0 && (s.first..s.first + s.visible_rows.get()).contains(&s.track));
    assert_eq!((s.position, s.anchor), (15_360, 15_360));
    assert!(s.sampler.pending.is_none() && s.sampler.preview.is_none());
    assert!(rt.find("notes-grid").is_some());
    #[cfg(feature = "workspace-experimental")]
    assert!(crate::workspace::mounted(s, crate::workspace::Panel::Notes));
    let recorded = s.song.doc().clone();
    let owner = recorded.track(target).unwrap();
    assert_eq!(owner.clips().len(), 3);
    let grid = Controller::editable_midi_grid(owner, owner.clip(starter).unwrap())?;
    assert_eq!(grid.notes.len(), 16);
    assert!(grid.notes.iter().any(|n| n.start == 282));
    assert_eq!(recorded.tracks()[0].clips(), before.tracks()[0].clips());
    assert_eq!(s.song.ctl.undo_stack().undo_len(), depth + 1);

    rt.update(|s, _| s.select_clip(0, 0));
    rt.frame(0.016);
    click(&mut rt, "arrange-slice");
    rt.settle_all();
    click(&mut rt, "sampler-midi-groove");
    assert!(
        rt.state.notice.contains("already occupies"),
        "{}",
        rt.state.notice
    );
    assert!(timeline_tools::sampler_visible(&rt.state));
    assert_eq!(rt.state.selected().unwrap().id(), source);
    assert!(rt.state.sampler.cuts == Some(cuts));
    assert!(Arc::ptr_eq(&recorded, rt.state.song.doc()));
    rt.state.undo();
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn held_pad_placement_cannot_follow_the_playhead_even_after_redraw() -> Result<()> {
    let (dir, mut rt) = mounted::<960, 280>()?;
    let before = rt.state.song.doc().clone();
    let files = std::fs::read_dir(dir.path())?.count();
    let revision = rt.state.song.ctl.document_revision();
    for redraw in [false, true] {
        rt.update(|s, _| s.position = 15_360);
        rt.frame(0.016);
        let (x, y) = rt.find("inline-sampler-print").unwrap();
        rt.pointer_down(x, y);
        rt.update(|s, _| s.position = 23_040);
        if redraw {
            rt.frame(0.016);
        }
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(std::fs::read_dir(dir.path())?.count(), files);
    }
    Ok(())
}

#[test]
fn review_and_live_drags_block_midi_and_pad_placement_until_cancelled() -> Result<()> {
    let (dir, mut rt) = mounted::<960, 280>()?;
    rt.state.song.ctl.add_live_forge_track("Ballast")?;
    rt.update(|s, _| {
        s.song.reindex();
        s.position = 15_360;
    });
    rt.frame(0.016);
    let before = rt.state.song.doc().clone();
    let files = std::fs::read_dir(dir.path())?.count();
    let revision = rt.state.song.ctl.document_revision();
    click(&mut rt, "inline-sampler-detect");
    for key in ["sampler-midi-groove", "inline-sampler-print"] {
        click(&mut rt, key);
        assert!(
            rt.state.notice.contains("cut preview"),
            "{}",
            rt.state.notice
        );
        assert!(rt.find("inline-sampler-apply").is_some());
        assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    }
    click(&mut rt, "inline-sampler-cancel");
    for surface in ["inline-sampler-wave", "loop-strip"] {
        if surface == "loop-strip" {
            click(&mut rt, "inline-sampler-loop");
        }
        let [x, y, w, h] = rt.presented(surface).unwrap().0;
        rt.pointer_down(x + w / 4., y + h / 2.);
        rt.pointer_move(x + w / 4. + 12., y + h / 2.);
        rt.frame(0.016);
        for key in ["sampler-midi-groove", "inline-sampler-print"] {
            rt.update(|s, tx| {
                s.notice.clear();
                tx.focus(key, true);
            });
            rt.frame(0.016);
            arrow(&mut rt, Key::Enter, false);
            assert!(
                rt.state.notice.contains("Finish the drag"),
                "{surface}: {key}: {}",
                rt.state.notice
            );
            assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
        }
        rt.cancel_pointer();
        rt.frame(0.016);
        assert!(rt.state.sampler.cuts.is_none());
    }
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert_eq!(std::fs::read_dir(dir.path())?.count(), files);
    click(&mut rt, "inline-sampler-print");
    assert_eq!(
        rt.state.song.doc().tracks()[0].clips().len(),
        2,
        "{}",
        rt.state.notice
    );
    rt.state.undo();
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn frame_keys_cancel_pending_pad_and_undo_preserves_uneven_ends_in_compact_dock() -> Result<()> {
    let (_dir, mut rt) = mounted::<320, 144>()?;
    let (source, _) = selected_region(&rt.state)?;
    assert_eq!((source.offset, source.frames), (3200, 28_800));
    let before = rt.state.song.doc().clone();
    let revision = rt.state.song.ctl.document_revision();
    click(&mut rt, "inline-sampler-pad-1");
    assert_eq!(rt.state.sampler.pending.as_ref().unwrap().frames(), 1800);
    click(&mut rt, "inline-sampler-start");
    arrow(&mut rt, Key::Right, false);
    assert!(rt.state.sampler.pending.is_none() && rt.state.sampler.preview.is_none());
    assert_eq!(rt.state.sampler.boundaries(source)[1], 1801);
    arrow(&mut rt, Key::Right, true);
    let mut uneven = source.even();
    uneven[1] = 1929;
    assert_eq!(rt.state.sampler.boundaries(source), uneven);
    click(&mut rt, "inline-sampler-end");
    arrow(&mut rt, Key::Home, false);
    assert_eq!(rt.state.sampler.boundaries(source)[2], 1930);
    arrow(&mut rt, Key::Left, false);
    click(&mut rt, "inline-sampler-undo");
    assert_eq!(rt.state.sampler.boundaries(source), uneven);
    click(&mut rt, "inline-sampler-undo");
    assert_eq!(rt.state.sampler.boundaries(source)[1], 1801);
    click(&mut rt, "inline-sampler-undo");
    assert!(rt.state.sampler.cuts.is_none());
    assert!(rt.state.sampler.preview.is_none());
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn stereo_reanalysis_cancel_replace_reset_and_undo_restore_exact_native_cuts() -> Result<()> {
    let (_dir, mut rt) = mounted::<960, 280>()?;
    let (source, audio) = selected_region(&rt.state)?;
    let before = rt.state.song.doc().clone();
    let mut manual = source.even();
    manual[0] = 73;
    manual[1] = 1593;
    manual[2] = 4811;
    manual[16] = 28_710;
    rt.state.sampler.cuts = Some((source, manual));
    rt.frame(0.016);
    click(&mut rt, "inline-sampler-detect");
    click(&mut rt, "inline-sampler-gap");
    click(&mut rt, "inline-sampler-cancel");
    assert_eq!(rt.state.sampler.boundaries(source), manual);
    assert!(rt.state.sampler.wave.history.is_none());
    click(&mut rt, "inline-sampler-detect");
    assert_eq!(rt.state.sampler.boundaries(source), manual);
    click(&mut rt, "inline-sampler-apply");
    let detected = rt.state.sampler.boundaries(source);
    assert_eq!((detected[0], detected[16]), (73, 28_710));
    for attack in [4703, 11_379, 20_601] {
        assert!(detected.contains(&attack));
        assert_eq!(audio.channel(0)[3200 + attack], 0.5);
        assert_eq!(audio.channel(1)[3200 + attack], -0.75);
    }
    click(&mut rt, "inline-sampler-even");
    assert!(rt.state.sampler.cuts.is_none());
    click(&mut rt, "inline-sampler-undo");
    assert_eq!(rt.state.sampler.boundaries(source), detected);
    click(&mut rt, "inline-sampler-undo");
    assert_eq!(rt.state.sampler.boundaries(source), manual);
    assert!(rt.state.sampler.preview.is_none() && rt.state.sampler.pending.is_none());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    Ok(())
}

#[test]
fn cancelled_drag_keeps_history_and_completed_drag_is_one_local_edit() -> Result<()> {
    let (_dir, mut rt) = mounted::<960, 280>()?;
    let (source, _) = selected_region(&rt.state)?;
    click(&mut rt, "inline-sampler-cut-0-true");
    let original = rt.state.sampler.boundaries(source);
    assert_eq!(original[0], 128);
    let [x, y, w, h] = rt.presented("inline-sampler-wave").unwrap().0;
    let (edge, mid) = (x + w / 4., y + h / 2.);
    for cancel in [true, false] {
        rt.pointer_down(edge, mid);
        rt.pointer_move(edge + 8., mid);
        rt.frame(0.016);
        rt.pointer_move(edge + 16., mid);
        rt.frame(0.016);
        assert!(rt.state.sampler.boundaries(source)[4] > 7200);
        if cancel {
            rt.cancel_pointer();
        } else {
            rt.pointer_up(edge + 16., mid);
            rt.frame(0.016);
            click(&mut rt, "inline-sampler-undo");
        }
        rt.frame(0.016);
        assert_eq!(rt.state.sampler.boundaries(source), original);
    }
    click(&mut rt, "inline-sampler-undo");
    assert!(rt.state.sampler.cuts.is_none());
    click(&mut rt, "inline-sampler-cut-0-true");
    // A document edit invalidates even an already mounted Undo button.
    rt.state.song.ctl.add_track("Another lane")?;
    click(&mut rt, "inline-sampler-undo");
    assert_eq!(rt.state.sampler.boundaries(source), original);
    assert!(rt.state.sampler.pending.is_none());
    Ok(())
}
