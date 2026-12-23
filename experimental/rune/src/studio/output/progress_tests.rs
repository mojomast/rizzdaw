use super::{Duration, ExportProgress, Page, Studio, clock, tests::runtime};
use rune::Runtime;
use std::{sync::mpsc, thread, time::Instant};

#[test]
fn render_clocks_keep_minutes_and_hours_distinct() {
    assert_eq!(clock(Duration::from_millis(999)), "00:00");
    assert_eq!(clock(Duration::from_secs(3599)), "59:59");
    assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
}

// Hold the worker in cleanup so even a fast machine exercises the interval
// between an accepted cancel request and the final join.
fn hold_worker(rt: &mut Runtime<Studio>) -> mpsc::Sender<()> {
    let (release, wait) = mpsc::channel();
    rt.poll = Some(crate::poll);
    rt.update(|s, tx| {
        let job = thread::spawn(move || {
            let _ = wait.recv();
            anyhow::bail!("Export cancelled")
        });
        super::begin_job(s, ExportProgress::default(), job);
        tx.request_poll();
    });
    rt.frame(0.016);
    release
}

fn finish(rt: &mut Runtime<Studio>) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while rt.state.output.busy() {
        assert!(Instant::now() < deadline, "export did not retire");
        thread::yield_now();
        rt.frame(0.11);
    }
}

#[test]
fn delivery_previews_the_parent_and_pattern_then_reports_the_published_directory()
-> anyhow::Result<()> {
    let mut rt = runtime()?;
    rt.poll = Some(crate::poll);
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let parent = folder.path();
    let text = |rt: &Runtime<Studio>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.label.as_deref().map(str::to_owned))
            .unwrap()
    };
    rt.click("range-loop");
    rt.click("deliver");
    rt.resolve_file_dialog(Some(parent.to_owned())).unwrap();
    rt.frame(0.016);
    assert_eq!(text(&rt, "export-parent"), parent.display().to_string());
    assert!(text(&rt, "export-stem-preview").contains("Afterglow Mix + Stems [unique ID]"));
    assert!(!rt.state.output.busy());
    assert_eq!(std::fs::read_dir(parent)?.count(), 0);
    rt.click("confirm-export");
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);
    let published = rt.state.output.last.as_ref().unwrap();
    assert_eq!(published.parent(), Some(parent));
    assert!(published.join("Master.wav").is_file());
    assert!(
        published
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .starts_with("Afterglow Mix + Stems ")
    );
    assert_eq!(
        text(&rt, "export-location"),
        format!("Last export    /    {}", published.display())
    );
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn stale_action_and_intent_cannot_cancel_an_identical_retry() -> anyhow::Result<()> {
    use crate::workspace_ui::progress_list::{self as ui, JobState, ProgressListHost};
    let mut rt = runtime()?;
    let release = hold_worker(&mut rt);
    let first = super::tasks::cancel_action(&rt.state).unwrap();
    let delayed = ui::reduce(&mut rt.state, first.clone()).pop().unwrap();
    let last = rt.state.song.ctl.source().with_file_name("previous.wav");
    rt.state.output.last = Some(last.clone());
    rt.state.notice = "Newer save error".into();
    // The worker returns an error, but no cancellation was accepted.
    drop(release);
    finish(&mut rt);
    let failed = &rt.state.progress_list_model("export").unwrap().jobs[0];
    assert!(matches!(&failed.state, JobState::Failed(_)));
    assert!(failed.output_path.is_none());
    assert_eq!(rt.state.output.last.as_ref(), Some(&last));
    assert_eq!(rt.state.notice, "Newer save error");
    let release = hold_worker(&mut rt);
    let id = rt.state.progress_list_model("export").unwrap().jobs[0]
        .job_id
        .clone();
    ui::dispatch_progress_list(&mut rt.state, first);
    rt.state.emit_progress_list(delayed);
    let revision = rt.state.progress_list_model("export").unwrap().revision;
    ui::dispatch_progress_list(
        &mut rt.state,
        ui::ProgressListAction::EditPath {
            list: "export".into(),
            job: id.clone(),
            path: "wrong.wav".into(),
            revision,
        },
    );
    assert!(!rt.state.output.progress.cancelled());
    assert!(rt.state.output.manual.is_none());
    assert_eq!(rt.state.output.last.as_ref(), Some(&last));
    rt.click("cancel-render");
    let row = &rt.state.progress_list_model("export").unwrap().jobs[0];
    assert_eq!(row.job_id, id);
    assert_eq!(row.state, JobState::Running);
    assert!(row.fraction.is_none() && rt.state.output.busy());
    drop(release);
    finish(&mut rt);
    assert_eq!(
        rt.state.progress_list_model("export").unwrap().jobs[0].state,
        JobState::Cancelled
    );
    Ok(())
}

