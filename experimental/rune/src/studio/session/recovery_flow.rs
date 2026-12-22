//! End-to-end crash boundary. A new process must discover the first edit
//! using only ordinary persisted recents and published project-family files.
#![cfg(all(feature = "workspace-experimental", any(unix, windows)))]

use super::{Controller, Score, Studio, Transition};
use crate::{layout::Layout, welcome};
use anyhow::{Context, Result, bail, ensure};
use rune::{Env, Runtime};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::{Duration, Instant},
};

const PHASE: &str = "RIZZ_TEST_RECOVERY_FLOW_PHASE";
const INTERRUPTED: i32 = 42;

#[test]
fn first_edit_reopens_from_welcome_and_saves_generated_media() -> Result<()> {
    journey(
        "first_edit_reopens_from_welcome_and_saves_generated_media",
        false,
    )
}

#[test]
fn saved_baseline_suppresses_the_same_completed_checkpoint() -> Result<()> {
    journey(
        "saved_baseline_suppresses_the_same_completed_checkpoint",
        true,
    )
}

struct Sandbox(PathBuf);

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn r10_sibling_scope_after_save_and_quit() -> Result<()> {
    journey("r10_sibling_scope_after_save_and_quit", true)
}

fn sibling_scope(root: &Path, writer: bool) -> Result<()> {
    use rizzdaw_rune::controller::recovery::recent_offers;
    let backdrop = root.join("Backdrop.rizz");
    let song = root.join("Song.rizz");
    let copy = root.join("Song - Copy.rizz");
    let take = root.join("Final.rizz");
    if writer {
        Controller::create(&backdrop)?;
        Controller::create(&song)?;
        let mut rt = runtime(Studio::new(Score::load(&backdrop, true)?));
        rt.update(|s, tx| s.request(Transition::Open(song.clone()), tx));
        settle(&mut rt)?;
        let track = rt.state.song.doc().tracks()[0].id();
        for (source, name, next) in [
            (&song, "Original edit", Some(&copy)),
            (&copy, "Copy edit", Some(&take)),
            (&take, "Final edit", None),
        ] {
            ensure!(rt.state.song.ctl.source() == source);
            rt.update(|s, _| s.run(|ctl| ctl.rename_track(track, name)));
            settle(&mut rt)?;
            ensure!(rt.state.dirty());
            ensure!(recent_offers(std::slice::from_ref(source)).len() == 1);
            if let Some(path) = next {
                rt.update(|s, tx| assert!(super::publish_as(s, tx, path, false)));
            } else {
                rt.update(Studio::save_current);
            }
            settle(&mut rt)?;
            ensure!(!rt.state.dirty());
        }
        rt.update(|s, tx| s.request(Transition::Quit, tx));
        ensure!(rt.state.prompt.is_none());
        return Ok(());
    }
    let mut state = Studio::new(Score::load(&backdrop, true)?);
    state.layout = Layout::load(&state.paths.local);
    ensure!(state.layout.recents.entries.len() == 3);
    state.welcome = Some(welcome::State::default());
    let mut rt = runtime(state);
    settle(&mut rt)?;
    let offers = rt.state.welcome.as_ref().unwrap().offers();
    ensure!(offers.len() == 2, "{} offers", offers.len());
    for (source, name) in [(&song, "Original edit"), (&copy, "Copy edit")] {
        let offer = offers.iter().find(|o| o.source == *source).context(name)?;
        let ctl = Controller::open_preserving(&offer.checkpoint, true)?;
        ensure!(ctl.project().tracks()[0].name() == name);
    }
    ensure!(recent_offers(std::slice::from_ref(&take)).is_empty());
    let ctl = Controller::open_preserving(&take, true)?;
    ensure!(ctl.project().tracks()[0].name() == "Final edit");
    Ok(())
}

