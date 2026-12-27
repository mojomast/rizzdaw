use super::{Duration, ExportProgress, Page, Studio, clock, tests::runtime};
use rune::Runtime;
use std::{sync::mpsc, thread, time::Instant};

#[cfg(all(
    feature = "workspace-experimental",
    feature = "manifold-experimental",
    any(unix, windows)
))]
#[path = "cold_delivery.rs"]
mod cold_delivery;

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
    let destination = format!("Delivery folder: {}", published.display());
    assert!(rt.state.output.message.contains(&destination));
    assert!(rt.state.notice.contains(&destination));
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
    // Keep the completed phase timings, but exercise a path well beyond the
    // two-line status without relying on host filesystem path limits.
    let long = (0..12)
        .fold(parent.to_owned(), |p, _| p.join("音楽 – Cafe\u{301} 🎧"))
        .join(published.file_name().unwrap());
    let full = format!("Delivery folder: {}", long.display());
    assert!(rt.state.output.progress.completed_phases().is_some());
    rt.update(|s, _| {
        s.output.message = s.output.message.replace(&destination, &full);
        s.output.last = Some(long.clone());
    });
    rt.frame(0.016);
    let status = rt
        .elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some("export-status"))
        .unwrap();
    assert!(status.label.as_deref().unwrap().contains(&full));
    let help = status.help.as_deref().unwrap();
    assert!(help.contains(&full) && help.contains("Publish "));
    assert!(text(&rt, "export-location").contains(&long.display().to_string()));
    Ok(())
}

