//! Exercise the mounted controls with a real null controller. No input list,
//! capture worker or metronome output is needed to configure a take.
use super::*;
use crate::{Controller, Score};
use anyhow::Result;
use rizzdaw_cli::Staging;
use rune::{Cx, Env, Runtime};
use std::sync::Arc;

#[path = "input_flow.rs"]
mod input_flow;

fn studio(dir: &Staging) -> Result<Studio> {
    let project = Controller::create(&dir.path().join("Count.rizz"))?;
    let mut s = Studio::new(Score::load(&project, true)?);
    s.layout = Default::default();
    s.ui_zoom = 1.;
    s.paths.local = dir.path().join("profile");
    s.switch(Page::Arrange);
    assert!(s.null);
    Ok(s)
}

fn click(rt: &mut Runtime<Studio>, key: &str) {
    assert!(rt.find(key).is_some(), "missing {key}");
    rt.click(key);
    rt.frame(0.25);
}

fn passive(rt: &Runtime<Studio>) {
    assert!(!rt.state.record.active() && rt.state.record.scan.is_none());
    assert!(rt.state.record.take.track().is_none());
    assert!(
        !rt.elements()
            .iter()
            .any(|e| !e.exiting && e.key.as_deref() == Some("arrange-rec-start"))
    );
    assert!(!rt.state.song.ctl.playback_pending_or_active());
}

#[test]
fn audio_in_count_and_click_are_independent_and_passive_on_null_output() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let s = studio(&dir)?;
    let doc = s.song.doc().clone();
    let mut rt = Runtime::new(s, crate::view, (1440., 900.), Env::new(true, 1.));
    rt.frame(0.016);
    click(&mut rt, "arrange-input");
    assert!(rt.find("arrangement").is_some());
    assert!(rt.find("arrange-rec-arm").is_none());
    assert!(rt.find("arrange-rec-scan").is_none());
    assert!(rt.find("arrange-input-meter").is_some());
    assert!(rt.find("arrange-input-peak").is_none());
    assert!(rt.elements().iter().any(|e| {
        e.key.as_deref() == Some("arrange-rec-target")
            && e.text
                .as_deref()
                .is_some_and(|t| t.contains("Recording unavailable"))
    }));
    assert!(rt.elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some("arrange-rec-detail")
            && e.text.as_deref().is_some_and(|t| t.contains("live output"))
    }));
    for count in [1, 2, 0, 1] {
        click(&mut rt, "arrange-rec-count");
        assert_eq!(rt.state.record.settings.count_bars, count);
        assert!(!rt.state.record.settings.through_take);
        passive(&rt);
    }
    click(&mut rt, "arrange-rec-click");
    for level in [75, 100, 0, 25, 50] {
        click(&mut rt, "arrange-rec-level");
        let cfg = &rt.state.record.settings;
        assert_eq!(cfg.volume, level);
        assert!(cfg.through_take && cfg.count_bars == 1);
        if level == 0 {
            assert!(rt.elements().iter().any(|e| {
                !e.exiting
                    && e.key.as_deref() == Some("arrange-rec-level")
                    && e.label.as_deref().is_some_and(|t| t.contains("Muted"))
            }));
        }
        passive(&rt);
    }
    click(&mut rt, "arrange-input");
    assert!(rt.find("arrange-rec-count").is_none());
    click(&mut rt, "arrange-input");
    click(&mut rt, "arrange-rec-click");
    assert!(!rt.state.record.settings.through_take);
    assert_eq!(rt.state.record.settings.count_bars, 1);
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    passive(&rt);
    Ok(())
}

fn compact(s: Studio) -> Runtime<Studio> {
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            el().size(640., 400.)
                .child(crate::timeline_tools::strip(s, &p, 640.))
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    click(&mut rt, "arrange-input");
    rt
}

fn check_row(rt: &Runtime<Studio>, actions: &[&str]) {
    let elements = rt.elements();
    let rect = |key: &str| {
        elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .unwrap_or_else(|| panic!("missing {key}"))
            .rect
    };
    let [left, top, width, height] = rect("arrange-record");
    assert_eq!((width, height), (640., 78.));
    let mut end = left;
    for key in ["target", "count", "click", "level"]
        .into_iter()
        .chain(actions.iter().copied())
    {
        let [x, y, w, h] = rect(&format!("arrange-rec-{key}"));
        assert!(
            x >= end && w > 0. && x + w <= left + width,
            "{key} overlaps or escapes"
        );
        assert!(
            y >= top && h > 0. && y + h <= top + 42.,
            "{key} overlaps setup"
        );
        end = x + w;
    }
}

