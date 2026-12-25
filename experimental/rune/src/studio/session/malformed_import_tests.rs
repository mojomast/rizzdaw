use super::{Controller, Page, Score, Studio};
use crate::browser::{self, ImportDestination};
use rune::{Env, Runtime};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

fn mount_clean(dir: &Path) -> anyhow::Result<(Runtime<Studio>, PathBuf, Vec<u8>)> {
    let source = Controller::create(&dir.join("Clean.rizz"))?;
    let saved = fs::read(&source)?;
    let mut s = Studio::new(Score::load(&source, true)?);
    s.paths.local = dir.join("profile");
    s.layout = Default::default();
    s.ui_zoom = 1.;
    s.switch(Page::Arrange);
    let mut rt = Runtime::new(s, crate::view, (1600., 960.), Env::new(true, 1.));
    rt.frame(0.016);
    rt.frame(0.016);
    Ok((rt, source, saved))
}

fn drain_browser_import(rt: &mut Runtime<Studio>) -> anyhow::Result<()> {
    let deadline = Instant::now() + Duration::from_secs(5);
    while rt.state.song.ctl.browser_import_active() {
        anyhow::ensure!(
            Instant::now() < deadline,
            "browser import timed out: {}",
            rt.state.notice
        );
        rt.update(|s, tx| {
            browser::poll(s, tx);
        });
        std::thread::sleep(Duration::from_millis(2));
    }
    rt.frame(0.016);
    Ok(())
}

fn write_malformed_audio(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let garbage_wav = dir.join("garbage.wav");
    fs::write(&garbage_wav, b"not audio")?;

    // Valid 44-byte RIFF/WAVE header claiming 4800 mono PCM16 frames, truncated body.
    let truncated_wav = dir.join("truncated.wav");
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&(36u32 + 9_600).to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&48_000u32.to_le_bytes());
    wav.extend_from_slice(&96_000u32.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&9_600u32.to_le_bytes());
    wav.extend_from_slice(&[0u8; 16]);
    fs::write(&truncated_wav, wav)?;

    // Valid fLaC STREAMINFO header claiming 4800 mono 48 kHz frames, corrupt frame payload.
    let corrupt_flac = dir.join("corrupt.flac");
    let mut flac = b"fLaC\x80\0\0\x22\x12\0\x12\0\0\0\x0b\0\0\x0b".to_vec();
    flac.extend_from_slice(&0x0bb8_00f0_0000_12c0u64.to_be_bytes());
    flac.extend_from_slice(&[0; 16]);
    flac.extend_from_slice(&[0xff, 0xf8, 0x00, 0xff, 0xde, 0xad, 0xbe, 0xef]);
    fs::write(&corrupt_flac, flac)?;

    // Valid MPEG-1 Layer III sync header followed by a truncated frame.
    let corrupt_mp3 = dir.join("corrupt.mp3");
    let mut mp3 = vec![0u8; 64];
    mp3[..4].copy_from_slice(&[0xff, 0xfb, 0x94, 0xc0]);
    fs::write(&corrupt_mp3, mp3)?;

    Ok(vec![garbage_wav, truncated_wav, corrupt_flac, corrupt_mp3])
}

fn write_malformed_midi(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    let bad_header = dir.join("bad.mid");
    fs::write(&bad_header, b"not midi")?;

    // Valid SMF header, NoteOn with no NoteOff and no EndOfTrack.
    let unclosed = dir.join("unclosed.mid");
    fs::write(
        &unclosed,
        b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk\0\0\0\x04\0\x90\x3c\x64",
    )?;

    Ok(vec![bad_header, unclosed])
}

