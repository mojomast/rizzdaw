//! Linux GNU project snapshots only. The move source is always a fixed child
//! of a newly created, pinned directory, never a caller-supplied file path.
//! Assumes a trusted kernel/filesystem and processes sharing the effective UID.

use std::ffi::{CString, OsStr, c_char, c_int, c_uint};
use std::fs::{self, File};
use std::io;
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, MetadataExt};
use std::path::{Path, PathBuf};

unsafe extern "C" {
    fn geteuid() -> c_uint;
    fn renameat2(
        from_dir: c_int,
        from: *const c_char,
        to_dir: c_int,
        to: *const c_char,
        flags: c_uint,
    ) -> c_int;
}

fn pinned(dir: &File) -> PathBuf {
    PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()))
}

fn matches_pin(path: &Path, pin: &File) -> io::Result<bool> {
    let named = fs::symlink_metadata(path)?;
    let held = pin.metadata()?;
    Ok((named.dev(), named.ino()) == (held.dev(), held.ino()))
}

fn owned(dir: &File) -> io::Result<bool> {
    let meta = dir.metadata()?;
    // SAFETY: no parameters or memory access by the caller.
    let uid = unsafe { geteuid() };
    Ok(meta.is_dir() && meta.uid() == uid)
}

fn private(dir: &File) -> io::Result<bool> {
    Ok(owned(dir)? && dir.metadata()?.mode() & 0o777 == 0o700)
}

#[must_use]
#[derive(Debug, PartialEq, Eq)]
pub enum Publication {
    Linked,
    Moved,
}

pub struct ProjectStage {
    parent: File,
    directory: File,
    name: PathBuf,
    initially_private: bool,
}

impl ProjectStage {
    /// Exclusively reserve a fresh staging directory. Even on mounts that
    /// ignore mkdir permissions, normal hard linking remains available.
    pub fn create(path: &Path) -> io::Result<Self> {
        let parent = File::open(path.parent().ok_or(io::ErrorKind::InvalidInput)?)?;
        // mkdir and open are separate. A parent writable by another principal
        // cannot establish exclusive provenance for a move, even with a UUID.
        let protected_parent = owned(&parent)? && parent.metadata()?.mode() & 0o022 == 0;
        let name = pinned(&parent).join(path.file_name().ok_or(io::ErrorKind::InvalidInput)?);
        fs::DirBuilder::new().mode(0o700).create(&name)?;
        if !fs::symlink_metadata(&name)?.is_dir() {
            return Err(io::Error::other("Project staging directory redirected"));
        }
        let directory = File::open(&name)?;
        if !matches_pin(&name, &directory)? || !directory.metadata()?.is_dir() {
            return Err(io::Error::other("Project staging directory changed"));
        }
        let initially_private = protected_parent && private(&directory)?;
        Ok(Self {
            parent,
            directory,
            name,
            initially_private,
        })
    }

    /// For save_atomic, verification and guarded cleanup while this pin lives.
    pub fn file(&self) -> PathBuf {
        pinned(&self.directory).join("verified.rizz")
    }

    pub fn publish(&self, pin: &File, leaf: &OsStr) -> io::Result<Publication> {
        self.publish_with(pin, leaf, |src, dst| fs::hard_link(src, dst), || Ok(()))
    }