fn narrow_runtime() -> anyhow::Result<Runtime<Studio>> {
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::Score::load(&source, true)?);
    s.switch(Page::Output);
    let mut rt = Runtime::new(
        s,
        |s, _cx| {
            let p = crate::Palette::new(s.style, 380., 540., 1.);
            #[cfg(feature = "workspace-experimental")]
            {
                super::view_with_cx(s, _cx, &p, 380., 540.)
            }
            #[cfg(not(feature = "workspace-experimental"))]
            {
                super::view(s, &p, 380., 540.)
            }
        },
        (380., 540.),
        rune::Env::new(true, 1.),
    );
    rt.frame(0.);
    Ok(rt)
}

#[test]
fn held_cancel_release_cannot_follow_a_replacement_worker() -> anyhow::Result<()> {
    let mut rt = narrow_runtime()?;
    let release = hold_worker(&mut rt);
    let cancel_path = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("cancel-render"))
            .expect("mounted cancel button")
            .path
    };
    let original_path = cancel_path(&rt);
    let first = rt.state.output.progress.clone();
    let (x, y) = rt.find("cancel-render").unwrap();
    rt.pointer_down(x, y);
    rt.frame(0.016);
    assert!(rt.pressing());
    assert!(!first.cancelled());

    // Retire A and install B before Rune commits another tree. An intervening
    // idle frame would drop the press even if both buttons had the same path.
    drop(release);
    let deadline = Instant::now() + Duration::from_secs(5);
    while !rt.state.output.job.as_ref().unwrap().is_finished() {
        assert!(Instant::now() < deadline, "first worker did not finish");
        thread::yield_now();
    }
    rt.update(|s, tx| assert!(super::poll(s, tx)));
    let release = hold_worker(&mut rt);
    let second = rt.state.output.progress.clone();
    assert_eq!(rt.find("cancel-render"), Some((x, y)));
    let replacement_path = cancel_path(&rt);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(!first.cancelled() && !second.cancelled());
    assert_ne!(original_path, replacement_path);
    assert!(rt.state.output.cancellable());

    // A fresh press on B must still survive ordinary same-worker redraws.
    rt.pointer_down(x, y);
    rt.invalidate();
    rt.frame(0.016);
    assert_eq!(cancel_path(&rt), replacement_path);
    rt.pointer_up(x, y);
    rt.frame(0.016);
    assert!(second.cancelled() && !first.cancelled());
    assert_eq!(rt.presented_focus_key(), Some("export-status"));
    drop(release);
    finish(&mut rt);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn narrow_output_has_one_keyboard_cancel_and_recovers_focus() -> anyhow::Result<()> {
    use rune::{Key, KeyEvent};
    let mut rt = narrow_runtime()?;
    assert!(rt.find("wui-prog-export").is_none());
    let release = hold_worker(&mut rt);
    let elements = rt.elements();
    let label = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("wui-prog-export-label-0"))
        .unwrap();
    assert!(label.text.as_deref().unwrap().contains("in progress"));
    assert!(!label.text.as_deref().unwrap().contains('%'));
    assert!(!elements.iter().any(|e| {
        e.key
            .as_deref()
            .is_some_and(|k| k.starts_with("wui-prog-export-cancel-"))
    }));
    for key in [
        "cancel-render",
        "deliver-path",
        "export-status",
        "wui-prog-export",
    ] {
        let [x, y, w, h] = elements
            .iter()
            .find(|e| e.key.as_deref() == Some(key))
            .unwrap()
            .rect;
        assert!(
            x >= 0. && x + w <= 381. && y >= 0. && y + h <= 541.,
            "{key}"
        );
    }
    rt.update(|_, tx| tx.focus("cancel-render", true));
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("cancel-render"));
    let enter = KeyEvent::from(Key::Enter);
    rt.key(enter.clone());
    rt.key_up(enter);
    rt.frame(0.016);
    assert!(rt.state.output.progress.cancelled());
    assert!(rt.find("cancel-render").is_none());
    assert_eq!(rt.presented_focus_key(), Some("export-status"));
    drop(release);
    finish(&mut rt);
    Ok(())
}

