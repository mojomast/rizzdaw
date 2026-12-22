//! Exercise the mounted Save As fallback through Rune events, including the
//! distinction between no replacement input and a genuinely empty field.
use super::{Controller, Score, Studio, save_dialog};
use anyhow::Result;
use rune::{Env, Key, KeyEvent, Mods, Runtime};
use std::{fs, path::PathBuf};

fn settle(rt: &mut Runtime<Studio>) {
    rt.frame(0.016);
    rt.frame(0.016);
}

fn fixture() -> Result<(Runtime<Studio>, PathBuf, Vec<u8>)> {
    // Temporary inputs are deliberately treated like recovery copies. Use a
    // separately supplied sandbox for the ordinary project name case.
    let base = std::env::var_os("R10_PROJECT_SANDBOX")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let root = base.join(format!("r10-save-{}", rizz_core::ProjectId::new()));
    fs::create_dir(&root)?;
    let name = if root.starts_with(std::env::temp_dir()) {
        "Project.rizz"
    } else {
        "Song.rizz"
    };
    let source = Controller::create(&root.join(name))?;
    let original = fs::read(&source)?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = root.join("profile");
    s.browser = crate::browser::State::new(&s.paths.local);
    let track = s.song.doc().tracks()[0].id();
    s.song.ctl.rename_track(track, "Unsaved take")?;
    assert!(s.dirty());
    #[cfg(any(unix, windows))]
    assert!(s.target.is_some());
    let mut rt = Runtime::new(s, crate::view, (1280., 800.), Env::new(true, 1.));
    settle(&mut rt);
    Ok((rt, source, original))
}

fn copy_of(source: &std::path::Path) -> PathBuf {
    let stem = source.file_stem().unwrap().to_str().unwrap();
    source.with_file_name(format!("{stem} - Copy.rizz"))
}

fn fallback(rt: &mut Runtime<Studio>) {
    // Rune rejects a second native request while the first is outstanding.
    // Exercise the real chooser error callback, then deliver the stale reply.
    rt.update(|s, tx| save_dialog(s, tx, false));
    settle(rt);
    assert!(rt.file_dialog().is_some() && !rt.state.project_path.active());
    rt.update(|s, tx| save_dialog(s, tx, false));
    settle(rt);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    let late = rt.state.song.ctl.source().with_file_name("Late.rizz");
    rt.resolve_file_dialog(Some(late.clone())).unwrap();
    settle(rt);
    assert!(!late.exists() && rt.state.dirty());
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
}

fn select_all(rt: &mut Runtime<Studio>) {
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    let event = KeyEvent {
        key: Key::Command('a'),
        mods: Mods {
            cmd: true,
            ..Default::default()
        },
    };
    rt.key(event.clone());
    rt.key_up(event);
}

fn enter(rt: &mut Runtime<Studio>) {
    rt.key(KeyEvent::from(Key::Enter));
    rt.key_up(KeyEvent::from(Key::Enter));
    settle(rt);
}

fn rejected(rt: &Runtime<Studio>, reason: &str) {
    assert!(rt.state.project_path.active() && rt.state.dirty());
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    let elements = rt.elements();
    let message = elements
        .iter()
        .find(|e| e.key.as_deref() == Some("project-path-message") && !e.exiting)
        .and_then(|e| e.help.as_deref())
        .unwrap();
    assert!(message.contains(reason), "{message}");
}

#[test]
fn empty_bare_and_non_sibling_retry_in_place_without_defaulting() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let copy = copy_of(&source);
    let folder = source.with_file_name("Other");
    fs::create_dir(&folder)?;
    let foreign = folder.join("Take.rizz");
    let target = source.with_file_name("Take.rizz");
    let revision = rt.state.song.ctl.document_revision();
    fallback(&mut rt);
    for (text, reason) in [
        ("", "full local path"),
        ("Take.rizz", "full local path"),
        (foreign.to_str().unwrap(), "choose a new sibling file"),
        (source.to_str().unwrap(), "choose a new sibling file"),
    ] {
        select_all(&mut rt);
        if text.is_empty() {
            rt.key(KeyEvent::from(Key::Backspace));
            rt.key_up(KeyEvent::from(Key::Backspace));
        } else {
            rt.paste(text);
        }
        settle(&mut rt);
        enter(&mut rt);
        rejected(&rt, reason);
        assert_eq!(rt.state.song.ctl.source(), source);
        assert_eq!(rt.state.song.ctl.document_revision(), revision);
        assert_eq!(fs::read(&source)?, original);
        assert!(!copy.exists() && !target.exists() && !foreign.exists());
    }
    select_all(&mut rt);
    rt.paste(source.with_file_name("Take").to_str().unwrap());
    settle(&mut rt);
    rt.click("project-path-confirm");
    settle(&mut rt);
    assert_eq!(rt.state.song.ctl.source(), target);
    assert!(!rt.state.project_path.active() && !rt.state.dirty());
    #[cfg(any(unix, windows))]
    assert!(rt.state.target.is_some());
    let saved = Controller::open_preserving(&target, true)?;
    assert_eq!(saved.project().tracks()[0].name(), "Unsaved take");
    assert_eq!(fs::read(&source)?, original);
    assert!(!copy.exists() && !foreign.exists());
    Ok(())
}

#[test]
fn first_paste_and_enter_without_an_intervening_frame_use_the_live_edit() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let target = source.with_file_name("First take.rizz");
    fallback(&mut rt);
    // Rely on the initial selection. No extra click, select-all or redraw.
    rt.paste(target.to_str().unwrap());
    enter(&mut rt);
    assert_eq!(rt.state.song.ctl.source(), target);
    assert!(target.is_file() && !rt.state.dirty());
    assert!(!copy_of(&source).exists());
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}

