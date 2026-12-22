use super::{State, Studio, Transition, tests::isolated_case};
use crate::{Controller, Score};
use anyhow::{Result, ensure};
use rune::{Env, Key, KeyEvent, Runtime};
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn settle(rt: &mut Runtime<Studio>) -> Result<()> {
    let until = Instant::now() + Duration::from_secs(15);
    loop {
        rt.frame(0.016);
        if rt.state.welcome.as_ref().is_none_or(State::idle) {
            rt.frame(0.016);
            return Ok(());
        }
        ensure!(Instant::now() < until, "Welcome never settled");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn key(rt: &mut Runtime<Studio>, key: Key) -> Result<()> {
    let event = KeyEvent::from(key);
    rt.key(event.clone());
    rt.key_up(event);
    settle(rt)
}

#[test]
fn local_studies_only_offer_independent_working_copies() -> Result<()> {
    isolated_case(
        "welcome::example_tests::local_studies_only_offer_independent_working_copies",
        working_copy,
    )
}

fn working_copy(root: &Path) -> Result<()> {
    let seed = Controller::create(&root.join("Backdrop.rizz"))?;
    let mut s = Studio::new(Score::load(&seed, true)?);
    s.layout = Default::default();
    s.welcome = Some(State::default());
    s.song.ctl.set_tempo(131.)?;
    let mut rt = Runtime::new(s, crate::view, (1024., 640.), Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    settle(&mut rt)?;
    rt.click("welcome-examples");
    settle(&mut rt)?;
    for file in [
        "Tidemarks.rizz",
        "Northbound Static.rizz",
        "Low Lantern.rizz",
        "fw289-low-end-duet.rizz",
        "Gravity.rizz.json",
        "Silt Radio - Full Mix.rizz.json",
    ] {
        assert!(
            rt.elements().iter().any(|e| {
                e.label
                    .as_deref()
                    .is_some_and(|text| text.contains(file) && text.contains("local"))
            }),
            "No local study guidance for {file}"
        );
    }
    key(&mut rt, Key::Escape)?;
    assert_eq!(rt.presented_focus_key(), Some("welcome-examples"));
    key(&mut rt, Key::Enter)?;
    assert_eq!(rt.presented_focus_key(), Some("study-tidemarks"));
    key(&mut rt, Key::Text(" ".into()))?;
    assert_eq!(rt.presented_focus_key(), Some("study-source"));

    // Tiny stand-in for an offline build, with a real backing and the blank
    // JSON's tempting filename. Neither input may ever become the live target.
    let source = root.join("Reference");
    fs::create_dir(&source)?;
    let blank = source.join("Tidemarks.rizz.json");
    fs::write(&blank, b"not the song")?;
    let song = source.join("Tidemarks.rizz");
    let wav = source.join("Take.wav");
    let audio = include_bytes!("../../../../../examples/afterglow/break.wav");
    fs::write(&wav, audio)?;
    {
        // The active backdrop is outside Reference. Author the offline
        // study beside its WAV so Save As remains sibling-only and the
        // relative media link resolves within the reference folder.
        let fixture = Controller::create(&source.join("Seed.rizz"))?;
        let mut ctl = Controller::open(&fixture, true)?;
        ctl.set_tempo(96.)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(&wav, track, 0)?;
        ctl.save_as(&song)?;
    }
    let original = fs::read(&song)?;
    fs::remove_file(&wav)?;
    key(&mut rt, Key::Text(source.to_str().unwrap().into()))?;
    rt.click("study-destination");
    key(&mut rt, Key::Text(root.to_str().unwrap().into()))?;
    let copy = root.join("Tidemarks Collected/Tidemarks.rizz");
    rt.click("study-collect");
    settle(&mut rt)?;
    assert!(rt.find("study-error").is_some());
    assert!(rt.find("study-open").is_none() && !copy.exists());
    assert!(rt.state.prompt.is_none());
    fs::write(&wav, audio)?;
    rt.click("study-collect");
    settle(&mut rt)?;
    assert!(copy.is_file());
    assert_eq!(rt.state.song.ctl.source(), seed);
    assert!(rt.state.prompt.is_none());
    assert!(rt.elements().iter().any(|e| {
        e.key.as_deref() == Some("study-open")
            && e.label
                .as_deref()
                .is_some_and(|l| l.contains(copy.to_str().unwrap()))
    }));
    rt.click("study-open");
    settle(&mut rt)?;
    assert!(matches!(&rt.state.prompt, Some(Transition::Reviewed(p, _)) if p == &copy));
    rt.click("cancel-discard");
    settle(&mut rt)?;
    assert_eq!(rt.state.song.ctl.source(), seed);
    assert!(rt.state.song.ctl.undo_stack().is_dirty());
    assert_eq!(fs::read(&song)?, original);
    assert_eq!(fs::read(&wav)?, audio.as_slice());
    fs::rename(&source, root.join("Hidden"))?;
    rt.click("study-open");
    settle(&mut rt)?;
    rt.click("discard");
    settle(&mut rt)?;
    assert_eq!(rt.state.song.ctl.source(), copy);
    assert_eq!(rt.state.song.ctl.project().tempo().get(), 96.);
    assert!(rt.state.target.is_some());
    Ok(())
}

#[test]
fn gravity_receipt_survives_back_and_refuses_a_replacement() -> Result<()> {
    isolated_case(
        "welcome::example_tests::gravity_receipt_survives_back_and_refuses_a_replacement",
        |root| {
            let seed = Controller::create(&root.join("Backdrop.rizz"))?;
            let mut s = Studio::new(Score::load(&seed, true)?);
            s.layout = Default::default();
            s.welcome = Some(State::default());
            s.song.ctl.set_tempo(131.)?;
            let mut rt = Runtime::new(s, crate::view, (1024., 640.), Env::new(true, 1.));
            rt.poll = Some(crate::poll);
            settle(&mut rt)?;
            for button in ["welcome-examples", "study-gravity"] {
                rt.click(button);
                settle(&mut rt)?;
            }
            rt.click("study-destination");
            key(&mut rt, Key::Text(root.to_str().unwrap().into()))?;
            rt.click("study-collect");
            settle(&mut rt)?;
            let copy = root.join("Gravity Collected/Gravity.rizz");
            let generation = blake3::hash(&fs::read(&copy)?);
            assert!(rt.find("study-open").is_some());
            for button in ["study-back", "study-lantern"] {
                rt.click(button);
                settle(&mut rt)?;
            }
            assert!(rt.find("study-open").is_none());
            for button in [
                "study-back",
                "study-back",
                "welcome-examples",
                "study-gravity",
            ] {
                rt.click(button);
                settle(&mut rt)?;
            }
            assert!(rt.find("study-open").is_some());
            rt.click("study-folders");
            settle(&mut rt)?;
            assert!(rt.find("study-source").is_some());
            assert!(rt.find("study-destination").is_some());
            assert!(rt.find("study-open").is_none());
            rt.click("study-back");
            settle(&mut rt)?;
            // A valid different project under the very same name cannot
            // refresh the receipt or become the target after confirmation.
            let replacement = fs::read(&seed)?;
            fs::write(&copy, &replacement)?;
            rt.click("study-gravity");
            settle(&mut rt)?;
            rt.click("study-open");
            settle(&mut rt)?;
            assert!(
                matches!(&rt.state.prompt, Some(Transition::Reviewed(p, hash))
                if p == &copy && *hash == generation)
            );
            rt.click("discard");
            settle(&mut rt)?;
            assert_eq!(rt.state.song.ctl.source(), seed);
            assert!(rt.state.song.ctl.undo_stack().is_dirty());
            assert_eq!(fs::read(&copy)?, replacement);
            Ok(())
        },
    )
}
