use super::*;
use crate::{Controller, Score};
use rizzdaw_rune::controller::recovery::Recovery;
use rune::{Env, Runtime};
use std::fs;

#[test]
fn recovery_review_changed_folder_copy_uses_opaque_ids_and_no_row_actions() -> Result<()> {
    crate::welcome::tests::isolated_case(
        "welcome::review::tests::recovery_review_changed_folder_copy_uses_opaque_ids_and_no_row_actions",
        changed_folder_copy,
    )
}

fn changed_folder_copy(root: &std::path::Path) -> Result<()> {
    let song = root.join("Mix.rizz");
    ensure!(
        !crate::recents::is_internal_path(&song),
        "transient fixture would be excluded from Recents"
    );
    let audio = root.join("Take.wav");
    fs::write(
        &audio,
        include_bytes!("../../../../../../examples/afterglow/break.wav"),
    )?;
    let seed = Controller::create(&root.join("Seed.rizz"))?;
    {
        let mut ctl = Controller::open(&seed, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(&audio, track, 0)?;
        ctl.save_as(&song)?;
    }
    {
        let mut ctl = Controller::open(&song, true)?;
        ctl.set_tempo(167.)?;
        let mut recovery = Recovery::default();
        assert!(recovery.snapshot(&ctl)?);
        let until = Instant::now() + Duration::from_secs(10);
        while recovery.next_wake().is_some() {
            recovery.tick_result(&ctl)?;
            ensure!(Instant::now() < until, "checkpoint did not finish");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    fs::write(&audio, b"different contents")?;
    // A newer torn generation must not strand the last good edit at Review.
    let good = super::super::recent_offers(std::slice::from_ref(&song))
        .pop()
        .context("missing checkpoint")?;
    let (id, stamp) = guard::generation(&song, &good.checkpoint).unwrap();
    let preserved = fs::read(&good.checkpoint)?;
    let sibling = |time: u128| {
        root.join(format!(
            "Mix.rizz.rune_{id}_{time}_{}.rizz",
            ProjectId::new()
        ))
    };
    let torn = sibling(stamp + 1);
    fs::write(&torn, b"torn")?;
    let torn_mtime = fs::metadata(&torn)?.modified()?;
    let mut studio = Studio::new(Score::load(&seed, true)?);
    studio.paths.local = root.join("profile");
    studio.layout = Default::default();
    studio.layout.recents.record(&song);
    studio.welcome = Some(super::super::State::default());
    let mut rt = Runtime::new(studio, crate::view, (640., 400.), Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    for key in ["welcome-review-0", "review-checkpoint"] {
        let until = Instant::now() + Duration::from_secs(10);
        loop {
            rt.frame(0.016);
            if rt.find(key).is_some() && rt.state.welcome.as_ref().unwrap().idle() {
                break;
            }
            ensure!(Instant::now() < until, "{key} did not mount");
            std::thread::sleep(Duration::from_millis(5));
        }
        if key == "welcome-review-0" {
            rt.click(key);
        }
    }
    let welcome = rt.state.welcome.as_ref().unwrap();
    let pin = welcome.pins[0].as_ref().unwrap();
    let elements = rt.elements();
    let text = |suffix: &str| {
        elements
            .iter()
            .find(|e| {
                !e.exiting
                    && e.key
                        .as_deref()
                        .is_some_and(|key| key.starts_with("wui-rec-") && key.ends_with(suffix))
            })
            .and_then(|e| e.text.as_deref())
    };
    let ids = text("-gens").context("missing recovery guidance")?;
    assert!(ids.contains("Save As"));
    let times = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("review-times"))
        .unwrap();
    let modified = times.text.as_deref().unwrap();
    assert!(
        modified.contains("Original:")
            && modified.contains("Checkpoint:")
            && modified.matches("UTC").count() == 2
    );
    assert!(elements.iter().any(|e| {
        e.key.as_deref() == Some("review-source")
            && e.text
                .as_deref()
                .is_some_and(|s| s.contains("Mix.rizz") && s.contains("Title: Seed"))
    }));
    for hash in &pin.hashes {
        let hex = hash.to_hex();
        assert!(!ids.contains(&hex[..8]) && !modified.contains(&hex[..8]));
        assert!(times.help.as_deref().unwrap().contains(&hex[..8]));
    }
    assert!(ids.contains("unsaved time unknown"));
    assert!(!ids.contains("newer") && !ids.contains("matches") && !ids.contains("lose saved"));
    assert!(text("-title").unwrap().contains("changed file"));
    assert!(text("-meta").unwrap().contains("content hash"));
    assert!(!text("-meta").unwrap().contains("external"));
    assert!(text("-portsummary").is_none());
    assert!(!elements.iter().any(|e| e.key.as_deref().is_some_and(|k| {
        k.starts_with("wui-rec-") && (k.ends_with("-locate") || k.ends_with("-open-copy"))
    })));
    assert_eq!(rt.state.song.ctl.source(), seed);
    assert_eq!(fs::read(audio)?, b"different contents");
    let offer = &welcome.offers()[0];
    assert_eq!(offer.checkpoint, good.checkpoint);
    assert_eq!(offer.rejected().len(), 1);
    let active = Arc::new(());
    let alive = Arc::downgrade(&active);
    pin.checked(offer, &alive)?;
    assert_eq!(fs::read(&torn)?, b"torn");
    // Same length and mtime are insufficient, even for still-invalid bytes.
    for bytes in [b"oops", b"torn"] {
        fs::write(&torn, bytes)?;
        fs::OpenOptions::new()
            .write(true)
            .open(&torn)?
            .set_modified(torn_mtime)?;
        assert_eq!(pin.checked(offer, &alive).is_ok(), bytes == b"torn");
    }
    fs::write(sibling(stamp + 2), b"torn")?;
    assert!(pin.checked(offer, &alive).is_err());
    assert_eq!(fs::read(&offer.checkpoint)?, preserved);
    Ok(())
}