#[test]
fn timer_repaints_worker_status_without_input() -> anyhow::Result<()> {
    let mut rt = runtime()?;
    assert!(rt.find("cancel-render").is_none());
    let release = hold_worker(&mut rt);
    assert!(rt.find("export-status").is_some());
    let message = &rt.state.output.message;
    assert!(message.contains("0%") && message.contains(rt.state.output.progress.stage()));
    assert!(message.contains("Elapsed ") && message.contains("ETA —"));
    assert!(
        rt.next_wake()
            .is_some_and(|d| d <= Duration::from_millis(100))
    );
    assert!(rt.find("cancel-render").is_some());
    assert!(rt.state.output.progress.cancel());
    rt.frame(0.11);
    assert!(rt.state.output.message.contains("Cancelling"));
    assert!(rt.find("cancel-render").is_none());
    drop(release);
    finish(&mut rt);
    assert_eq!(rt.state.notice, "Export cancelled");
    Ok(())
}

#[test]
#[cfg(feature = "workspace-experimental")]
fn silent_stem_report_tracks_the_delivered_job_and_retires_on_master_export() -> anyhow::Result<()>
{
    let mut rt = runtime()?;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    rt.poll = Some(crate::poll);
    let ids: Vec<_> = rt
        .state
        .song
        .doc()
        .tracks()
        .iter()
        .map(|t| t.id())
        .collect();
    for id in ids {
        rt.state.song.ctl.set_mute(id, true)?;
    }
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    rt.click("range-loop");
    rt.click("bounce-stems");
    rt.resolve_file_dialog(Some(folder.path().to_owned()))
        .unwrap();
    rt.frame(0.016);
    rt.click("confirm-export");
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);
    let names = rt.state.output.progress.completed_silent_stems().unwrap();
    assert_eq!(names.len(), 4);
    let id = &rt.state.output.tasks.model.as_ref().unwrap().jobs[0].job_id;
    let key = format!("wui-exr-{id}-0-stem-0");
    assert!(rt.find(&key).is_some());
    assert!(rt.state.output.message.contains(&names[0]));
    let last = rt.state.output.last.clone().unwrap();
    rt.update(|s, tx| {
        s.song.ctl.set_loop(None, false).unwrap();
        s.output.region = 1;
        super::choose(s, tx, super::Product::Stems, false);
        tx.instant();
    });
    rt.frame(0.016);
    assert!(rt.find(&key).is_none());
    assert!(rt.state.output.message.contains("no loop range"));
    assert_eq!(rt.state.output.last.as_ref(), Some(&last));
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    rt.click("render");
    rt.resolve_file_dialog(Some(folder.path().join("master.wav")))
        .unwrap();
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);
    assert!(rt.state.output.progress.completed_silent_stems().is_none());
    assert!(rt.find(&key).is_none());
    assert!(rt.find("export-report-master").is_some());
    Ok(())
}

