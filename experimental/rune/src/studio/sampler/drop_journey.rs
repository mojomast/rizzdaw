//! Drag a real inline pad onto the mounted Arrange surface with null audio.
use super::{Palette, Studio, selected_region};
use crate::{Score, Style, timeline_tools};
use rizz_core::ProjectId;
use rune::{Cx, Env, Runtime, el};
use std::{fs, path::PathBuf, sync::Arc};

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mounted() -> anyhow::Result<(Scratch, Runtime<Studio>)> {
    let dir = Scratch(std::env::temp_dir().join(format!("pad-drop-{}", ProjectId::new())));
    fs::create_dir(&dir.0)?;
    let fixture = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    for file in [
        "Afterglow.rizz.json",
        "break.wav",
        "sub.wav",
        "chords.wav",
        "glass.wav",
    ] {
        fs::copy(fixture.join(file), dir.0.join(file))?;
    }
    let mut s = Studio::new(Score::load(&dir.0.join("Afterglow.rizz.json"), true)?);
    s.select_clip(0, 0);
    timeline_tools::show(&mut s, timeline_tools::Tool::Sampler);
    let rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(Style::Precision, 972., 800., 1.);
            let strip = timeline_tools::panel(s, &p, 972., 280.).expect("mounted sampler");
            el().size(972., 800.)
                .child(p.arrangement(s, 972., 520.).absolute(0., 0.))
                .child(strip.absolute(0., 520.))
        },
        (972., 800.),
        Env::new(true, 1.),
    );
    Ok((dir, rt))
}

fn history(s: &Studio) -> (u64, usize, usize) {
    let stack = s.song.ctl.undo_stack();
    (
        s.song.ctl.document_revision(),
        stack.undo_len(),
        stack.redo_len(),
    )
}

// Four bars span 768 points after the 192-point header. At x=388 the raw
// tick is 3920, which must snap back to bar two on the default 1/16 grid.
const DROP: (f32, f32) = (388., 180.);

fn hover(rt: &mut Runtime<Studio>) {
    let before = rt.state.song.doc().clone();
    let baseline = history(&rt.state);
    rt.frame(0.016);
    let [x, y, w, h] = rt
        .elements()
        .into_iter()
        .find(|e| e.key.as_deref() == Some("inline-sampler-pad-5"))
        .expect("pad six")
        .rect;
    rt.pointer_down(x + w / 2., y + h / 2.);
    rt.frame(0.016);
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    rt.pointer_move(x + w / 2., y - 4.);
    assert!(rt.is_app_dragging());
    rt.pointer_move(DROP.0, DROP.1);
    rt.frame(0.016);
    let target = rt.state.edit.file_drop.expect("pad hover target");
    assert_eq!((target.lane, target.tick), (Some(1), 3840));
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), baseline);
    assert!(rt.state.sampler.pending.is_none());
}

fn release(rt: &mut Runtime<Studio>) {
    rt.pointer_up(DROP.0, DROP.1);
    rt.frame(0.016);
    assert!(!rt.is_app_dragging());
    assert!(rt.state.edit.file_drop.is_none());
    assert!(rt.state.sampler.pending.is_none());
}

#[test]
fn pad_drop_prints_the_pressed_cut_at_the_hovered_tick_as_one_edit() -> anyhow::Result<()> {
    let (dir, mut rt) = mounted()?;
    let wav = dir.0.join("break.wav");
    let bytes = fs::read(&wav)?;
    let before = rt.state.song.doc().clone();
    let playhead = rt.state.position;
    let (source, _) = selected_region(&rt.state)?;
    // Pad one remains selected; only pad six should print 12,128 frames.
    rt.state.sampler.move_cut(source, 6, true);
    hover(&mut rt);
    release(&mut rt);
    let s = &mut rt.state;
    let printed = s.song.doc().clone();
    let lane = &printed.tracks()[1];
    assert_eq!(lane.clips().len(), 2, "{}", s.notice);
    let hit = lane
        .clips()
        .iter()
        .find(|c| before.tracks()[1].clip(c.id()).is_none())
        .unwrap();
    assert_eq!(hit.start().get(), 3840);
    assert_eq!(
        s.song.ctl.native_audio(hit.media()).unwrap().frames(),
        12_128
    );
    assert_eq!(printed.tracks()[0].clips(), before.tracks()[0].clips());
    assert_eq!(printed.media().len(), before.media().len() + 1);
    assert_eq!(s.position, playhead);
    assert_eq!(s.song.ctl.undo_stack().undo_len(), 1);
    s.undo();
    assert!(Arc::ptr_eq(&before, s.song.doc()));
    s.redo();
    assert!(Arc::ptr_eq(&printed, s.song.doc()));
    assert!(fs::read(wav)? == bytes);
    Ok(())
}

