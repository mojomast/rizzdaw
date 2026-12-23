//! S1 characterization of blocking and background Studio saves.
use super::{Controller, Folder, Result, SaveFlight, SaveTarget};
use crate::controller::project;
use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

fn siblings(dir: &Folder, prefix: &str) -> Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(&dir.0)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with(prefix) {
            paths.push(entry.path());
        }
    }
    Ok(paths)
}

#[test]
fn blocked_commit_leaves_two_recoverable_generations() -> Result<()> {
    let dir = Folder::new()?;
    let path = Controller::create(&dir.0.join("song.rizz"))?;
    let original = fs::read(&path)?;
    let mut ctl = Controller::open_preserving(&path, true)?;
    let before = ctl.project().clone();
    let mut target = SaveTarget::adopt(&ctl)?;
    ctl.set_tempo(147.)?;
    let pending = ctl.project().clone();
    let digest = rizz_persist::paths::hash_file(&path)?;
    let writer = rizz_persist::save::try_guard_replacement(&path, &digest)?;
    assert!(target.save(&mut ctl).is_err());
    drop(writer);
    assert_eq!(fs::read(&path)?, original);
    assert!(ctl.undo_stack().is_dirty());
    let backups = siblings(&dir, "Rune Backup ")?;
    let stages = siblings(&dir, ".rune-save-")?;
    assert_eq!((backups.len(), stages.len()), (1, 1));
    assert_eq!(fs::read(&backups[0])?, original);
    for (file, doc) in [(&backups[0], &before), (&stages[0], &pending)] {
        let recovered = Controller::open_preserving(file, true)?;
        assert_eq!(recovered.project(), doc);
        assert!(SaveTarget::adopt(&recovered).is_err());
    }
    ctl.set_tempo(151.)?;
    target.save(&mut ctl)?;
    assert!(!ctl.undo_stack().is_dirty());
    assert_eq!(Controller::open(&path, true)?.project(), ctl.project());
    let retried = siblings(&dir, "Rune Backup ")?;
    #[cfg(unix)]
    assert_eq!(retried, backups, "retry must reuse the verified generation");
    #[cfg(windows)]
    assert_eq!(retried.len(), 2);
    assert_eq!(fs::read(&backups[0])?, original);
    assert_eq!(Controller::open(&stages[0], true)?.project(), &pending);
    let prior = fs::read(&path)?;
    ctl.set_tempo(155.)?;
    target.save(&mut ctl)?;
    let latest = siblings(&dir, "Rune Backup ")?;
    assert_eq!(latest.len(), retried.len() + 1);
    let added = latest.iter().find(|file| !retried.contains(file)).unwrap();
    assert_eq!(fs::read(added)?, prior);
    assert_eq!(fs::read(&backups[0])?, original);
    assert_eq!(Controller::open(&stages[0], true)?.project(), &pending);
    Ok(())
}

#[test]
fn intervening_edit_requires_snapshot_specific_completion() -> Result<()> {
    let dir = Folder::new()?;
    let path = Controller::create(&dir.0.join("song.rizz"))?;
    let mut ctl = Controller::open_preserving(&path, true)?;
    ctl.set_tempo(147.)?;
    let history = ctl.project().clone();
    let captured = ctl.captured_project()?;
    let staged = ctl.publish_snapshot(&dir.0.join("snapshot.rizz"), &captured)?;
    ctl.set_tempo(151.)?;
    assert_eq!(Controller::open(&staged, true)?.project(), &captured);
    // Model delayed acknowledgment only. Today's save holds &mut Controller
    // throughout; a future worker must return the original history identity.
    ctl.history.inner.mark_saved_snapshot(&history);
    assert_eq!(ctl.project().tempo().get(), 151.);
    assert!(ctl.undo_stack().is_dirty());
    assert!(ctl.undo()? && !ctl.undo_stack().is_dirty());
    assert!(ctl.redo()? && ctl.undo_stack().is_dirty());
    Ok(())
}