#[test]
#[cfg(feature = "workspace-experimental")]
fn published_delivery_navigates_only_while_the_render_snapshot_matches() -> anyhow::Result<()> {
    use crate::workspace_ui::export_issues::{ExportReportAction, ExportReportHost};
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut s = Studio::new(crate::Score::load(&source, true)?);
    s.switch(Page::Output);
    let doc = s.song.doc().clone();
    for track in doc.tracks().iter().skip(1) {
        s.song.ctl.set_mute(track.id(), true)?;
    }
    s.song.ctl.set_loop(Some((0, 960)), true)?;
    let mut rt = Runtime::new(s, crate::view, (1600., 1080.), rune::Env::new(true, 1.));
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    rt.click("range-loop");
    rt.click("deliver");
    rt.resolve_file_dialog(Some(folder.path().to_owned()))
        .unwrap();
    rt.frame(0.016);
    rt.click("confirm-export");
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);

    let tasks = rt.state.output.tasks.model.as_ref().unwrap();
    let report = format!("{}-0", tasks.jobs[0].job_id);
    let before = rt.state.song.doc().clone();
    let delayed = ExportReportAction::NavigateToTrack {
        report: report.clone(),
        stem: "2".into(),
        track_index: 2,
        job: tasks.revision,
        revision: rt.state.song.ctl.document_revision(),
    };
    let text = |rt: &Runtime<Studio>, key: &str| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some(key))
            .and_then(|e| e.text.clone())
            .unwrap()
    };
    assert!(text(&rt, "export-report-master").contains("Master RMS L"));
    assert!(text(&rt, "export-report-master").contains("after clamp: samples over 0 dBFS L0 R0"));
    assert!(text(&rt, "export-report-missing").contains("invalid sample counts"));
    assert!(text(&rt, &format!("wui-exr-{report}-master")).contains("peak L"));
    let audible = text(&rt, &format!("wui-exr-{report}-stem-0-text"));
    assert!(audible.contains("peak L") && audible.contains("RMS L"));
    let row = format!("wui-exr-{report}-stem-2");
    assert!(text(&rt, &format!("{row}-text")).contains("silent pre-dither"));
    let rows = rt.elements();
    let mut matching = rows
        .iter()
        .filter(|e| !e.exiting && e.key.as_deref() == Some(row.as_str()));
    let label = matching.next().unwrap().label.as_deref().unwrap();
    assert!(label.contains("samples over 0 dBFS L0 R0") && label.contains("silent pre-dither"));
    assert!(matching.next().is_none(), "only one track action per stem");
    let position = rt.state.position;
    rt.click(&row);
    assert!(rt.state.page == Page::Arrange);
    assert_eq!((rt.state.track, rt.state.anchor), (2, 0));
    assert_eq!(rt.state.position, position);
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before));

    // Undo restores the same document pointer but not the render revision.
    rt.update(|s, tx| {
        s.switch(Page::Output);
        s.select_track(0);
        s.song.ctl.set_master_volume(-6.).unwrap();
        assert!(s.song.ctl.undo().unwrap());
        tx.instant();
    });
    rt.frame(0.016);
    assert!(std::sync::Arc::ptr_eq(rt.state.song.doc(), &before));
    assert!(text(&rt, "export-report-status").starts_with("Stale report"));
    rt.state.export_report_intent(delayed);
    assert!(rt.state.page == Page::Output);
    assert_eq!(rt.state.track, 0);
    Ok(())
}

