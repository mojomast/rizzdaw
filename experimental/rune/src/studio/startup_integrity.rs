//! Automatic Blank/Template startup must own a fresh name before opening it.

use super::create_startup_project;
use rizzdaw_cli::Staging;
use std::{fs, io, path::Path};

fn assert_occupied(path: &Path) {
    let Err(error) = create_startup_project(path) else {
        panic!("startup adopted {}", path.display());
    };
    // A decode error from opening someone else's file is not a safe refusal.
    assert_eq!(
        error.downcast_ref::<io::Error>().map(io::Error::kind),
        Some(io::ErrorKind::AlreadyExists),
        "{error:#}"
    );
}

#[test]
fn invalid_destination_is_refused_before_decode() -> anyhow::Result<()> {
    let root = Staging::new(&std::env::temp_dir())?;
    let path = root.path().join("New Project.rizz");
    let original: &[u8] = b"unfinished project, keep for recovery";
    fs::write(&path, original)?;

    assert_occupied(&path);
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fs::read_dir(root.path())?.count(), 1);
    Ok(())
}

#[cfg(unix)]
#[test]
fn dangling_and_live_destination_links_are_both_occupied() -> anyhow::Result<()> {
    let root = Staging::new(&std::env::temp_dir())?;
    let path = root.path().join("New Project.rizz");
    let relative = Path::new("Session.rizz");
    let session = root.path().join(relative);
    std::os::unix::fs::symlink(relative, &path)?;

    assert_occupied(&path);
    assert_eq!(fs::read_link(&path)?, relative);
    assert!(!session.try_exists()?);

    // The same link now resolves to a valid project that explicit Open accepts.
    super::Controller::create(&session)?;
    let original = fs::read(&session)?;
    super::Score::load(&path, true)?;
    assert_occupied(&path);
    assert_eq!(fs::read_link(&path)?, relative);
    assert_eq!(fs::read(&session)?, original);
    assert_eq!(fs::read_dir(root.path())?.count(), 2);
    Ok(())
}

#[cfg(any(unix, windows))]
#[test]
fn template_cannot_adopt_a_newer_save_of_the_same_project() -> anyhow::Result<()> {
    use super::{Score, Studio, apply_pending_template, templates};

    let root = Staging::new(&std::env::temp_dir())?;
    let opened = create_startup_project(&root.path().join("New Project.rizz"))?;
    let path = opened.ctl.source().to_owned();
    let id = opened.doc().meta().id;

    // A second editor saves after the reviewed open but before Studio::new
    // adopts the target. The path and document ID still match the first open.
    let mut editor = Studio::new(Score::load(&path, true)?);
    editor.song.ctl.set_tempo(143.)?;
    editor.target.as_mut().unwrap().save(&mut editor.song.ctl)?;
    drop(editor);
    let saved = fs::read(&path)?;

    let mut startup = Studio::new(opened);
    assert!(startup.target.is_none());
    startup.pending_template = templates::by_id("electronic");
    apply_pending_template(&mut startup);
    assert_eq!(startup.song.doc().tempo().get(), 124.);
    assert!(startup.song.ctl.undo_stack().is_dirty());
    assert!(startup.notice.contains("Save As"));

    assert_eq!(fs::read(&path)?, saved);
    let disk = Score::load(&path, true)?;
    assert_eq!(disk.doc().meta().id, id);
    assert_eq!(disk.doc().tempo().get(), 143.);
    Ok(())
}
