//! First bass through the mounted Arrange controls and Studio keyboard capture.

use super::*;
use std::time::{Duration, Instant};

#[test]
fn mounted_first_bass_from_blank_to_keyboard_release() -> anyhow::Result<()> {
    use std::{env, process::Command};

    // Studio::new constructs the browser before we could replace its profile.
    // Redirect the child only, and require proof that its exact filter ran.
    const ROOT: &str = "RIZZ_TEST_FIRST_BASS_ROOT";
    let Some(root) = env::var_os(ROOT) else {
        let dir = Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let (_, module) = module_path!().split_once("::").unwrap();
        let status = Command::new(env::current_exe()?)
            .current_dir(&root)
            .args(["--exact", "--nocapture"])
            .arg(format!(
                "{module}::mounted_first_bass_from_blank_to_keyboard_release"
            ))
            .env("RIZZ_AUDIO", "0")
            .envs(
                [
                    ROOT,
                    "HOME",
                    "USERPROFILE",
                    "LOCALAPPDATA",
                    "APPDATA",
                    "XDG_DATA_HOME",
                    "XDG_CONFIG_HOME",
                    "TMPDIR",
                    "TEMP",
                    "TMP",
                ]
                .map(|key| (key, &root)),
            )
            .status()?;
        anyhow::ensure!(status.success() && root.join("passed").is_file());
        return Ok(());
    };
    let root = std::path::PathBuf::from(root);
    anyhow::ensure!(env::current_dir()? == root && env::temp_dir() == root);
    anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    let path = crate::Controller::create(&root.join("Bass.rizz"))?;
    first_bass(Studio::new(crate::Score::load(&path, true)?))?;
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}

fn first_bass(mut s: Studio) -> anyhow::Result<()> {
    use crate::typing;
    use rizzdaw_rune::controller::forge::patch_preset;

    s.ui_zoom = 1.;
    let size = (1440., 900.);
    let mut rt = crate::studio_input(crate::AppSpec::without_init("Studio", size, crate::view), s)
        .headless_runtime(size, Env::new(true, 1.));
    rt.poll = None;
    rt.window_focus(true);
    rt.frame(0.);
    let blank = rt.state.song.doc().clone();
    assert_eq!(blank.tracks().len(), 1);
    assert!(
        blank.tracks()[0].clips().is_empty() && blank.tracks()[0].native_instrument().is_none()
    );
    assert!(rt.state.null && rt.state.song.ctl.telemetry().null_audio);
    assert!(rt.find("sounds-add").is_none());
    let depth = rt.state.song.ctl.undo_stack().undo_len();

    let start = Instant::now();
    let mut interactions = Vec::new();
    let mut tap = |rt: &mut Runtime<Studio>, id: &'static str| {
        click(rt, id);
        interactions.push((id, start.elapsed()));
    };
    tap(&mut rt, "arrange-sounds");
    assert!(crate::timeline_tools::sounds_visible(&rt.state));
    tap(&mut rt, "sounds-bank-bass");
    assert_eq!(rt.state.browser.sounds.bank, "Bass");
    assert_eq!(rt.state.browser.sounds.current, Some("Ballast"));

    // Simulate preview permission for this click only. The controller stays
    // on the null driver; no Studio poll can commit the request to an output.
    rt.state.null = false;
    tap(&mut rt, "sounds-bass-1");
    rt.state.null = true;
    assert_eq!(rt.state.browser.sounds.current, Some("Intake"));
    assert_eq!(rt.state.browser.selected_forge, Some("Intake"));
    let preview = &rt.state.browser.preview;
    assert!(preview.playback_pending() && !preview.is_playing());
    assert!(
        preview.selected_path().is_some_and(|path| {
            path.starts_with("forge-presets/Intake") && path.ends_with("36")
        })
    );
    assert!(Arc::ptr_eq(&blank, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth);

    tap(&mut rt, "sounds-add");
    assert_eq!(rt.presented_focus_key(), Some("sounds-perform"));
    assert!(!rt.state.browser.preview.playback_pending());
    assert!(rt.state.browser.preview.selected_path().is_none());
    let added = rt.state.song.doc().clone();
    assert_eq!(added.tracks().len(), 2);
    let track = &added.tracks()[rt.state.track];
    assert!(blank.track(track.id()).is_none());
    assert_eq!(track.name(), "Intake");
    assert!(track.clips().is_empty() && playable(&rt.state).is_some());
    let slot = track.native_instrument().expect("added instrument");
    assert_eq!(patch_preset(&slot.patch_json).as_deref(), Some("Intake"));

    let a = KeyEvent::from(Key::Text("a".into()));
    rt.key(a.clone());
    rt.frame(0.016);
    interactions.push(("A down", start.elapsed()));
    assert!(typing::held_pitch(&rt.state, 60));
    assert_eq!(activity(&rt.state).as_deref(), Some("Intake: C4"));

    // Keep the first attack held through cold voice installation. Poll only
    // the typing worker and read the selected track's silent engine meters.
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        rt.update(|s, tx| {
            typing::poll(s, tx);
        });
        let frame = rt.state.song.ctl.telemetry();
        assert!(frame.null_audio && !frame.status.playing && !frame.device_lost);
        assert!(typing::held_pitch(&rt.state, 60), "{}", rt.state.notice);
        if typing::ready(&rt.state)
            && frame
                .tracks
                .get(&track.id())
                .is_some_and(|m| m.peak_l.max(m.peak_r) > 0.001)
        {
            break;
        }
        anyhow::ensure!(
            Instant::now() < deadline,
            "no Intake monitor signal: {}",
            rt.state.notice
        );
        std::thread::sleep(Duration::from_millis(4));
    }
    rt.key_up(a);
    rt.frame(0.016);
    let elapsed = start.elapsed();
    interactions.push(("A up", elapsed));
    assert!(typing::ready(&rt.state) && !typing::held_pitch(&rt.state, 60));
    assert!(activity(&rt.state).is_none());
    assert!(!rt.state.midiin.input.connected() && !rt.state.midiin.monitor);
    assert!(Arc::ptr_eq(&added, rt.state.song.doc()));
    assert_eq!(rt.state.song.ctl.undo_stack().undo_len(), depth + 1);
    eprintln!(
        "First bass automation from mounted blank through release: {elapsed:?}, {} interactions: {interactions:?}. Silent driver; speaker latency unmeasured.",
        interactions.len()
    );
    Ok(())
}