#[test]
fn master_ceiling_measurement_keeps_the_rendered_gain_after_edits() -> anyhow::Result<()> {
    let mut rt = runtime()?;
    rt.poll = Some(crate::poll);
    rt.state.song.ctl.set_master_volume(-6.)?;
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    rt.click("range-loop");
    rt.click("render");
    let path = std::env::temp_dir().join(format!("gain-{}.wav", rizz_core::ProjectId::new()));
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);
    assert!(rt.state.output.progress.completed_master().is_some());
    let measurement = rt.state.output.message.clone();
    let status = |rt: &Runtime<Studio>| {
        rt.elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("export-status"))
            .unwrap()
            .text
            .clone()
            .unwrap()
    };
    assert!(status(&rt).starts_with("Rendered master -6.00 dB gain"));
    rt.update(|s, _| s.song.ctl.set_master_volume(6.).unwrap());
    rt.frame(0.016);
    let previous = format!("Earlier mix -6.00 dB gain · {measurement}");
    assert_eq!(status(&rt), previous);
    assert!(
        super::master_preview(&rt.state)
            .0
            .contains("master +6.00 dB")
    );
    rt.update(|s, _| assert!(s.song.ctl.undo().unwrap()));
    rt.frame(0.016);
    assert_eq!(status(&rt), previous);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn cancel_keeps_session_guarded_until_join_and_retry_has_fresh_progress() -> anyhow::Result<()> {
    let mut rt = runtime()?;
    let session = rt.state.session_id;
    let last = rt.state.song.ctl.source().with_file_name("previous.wav");
    rt.state.output.last = Some(last.clone());
    let release = hold_worker(&mut rt);
    let token = rt.state.output.progress.clone();
    rt.click("cancel-render");
    rt.frame(0.016);
    assert!(token.cancelled() && rt.state.output.busy());
    rt.update(|s, tx| {
        s.switch(Page::Arrange);
        let other = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/night-market/Night Market.rizz.json");
        s.request(crate::session::Transition::Open(other), tx);
        assert_eq!(s.session_id, session);
        assert_eq!(s.notice, super::WAIT_NOTICE);
        assert!(matches!(
            crate::session::close_request(s, tx),
            rune::CloseResponse::Defer
        ));
        assert!(matches!(
            crate::session::quit_request(s, tx),
            rune::QuitResponse::Defer
        ));
        assert!(s.prompt.is_none());
    });
    rt.frame(0.11);
    assert!(rt.state.output.busy());
    drop(release);
    finish(&mut rt);
    assert_eq!(rt.state.session_id, session);
    assert_eq!(rt.state.notice, "Export cancelled");
    assert_eq!(rt.state.output.last, Some(last));

    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    rt.update(|s, _| s.switch(Page::Output));
    rt.frame(0.016);
    assert!(rt.find("cancel-render").is_none());
    rt.click("range-loop");
    rt.click("render");
    let path = std::env::temp_dir().join(format!("retry-{}.wav", rizz_core::ProjectId::new()));
    rt.resolve_file_dialog(Some(path.clone())).unwrap();
    rt.frame(0.016);
    finish(&mut rt);
    assert!(token.cancelled() && !rt.state.output.progress.cancelled());
    assert_eq!(rt.state.output.last.as_ref(), Some(&path));
    #[cfg(feature = "workspace-experimental")]
    {
        use crate::workspace_ui::progress_list::{JobState, ProgressListHost};
        let row = &rt.state.progress_list_model("export").unwrap().jobs[0];
        assert_eq!(row.state, JobState::Finished);
        assert_eq!(row.output_path.as_deref(), path.to_str());
        assert!(!row.path_editable);
    }
    assert!(token.completed_phases().is_none());
    let progress = &rt.state.output.progress;
    let total: Duration = progress.completed_phases().unwrap().into_iter().sum();
    assert_eq!(progress.elapsed(), total);
    assert!(
        rt.state
            .output
            .message
            .starts_with(&format!("Rendered in {:.2} s", total.as_secs_f64()))
    );
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn cancelled_worker_does_not_erase_a_newer_notice_during_cleanup() -> anyhow::Result<()> {
    let mut rt = runtime()?;
    let release = hold_worker(&mut rt);
    rt.click("cancel-render");
    assert!(rt.state.output.progress.cancelled());
    let error = "Save failed: disk full · use Save as";
    rt.update(|s, _| {
        s.switch(Page::Arrange);
        s.notice = error.into();
    });
    drop(release);
    finish(&mut rt);
    assert_eq!(rt.state.notice, error);
    assert_eq!(rt.state.output.message, "Export cancelled");
    assert!(rt.state.output.last.is_none());
    Ok(())
}

#[test]
fn delayed_success_keeps_newer_notice_and_extensionless_retry_cannot_replace_wav()
-> anyhow::Result<()> {
    let mut rt = runtime()?;
    let base = std::env::temp_dir().join(format!("snapshot-{}", rizz_core::ProjectId::new()));
    let target = base.with_extension("wav");
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    rt.click("range-loop");
    rt.click("render");
    rt.resolve_file_dialog(Some(target.clone())).unwrap();
    rt.frame(0.016);
    // Delay installing the poll until after the edit. This exercises the
    // same ordering even if the small loop has already finished on disk.
    assert!(rt.state.output.busy());
    let error = "Save failed: permission denied · use Save as";
    rt.update(|s, tx| {
        s.switch(Page::Arrange);
        s.song.ctl.set_master_volume(-6.).unwrap();
        s.notice = error.into();
        tx.request_poll();
    });
    rt.poll = Some(crate::poll);
    finish(&mut rt);
    assert_eq!(rt.state.notice, error);
    assert_eq!(rt.state.output.last.as_ref(), Some(&target));
    let original = std::fs::read(&target)?;
    assert!(original.starts_with(b"RIFF"));
    rt.update(|s, _| s.switch(Page::Output));
    rt.settle_all();
    rt.frame(0.016);
    assert!(rt.elements().iter().any(|el| {
        !el.exiting
            && el.key.as_deref() == Some("export-status")
            && el
                .text
                .as_deref()
                .is_some_and(|text| text.starts_with("Earlier mix"))
    }));
    rt.click("render");
    rt.resolve_file_dialog(Some(base.clone())).unwrap();
    rt.frame(0.016);
    assert!(!rt.state.output.busy());
    assert!(rt.state.output.message.contains("already exists"));
    assert_eq!(rt.state.output.last.as_ref(), Some(&target));
    assert!(!base.exists());
    assert_eq!(std::fs::read(&target)?, original);
    std::fs::remove_file(target)?;
    Ok(())
}