#[test]
fn compact_offline_audio_settings_only_opens_settings() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compact(studio(&dir)?);
    check_row(&rt, &["settings"]);
    assert!(rt.find("arrange-rec-arm").is_none());
    assert!(rt.find("arrange-rec-scan").is_none());
    click(&mut rt, "arrange-rec-settings");
    assert!(rt.state.page == Page::Settings && rt.state.null);
    passive(&rt);
    Ok(())
}

#[test]
fn compact_click_setup_fits_beside_arm_and_preserves_punch_passes() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.song.ctl.set_loop(Some((960, 4800)), true)?;
    let doc = s.song.doc().clone();
    s.null = false; // Expose live controls only; the controller still rejects Arm.
    let mut rt = compact(s);
    for key in ["punch", "passes", "count", "count", "click", "level"] {
        click(&mut rt, &format!("arrange-rec-{key}"));
    }
    let cfg = &rt.state.record.settings;
    assert!(cfg.length == Length::PunchLoop && cfg.passes == 2);
    assert!(cfg.count_bars == 2 && cfg.through_take && cfg.volume == 75);
    check_row(&rt, &["arm"]);
    passive(&rt);
    click(&mut rt, "arrange-rec-arm");
    assert!(
        rt.state.notice.contains("live audio device"),
        "{}",
        rt.state.notice
    );
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    passive(&rt);
    Ok(())
}

#[test]
fn compact_armed_frame_fits_start_and_disarm_and_rejects_stale_setup() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.null = false;
    // Model the frame still on screen after disarming. The real controller
    // remains null and idle, so every action in this frame must be stale.
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            el().size(640., 400.)
                .child(inline_frame(s, &p, 640., Phase::Armed, 0))
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    check_row(&rt, &["start", "disarm"]);
    rt.state.notice = "Disarmed".into();
    for key in ["count", "click", "level", "start", "disarm"] {
        click(&mut rt, &format!("arrange-rec-{key}"));
    }
    let cfg = &rt.state.record.settings;
    assert!(cfg.count_bars == 0 && !cfg.through_take && cfg.volume == 50);
    assert_eq!(rt.state.notice, "Disarmed");
    assert!(!rt.state.record.active() && rt.state.record.scan.is_none());
    rt.update(|s, tx| {
        s.playing = true;
        tx.instant();
    });
    rt.frame(0.25);
    check_row(&rt, &["disarm"]);
    assert!(rt.find("arrange-rec-start").is_none());
    assert!(rt.elements().iter().any(|e| {
        !e.exiting
            && e.key.as_deref() == Some("arrange-rec-detail")
            && e.text
                .as_deref()
                .is_some_and(|t| t.contains("Stop playback"))
    }));
    Ok(())
}

#[test]
fn cancelled_or_stale_click_gestures_cannot_configure_another_take() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.song.ctl.add_track("Second")?;
    let mut rt = compact(s);
    let (x, y) = rt.find("arrange-rec-count").unwrap();
    rt.pointer_down(x, y);
    rt.cancel_pointer();
    rt.frame(0.016);
    assert_eq!(rt.state.record.settings.count_bars, 0);

    // Before redraw the old callback must validate its stamp. After redraw
    // the new callback must not inherit the old control's held pointer.
    for (track, redraw) in [(1, false), (0, true)] {
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(rt.pressing());
        rt.state.select_track(track);
        if redraw {
            rt.invalidate();
            rt.frame(0.016);
        }
        rt.pointer_up(x, y);
        rt.invalidate();
        rt.frame(0.25);
        assert_eq!(rt.state.record.settings.count_bars, 0);
    }
    let (x, y) = rt.find("arrange-rec-click").unwrap();
    rt.pointer_down(x, y);
    rt.state.record.next_capture();
    rt.invalidate();
    rt.frame(0.016);
    rt.pointer_up(x, y);
    rt.frame(0.25);
    assert!(!rt.state.record.settings.through_take);
    click(&mut rt, "arrange-rec-click");
    assert!(rt.state.record.settings.through_take);
    passive(&rt);
    Ok(())
}

#[test]
fn retake_keeps_the_original_tick_and_rejects_another_owner_or_session() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.song.ctl.add_track("Other lane")?;
    let track = s.song.doc().tracks()[0].id();
    let other = s.song.doc().tracks()[1].id();
    let origin = TakeOrigin {
        session: s.session_id,
        track,
        tick: 1_137,
        punch_end: None,
    };
    // Inspecting another lane or moving the cursor does not move a retake.
    s.select_track(1);
    s.position = 9_600;
    assert_eq!(origin.check(&s, Some(track)), Ok(1_137));
    assert!(origin.check(&s, Some(other)).is_err());
    assert!(origin.check(&s, None).is_err());
    s.session_id = rizz_core::ProjectId::new();
    assert!(origin.check(&s, Some(track)).is_err());
    assert!(!s.record.active() && s.record.scan.is_none());
    Ok(())
}

