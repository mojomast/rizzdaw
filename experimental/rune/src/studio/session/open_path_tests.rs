use super::{Controller, Score, Studio};
use rune::{AppSpec, Env, Key, KeyEvent, Runtime};
use std::{env, process::Command};

fn confirm(rt: &mut Runtime<Studio>, path: &std::path::Path) {
    rt.frame(0.016);
    rt.frame(0.016);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    assert!(rt.file_dialog().is_none());
    let session = rt.state.session_id;
    let event = KeyEvent::from(Key::Text(path.to_str().unwrap().into()));
    rt.key(event.clone());
    rt.key_up(event);
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, session);
    rt.click("project-path-confirm");
    rt.frame(0.016);
    assert_ne!(rt.state.session_id, session, "{}", rt.state.notice);
    assert_eq!(rt.state.song.ctl.source(), path);
    assert!(!rt.state.project_path.active());
}

#[test]
fn mounted_open_clicks_through_unavailable_portal() -> anyhow::Result<()> {
    // Opening replaces Studio and flushes recents to the newly resolved profile.
    const CHILD: &str = "RIZZ_TEST_OPEN_PATH_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = rizzdaw_cli::Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let status = Command::new(env::current_exe()?)
            .args([
                "--exact",
                "session::open_path_tests::mounted_open_clicks_through_unavailable_portal",
            ])
            .envs(
                [
                    CHILD,
                    "HOME",
                    "USERPROFILE",
                    "LOCALAPPDATA",
                    "APPDATA",
                    "XDG_DATA_HOME",
                    "XDG_CONFIG_HOME",
                ]
                .map(|k| (k, &root)),
            )
            .status()?;
        anyhow::ensure!(status.success() && root.join("passed").is_file());
        return Ok(());
    };
    let root = std::path::PathBuf::from(root);
    anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    let first = Controller::create(&root.join("First.rizz"))?;
    let second = Controller::create(&root.join("Second 曲.rizz"))?;
    let mut studio = Studio::new(Score::load(&first, true)?);
    studio.welcome = Some(crate::welcome::State::default());
    let size = (1440., 900.);
    let mut rt = AppSpec {
        on_key: Some(crate::studio_key),
        ..AppSpec::without_init("Studio", size, crate::view)
    }
    .with_state(studio)
    .on_key_capture(crate::studio_key_capture)
    .modifier_keys()
    .headless_runtime(size, Env::new(true, 1.));
    rt.frame(0.);

    // Some portals report Cancel even when no chooser appeared. Welcome's
    // explicit Open path must still work without requesting a second chooser.
    rt.click("welcome-open");
    rt.resolve_file_dialog(None).unwrap();
    rt.frame(0.016);
    assert!(!rt.state.project_path.active());
    rt.click("project-open-path");
    confirm(&mut rt, &second);
    assert!(rt.state.welcome.is_none());

    // A pending chooser makes Rune deliver Err to File > Open, exercising
    // the unavailable-portal callback without depending on a desktop service.
    rt.update(|_, tx| tx.open_folder(Default::default(), |_: &mut Studio, _, _| {}));
    rt.click("menu-file");
    rt.click("open-project");
    rt.frame(0.016);
    rt.frame(0.016);
    assert!(rt.state.project_path.active());
    rt.resolve_file_dialog(None).unwrap();
    confirm(&mut rt, &first);
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}
