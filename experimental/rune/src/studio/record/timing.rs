//! Read-only WAV timing review on the Record page. Uses the existing engine
//! comparator on two chosen files; never opens an input, edits a project,
//! writes a WAV or applies a capture offset.
use super::{Palette, Studio};
use rizzdaw_rune::controller::timing::Report;
use rune::{El, FileDialogOptions, Tx, el};
use std::path::PathBuf;
use std::thread::{Builder, JoinHandle};
use std::time::Duration;

#[derive(Default)]
pub(super) struct State {
    files: [Option<PathBuf>; 2],
    worker: Option<JoinHandle<Result<Report, String>>>,
    report: Option<Result<Report, String>>,
}

fn choose(s: &mut Studio, tx: &mut Tx, slot: usize, title: &'static str) {
    if s.record.timing.worker.is_some() {
        s.notice = "Wait for the timing review to finish".into();
        return;
    }
    let options = FileDialogOptions {
        title: title.into(),
        ..Default::default()
    }
    .filter("WAV", &["wav"]);
    tx.open_file(options, move |s: &mut Studio, answer, tx| {
        match answer {
            Ok(Some(path)) => {
                s.record.timing.files[slot] = Some(path);
                s.record.timing.report = None;
                s.notice =
                    "Timing review file selected · no offset or existing take was changed".into();
            }
            Ok(None) => s.notice = "Timing review file selection cancelled".into(),
            Err(error) => s.notice = format!("Timing review chooser unavailable: {error}"),
        }
        tx.instant();
    });
}

pub(super) fn measure(s: &mut Studio) {
    let [Some(reference), Some(recorded)] = s.record.timing.files.clone() else {
        s.notice = "Choose a reference WAV and a recorded WAV before measuring".into();
        return;
    };
    if s.record.timing.worker.is_some() {
        return;
    }
    s.record.timing.report = None;
    match Builder::new()
        .name("rune-timing-review".into())
        .spawn(move || Report::measure(&reference, &recorded))
    {
        Ok(worker) => {
            s.record.timing.worker = Some(worker);
            s.notice = "Comparing WAVs for timing review…".into();
        }
        Err(error) => {
            let message = format!("Could not start timing review: {error}");
            s.notice = message.clone();
            s.record.timing.report = Some(Err(message));
        }
    }
}

pub(super) fn poll(s: &mut Studio, tx: &mut Tx) -> bool {
    if s.record.timing.worker.is_none() {
        return false;
    }
    if !s
        .record
        .timing
        .worker
        .as_ref()
        .is_some_and(|worker| worker.is_finished())
    {
        tx.wake_after(Duration::from_millis(75));
        return false;
    }
    let Some(worker) = s.record.timing.worker.take() else {
        return false;
    };
    let result = worker
        .join()
        .unwrap_or_else(|_| Err("Timing review worker failed".to_owned()));
    s.notice = match &result {
        Ok(_) => "Timing review complete - not applied".into(),
        Err(error) => format!("Timing review failed: {error}"),
    };
    s.record.timing.report = Some(result);
    true
}