#[test]
fn no_replacement_input_then_enter_publishes_copy_and_retargets_save() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let copy = copy_of(&source);
    fallback(&mut rt);
    assert!(!copy.exists());
    // Characterization: selection is not deletion. No path text arrived.
    select_all(&mut rt);
    enter(&mut rt);
    assert_eq!(rt.state.song.ctl.source(), copy);
    assert!(!rt.state.project_path.active() && !rt.state.dirty());
    let saved = Controller::open_preserving(&copy, true)?;
    assert_eq!(saved.project().tracks()[0].name(), "Unsaved take");
    drop(saved);
    #[cfg(any(unix, windows))]
    {
        let track = rt.state.song.doc().tracks()[0].id();
        rt.state.song.ctl.rename_track(track, "Next edit")?;
        rt.update(Studio::save_current);
        settle(&mut rt);
        assert!(rt.file_dialog().is_none() && !rt.state.dirty());
        let reopened = Controller::open_preserving(&copy, true)?;
        assert_eq!(reopened.project().tracks()[0].name(), "Next edit");
    }
    assert_eq!(fs::read(&source)?, original);
    Ok(())
}

#[test]
fn unchanged_suggestion_cannot_overwrite_an_occupied_copy() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let copy = copy_of(&source);
    fallback(&mut rt);
    fs::write(&copy, b"another writer")?;
    rt.click("project-path-confirm");
    settle(&mut rt);
    rejected(&rt, "publishing");
    assert_eq!(rt.state.song.ctl.source(), source);
    assert_eq!(fs::read(&source)?, original);
    assert_eq!(fs::read(&copy)?, b"another writer");
    Ok(())
}

#[test]
fn changed_document_retires_the_draft_instead_of_saving_either_path() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let target = source.with_file_name("Superseded.rizz");
    fallback(&mut rt);
    select_all(&mut rt);
    rt.paste(target.to_str().unwrap());
    settle(&mut rt);
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.rename_track(track, "Newer edit")?;
    enter(&mut rt);
    assert!(rt.state.notice.contains("retry Save"));
    assert!(!rt.state.project_path.active() && rt.state.dirty());
    assert_eq!(rt.state.song.ctl.source(), source);
    assert_eq!(fs::read(&source)?, original);
    assert!(!target.exists() && !copy_of(&source).exists());
    Ok(())
}

// Windows pins deny the external rename. Unix detects it at in-place Save;
// Save As must still let the user rescue the in-memory edit elsewhere.
#[cfg(unix)]
#[test]
fn missing_or_replaced_project_blocks_in_place_but_allows_a_fresh_sibling() -> Result<()> {
    for replaced in [false, true] {
        let (mut rt, source, original) = fixture()?;
        let moved = source.with_file_name("Moved.rizz");
        let rescue = source.with_file_name("Rescue.rizz");
        fs::rename(&source, &moved)?;
        if replaced {
            fs::write(&source, b"external generation")?;
        }
        rt.update(Studio::save_current);
        settle(&mut rt);
        assert!(rt.state.dirty() && rt.state.notice.contains("Save failed"));
        fallback(&mut rt);
        select_all(&mut rt);
        rt.paste(rescue.to_str().unwrap());
        settle(&mut rt);
        enter(&mut rt);
        assert_eq!(rt.state.song.ctl.source(), rescue);
        assert!(!rt.state.dirty() && rt.state.target.is_some());
        assert_eq!(fs::read(&moved)?, original);
        if replaced {
            assert_eq!(fs::read(&source)?, b"external generation");
        } else {
            assert!(!source.exists());
        }
    }
    Ok(())
}

#[test]
fn missing_or_changed_import_blocks_save_until_the_original_audio_returns() -> Result<()> {
    let (mut rt, source, original) = fixture()?;
    let audio = source.with_file_name("Beat.wav");
    let moved = source.with_file_name("Moved.wav");
    let target = source.with_file_name("Mix.rizz");
    let mut wav = hound::WavWriter::create(
        &audio,
        hound::WavSpec {
            channels: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        },
    )?;
    for _ in 0..4800 {
        wav.write_sample(100_i16)?;
    }
    wav.finalize()?;
    let bytes = fs::read(&audio)?;
    let track = rt.state.song.doc().tracks()[0].id();
    rt.state.song.ctl.import_audio(&audio, track, 0)?;
    fallback(&mut rt);
    select_all(&mut rt);
    rt.paste(target.to_str().unwrap());
    settle(&mut rt);
    fs::rename(&audio, &moved)?;
    enter(&mut rt);
    rejected(&rt, "Existing audio source missing");
    assert!(!target.exists() && !audio.exists());
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    fs::write(&audio, &changed)?;
    enter(&mut rt);
    rejected(&rt, "content hash mismatch");
    assert_eq!(fs::read(&audio)?, changed);
    assert!(!target.exists());
    assert_eq!(rt.state.song.ctl.source(), source);
    fs::write(&audio, &bytes)?;
    enter(&mut rt);
    assert_eq!(rt.state.song.ctl.source(), target);
    assert!(!rt.state.dirty());
    let reopened = Controller::open_preserving(&target, true)?;
    assert_eq!(reopened.project().tracks()[0].clips().len(), 1);
    assert_eq!(fs::read(&audio)?, bytes);
    assert_eq!(fs::read(&source)?, original);
    assert!(!copy_of(&source).exists());
    Ok(())
}
