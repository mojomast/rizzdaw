//! Create-new publication of completed, private regular-file stages.

use std::{fs, io, path::Path};

/// A moved stage's old name is immediately available to other writers.
#[must_use = "only clean up the staging name after a link"]
#[derive(Debug, PartialEq, Eq)]
pub enum Publication {
    Linked,
    Moved,
}

/// Atomically claim `target` without replacing an existing entry. The caller
/// owns and controls `stage` and its directory throughout publication, handles
/// verification and durability, and must allow delete sharing on Windows.
/// Never use this on a live source file: the fallback consumes the stage.
pub fn publish_new(stage: &Path, target: &Path) -> io::Result<Publication> {
    publish_with(stage, target, || fs::hard_link(stage, target), move_new)
}

fn check_stage(stage: &Path) -> io::Result<fs::Metadata> {
    let meta = fs::symlink_metadata(stage)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("Cannot publish a reparse point"));
        }
    }
    if !meta.is_file() {
        return Err(io::Error::other("Expected a regular staging file"));
    }
    Ok(meta)
}

// Reject observable substitutions during the failed link. As with link(),
// the final syscall still requires a caller-controlled source name.
fn recheck_stage(stage: &Path, original: &fs::Metadata) -> io::Result<()> {
    let current = check_stage(stage)?;
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        (current.dev(), current.ino()) == (original.dev(), original.ino())
    };
    #[cfg(not(unix))]
    let same = current.created()? == original.created()?;
    if !same || current.len() != original.len() {
        return Err(io::Error::other("Publication stage changed"));
    }
    Ok(())
}

fn link_unavailable(error: &io::Error) -> bool {
    // Linux FAT can report EPERM. Do not treat EACCES or a general
    // PermissionDenied as a missing filesystem capability.
    #[cfg(target_os = "linux")]
    if error.raw_os_error() == Some(1) {
        return true;
    }
    #[cfg(windows)]
    if matches!(error.raw_os_error(), Some(1 | 50)) {
        // ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED
        return true;
    }
    error.kind() == io::ErrorKind::Unsupported
}