#[test]
fn failed_or_cancelled_delivery_replaces_previous_success_feedback() -> anyhow::Result<()> {
    let mut rt = runtime()?;
    rt.state.output.product = super::Product::Delivery;
    let previous = std::env::temp_dir().join("Earlier delivery");
    rt.state.output.last = Some(previous.clone());
    for cancel in [false, true] {
        rt.state.output.message = format!(
            "Rendered in 1.00 s · Delivery folder: {}",
            previous.display()
        );
        rt.state.notice = rt.state.output.message.clone();
        let release = hold_worker(&mut rt);
        if cancel {
            assert!(rt.state.output.progress.cancel());
        }
        drop(release);
        finish(&mut rt);
        let expected = if cancel {
            "Export cancelled"
        } else {
            "Export failed"
        };
        for message in [&rt.state.output.message, &rt.state.notice] {
            assert!(message.starts_with(expected), "{message}");
            assert!(!message.contains("Earlier delivery"));
        }
        assert_eq!(rt.state.output.last.as_ref(), Some(&previous));
    }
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
    let label = element_label(&rt, &key);
    assert!(
        label.contains("samples over 0 dBFS L0 R0") && label.contains("silent pre-dither"),
        "{label}"
    );
    assert!(
        element_text(&rt, &format!("wui-exr-{id}-0-stem-0-text")).contains("silent pre-dither")
    );
    assert!(element_text(&rt, "export-report-master").contains("Stems only · no master"));
    assert!(element_text(&rt, "export-report-preclamp").contains("stems only"));
    assert!(rt.find(&format!("wui-exr-{id}-0-master")).is_none());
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
    assert!(element_text(&rt, "export-report-master").contains("Master silent pre-dither"));
    assert!(element_text(&rt, "export-report-stems").contains("Mix only · no stems"));
    let master_report = format!(
        "{}-0",
        rt.state.output.tasks.model.as_ref().unwrap().jobs[0].job_id
    );
    let master_face = element_text(&rt, &format!("wui-exr-{master_report}-master"));
    assert!(master_face.contains("silent pre-dither"), "{master_face}");
    assert!(
        !master_face.contains("no measurement") && !master_face.contains("missing"),
        "{master_face}"
    );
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
    // This test edits a live document with recovery enabled. The checkpoint
    // writer needs a writable sibling directory even when examples are read-only.
    let project = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let examples =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/afterglow");
    for name in [
        "Afterglow.rizz.json",
        "break.wav",
        "sub.wav",
        "chords.wav",
        "glass.wav",
    ] {
        std::fs::copy(examples.join(name), project.path().join(name))?;
    }
    let source = project.path().join("Afterglow.rizz.json");
    let mut studio = Studio::new(crate::Score::load(&source, true)?);
    studio.switch(Page::Output);
    // Retain the private project on error or panic; never remove it while a
    // background worker may still be running. Clean up only after success.
    let project = std::mem::ManuallyDrop::new(project);
    let mut rt = Runtime::new(studio, crate::view, (1280., 720.), rune::Env::new(true, 1.));
    rt.frame(0.);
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
    // Failure must leave the disposable source intact for a detached writer.
    // A retry or coalescing delay is not successful completion. Without the
    // workspace feature the first autosave is intentionally deferred.
    let deadline = Instant::now() + Duration::from_secs(5);
    while let Some(delay) = rt.state.recovery.next_wake() {
        if delay > Duration::from_millis(150) {
            assert!(
                !cfg!(feature = "workspace-experimental"),
                "unexpected recovery delay: {delay:?}"
            );
            break;
        }
        assert!(Instant::now() < deadline, "{}", rt.state.notice);
        thread::yield_now();
        rt.frame(0.11);
        assert_eq!(rt.state.notice, error);
    }
    assert_eq!(rt.state.recovery.failure(), None);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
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
    #[cfg(feature = "workspace-experimental")]
    {
        let expected = rt.state.song.ctl.project().clone();
        assert_eq!(expected.master().volume_db().get(), -6.0);
        assert_eq!(
            expected.loop_range().map(|(a, b)| (a.0, b.0)),
            Some((240, 480))
        );
        assert!(expected.loop_enabled());
        drop(rt);
        let mut checkpoints = Vec::new();
        for entry in std::fs::read_dir(project.path())? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("Afterglow.rizz.json.rune_")
            {
                checkpoints.push(entry.path());
            }
        }
        assert_eq!(checkpoints.len(), 1);
        let recovered = crate::Controller::open(&checkpoints[0], true)?;
        let actual = recovered.project();
        assert_eq!(actual.meta().id, expected.meta().id);
        assert_eq!(actual.loop_range(), expected.loop_range());
        assert_eq!(actual.loop_enabled(), expected.loop_enabled());
        assert_eq!(
            actual.master().volume_db().get(),
            expected.master().volume_db().get()
        );
        assert_eq!(actual.media().len(), 4);
        assert!(
            expected
                .media()
                .keys()
                .all(|id| actual.media().contains_key(id))
        );
    }
    #[cfg(not(feature = "workspace-experimental"))]
    drop(rt);
    drop(std::mem::ManuallyDrop::into_inner(project));
    Ok(())
}

#[cfg(unix)]
#[test]
fn save_then_checkpoint_failure_survives_export_join() -> anyhow::Result<()> {
    competing_failures(true)
}

#[cfg(unix)]
#[test]
fn checkpoint_then_save_failure_survives_export_join() -> anyhow::Result<()> {
    competing_failures(false)
}