#[test]
fn dropping_a_pad_during_detection_preserves_the_review() -> anyhow::Result<()> {
    let (dir, mut rt) = mounted()?;
    let before = rt.state.song.doc().clone();
    let baseline = history(&rt.state);
    let files = fs::read_dir(&dir.0)?.count();
    rt.frame(0.);
    rt.click("inline-sampler-detect");
    hover(&mut rt);
    release(&mut rt);
    assert!(
        rt.state.notice.contains("cut preview"),
        "{}",
        rt.state.notice
    );
    assert!(rt.find("inline-sampler-cancel").is_some());
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), baseline);
    assert_eq!(fs::read_dir(&dir.0)?.count(), files);
    Ok(())
}

#[test]
fn queued_play_blocks_drop_and_place_before_the_ui_reports_playback() -> anyhow::Result<()> {
    let (dir, mut rt) = mounted()?;
    let before = rt.state.song.doc().clone();
    let baseline = history(&rt.state);
    let files = fs::read_dir(&dir.0)?.count();
    hover(&mut rt);
    rt.state.song.ctl.play()?;
    assert!(rt.state.song.ctl.playback_pending_or_active() && !rt.state.playing);
    release(&mut rt);
    assert!(
        rt.state.notice.contains("Stop and recheck"),
        "{}",
        rt.state.notice
    );
    rt.state.notice.clear();
    rt.click("inline-sampler-print");
    rt.frame(0.016);
    assert!(
        rt.state.notice.contains("Stop and recheck"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!(history(&rt.state), baseline);
    assert_eq!(fs::read_dir(&dir.0)?.count(), files);
    rt.state.song.ctl.stop()?;
    Ok(())
}

#[test]
fn pad_drop_refuses_another_clip_session_or_cut_after_hover() -> anyhow::Result<()> {
    let (dir, mut rt) = mounted()?;
    let wav = dir.0.join("break.wav");
    let bytes = fs::read(&wav)?;
    let before = rt.state.song.doc().clone();
    let baseline = history(&rt.state);
    let playhead = rt.state.position;
    let (source, _) = selected_region(&rt.state)?;
    let files = fs::read_dir(&dir.0)?.count();
    let mut refuse = |name: &str, change: &dyn Fn(&mut Studio)| -> anyhow::Result<()> {
        rt.state.select_clip(0, 0);
        rt.state.notice.clear();
        hover(&mut rt);
        change(&mut rt.state);
        rt.frame(0.016);
        release(&mut rt);
        let s = &rt.state;
        assert!(s.notice.contains("drag it again"), "{name}: {}", s.notice);
        assert!(Arc::ptr_eq(&before, s.song.doc()), "{name}");
        assert_eq!(history(s), baseline, "{name}");
        assert_eq!(s.position, playhead, "{name}");
        assert!(fs::read(&wav)? == bytes, "{name}");
        assert_eq!(fs::read_dir(&dir.0)?.count(), files, "{name}: orphan print");
        Ok(())
    };
    // These clips share the same media, offset and duration.
    refuse("clip", &|s| s.select_clip(0, 1))?;
    refuse("session", &|s| s.session_id = ProjectId::new())?;
    refuse("cut", &|s| s.sampler.move_cut(source, 6, true))?;
    assert_eq!(rt.state.sampler.boundaries(source)[6], 72_128);
    Ok(())
}