#[test]
fn retake_requires_both_original_punch_edges_even_after_rearming() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let track = s.song.doc().tracks()[0].id();
    let origin = TakeOrigin {
        session: s.session_id,
        track,
        tick: 961,
        punch_end: Some(4_802),
    };
    s.record.settings.length = Length::PunchLoop;
    s.song.ctl.set_loop(Some((961, 4_802)), true)?;
    assert_eq!(origin.check(&s, Some(track)), Ok(961));
    for range in [Some((962, 4_802)), Some((961, 4_803)), None] {
        s.song.ctl.set_loop(range, range.is_some())?;
        assert!(origin.check(&s, Some(track)).is_err());
    }
    s.song.ctl.set_loop(Some((961, 4_802)), true)?;
    s.record.settings.length = Length::Manual;
    assert!(origin.check(&s, Some(track)).is_err());
    assert!(!s.record.active() && s.record.scan.is_none());
    Ok(())
}

#[test]
fn restoring_review_recovers_settings_once_and_retires_old_actions() {
    // Empty captures exercise only Studio's ownership transfer; no writer,
    // device or fabricated successful controller delivery.
    let mut state = State::default();
    state.settings.length = Length::PunchLoop;
    state.settings.passes = 3;
    state.previous = Some((Capture::default(), std::mem::take(&mut state.settings)));
    state.settings.channel = 7;
    let generation = state.generation;
    assert!(state.restore_review());
    assert!(state.settings.length == Length::PunchLoop);
    assert_eq!((state.settings.channel, state.settings.passes), (0, 3));
    assert_ne!(state.generation, generation);
    assert!(!state.restore_review());
}

#[test]
fn held_audio_action_cannot_follow_a_replacement_generation() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = compact(studio(&dir)?);
    // Exercise the same action wrapper as Start with the safe offline button.
    for redraw in [false, true] {
        let (x, y) = rt.find("arrange-rec-settings").unwrap();
        rt.pointer_down(x, y);
        rt.frame(0.016);
        assert!(rt.pressing());
        rt.state.record.next_capture();
        if redraw {
            rt.invalidate();
            rt.frame(0.016);
        }
        rt.pointer_up(x, y);
        rt.invalidate();
        rt.frame(0.25);
        assert!(rt.state.page == Page::Arrange);
        passive(&rt);
    }
    click(&mut rt, "arrange-rec-settings");
    assert!(rt.state.page == Page::Settings);
    Ok(())
}

#[test]
fn held_cancel_survives_count_in_but_not_a_new_capture() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut rt = Runtime::new(
        studio(&dir)?,
        |s: &Studio, _: &mut Cx<Studio>| {
            let phase = if s.position == 0 {
                Phase::Opening
            } else {
                Phase::Recording
            };
            let stamp = strip::Stamp::new(s, phase);
            let control = Palette::new(s.style, 640., 400., 1.).control(
                "rec-cancel",
                "Cancel",
                72.,
                false,
                |s| s.notice.push_str("cancelled"),
            );
            stamp.scoped("rec-cancel", 72., 1., control)
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    for replace in [true, false] {
        rt.update(|s, _| {
            s.position = 0;
            s.notice.clear();
        });
        rt.frame(0.016);
        let (x, y) = rt.find("rec-cancel").unwrap();
        rt.pointer_down(x, y);
        rt.update(|s, _| {
            s.position = 1;
            if replace {
                s.record.next_capture();
            }
        });
        rt.frame(0.016);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert_eq!(rt.state.notice, if replace { "" } else { "cancelled" });
    }
    Ok(())
}

#[test]
fn compact_countdown_keeps_cancel_visible_and_ignores_retired_capture() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.record.settings.count_bars = 2;
    s.record.settings.volume = 0;
    // Present the last frame of a retired count-in over the idle controller.
    // No fake capture, input stream or bypass of the Cancel guard.
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            el().size(640., 400.)
                .child(inline_frame(s, &p, 640., Phase::Opening, 7))
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    for key in ["count", "click", "level", "arm", "start", "stop", "scan"] {
        assert!(rt.find(&format!("arrange-rec-{key}")).is_none());
    }
    let elements = rt.elements();
    let text = |key: &str| {
        elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text.as_deref())
            .unwrap()
    };
    assert!(text("arrange-rec-target").contains("7 beats left"));
    assert!(text("arrange-rec-target").contains("Monitoring off"));
    assert!(text("arrange-rec-feedback").starts_with("Click muted"));
    assert!(text("arrange-rec-feedback").contains("Cancel"));
    let [x, y, w, h] = rt.presented("arrange-rec-cancel").unwrap().0;
    assert!(x >= 0. && y >= 0. && x + w <= 640. && y + h <= 42.);
    rt.state.notice = "Already disarmed".into();
    click(&mut rt, "arrange-rec-cancel");
    assert_eq!(rt.state.notice, "Already disarmed");
    passive(&rt);
    Ok(())
}