#[cfg(unix)]
fn competing_failures(save_first: bool) -> anyhow::Result<()> {
    use std::{fs, mem::ManuallyDrop};

    let root = ManuallyDrop::new(rizzdaw_cli::Staging::new(&std::env::temp_dir())?);
    let dir = root.path().join("source");
    let moved = root.path().join("offline");
    fs::create_dir(&dir)?;
    let source = crate::Controller::create(&dir.join("Song.rizz"))?;
    let original = fs::read(&source)?;
    let mut studio = Studio::new(crate::Score::load(&source, true)?);
    assert!(studio.target.is_some());
    // Finish discovery while the original is online, so the failure below
    // must come from a real checkpoint write, not a failed directory scan.
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        studio.recovery.tick_result(&studio.song.ctl)?;
        if studio.recovery.next_wake().is_none() {
            break;
        }
        assert!(Instant::now() < deadline);
        thread::yield_now();
    }
    let mut rt = Runtime::new(studio, crate::view, (1280., 720.), rune::Env::new(true, 1.));
    rt.frame(0.);
    let target = root.path().join("mix.wav");
    let progress = ExportProgress::default();
    rt.state.song.ctl.set_loop(Some((240, 480)), true)?;
    let render = rt.state.song.ctl.export_wav_tracked_to(
        &target,
        super::WavRange::Loop,
        super::WavDepth::Float32,
        progress.clone(),
    )?;
    // Hold delivery of the successful result until both errors are visible.
    let (release, wait) = mpsc::channel::<()>();
    let job = thread::spawn(move || {
        let result = render.join().unwrap();
        let _ = wait.recv();
        result
    });
    super::begin_job(&mut rt.state, progress, job);
    rt.state.song.ctl.set_master_volume(-6.)?;
    let edited = rt.state.song.ctl.project().clone();
    let revision = rt.state.song.ctl.document_revision();
    // Unix permits moving the pinned source. Block recreation of its parent
    // even under privileged test users, without changing host permissions.
    fs::rename(&dir, &moved)?;
    fs::write(&dir, b"offline")?;
    let fail_save = |rt: &mut Runtime<Studio>| {
        rt.update(Studio::save_current);
        crate::session::settle_save(rt);
        assert!(
            rt.state.notice.starts_with("Save failed:"),
            "{}",
            rt.state.notice
        );
        rt.state.notice.clone()
    };
    let save = save_first.then(|| fail_save(&mut rt));
    let s = &mut rt.state;
    assert!(s.recovery.snapshot(&s.song.ctl)?);
    rt.poll = Some(crate::poll);
    rt.update(|_, tx| tx.request_poll());
    let deadline = Instant::now() + Duration::from_secs(5);
    while rt.state.recovery.failure().is_none() {
        assert!(Instant::now() < deadline);
        rt.frame(0.16);
        thread::yield_now();
    }
    let failure = rt.state.recovery.failure().unwrap().to_owned();
    assert!(failure.contains("checkpoint failed"), "{failure}");
    let save = save.unwrap_or_else(|| fail_save(&mut rt));
    let check = |rt: &Runtime<Studio>| {
        assert_eq!(rt.state.notice, save);
        assert_eq!(rt.state.recovery.failure(), Some(failure.as_str()));
        let footer = rt
            .elements()
            .into_iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("footer-message"))
            .unwrap();
        let text = footer.text.as_deref().unwrap();
        assert!(text.contains(&save) && text.contains(&failure), "{text}");
        assert_eq!(footer.label.as_deref(), Some(text));
    };
    rt.frame(0.16);
    assert!(rt.state.output.busy());
    check(&rt);
    drop(release);
    finish(&mut rt);
    check(&rt);
    assert_eq!(rt.state.output.last.as_ref(), Some(&target));
    let wav = fs::read(&target)?;
    assert!(wav.starts_with(b"RIFF"));

    // A successful checkpoint retry clears only its own warning. It is
    // neither a successful Save nor a reason to lose the foreground error.
    assert_eq!(fs::read(&dir)?, b"offline");
    fs::remove_file(&dir)?;
    fs::rename(&moved, &dir)?;
    let s = &mut rt.state;
    assert!(s.recovery.snapshot(&s.song.ctl)?);
    rt.update(|_, tx| tx.request_poll());
    let deadline = Instant::now() + Duration::from_secs(5);
    while rt.state.recovery.next_wake().is_some() {
        assert!(Instant::now() < deadline);
        rt.frame(0.16);
        thread::yield_now();
    }
    assert_eq!(rt.state.recovery.failure(), None);
    assert_eq!(rt.state.notice, save);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    assert_eq!(rt.state.song.ctl.document_revision(), revision);
    assert!(std::sync::Arc::ptr_eq(rt.state.song.ctl.project(), &edited));
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read(&target)?, wav);
    drop(rt);
    drop(ManuallyDrop::into_inner(root));
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
fn element_text(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.text)
        .unwrap_or_else(|| panic!("missing text element {key}"))
}

#[cfg(feature = "workspace-experimental")]
fn element_label(rt: &Runtime<Studio>, key: &str) -> String {
    rt.elements()
        .into_iter()
        .find(|e| !e.exiting && e.key.as_deref() == Some(key))
        .and_then(|e| e.label)
        .unwrap_or_else(|| panic!("missing label element {key}"))
}