    fn publish_with(
        &self,
        pin: &File,
        leaf: &OsStr,
        link: impl FnOnce(&Path, &Path) -> io::Result<()>,
        before_move: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Publication> {
        if Path::new(leaf).file_name() != Some(leaf) {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let file = self.file();
        if !pin.metadata()?.is_file() || !matches_pin(&file, pin)? {
            return Err(io::Error::other("Project stage changed"));
        }
        match link(&file, &pinned(&self.parent).join(leaf)) {
            Ok(()) => return Ok(Publication::Linked),
            // Linux FAT can return EPERM. EACCES is not a capability signal.
            Err(e) if e.raw_os_error() == Some(1) || e.kind() == io::ErrorKind::Unsupported => (),
            Err(e) => return Err(e),
        }
        if !self.initially_private
            || !private(&self.directory)?
            || !matches_pin(&file, pin)?
            || !owned(&self.parent)?
            || self.parent.metadata()?.mode() & 0o022 != 0
            || pin.metadata()?.nlink() != 1
        {
            return Err(io::Error::other(
                "Hard links unavailable; cannot prove private project stage",
            ));
        }
        let target = CString::new(leaf.as_bytes())?;
        const RENAME_NOREPLACE: c_uint = 1;
        before_move()?;
        // SAFETY: both descriptors and both terminated leaf names are live.
        // Neither public directory path is resolved again. Never retry with
        // plain rename, even when the filesystem rejects NOREPLACE.
        if unsafe {
            renameat2(
                self.directory.as_raw_fd(),
                c"verified.rizz".as_ptr(),
                self.parent.as_raw_fd(),
                target.as_ptr(),
                RENAME_NOREPLACE,
            )
        } != 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Publication::Moved)
    }

    /// Best effort only; do not follow a renamed or substituted directory.
    pub fn remove_empty(self) {
        if matches_pin(&self.name, &self.directory).unwrap_or(false) {
            let _ = fs::remove_dir(&self.name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::ErrorKind;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Folder(PathBuf);
    impl Folder {
        fn new() -> io::Result<Self> {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let path = std::env::temp_dir().join(format!(
                "rizz-private-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::DirBuilder::new().mode(0o700).create(&path)?;
            Ok(Self(path))
        }

        fn stage(&self, name: &str, data: &[u8]) -> io::Result<(ProjectStage, File)> {
            let stage = ProjectStage::create(&self.0.join(name))?;
            fs::write(stage.file(), data)?;
            let pin = File::open(stage.file())?;
            Ok((stage, pin))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn unavailable(_: &Path, _: &Path) -> io::Result<()> {
        Err(io::Error::from_raw_os_error(1))
    }

    #[test]
    fn final_boundary_substitution_of_both_directory_names_cannot_redirect_move_or_cleanup()
    -> io::Result<()> {
        let dir = Folder::new()?;
        let parent = dir.0.join("original");
        fs::DirBuilder::new().mode(0o700).create(&parent)?;
        let stage = ProjectStage::create(&parent.join("stage"))?;
        fs::write(stage.file(), b"ours")?;
        let pin = File::open(stage.file())?;
        let relocated = dir.0.join("relocated");
        let result = stage.publish_with(&pin, OsStr::new("out.rizz"), unavailable, || {
            fs::rename(&parent, &relocated)?;
            fs::rename(relocated.join("stage"), relocated.join("private"))?;
            // Empty replacement tests the remove_empty identity guard.
            fs::create_dir(relocated.join("stage"))?;
            fs::create_dir_all(parent.join("stage"))?;
            fs::write(parent.join("stage/verified.rizz"), b"fake")
        })?;
        assert_eq!(result, Publication::Moved);
        stage.remove_empty();
        assert!(relocated.join("stage").is_dir());
        assert!(matches_pin(&relocated.join("out.rizz"), &pin)?);
        assert_eq!(fs::read(parent.join("stage/verified.rizz"))?, b"fake");
        assert!(!parent.join("out.rizz").try_exists()?);
        Ok(())
    }

    #[test]
    fn competitor_at_syscall_keeps_its_file_and_stage_can_retry() -> io::Result<()> {
        let dir = Folder::new()?;
        let (stage, pin) = dir.stage("stage", b"mine")?;
        let target = dir.0.join("out");
        let err = stage
            .publish_with(&pin, OsStr::new("out"), unavailable, || {
                fs::write(&target, b"theirs")
            })
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read(target)?, b"theirs");
        assert!(matches_pin(&stage.file(), &pin)?);
        assert_eq!(
            stage.publish_with(&pin, OsStr::new("retry"), unavailable, || Ok(()))?,
            Publication::Moved
        );
        assert_eq!(fs::read(dir.0.join("retry"))?, b"mine");
        Ok(())
    }

    #[test]
    fn directory_permissions_and_source_identity_gate_the_fallback() -> io::Result<()> {
        let dir = Folder::new()?;
        let (stage, pin) = dir.stage("stage", b"mine")?;
        assert!(ProjectStage::create(&dir.0.join("stage")).is_err());
        let reject = || {
            stage.publish_with(&pin, OsStr::new("out"), unavailable, || {
                panic!("move reached")
            })
        };
        stage
            .directory
            .set_permissions(fs::Permissions::from_mode(0o755))?;
        assert!(reject().is_err());
        stage
            .directory
            .set_permissions(fs::Permissions::from_mode(0o700))?;
        stage
            .parent
            .set_permissions(fs::Permissions::from_mode(0o770))?;
        assert!(reject().is_err());
        stage
            .parent
            .set_permissions(fs::Permissions::from_mode(0o700))?;
        fs::rename(stage.file(), dir.0.join("original"))?;
        fs::write(stage.file(), b"fake")?;
        assert!(reject().is_err());
        assert_eq!(fs::read(stage.file())?, b"fake");
        assert!(!dir.0.join("out").try_exists()?);
        Ok(())
    }

    #[test]
    fn dangling_target_and_unrelated_link_error_do_not_consume_source() -> io::Result<()> {
        let dir = Folder::new()?;
        let (stage, pin) = dir.stage("stage", b"mine")?;
        let name = OsStr::new("out");
        let err = stage
            .publish_with(
                &pin,
                name,
                |_, _| Err(ErrorKind::PermissionDenied.into()),
                || panic!("move reached"),
            )
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::PermissionDenied);
        symlink("missing", dir.0.join(name))?;
        let err = stage
            .publish_with(&pin, name, unavailable, || Ok(()))
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::AlreadyExists);
        assert_eq!(fs::read_link(dir.0.join(name))?, Path::new("missing"));
        assert!(matches_pin(&stage.file(), &pin)?);
        Ok(())
    }
}