pub(super) fn section(s: &Studio, p: &Palette, u: f32, w: f32) -> El {
    let state = &s.record.timing;
    let name = |slot: usize| {
        state.files[slot]
            .as_ref()
            .and_then(|path| path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| "none chosen".into())
    };
    let text_width = (w - 56. * u).max(1.);
    // Stack controls below 600pt so buttons and filenames stay inside the
    // Record panel's supported minimum width (456pt).
    let stacked = w < 600. * u;
    let choose_w = if stacked { 220. } else { 176. };
    let (recorded_x, recorded_y, measure_x, measure_y, measure_w) = if stacked {
        (28. * u, 628. * u, 28. * u, 664. * u, 220.)
    } else {
        (212. * u, 592. * u, 396. * u, 592. * u, 140.)
    };
    let (ref_name_y, rec_name_y, rec_name_x, rec_name_w) = if stacked {
        (704. * u, 728. * u, 28. * u, text_width)
    } else {
        (628. * u, 628. * u, 300. * u, 264. * u)
    };
    let (status_y, detail_y, note_y) = if stacked {
        (760. * u, 786. * u, 810. * u)
    } else {
        (660. * u, 686. * u, 710. * u)
    };
    let mut root = el()
        .child(
            p.label("Timing review", 16., 700., p.accent)
                .key("timing-title")
                .absolute(28. * u, 536. * u),
        )
        .child(
            p.label(
                "Read-only WAV comparison · first 2 seconds · no input capture or clock sync",
                12.,
                550.,
                p.dim,
            )
            .key("timing-subtitle")
            .absolute(28. * u, 562. * u),
        )
        .child(
            p.control(
                "timing-reference",
                "Choose reference WAV",
                choose_w,
                false,
                |_| {},
            )
            .on_press(|s: &mut Studio, tx: &mut Tx| choose(s, tx, 0, "Choose reference WAV"))
            .absolute(28. * u, 592. * u),
        )
        .child(
            p.control(
                "timing-recorded",
                "Choose recorded WAV",
                choose_w,
                false,
                |_| {},
            )
            .on_press(|s: &mut Studio, tx: &mut Tx| choose(s, tx, 1, "Choose recorded WAV"))
            .absolute(recorded_x, recorded_y),
        )
        .child(
            p.control("timing-measure", "Measure delay", measure_w, false, |_| {})
                .on_press(|s: &mut Studio, _tx: &mut Tx| measure(s))
                .absolute(measure_x, measure_y),
        )
        .child(
            p.label(format!("Reference: {}", name(0)), 12., 550., p.dim)
                .key("timing-reference-name")
                .w(if stacked { text_width } else { 264. * u })
                .truncate_middle()
                .absolute(28. * u, ref_name_y),
        )
        .child(
            p.label(format!("Recorded: {}", name(1)), 12., 550., p.dim)
                .key("timing-recorded-name")
                .w(rec_name_w)
                .truncate_middle()
                .absolute(rec_name_x, rec_name_y),
        );
    if state.worker.is_some() {
        root = root.child(
            p.label("Comparing WAVs…", 13., 650., p.accent)
                .key("timing-worker")
                .absolute(28. * u, status_y),
        );
    } else if let Some(result) = &state.report {
        match result {
            Ok(report) => {
                root = root
                    .child(
                        p.label(report.summary(), 14., 650., p.accent)
                            .key("timing-status")
                            .w(text_width)
                            .wrap()
                            .absolute(28. * u, status_y),
                    )
                    .child(
                        p.label(report.detail(), 12., 550., p.ink)
                            .key("timing-detail")
                            .w(text_width)
                            .wrap()
                            .absolute(28. * u, detail_y),
                    )
                    .child(
                        p.label(
                            "Not applied · review only. Existing takes, offsets and WAV files stay unchanged; applying a future-take offset needs separate authorization.",
                            12.,
                            550.,
                            p.dim,
                        )
                        .key("timing-apply-note")
                        .w(text_width)
                        .wrap()
                        .max_lines(2)
                        .absolute(28. * u, note_y),
                    );
            }
            Err(error) => {
                root = root.child(
                    p.label(
                        format!("Timing review failed: {error}"),
                        13.,
                        600.,
                        p.accent,
                    )
                    .key("timing-error")
                    .w(text_width)
                    .wrap()
                    .max_lines(2)
                    .absolute(28. * u, status_y),
                );
            }
        }
    } else {
        root = root.child(
            p.label(
                "Choose a reference WAV and the recorded WAV of the same sharp sound at Offset 0. Nothing is applied.",
                12.,
                550.,
                p.dim,
            )
            .key("timing-idle")
            .w(text_width)
            .wrap()
            .max_lines(2)
            .absolute(28. * u, status_y),
        );
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Controller, Score};
    use rune::{Env, Runtime};
    use std::fs;
    use std::path::Path;
    use std::time::{Duration, Instant};

    fn wav(path: &Path, hit: usize, amplitude: f32) {
        let mut file = hound::WavWriter::create(
            path,
            hound::WavSpec {
                sample_rate: 48_000,
                channels: 1,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for i in 0..8_192 {
            file.write_sample(if i == hit { amplitude } else { 0. })
                .unwrap();
        }
        file.finalize().unwrap();
    }

    #[test]
    fn mounted_record_page_reviews_known_lag_and_polarity_without_side_effects()
    -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Take.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(crate::Page::Record);
        let reference = dir.path().join("reference.wav");
        let recorded = dir.path().join("recorded.wav");
        wav(&reference, 1_000, 0.25);
        wav(&recorded, 1_600, -0.25);
        let before = (fs::read(&reference)?, fs::read(&recorded)?);
        let doc = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(s, crate::view, (1440., 1400.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);

        rt.click("timing-reference");
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(Some(reference.clone())).unwrap();
        rt.frame(0.016);
        rt.click("timing-recorded");
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(Some(recorded.clone())).unwrap();
        rt.frame(0.016);
        assert_eq!(
            rt.state.record.timing.files,
            [Some(reference.clone()), Some(recorded.clone())]
        );

        rt.click("timing-measure");
        rt.frame(0.016);
        let start = Instant::now();
        while rt.state.record.timing.report.is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timing review did not finish: {}",
                rt.state.notice
            );
            std::thread::sleep(Duration::from_millis(5));
            rt.frame(0.016);
        }
        let report = rt
            .state
            .record
            .timing
            .report
            .as_ref()
            .unwrap()
            .as_ref()
            .unwrap();
        assert_eq!(report.alignment.lag_frames, 600);
        assert_eq!(report.alignment.lag_ms(), 12.5);
        assert_eq!(report.alignment.correction_ms(), -12.5);
        assert_eq!(report.proposed_offset_ms(), -13);
        assert!(report.alignment.inverted);

        let elements = rt.elements();
        let text = |key: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .and_then(|e| e.text.as_deref())
        };
        assert_eq!(
            text("timing-status"),
            Some("Recording is 12.50 ms late · 100% match · inverted polarity")
        );
        assert!(
            text("timing-detail").is_some_and(|line| line.contains("+600 frames at 48000 Hz")
                && line.contains("-13 ms (not applied)"))
        );
        assert!(text("timing-apply-note").is_some_and(|line| line.contains("Not applied")));
        assert!(rt.find("timing-apply").is_none());
        assert_eq!(
            rt.state.notice, "Timing review complete - not applied",
            "footer notice leaves the comparing state"
        );
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.undo_stack().is_dirty());
        assert_eq!(before, (fs::read(&reference)?, fs::read(&recorded)?));

        // Choosing a new file after a completed review clears the stale report.
        let replacement = dir.path().join("replacement.wav");
        wav(&replacement, 1_000, 0.25);
        rt.click("timing-reference");
        assert!(rt.file_dialog().is_some());
        rt.resolve_file_dialog(Some(replacement.clone())).unwrap();
        rt.frame(0.016);
        assert!(rt.state.record.timing.report.is_none());
        assert!(rt.find("timing-status").is_none());
        assert!(rt.find("timing-idle").is_some());
        assert!(rt.state.notice.contains("selected"));
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        Ok(())
    }

    #[test]
    fn compact_timing_controls_and_names_stay_inside_panel_bounds() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Take.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(crate::Page::Record);
        let reference = dir.path().join("reference.wav");
        let recorded = dir.path().join("recorded.wav");
        wav(&reference, 1_000, 0.25);
        wav(&recorded, 1_600, -0.25);
        s.record.timing.files = [Some(reference), Some(recorded)];
        let (width, height) = (456., 1400.);
        let mut rt = Runtime::new(s, crate::view, (width, height), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.click("timing-measure");
        rt.frame(0.016);
        let start = Instant::now();
        while rt.state.record.timing.report.is_none() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timing review did not finish: {}",
                rt.state.notice
            );
            std::thread::sleep(Duration::from_millis(5));
            rt.frame(0.016);
        }
        let elements = rt.elements();
        for key in [
            "timing-reference",
            "timing-recorded",
            "timing-measure",
            "timing-reference-name",
            "timing-recorded-name",
            "timing-status",
            "timing-detail",
            "timing-apply-note",
        ] {
            let element = elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .unwrap_or_else(|| panic!("missing timing element {key}"));
            let [x, y, w, h] = element.rect;
            assert!(
                x >= -0.5 && x + w <= width + 0.5 && y >= -0.5 && y + h <= height + 0.5,
                "{key} rect {x},{y},{w},{h} escapes {width}x{height}"
            );
        }
        // The stacked controls do not overlap each other or the labels.
        let rect = |key: &str| {
            elements
                .iter()
                .find(|e| !e.exiting && e.key.as_deref() == Some(key))
                .map(|e| e.rect)
                .expect("timing rect")
        };
        let reference = rect("timing-reference");
        let recorded = rect("timing-recorded");
        let measure = rect("timing-measure");
        assert!(
            reference[1] + reference[3] <= recorded[1] && recorded[1] + recorded[3] <= measure[1],
            "compact timing controls stack without overlap: {reference:?} {recorded:?} {measure:?}"
        );
        Ok(())
    }

    #[test]
    fn mounted_mismatched_rate_shows_error_without_side_effects() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Take.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.layout = Default::default();
        s.paths.local = dir.path().join("profile");
        s.switch(crate::Page::Record);
        let reference = dir.path().join("reference.wav");
        let recorded = dir.path().join("recorded-44k.wav");
        wav(&reference, 1_000, 0.3);
        let mut file = hound::WavWriter::create(
            &recorded,
            hound::WavSpec {
                sample_rate: 44_100,
                channels: 1,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for i in 0..8_192 {
            file.write_sample(if i == 1_000 { -0.3 } else { 0. })
                .unwrap();
        }
        file.finalize().unwrap();
        s.record.timing.files = [Some(reference.clone()), Some(recorded.clone())];
        let before = (fs::read(&reference)?, fs::read(&recorded)?);
        let doc = s.song.doc().clone();
        let revision = s.song.ctl.document_revision();
        let mut rt = Runtime::new(s, crate::view, (1440., 1400.), Env::new(true, 1.));
        rt.poll = Some(crate::poll);
        rt.frame(0.016);
        rt.click("timing-measure");
        rt.frame(0.016);
        let start = Instant::now();
        while rt.state.record.timing.worker.is_some() {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "timing review did not finish: {}",
                rt.state.notice
            );
            std::thread::sleep(Duration::from_millis(5));
            rt.frame(0.016);
        }
        let elements = rt.elements();
        let error = elements
            .iter()
            .find(|e| !e.exiting && e.key.as_deref() == Some("timing-error"))
            .and_then(|e| e.text.as_deref())
            .expect("mounted timing error");
        assert!(error.contains("sample rates differ"), "{error}");
        assert!(rt.find("timing-status").is_none());
        assert!(rt.find("timing-apply").is_none());
        assert!(
            rt.state.notice.starts_with("Timing review failed:")
                && rt.state.notice.contains("sample rates differ"),
            "{}",
            rt.state.notice
        );
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert!(std::sync::Arc::ptr_eq(&doc, rt.state.song.doc()));
        assert!(!rt.state.song.ctl.undo_stack().is_dirty());
        assert_eq!(before, (fs::read(&reference)?, fs::read(&recorded)?));
        Ok(())
    }

    #[test]
    fn missing_file_and_mismatched_rate_are_refused_without_a_report() -> anyhow::Result<()> {
        let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = Controller::create(&dir.path().join("Take.rizz"))?;
        let mut s = Studio::new(Score::load(&project, true)?);
        s.switch(crate::Page::Record);
        measure(&mut s);
        assert!(s.record.timing.report.is_none());
        assert!(s.notice.contains("Choose a reference WAV"));

        let reference = dir.path().join("reference.wav");
        let recorded = dir.path().join("recorded-44k.wav");
        wav(&reference, 1_000, 0.3);
        let mut file = hound::WavWriter::create(
            &recorded,
            hound::WavSpec {
                sample_rate: 44_100,
                channels: 1,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )
        .unwrap();
        for i in 0..8_192 {
            file.write_sample(if i == 1_000 { -0.3 } else { 0. })
                .unwrap();
        }
        file.finalize().unwrap();
        let before = (fs::read(&reference)?, fs::read(&recorded)?);
        let report = Report::measure(&reference, &recorded).unwrap_err();
        assert!(report.contains("sample rates differ"), "{report}");
        assert_eq!(before, (fs::read(&reference)?, fs::read(&recorded)?));
        Ok(())
    }
}