#[cfg(feature = "workspace-experimental")]
fn decoded_levels(path: &std::path::Path) -> anyhow::Result<([f32; 2], [f64; 2], [u64; 2], u64)> {
    let audio = rizz_media::decode_file(path)?.buffer;
    let frames = audio.frames();
    let mut peak = [0_f32; 2];
    let mut energy = [0_f64; 2];
    let mut clipped = [0_u64; 2];
    for ch in 0..2 {
        for &sample in audio.channel(ch) {
            peak[ch] = peak[ch].max(sample.abs());
            let x = f64::from(sample);
            energy[ch] += x * x;
            clipped[ch] += u64::from(sample.abs() > 1.);
        }
    }
    let rms = energy.map(|sum| (sum / frames as f64).sqrt());
    Ok((peak, rms, clipped, frames as u64))
}

#[cfg(feature = "workspace-experimental")]
fn db_display(linear: f64) -> String {
    format!("{:+.1}", (20. * linear.log10()) as f32)
}

#[cfg(feature = "workspace-experimental")]
fn stereo_report_fixture() -> anyhow::Result<(Runtime<Studio>, usize, rizzdaw_cli::Staging)> {
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let project = crate::Controller::create(&folder.path().join("Report.rizz"))?;
    let source = folder.path().join("Stereo.wav");
    let mut writer = hound::WavWriter::create(
        &source,
        hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        },
    )?;
    for i in 0..6_000 {
        let left = match i % 4 {
            0 => 0.99_f32,
            1 => -0.8_f32,
            2 => 0.25_f32,
            _ => 0.1_f32,
        };
        let right = if i % 3 == 0 { -0.125_f32 } else { 0.0625_f32 };
        writer.write_sample(left)?;
        writer.write_sample(right)?;
    }
    writer.finalize()?;
    let mut song = crate::Score::load(&project, true)?;
    song.ctl.set_tempo(120.)?;
    let track = song.doc().tracks()[0].id();
    song.ctl.import_audio(&source, track, 0)?;
    song.ctl.set_volume(track, 6.)?;
    song.reindex();
    let track_index = song
        .doc()
        .tracks()
        .iter()
        .position(|t| t.id() == track)
        .unwrap();
    let mut studio = Studio::new(song);
    studio.switch(Page::Output);
    let mut rt = Runtime::new(
        studio,
        crate::view,
        (1600., 1080.),
        rune::Env::new(true, 1.),
    );
    rt.poll = Some(crate::poll);
    rt.frame(0.);
    Ok((rt, track_index, folder))
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn report_matches_decoded_stereo_wav_and_exposes_pre_clamp_separately() -> anyhow::Result<()> {
    let (mut rt, track_index, _fixture) = stereo_report_fixture()?;
    let parent = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    rt.click("deliver");
    rt.resolve_file_dialog(Some(parent.path().to_owned()))
        .unwrap();
    rt.frame(0.016);
    rt.click("confirm-export");
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);

    let set = rt.state.output.last.clone().expect("published delivery");
    let (report_key, stem_name, stem_measure, master_measure, pre_clamp) = {
        let tasks = rt
            .state
            .output
            .tasks
            .model
            .as_ref()
            .expect("export report model");
        let report_key = format!("{}-0", tasks.jobs[0].job_id);
        let stem = &rt
            .state
            .output
            .progress
            .completed_stems()
            .expect("stem levels")[0];
        (
            report_key,
            stem.name.clone(),
            stem.levels,
            rt.state
                .output
                .progress
                .completed_master_stereo()
                .expect("master stereo levels"),
            rt.state
                .output
                .progress
                .completed_master()
                .expect("pre-clamp master levels"),
        )
    };
    let (master_peak, master_rms, master_clipped, master_frames) =
        decoded_levels(&set.join("Master.wav"))?;
    let (stem_peak, stem_rms, stem_clipped, stem_frames) = decoded_levels(&set.join(&stem_name))?;
    assert_eq!((master_frames, stem_frames), (6_000, 6_000));
    assert_eq!(master_peak, master_measure.peak);
    assert_eq!(master_clipped, master_measure.clipped);
    for ch in 0..2 {
        assert!((master_rms[ch] - master_measure.rms[ch]).abs() < 1e-12);
    }
    assert_eq!(stem_peak, stem_measure.peak);
    assert_eq!(stem_clipped, stem_measure.clipped);
    for ch in 0..2 {
        assert!((stem_rms[ch] - stem_measure.rms[ch]).abs() < 1e-12);
    }
    assert!(
        stem_clipped[0] > 0 && stem_clipped[1] == 0,
        "{stem_clipped:?}"
    );
    assert_eq!(
        master_clipped,
        [0, 0],
        "engine output clamp reaches the delivered master"
    );
    assert!(
        pre_clamp.clipped > 0 && pre_clamp.peak > 1.,
        "{pre_clamp:?}"
    );

    let master_summary = element_text(&rt, "export-report-master");
    let expected_master = format!(
        "Master RMS L{} R{} dBFS · peak L{} R{} dBFS",
        db_display(master_rms[0]),
        db_display(master_rms[1]),
        db_display(f64::from(master_peak[0])),
        db_display(f64::from(master_peak[1])),
    );
    assert!(
        master_summary.contains(&expected_master),
        "{master_summary}"
    );
    assert!(
        master_summary.contains("after clamp: samples over 0 dBFS L0 R0"),
        "{master_summary}"
    );
    assert!(
        master_summary.contains(&format!(
            "{} clipped channel samples before output clamp",
            pre_clamp.clipped
        )),
        "{master_summary}"
    );
    let face_master = element_text(&rt, &format!("wui-exr-{report_key}-master"));
    let expected_face = format!(
        "master — peak L{} R{} dBFS",
        db_display(f64::from(master_peak[0])),
        db_display(f64::from(master_peak[1])),
    );
    assert!(face_master.contains(&expected_face), "{face_master}");

    let preclamp_row = element_text(&rt, "export-report-preclamp");
    assert!(
        preclamp_row.contains("pre-clamp sample peak"),
        "{preclamp_row}"
    );
    assert!(
        preclamp_row.contains(&format!("{:+.2} dBFS", 20. * pre_clamp.peak.log10())),
        "{preclamp_row}"
    );
    assert!(
        preclamp_row.contains(&format!("{} clipped channel samples", pre_clamp.clipped)),
        "{preclamp_row}"
    );

    let delivery = element_text(&rt, "export-report-delivery");
    assert!(delivery.contains("Mix + stems"), "{delivery}");
    assert!(delivery.contains("6000 frames @ 48000 Hz"), "{delivery}");
    assert!(delivery.contains("stereo 32-bit float"), "{delivery}");
    assert!(delivery.contains("before dither"), "{delivery}");

    let stem_summary = element_text(&rt, "export-report-stems");
    assert!(
        stem_summary.contains("1 stems · 0 silent · 1 over 0 dBFS before encoding"),
        "{stem_summary}"
    );
    let stem_text = element_text(&rt, &format!("wui-exr-{report_key}-stem-0-text"));
    let expected_stem = format!(
        "peak L{} R{} dBFS · RMS L{} R{} dBFS",
        db_display(f64::from(stem_peak[0])),
        db_display(f64::from(stem_peak[1])),
        db_display(stem_rms[0]),
        db_display(stem_rms[1]),
    );
    assert!(stem_text.contains(&expected_stem), "{stem_text}");
    assert!(
        !stem_text.contains("CLIPPED"),
        "float WAV preserves overs: {stem_text}"
    );
    let stem_row = format!("wui-exr-{report_key}-stem-0");
    let label = element_label(&rt, &stem_row);
    assert!(
        label.contains(&format!(
            "{stem_name} · samples over 0 dBFS L{} R{}",
            stem_clipped[0], stem_clipped[1]
        )),
        "{label}"
    );

    rt.click(&stem_row);
    rt.frame(0.016);
    assert!(rt.state.page == Page::Arrange);
    assert_eq!(rt.state.track, track_index);
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn pcm_report_keeps_pre_dither_measurements_separate_from_delivered_wav() -> anyhow::Result<()> {
    let (mut rt, _track_index, _fixture) = stereo_report_fixture()?;
    rt.click("depth-2");
    let parent = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    rt.click("deliver");
    rt.resolve_file_dialog(Some(parent.path().to_owned()))
        .unwrap();
    rt.frame(0.016);
    rt.click("confirm-export");
    rt.frame(0.016);
    finish(&mut rt);
    rt.frame(0.016);

    let set = rt.state.output.last.clone().expect("published delivery");
    let (report_key, stem_name, levels) = {
        let tasks = rt
            .state
            .output
            .tasks
            .model
            .as_ref()
            .expect("export report model");
        let stem = &rt
            .state
            .output
            .progress
            .completed_stems()
            .expect("stem levels")[0];
        (
            format!("{}-0", tasks.jobs[0].job_id),
            stem.name.clone(),
            stem.levels,
        )
    };
    let (decoded_peak, _decoded_rms, decoded_clipped, decoded_frames) =
        decoded_levels(&set.join(&stem_name))?;
    assert_eq!(decoded_frames, 6_000);
    assert_eq!(
        decoded_clipped,
        [0, 0],
        "PCM delivery clamps samples over full scale"
    );
    assert!(decoded_peak[0] <= 1.0);
    assert!(
        levels.peak[0] > 1.0 && levels.clipped[0] > 0 && levels.clipped[1] == 0,
        "pre-dither encoder input stays distinct: {levels:?}"
    );

    let stem_text = element_text(&rt, &format!("wui-exr-{report_key}-stem-0-text"));
    assert!(
        stem_text.contains(&format!(
            "peak L{} R{} dBFS",
            db_display(f64::from(levels.peak[0])),
            db_display(f64::from(levels.peak[1]))
        )),
        "{stem_text}"
    );
    assert!(stem_text.contains("CLIPPED"), "{stem_text}");
    assert!(element_text(&rt, "export-report-missing").contains("before dither"));
    let delivery = element_text(&rt, "export-report-delivery");
    assert!(delivery.contains("stereo 16-bit PCM"), "{delivery}");
    assert!(delivery.contains("before dither"), "{delivery}");
    Ok(())
}

