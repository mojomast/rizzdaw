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

fn isolated(test: &str, run: fn(&std::path::Path) -> anyhow::Result<()>) -> anyhow::Result<()> {
    // Opening replaces Studio and flushes recents to the newly resolved profile.
    const CHILD: &str = "RIZZ_TEST_OPEN_PATH_ROOT";
    let Some(root) = env::var_os(CHILD) else {
        let dir = rizzdaw_cli::Staging::new(&env::temp_dir())?;
        let root = rizz_persist::paths::canonical_path(dir.path())?;
        let status = Command::new(env::current_exe()?)
            .arg("--exact")
            .arg(format!("session::open_path_tests::{test}"))
            .envs(
                [
                    CHILD,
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
                .map(|k| (k, &root)),
            )
            .status()?;
        anyhow::ensure!(status.success() && root.join("passed").is_file());
        return Ok(());
    };
    let root = std::path::PathBuf::from(root);
    anyhow::ensure!(crate::link::AppPaths::local().local == root.join("RizzDAW-Rune"));
    run(&root)?;
    std::fs::write(root.join("passed"), [])?;
    Ok(())
}

#[test]
fn mounted_open_clicks_through_unavailable_portal() -> anyhow::Result<()> {
    isolated("mounted_open_clicks_through_unavailable_portal", open_case)
}

fn open_case(root: &std::path::Path) -> anyhow::Result<()> {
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
    Ok(())
}

#[test]
fn new_template_waits_for_a_name_without_a_portal() -> anyhow::Result<()> {
    isolated("new_template_waits_for_a_name_without_a_portal", new_case)
}

fn new_case(root: &std::path::Path) -> anyhow::Result<()> {
    let source = Controller::create(&root.join("Demo.rizz"))?;
    let mut studio = Studio::new(Score::load(&source, true)?);
    studio.welcome = Some(crate::welcome::State::default());
    let mut rt = Runtime::new(studio, crate::view, (1280., 800.), Env::new(true, 1.));
    rt.frame(0.);
    let home = crate::projects_dir();
    anyhow::ensure!(home.starts_with(root));
    let session = rt.state.session_id;
    // A real chooser error, then the superseded Open answer. Neither may
    // silently create a template, switch projects or dismiss the name field.
    rt.update(super::open);
    rt.frame(0.016);
    rt.click("welcome-template-1");
    rt.frame(0.016);
    rt.resolve_file_dialog(Some(source.clone())).unwrap();
    rt.frame(0.016);
    assert_eq!(rt.state.session_id, session);
    assert_eq!(std::fs::read_dir(&home)?.count(), 0);
    assert_eq!(rt.presented_focus_key(), Some("project-path"));
    // Typing replaces just the suggested name; the project home survives.
    rt.key(KeyEvent::from(Key::Text("Harbour 夜".into())));
    rt.frame(0.016);
    rt.click("project-path-confirm");
    rt.frame(0.016);
    let target = home.join("Harbour 夜.rizz");
    assert_eq!(rt.state.song.ctl.source(), target, "{}", rt.state.notice);
    assert!(rt.state.welcome.is_none() && !rt.state.dirty());
    assert!(rt.state.target.is_some());
    let reopened = Controller::open_preserving(&target, true)?;
    assert_eq!(reopened.project().meta().title, "Harbour 夜");
    assert_eq!(reopened.project().tracks().len(), 4);
    assert_eq!(reopened.project().tracks()[0].name(), "Drums");
    Ok(())
}