#[test]
fn compact_pending_audio_offers_keep_retake_discard_and_rejects_stale_presses() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    let doc = s.song.doc().clone();
    s.notice = "Review ended".into();
    // Mount a retired review frame over an idle null controller.
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            inline_frame(s, &p, 640., Phase::Ready, 0)
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    let [x, _, w, _] = rt.presented("arrange-rec-target").unwrap().0;
    let mut end = x + w;
    for (id, label) in [
        ("commit", "Keep"),
        ("retake", "Retake"),
        ("discard", "Discard"),
    ] {
        let key = format!("arrange-rec-{id}");
        let [x, y, w, h] = rt.presented(&key).unwrap().0;
        assert!(x >= end && x + w <= 640. && y >= 0. && y + h <= 42.);
        end = x + w;
        assert!(rt.elements().iter().any(|e| !e.exiting
            && e.key.as_deref() == Some(key.as_str())
            && e.label.as_deref().is_some_and(|t| t.starts_with(label))));
        click(&mut rt, &key);
        assert_eq!(rt.state.notice, "Review ended");
        passive(&rt);
    }
    for id in ["dismiss", "cancel", "reveal", "next-file", "clock"] {
        assert!(rt.find(&format!("arrange-rec-{id}")).is_none());
    }
    assert!(review_hint(2).contains("stacks passes"));
    assert!(Arc::ptr_eq(&doc, rt.state.song.doc()));
    Ok(())
}

#[test]
fn interrupted_audio_only_offers_file_recovery_and_dismissal() -> Result<()> {
    let dir = Staging::new(&std::env::temp_dir())?;
    let mut s = studio(&dir)?;
    s.switch(Page::Record);
    s.notice = "Review closed".into();
    // An unverified path is display data only. Never create or reveal a file.
    let mut rt = Runtime::new(
        s,
        |s: &Studio, _: &mut Cx<Studio>| {
            let p = Palette::new(s.style, 640., 400., 1.);
            let mut stamp = strip::Stamp::new(s, Phase::Unimportable);
            stamp.recovery = Some((2, 3));
            let path = s.song.ctl.source().with_extension("wav");
            el().size(640., 400.)
                .child(stamp.review_actions(&p).unwrap().0)
                .child(strip::file_row(s, &p, 416., stamp, Some(&path)).absolute(0., 36.))
        },
        (640., 400.),
        Env::new(true, 1.),
    );
    rt.frame(0.016);
    for key in [
        "rec-commit",
        "rec-retake",
        "rec-discard",
        "rec-cancel",
        "rec-start",
    ] {
        assert!(rt.find(key).is_none());
    }
    assert!(rt.find("rec-reveal").is_some());
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("rec-next-file")
                && e.label.as_deref().is_some_and(|t| t.contains("2 of 3")))
    );
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("rec-safety")
                && e.text.as_deref() == Some("Dismiss deletes nothing"))
    );
    let [_, top, _, height] = rt.presented("rec-safety").unwrap().0;
    let [x, y, w, h] = rt.presented("rec-feedback").unwrap().0;
    assert!(y >= top + height && x + w <= 416. && y + h <= 72.);
    assert!(
        rt.elements()
            .iter()
            .any(|e| e.key.as_deref() == Some("rec-feedback")
                && e.text.as_deref().is_some_and(|t| t.ends_with(".wav")))
    );
    click(&mut rt, "rec-next-file");
    click(&mut rt, "rec-dismiss");
    assert_eq!(rt.state.notice, "Review closed");
    passive(&rt);
    Ok(())
}

#[test]
fn silent_count_and_failed_click_do_not_misreport_recording_or_review() {
    let mut cfg = Settings {
        count_bars: 2,
        volume: 0,
        ..Settings::default()
    };
    let warning = strip::click_warning;
    assert_eq!(
        warning(Phase::Opening, &cfg, None).as_deref(),
        Some("Click muted")
    );
    assert!(warning(Phase::Recording, &cfg, None).is_none());
    cfg.through_take = true;
    assert_eq!(
        warning(Phase::Recording, &cfg, None).as_deref(),
        Some("Click muted")
    );
    cfg.volume = 50;
    assert!(warning(Phase::Recording, &cfg, None).is_none());
    assert_eq!(
        warning(Phase::Recording, &cfg, Some("Output lost")).as_deref(),
        Some("Click muted: Output lost")
    );
    for phase in [
        Phase::Idle,
        Phase::Armed,
        Phase::Finalizing,
        Phase::Ready,
        Phase::Unimportable,
    ] {
        assert!(warning(phase, &cfg, Some("Output lost")).is_none());
    }
}