#[test]
#[ignore = "100 guarded replacements plus strict media reopen of every backup"]
fn repeated_growth() -> Result<()> {
    let dir = Folder::new()?;
    let seed = Controller::create(&dir.0.join("seed.rizz"))?;
    let mut ctl = Controller::open_preserving(&seed, true)?;
    let wav = dir.0.join("tone.wav");
    let mut out = hound::WavWriter::create(
        &wav,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for i in 0..4800 {
        out.write_sample(if i % 100 < 50 { 1000i16 } else { -1000 })?;
    }
    out.finalize()?;
    ctl.import_audio(&wav, ctl.project().tracks()[0].id(), 0)?;
    ctl.save_as(&dir.0.join("song.rizz"))?;
    let mut target = SaveTarget::adopt(&ctl)?;
    let mut expected = Vec::new();
    let mut total = 0;
    for n in 1..=100 {
        let prior = fs::read(ctl.source())?;
        total += prior.len();
        expected.push(prior);
        // Keep fixed-length audio valid and make each backup distinguishable.
        ctl.rename_track(ctl.project().tracks()[0].id(), &format!("Take {n}"))?;
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        if matches!(n, 1 | 10 | 100) {
            let files = siblings(&dir, "Rune Backup ")?;
            let mut bytes = 0;
            for file in &files {
                bytes += fs::metadata(file)?.len();
            }
            eprintln!("changed={n} backups={} bytes={bytes}", files.len());
            assert_eq!((files.len(), bytes), (n as usize, total as u64));
        }
    }
    target.save(&mut ctl)?; // clean save
    let mut actual = Vec::new();
    for file in siblings(&dir, "Rune Backup ")? {
        actual.push(fs::read(&file)?);
        let recovered = Controller::open(&file, true)?;
        assert_eq!(recovered.project().media().len(), 1);
        assert!(SaveTarget::adopt(&recovered).is_err());
    }
    expected.sort_unstable();
    actual.sort_unstable();
    assert!(
        actual == expected,
        "backup multiset differs from prior bytes"
    );
    Ok(())
}

fn latency_cases(run: impl Fn(&str, &Path, &rizz_persist::Extensions) -> Result<()>) -> Result<()> {
    for (case, tracks, bytes) in [
        ("small", 1, 0),
        ("typical", 24, 1 << 20),
        ("large", 96, 32 << 20),
    ] {
        let dir = Folder::new()?;
        let seed = Controller::create(&dir.0.join("seed.rizz"))?;
        let loaded = project::load(&seed)?;
        let mut doc = (*loaded.document).clone();
        for i in 1..tracks {
            doc = doc.with_track(std::sync::Arc::new(rizz_core::Track::new(
                rizz_core::TrackId::new(),
                format!("Track {i}"),
                rizz_core::document::Rgb::new(94, 206, 202),
            )));
        }
        let mut extensions = loaded.extensions;
        if bytes > 0 {
            // Deterministic opaque state, not zero padding that compresses away.
            let mut payload = vec![0; bytes];
            blake3::Hasher::new().finalize_xof().fill(&mut payload);
            for b in &mut payload {
                *b = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/"
                    [usize::from(*b & 63)];
            }
            extensions
                .extensions
                .insert("probe".into(), String::from_utf8(payload)?.into());
        }
        let path = project::publish(&seed, &dir.0.join("song.rizz"), &doc, &extensions)?;
        eprintln!(
            "case={case} tracks={tracks} payload={bytes} path={}",
            path.display()
        );
        run(case, &path, &extensions)?;
        assert_eq!(siblings(&dir, "Rune Backup ")?.len(), 7);
    }
    Ok(())
}

#[test]
#[ignore = "disk timing: run serially on each target volume"]
fn guarded_latency() -> Result<()> {
    latency_cases(|case, path, extensions| {
        let mut ctl = Controller::open_preserving(path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        for sample in 1..=7 {
            ctl.set_tempo(135. + f64::from(sample))?;
            let start = Instant::now();
            target.save(&mut ctl)?;
            let elapsed = start.elapsed();
            assert!(!ctl.undo_stack().is_dirty());
            eprintln!(
                "case={case} sample={sample} file_bytes={} save_us={}",
                fs::metadata(path)?.len(),
                elapsed.as_micros()
            );
        }
        let reopened = project::load(path)?;
        assert_eq!(&reopened.document, ctl.project());
        assert_eq!(reopened.extensions.extensions, extensions.extensions);
        Ok(())
    })
}

#[test]
#[ignore = "disk timing: compare serially with guarded_latency on the same volume"]
fn save_flight_latency() -> Result<()> {
    latency_cases(|case, path, extensions| {
        let mut ctl = Controller::open_preserving(path, true)?;
        let mut slot = Some(SaveTarget::adopt(&ctl)?);
        for sample in 1..=7 {
            ctl.set_tempo(135. + f64::from(sample))?;
            let captured = ctl.project().clone();
            let start = Instant::now();
            let mut flight = SaveFlight::start(&mut slot, &mut ctl)?;
            let dispatched = Instant::now();
            ctl.set_tempo(155. + f64::from(sample))?;
            let edited = ctl.project().clone();

            // The public API acknowledges inside the terminal poll. Worker
            // wall time is observed from start's return through that poll,
            // including the intervening edit and polling cadence.
            let mut max_poll = Duration::ZERO;
            let (worker, ack) = loop {
                let before = Instant::now();
                let reply = flight.poll(&mut ctl);
                let after = Instant::now();
                let cost = after - before;
                max_poll = max_poll.max(cost);
                if let Some(result) = reply {
                    slot = Some(result?);
                    break (after - dispatched, cost);
                }
                std::thread::sleep(Duration::from_millis(1));
            };

            let reopened = project::load(path)?;
            assert_eq!(reopened.document, captured);
            assert_eq!(reopened.extensions.extensions, extensions.extensions);
            assert_eq!(ctl.project(), &edited);
            assert!(ctl.undo_stack().is_dirty());
            assert!(ctl.undo()? && !ctl.undo_stack().is_dirty());
            assert_eq!(ctl.project(), &captured);
            assert!(ctl.redo()? && ctl.undo_stack().is_dirty());
            assert_eq!(ctl.project(), &edited);
            eprintln!(
                "case={case} sample={sample} file_bytes={} ui_capture_us={} worker_observed_us={} max_poll_ns={} ack_poll_ns={}",
                fs::metadata(path)?.len(),
                (dispatched - start).as_micros(),
                worker.as_micros(),
                max_poll.as_nanos(),
                ack.as_nanos(),
            );
        }
        Ok(())
    })
}