fn journey(test: &str, save: bool) -> Result<()> {
    let siblings = test == "r10_sibling_scope_after_save_and_quit";
    if let Some(phase) = env::var_os(PHASE) {
        let root = env::current_dir()?;
        // Studio::new resolves AppPaths again on every transition. Check the
        // actual profile before constructing even the first Studio instance.
        ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
        ensure!(env::temp_dir() == root.join("tmp"));
        if siblings {
            ensure!(phase == "writer" || phase == "reader");
            return sibling_scope(&root, phase == "writer");
        }
        let song = root.join("Song.rizz");
        if phase == "writer" {
            return write_and_interrupt(&root, &song, save);
        }
        ensure!(phase == "reader");
        return cold_welcome(&root, &song, save);
    }

    let dir = env::temp_dir().join(format!("recovery-{}", uuid::Uuid::new_v4()));
    fs::create_dir(&dir)?;
    let sandbox = Sandbox(dir);
    let root = rizz_persist::paths::canonical_path(&sandbox.0)?;
    // Recents deliberately excludes the process temp tree. Put that tree
    // *beside* the song without changing environment in the parent test runner.
    let tmp = root.join("tmp");
    fs::create_dir(&tmp)?;
    let writer_status = if siblings { 0 } else { INTERRUPTED };
    for (phase, expected) in [("writer", writer_status), ("reader", 0)] {
        let mut child = Command::new(env::current_exe()?)
            .current_dir(&root)
            .arg("--exact")
            .arg(format!("session::recovery_flow::{test}"))
            .arg("--nocapture")
            .env(PHASE, phase)
            .envs(["TMPDIR", "TMP", "TEMP"].map(|k| (k, &tmp)))
            .envs(
                [
                    "HOME",
                    "USERPROFILE",
                    "LOCALAPPDATA",
                    "APPDATA",
                    "XDG_DATA_HOME",
                    "XDG_CONFIG_HOME",
                ]
                .map(|k| (k, &root)),
            )
            .spawn()?;
        let limit = Instant::now() + Duration::from_secs(45);
        loop {
            if let Some(status) = child.try_wait()? {
                ensure!(status.code() == Some(expected), "{phase} failed: {status}");
                break;
            }
            if Instant::now() >= limit {
                let _ = child.kill();
                let _ = child.wait();
                bail!("{phase} did not finish");
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
    Ok(())
}

fn runtime(state: Studio) -> Runtime<Studio> {
    let mut rt = Runtime::new(state, crate::view, (1280., 800.), Env::new(true, 1.));
    rt.poll = Some(crate::poll);
    rt
}

fn settle(rt: &mut Runtime<Studio>) -> Result<()> {
    let limit = Instant::now() + Duration::from_secs(10);
    loop {
        rt.frame(0.16);
        let s = &rt.state;
        ensure!(!s.notice.starts_with("Recovery:"), "{}", s.notice);
        let wake = s.recovery.next_wake();
        // Only worker harvesting is expected here. Never wait through a
        // failed write's retry or let a delayed first checkpoint pass.
        ensure!(
            wake.is_none_or(|d| d <= Duration::from_millis(150)),
            "unexpected recovery delay {wake:?}: {}",
            s.notice
        );
        if wake.is_none() && s.welcome.as_ref().is_none_or(welcome::State::idle) {
            return Ok(());
        }
        ensure!(
            Instant::now() < limit,
            "recovery worker timeout: {}",
            s.notice
        );
        thread::sleep(Duration::from_millis(5));
    }
}

fn write_and_interrupt(root: &Path, song: &Path, save: bool) -> Result<()> {
    let backdrop = Controller::create(&root.join("Backdrop.rizz"))?;
    let mut seed = Controller::open(&backdrop, true)?;
    let beat = seed.add_drum_track()?;
    seed.save_as(song)?;
    drop(seed);
    let original = fs::read(song)?;
    let mut rt = runtime(Studio::new(Score::load(&backdrop, true)?));
    // Prime the layout debounce, then exercise the actual Open flush.
    rt.state.layout.mark();
    rt.state.layout.flush(&root.join("RizzDAW-Rune"));
    rt.update(|s, tx| s.request(Transition::Open(song.to_owned()), tx));
    settle(&mut rt)?;
    ensure!(rt.state.song.ctl.source() == song && rt.state.target.is_some());
    let recent = Layout::load(&rt.state.paths.local).recents;
    ensure!(recent.entries.len() == 1 && recent.entries[0].path == song);
    let old = generated(&rt.state.song.ctl, 121)?;
    rt.update(|s, _| s.run(|ctl| ctl.set_drum_step(beat, 0, 0, 55)));
    ensure!(rt.state.dirty(), "first edit failed: {}", rt.state.notice);
    // No manual snapshot, transport playback, Save or shutdown callback.
    settle(&mut rt)?;
    ensure!(rt.state.dirty() && fs::read(song)? == original);
    let edited = generated(&rt.state.song.ctl, 55)?;
    ensure!(edited != old && fs::read(&edited)? != fs::read(&old)?);
    let checkpoint = checkpoint(root)?;
    let verified = Controller::open_preserving(&checkpoint, true)?;
    ensure!(generated(&verified, 55)? == edited);
    if save {
        rt.update(|s, tx| s.save_current(tx));
        ensure!(!rt.state.dirty(), "Save failed: {}", rt.state.notice);
        ensure!(fs::read(song)? != original);
    }
    // Deliberately skip all Rust destructors while Studio is live. The
    // sentinel also prevents an unmatched libtest filter from passing.
    std::process::exit(INTERRUPTED)
}

fn checkpoint(root: &Path) -> Result<PathBuf> {
    let mut paths = Vec::new();
    for entry in fs::read_dir(root)? {
        let entry = entry?;
        if entry
            .file_name()
            .to_string_lossy()
            .starts_with("Song.rizz.rune_")
        {
            paths.push(entry.path());
        }
    }
    ensure!(
        paths.len() == 1,
        "expected one automatic checkpoint: {paths:?}"
    );
    Ok(paths.remove(0))
}

fn generated(ctl: &Controller, velocity: u8) -> Result<PathBuf> {
    let doc = ctl.project();
    let clip = &doc.tracks()[1].clips()[0];
    ensure!(ctl.drum_rack(clip.id())?.pads[0].steps[0] == velocity);
    let media = &doc.media()[&clip.media()];
    let relative = media
        .path_relative()
        .context("missing relative drum path")?;
    let wav = ctl.source().parent().unwrap().join(relative);
    let owner = doc.meta().id;
    let folder = ctl
        .source()
        .parent()
        .unwrap()
        .join(format!("Rune Media {owner}"));
    ensure!(wav.parent() == Some(folder.as_path()) && wav == Path::new(media.path_absolute()));
    ensure!(
        fs::read_to_string(folder.join(".rune-owner"))?
            == format!("Rune generated audio v1\n{owner}\n")
    );
    ensure!(rizz_media::to_hex(&rizz_media::hash_file(&wav)?) == *media.content_hash());
    ensure!(
        ctl.native_audio(clip.media())
            .is_some_and(|audio| audio.frames() > 0)
    );
    Ok(wav)
}

fn cold_welcome(root: &Path, song: &Path, saved: bool) -> Result<()> {
    let original = fs::read(song)?;
    let checkpoint = checkpoint(root)?;
    let snapshot = fs::read(&checkpoint)?;
    let mut state = Studio::new(Score::load(&root.join("Backdrop.rizz"), true)?);
    state.layout = Layout::load(&state.paths.local);
    let entries = &state.layout.recents.entries;
    ensure!(entries.len() == 1 && entries[0].path == song);
    state.welcome = Some(welcome::State::default());
    let mut rt = runtime(state);
    settle(&mut rt)?;
    let baseline = Controller::open_preserving(song, true)?;
    let old = generated(&baseline, if saved { 55 } else { 121 })?;
    let offers = rt.state.welcome.as_ref().unwrap().offers();
    if saved {
        let verified = Controller::open_preserving(&checkpoint, true)?;
        ensure!(generated(&verified, 55)? == old);
        ensure!(offers.is_empty() && rt.find("welcome-recovery").is_none());
        ensure!(rt.find("welcome-recent-0").is_some());
    } else {
        ensure!(
            offers.len() == 1 && offers[0].source == song && offers[0].checkpoint == checkpoint
        );
        ensure!(rt.find("welcome-recover-open").is_some());
        rt.click("welcome-recover-open");
        settle(&mut rt)?;
        ensure!(rt.state.welcome.is_none() && rt.state.song.ctl.source() == checkpoint);
        ensure!(rt.state.target.is_none());
        let edited = generated(&rt.state.song.ctl, 55)?;
        let bytes = fs::read(&edited)?;
        ensure!(edited != old && bytes != fs::read(&old)?);
        let sibling = root.join("Rescued.rizz");
        // Save on a recovery artifact must route through Save As.
        rt.update(|s, tx| s.save_current(tx));
        rt.resolve_file_dialog(Some(sibling.clone()))
            .context("missing Save As chooser")?;
        settle(&mut rt)?;
        ensure!(
            rt.state.song.ctl.source() == sibling && rt.state.target.is_some(),
            "{}",
            rt.state.notice
        );
        let reopened = Controller::open_preserving(&sibling, true)?;
        ensure!(generated(&reopened, 55)? == edited && fs::read(edited)? == bytes);
        let recent = Layout::load(&rt.state.paths.local).recents;
        ensure!(
            recent.entries.len() == 2
                && recent.entries[0].path == sibling
                && recent.entries[1].path == song
        );
    }
    ensure!(fs::read(song)? == original && fs::read(checkpoint)? == snapshot);
    Ok(())
}