#[test]
fn malformed_media_imports_leave_clean_session_clips_history_selection_and_disk_intact()
-> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, source, saved) = mount_clean(dir.path())?;
    let before = rt.state.song.doc().clone();
    let tracks_before = before.tracks().len();
    let selection_before = (rt.state.track, rt.state.clip);
    let page_before = rt.state.page;

    let assert_unchanged = |rt: &Runtime<Studio>, case: &str| -> anyhow::Result<()> {
        let doc = rt.state.song.doc();
        assert!(Arc::ptr_eq(&before, doc), "{case}: document changed");
        assert_eq!(
            doc.tracks().len(),
            tracks_before,
            "{case}: track count changed"
        );
        assert!(
            doc.tracks().iter().all(|t| t.clips().is_empty()),
            "{case}: partial clip created"
        );
        assert!(doc.media().is_empty(), "{case}: partial media ref created");
        assert_eq!(
            (rt.state.track, rt.state.clip),
            selection_before,
            "{case}: selection changed"
        );
        assert!(rt.state.page == page_before, "{case}: page changed");
        assert!(
            !rt.state.song.ctl.undo_stack().is_dirty(),
            "{case}: clean session became dirty"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().undo_len(),
            0,
            "{case}: undo entry pushed"
        );
        assert_eq!(
            rt.state.song.ctl.undo_stack().redo_len(),
            0,
            "{case}: redo stack mutated"
        );
        assert!(
            !rt.state.notice.is_empty(),
            "{case}: missing failure notice"
        );
        assert_eq!(
            fs::read(&source)?,
            saved,
            "{case}: project file on disk changed"
        );
        Ok(())
    };

    let audio_files = write_malformed_audio(dir.path())?;
    let midi_files = write_malformed_midi(dir.path())?;

    // 1. Synchronous Studio::import via the native chooser path.
    for path in &audio_files {
        rt.state.notice.clear();
        rt.update(browser::import::native);
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        rt.frame(0.016);
        assert_unchanged(&rt, &format!("native-import({})", path.display()))?;
    }

    // 2. Async browser import to both selected track and new arrangement track.
    for path in &audio_files {
        for (lane, dest, label) in [
            (
                Some(0),
                ImportDestination::SelectedTrack,
                "browser-selected",
            ),
            (None, ImportDestination::Arrange, "browser-new-track"),
        ] {
            rt.state.notice.clear();
            browser::start_file_import(&mut rt.state, path, lane, 0, dest);
            drain_browser_import(&mut rt)?;
            assert_unchanged(&rt, &format!("{label}({})", path.display()))?;
        }
    }

    // 3. Mounted MIDI import via the native chooser path.
    for path in &midi_files {
        rt.state.notice.clear();
        rt.update(crate::notes::import);
        rt.frame(0.016);
        rt.resolve_file_dialog(Some(path.clone())).unwrap();
        rt.frame(0.016);
        assert_unchanged(&rt, &format!("midi-import({})", path.display()))?;
    }

    Ok(())
}

#[test]
fn malformed_media_imports_preserve_existing_selection_and_redo_stack() -> anyhow::Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let (mut rt, source, saved) = mount_clean(dir.path())?;
    rt.state.song.ctl.set_tempo(132.)?;
    assert!(rt.state.song.ctl.undo()?);

    let before = rt.state.song.doc().clone();
    let selection_before = (rt.state.track, rt.state.clip);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);

    let audio_files = write_malformed_audio(dir.path())?;
    let midi_files = write_malformed_midi(dir.path())?;

    // Synchronous import, async new-track browser import, and MIDI import.
    rt.state.import(&audio_files[0]);
    rt.frame(0.016);
    browser::start_file_import(
        &mut rt.state,
        &audio_files[2],
        None,
        0,
        ImportDestination::Arrange,
    );
    drain_browser_import(&mut rt)?;
    rt.update(crate::notes::import);
    rt.frame(0.016);
    rt.resolve_file_dialog(Some(midi_files[0].clone())).unwrap();
    rt.frame(0.016);

    assert!(Arc::ptr_eq(&before, rt.state.song.doc()));
    assert_eq!((rt.state.track, rt.state.clip), selection_before);
    assert!(!rt.state.song.ctl.undo_stack().is_dirty());
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), 0);
    assert_eq!(rt.state.song.ctl.undo_stack().redo_len(), 1);
    assert_eq!(fs::read(&source)?, saved);

    // Resident redo entry must remain intact and replay cleanly.
    assert!(rt.state.song.ctl.redo()?);
    assert!((rt.state.song.doc().tempo().get() - 132.).abs() < f64::EPSILON);
    Ok(())
}