#[cfg(feature = "workspace-experimental")]
#[test]
fn replaced_document_cannot_reuse_a_matching_revision_report() -> anyhow::Result<()> {
    use crate::workspace_ui::export_issues::{ExportReportAction, ExportReportHost};
    let mut rt = runtime()?;
    let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    rt.poll = Some(crate::poll);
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
    let (report_key, action, doc_revision) = {
        let tasks = rt
            .state
            .output
            .tasks
            .model
            .as_ref()
            .expect("export report model");
        let report = format!("{}-0", tasks.jobs[0].job_id);
        let revision = rt.state.song.ctl.document_revision();
        let action = ExportReportAction::NavigateToTrack {
            report: report.clone(),
            stem: "0".into(),
            track_index: 0,
            job: tasks.revision,
            revision,
        };
        (report, action, revision)
    };
    rt.update(|s, _| s.select_track(1));
    let source = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples/afterglow/Afterglow.rizz.json");
    let mut fresh = crate::Score::load(&source, true)?;
    fresh.ctl.set_loop(Some((240, 480)), true)?;
    assert_eq!(
        fresh.ctl.document_revision(),
        doc_revision,
        "colliding revision fixture"
    );
    rt.update(move |s, _| s.song = fresh);
    rt.frame(0.016);
    assert!(element_text(&rt, "export-report-status").starts_with("Stale report"));
    let row = format!("wui-exr-{report_key}-stem-0");
    assert!(rt.find(&row).is_some());
    // The stale row is visible for inspection but carries no navigation
    // handler; the retained intent is also refused at re-resolution.
    assert!(rt.state.page == Page::Output);
    assert_eq!(rt.state.track, 1);
    rt.state.export_report_intent(action);
    assert!(rt.state.page == Page::Output && rt.state.track == 1);
    Ok(())
}