fn publish_with(
    stage: &Path,
    target: &Path,
    link: impl FnOnce() -> io::Result<()>,
    move_file: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<Publication> {
    let original = check_stage(stage)?;
    match link() {
        Ok(()) => return Ok(Publication::Linked),
        Err(e) if link_unavailable(&e) => (),
        Err(e) => return Err(e),
    }
    recheck_stage(stage, &original)?;
    move_file(stage, target).map_err(|e| {
        if e.kind() == io::ErrorKind::AlreadyExists {
            e
        } else {
            io::Error::new(
                e.kind(),
                format!("Hard links unavailable; safe no-replace move failed: {e}"),
            )
        }
    })?;
    Ok(Publication::Moved)
}

#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn move_new(stage: &Path, target: &Path) -> io::Result<()> {
    use std::ffi::{CString, c_char, c_int, c_uint};
    use std::os::unix::ffi::OsStrExt;
    unsafe extern "C" {
        fn renameat2(
            from_dir: c_int,
            from: *const c_char,
            to_dir: c_int,
            to: *const c_char,
            flags: c_uint,
        ) -> c_int;
    }
    const AT_FDCWD: c_int = -100;
    const RENAME_NOREPLACE: c_uint = 1;
    let from = CString::new(stage.as_os_str().as_bytes())?;
    let to = CString::new(target.as_os_str().as_bytes())?;
    // SAFETY: both C strings remain live for the synchronous call. Never
    // retry without NOREPLACE, including on older kernels/filesystems.
    if unsafe {
        renameat2(
            AT_FDCWD,
            from.as_ptr(),
            AT_FDCWD,
            to.as_ptr(),
            RENAME_NOREPLACE,
        )
    } == 0
    {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(windows)]
fn move_new(stage: &Path, target: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn MoveFileExW(from: *const u16, to: *const u16, flags: u32) -> i32;
    }
    fn wide(path: &Path) -> io::Result<Vec<u16>> {
        let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
        if units.contains(&0) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        units.push(0);
        Ok(units)
    }
    let from = wide(stage)?;
    let to = wide(target)?;
    // SAFETY: terminated buffers live through the call. Zero flags means
    // neither MOVEFILE_REPLACE_EXISTING nor MOVEFILE_COPY_ALLOWED.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), 0) } != 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

#[cfg(not(any(windows, all(target_os = "linux", target_env = "gnu"))))]
fn move_new(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> io::Result<Self> {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "rizz-publish-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn unsupported() -> io::Result<()> {
        Err(ErrorKind::Unsupported.into())
    }

    #[test]
    fn unrelated_link_errors_never_attempt_a_move() -> io::Result<()> {
        let dir = Folder::new()?;
        let stage = dir.0.join("stage");
        let dest = dir.0.join("dest");
        fs::write(&stage, b"original")?;
        for kind in [
            ErrorKind::AlreadyExists,
            ErrorKind::PermissionDenied,
            ErrorKind::Other,
        ] {
            let err = publish_with(
                &stage,
                &dest,
                || Err(kind.into()),
                |_, _| panic!("unexpected move"),
            )
            .unwrap_err();
            assert_eq!(err.kind(), kind);
        }
        assert_eq!(fs::read(stage)?, b"original");
        assert!(!dest.try_exists()?);
        Ok(())
    }

    #[test]
    fn unsupported_move_leaves_verified_stage_for_retry() -> io::Result<()> {
        let dir = Folder::new()?;
        let stage = dir.0.join("verified.rizz");
        let dest = dir.0.join("new.rizz");
        fs::write(&stage, b"verified")?;
        let err = publish_with(&stage, &dest, unsupported, |_, _| unsupported()).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported);
        assert!(err.to_string().contains("no-replace"));
        assert!(!dest.try_exists()?);
        assert_eq!(fs::read(&stage)?, b"verified");
        let result = publish_new(&stage, &dest)?;
        assert_eq!(stage.try_exists()?, result == Publication::Linked);
        assert_eq!(fs::read(dest)?, b"verified");
        Ok(())
    }

    #[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
    #[test]
    fn unsupported_links_racing_for_one_name_keep_loser_and_winner_intact() -> io::Result<()> {
        let dir = Folder::new()?;
        let dest = dir.0.join("mix.wav");
        let barrier = std::sync::Barrier::new(2);
        let a = dir.0.join("a.tmp");
        let b = dir.0.join("b.tmp");
        fs::write(&a, [1; 8192])?;
        fs::write(&b, [2; 8192])?;
        let race = |stage: &Path| {
            publish_with(stage, &dest, unsupported, |s, t| {
                barrier.wait();
                move_new(s, t)
            })
        };
        let (first, second) = std::thread::scope(|scope| {
            let thread = scope.spawn(|| race(&a));
            let second = race(&b);
            (thread.join().unwrap(), second)
        });
        let (winner, loser, error, byte) = match (first, second) {
            (Ok(Publication::Moved), Err(e)) => (a, b, e, 1),
            (Err(e), Ok(Publication::Moved)) => (b, a, e, 2),
            other => panic!("expected exactly one winner: {other:?}"),
        };
        assert_eq!(error.kind(), ErrorKind::AlreadyExists);
        assert!(!winner.try_exists()?);
        assert_eq!(fs::read(dest)?, vec![byte; 8192]);
        assert_eq!(fs::read(loser)?, vec![3 - byte; 8192]);
        Ok(())
    }

    #[cfg(any(windows, all(target_os = "linux", target_env = "gnu")))]
    #[test]
    fn native_link_error_moves_pinned_project_out_of_private_directory() -> io::Result<()> {
        use std::io::Read;
        let dir = Folder::new()?;
        let private = dir.0.join(".stage");
        fs::create_dir(&private)?;
        let stage = private.join("verified.rizz");
        let target = dir.0.join("take-♪.rizz");
        fs::write(&stage, b"verified")?;
        let mut pin = fs::File::open(&stage)?;
        let result = publish_with(
            &stage,
            &target,
            || Err(io::Error::from_raw_os_error(1)),
            move_new,
        )?;
        assert_eq!(result, Publication::Moved);
        fs::remove_dir(private)?;
        let mut bytes = Vec::new();
        pin.read_to_end(&mut bytes)?;
        assert_eq!(bytes, fs::read(target)?);
        Ok(())
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn same_size_replacement_between_attempts_is_not_moved() -> io::Result<()> {
        let dir = Folder::new()?;
        let stage = dir.0.join("stage");
        let original = dir.0.join("original");
        let target = dir.0.join("dest");
        fs::write(&stage, b"ours")?;
        let result = publish_with(
            &stage,
            &target,
            || {
                fs::rename(&stage, &original)?;
                fs::write(&stage, b"fake")?;
                unsupported()
            },
            move_new,
        );
        assert!(result.is_err());
        assert!(!target.try_exists()?);
        assert_eq!(fs::read(stage)?, b"fake");
        assert_eq!(fs::read(original)?, b"ours");
        Ok(())
    }

    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn dangling_target_and_redirected_stage_are_never_followed() -> io::Result<()> {
        use std::os::unix::fs::symlink;
        let dir = Folder::new()?;
        let stage = dir.0.join("stage");
        let target = dir.0.join("target");
        fs::write(&stage, b"mine")?;
        symlink("missing", &target)?;
        assert_eq!(
            publish_with(&stage, &target, unsupported, move_new)
                .unwrap_err()
                .kind(),
            ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read_link(&target)?, Path::new("missing"));
        let other = dir.0.join("other");
        assert!(
            publish_with(
                &stage,
                &other,
                || {
                    fs::rename(&stage, dir.0.join("moved"))?;
                    symlink("moved", &stage)?;
                    unsupported()
                },
                move_new
            )
            .is_err()
        );
        assert!(!other.try_exists()?);
        assert!(stage.is_symlink());
        Ok(())
    }
}
