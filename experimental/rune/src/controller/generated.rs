//! New generated audio belongs to a project family (including sibling Save As,
//! backups and recovery), never to a title or a filename prefix. The marker
//! permits create-new publication only. It never authorizes cleanup of media.
use super::project;
use anyhow::{Context, Result, ensure};
use rizz_core::{Document, MediaId, MediaRef, ProjectId};
use rizz_media::MediaCache;
use rizz_persist::paths::{canonical_path, relocate_media};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
};

const MARKER: &str = ".rune-owner";

fn folder_name(owner: ProjectId) -> String {
    format!("Rune Media {owner}")
}

fn plain(meta: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions and other reparse points need not be symlinks.
        if meta.file_attributes() & 0x400 != 0 {
            return false;
        }
    }
    !meta.is_symlink()
}

pub(super) fn regular(meta: &fs::Metadata) -> bool {
    plain(meta) && meta.is_file()
}

/// Hold the directory across worker dispatch and private-stage cleanup. On
/// Linux do IO through the open directory, on Windows deny delete sharing.
/// Only the ordinary canonical path ever enters the document.
pub(super) struct Destination {
    owner: ProjectId,
    path: PathBuf,
    io: PathBuf,
    #[cfg(any(unix, windows))]
    directory: File,
}

impl Destination {
    pub(super) fn new(source: &Path, owner: ProjectId, name: &str) -> Result<Self> {
        let root = canonical_path(source.parent().context("Missing project folder")?)?;
        Self::open(&root, owner, name, true)
    }

    /// Deferred drums already have a destination. Only the controller's
    /// identity-pinned pending prints may reach here; never claim a new folder
    /// from a saved media path or follow a redirected relative reference.
    pub(super) fn resume(owner: ProjectId, media: &MediaRef) -> Result<Self> {
        let (root, name) = Self::existing_root(owner, media)?;
        Self::open(&root, owner, &name, false)
    }

    /// Read-only ownership classification query for collection review:
    /// validates the same canonical owned folder, relative link and marker as
    /// [`Self::resume`] without exposing or returning a publication handle.
    pub(super) fn owns(owner: ProjectId, media: &MediaRef) -> bool {
        let Ok((root, name)) = Self::existing_root(owner, media) else {
            return false;
        };
        Self::open(&root, owner, &name, false).is_ok()
    }

    fn existing_root(owner: ProjectId, media: &MediaRef) -> Result<(PathBuf, String)> {
        let path = Path::new(media.path_absolute());
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .context("Invalid generated name")?
            .to_owned();
        let root = path
            .parent()
            .and_then(Path::parent)
            .context("Invalid generated path")?
            .to_path_buf();
        let relative = format!("{}/{name}", folder_name(owner));
        ensure!(
            root.is_absolute()
                && canonical_path(&root)? == root
                && path == root.join(folder_name(owner)).join(&name)
                && media.path_relative() == Some(relative.as_str()),
            "Generated media destination changed"
        );
        Ok((root, name))
    }

    fn validate_name(name: &str) -> Result<()> {
        let stem = name
            .strip_suffix(".wav")
            .context("Expected generated WAV")?;
        ensure!(
            !stem.is_empty()
                && stem
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b' ')),
            "Invalid generated media name"
        );
        Ok(())
    }

    /// Retry a no-replace collision without reopening the directory by name.
    #[cfg(feature = "manifold-experimental")]
    pub(super) fn set_name(&mut self, name: &str) -> Result<()> {
        Self::validate_name(name)?;
        self.path.set_file_name(name);
        self.io.set_file_name(name);
        Ok(())
    }

    fn open(root: &Path, owner: ProjectId, name: &str, create: bool) -> Result<Self> {
        Self::validate_name(name)?;
        let dir = root.join(folder_name(owner));
        let mut created = false;
        if create {
            #[cfg_attr(not(unix), allow(unused_mut))]
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
            match builder.create(&dir) {
                Ok(()) => created = true,
                Err(e) if e.kind() == ErrorKind::AlreadyExists => (),
                Err(e) => return Err(e).context("Creating project media folder"),
            }
        }
        let meta = fs::symlink_metadata(&dir)?;
        ensure!(
            plain(&meta) && meta.is_dir(),
            "Unsafe media folder: {}",
            dir.display()
        );
        #[cfg(unix)]
        let directory = File::open(&dir)?;
        #[cfg(windows)]
        let directory = {
            use std::os::windows::fs::OpenOptionsExt;
            File::options()
                .read(true)
                .share_mode(3)
                .custom_flags(0x0200_0000 | 0x0020_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
                .open(&dir)?
        };
        #[cfg(target_os = "linux")]
        let io = {
            use std::os::fd::AsRawFd;
            PathBuf::from(format!("/proc/self/fd/{}", directory.as_raw_fd()))
        };
        #[cfg(not(target_os = "linux"))]
        let io = dir.clone();
        let dest = Self {
            owner,
            path: dir.join(name),
            io: io.join(name),
            #[cfg(any(unix, windows))]
            directory,
        };
        dest.check_directory()?;
        if created {
            // Only the successful mkdir owns initialization. Never adopt an
            // existing unmarked folder, even if it looks empty.
            let mut file = File::create_new(io.join(MARKER))?;
            file.write_all(dest.marker().as_bytes())?;
            file.sync_all()?;
        }
        // A simultaneous first render may observe mkdir before marker sync.
        // Wait only for that short window; never repair another job's marker.
        for _ in 0..10 {
            match fs::symlink_metadata(io.join(MARKER)) {
                Err(e) if e.kind() == ErrorKind::NotFound => (),
                Ok(m) if regular(&m) && m.len() == 0 => (),
                _ => break,
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        dest.check()?;
        Ok(dest)
    }

    fn marker(&self) -> String {
        format!("Rune generated audio v1\n{}\n", self.owner)
    }

    fn check_directory(&self) -> Result<()> {
        let dir = self.path.parent().context("Missing media folder")?;
        let meta = fs::symlink_metadata(dir)?;
        ensure!(
            plain(&meta) && meta.is_dir() && canonical_path(dir)? == dir,
            "Generated media folder redirected: {}",
            dir.display()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            let pinned = self.directory.metadata()?;
            ensure!(
                (pinned.dev(), pinned.ino()) == (meta.dev(), meta.ino()),
                "Generated media folder replaced"
            );
        }
        #[cfg(windows)]
        ensure!(plain(&self.directory.metadata()?), "Unsafe media folder");
        Ok(())
    }

    pub(super) fn check(&self) -> Result<()> {
        self.check_directory()?;
        let path = self.io.with_file_name(MARKER);
        let expected = self.marker();
        let meta = fs::symlink_metadata(&path)
            .with_context(|| format!("Missing media owner: {}", self.path.display()))?;
        ensure!(
            regular(&meta) && meta.len() == expected.len() as u64,
            "Invalid project media owner"
        );
        let mut bytes = Vec::new();
        File::open(path)?
            .take(meta.len() + 1)
            .read_to_end(&mut bytes)?;
        ensure!(
            bytes == expected.as_bytes(),
            "Project media folder belongs to another project"
        );
        Ok(())
    }

    pub(super) fn absolute(&self) -> Result<&str> {
        self.path.to_str().context("Non-UTF-8 generated media path")
    }

    pub(super) fn relative(&self) -> String {
        format!(
            "{}/{}",
            folder_name(self.owner),
            self.path.file_name().unwrap().to_string_lossy()
        )
    }

    pub(super) fn io_path(&self) -> &Path {
        &self.io
    }

    pub(super) fn stage(self, media: MediaId, cache: Arc<MediaCache>) -> Result<(Pending, File)> {
        let (scratch, file) = self.scratch()?;
        Ok((
            Pending {
                scratch,
                dest: self,
                media,
                cache: Some(cache),
            },
            file,
        ))
    }

    pub(super) fn scratch(&self) -> Result<(Scratch, File)> {
        self.check()?;
        let path = self
            .io
            .with_file_name(format!(".rune-stage-{}.wav", MediaId::new()));
        Scratch::create(path)
    }
}

/// One random, create-new leaf directly under the pinned directory. Never
/// traverse a job subfolder during cleanup or unlink a public destination.
pub(super) struct Scratch {
    pub(super) path: PathBuf,
    pin: File,
}

impl Scratch {
    pub(super) fn create(path: PathBuf) -> Result<(Self, File)> {
        let pin = File::create_new(&path)?;
        let scratch = Self { path, pin };
        let writer = scratch.pin.try_clone()?;
        Ok((scratch, writer))
    }

    pub(super) fn verify(&self) -> Result<()> {
        self.verify_at(&self.path)
    }

    pub(super) fn verify_at(&self, path: &Path) -> Result<()> {
        Self::verify_file(&self.pin, path)
    }

    pub(super) fn verify_file(pin: &File, path: &Path) -> Result<()> {
        let current = fs::symlink_metadata(path)?;
        let original = pin.metadata()?;
        ensure!(regular(&current), "Unsafe generated audio stage");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                (current.dev(), current.ino()) == (original.dev(), original.ino()),
                "Generated stage replaced"
            );
        }
        #[cfg(not(unix))]
        ensure!(
            current.created()? == original.created()? && current.len() == original.len(),
            "Generated stage replaced"
        );
        Ok(())
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if self.verify().is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

/// Drop the scratch before its directory handle. A discarded render owns only
/// its private file and provisional cache entry, including after a failed apply.
pub(super) struct Pending {
    scratch: Scratch,
    dest: Destination,
    media: MediaId,
    cache: Option<Arc<MediaCache>>,
}

impl Drop for Pending {
    fn drop(&mut self) {
        if let Some(cache) = &self.cache {
            cache.evict(self.media);
        }
    }
}

impl Pending {
    pub(super) fn path(&self) -> &Path {
        &self.scratch.path
    }

    pub(super) fn admission(&self, doc: &Document, rate: u32, source: &Path) -> Result<u64> {
        let staged = relocate_media(doc, self.media, self.path(), Some(source));
        project::admission(&staged, rate, source)
    }

    pub(super) fn publish(
        mut self,
        media: &MediaRef,
        apply: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        self.dest.check()?;
        self.scratch.verify()?;
        ensure!(
            media.id() == self.media
                && media.path_absolute() == self.dest.absolute()?
                && rizz_media::to_hex(&rizz_media::hash_file(self.path())?)
                    == *media.content_hash(),
            "Generated audio changed before publication"
        );
        fs::hard_link(self.path(), self.dest.io_path())
            .with_context(|| format!("Publishing {}", self.dest.path.display()))?;
        self.dest.check()?;
        self.scratch.verify_at(self.dest.io_path())?;
        apply()?;
        self.cache = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::DocumentController;
    use rizzdaw_cli::Staging;

    fn blank(root: &Path) -> Result<DocumentController> {
        let path = DocumentController::create(&root.join("Original.rizz"))?;
        DocumentController::open(path, true)
    }

    #[test]
    fn over_budget_smf_preserves_generated_media_and_history() -> Result<()> {
        let temp = Staging::new(&std::env::temp_dir())?;
        let mut ctl = blank(temp.path())?;
        let track = ctl.project().tracks()[0].id();
        ctl.append_midi(track)?;
        ctl.set_track_locked(track, true)?;
        let locked = ctl.project().clone();
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let depth = ctl.undo_stack().undo_len();
        let remaining = ctl.import_remaining;
        let dir = temp.path().join(folder_name(before.meta().id));
        let snapshot = || -> Result<std::collections::BTreeMap<_, _>> {
            fs::read_dir(&dir)?
                .map(|entry| {
                    let entry = entry?;
                    Ok((entry.file_name(), rizz_media::hash_file(&entry.path())?))
                })
                .collect()
        };
        let original = snapshot()?;

        // Type 0, 480 PPQ. Hold 33 distinct keys for 122880 pulses (64 bars).
        let mut events = Vec::new();
        for key in 48..=80 {
            events.extend_from_slice(&[0, 0x90, key, 96]);
        }
        events.extend_from_slice(&[0x87, 0xc0, 0, 0x80, 48, 0]);
        for key in 49..=80 {
            events.extend_from_slice(&[0, 0x80, key, 0]);
        }
        events.extend_from_slice(&[0, 0xff, 0x2f, 0]);
        let mut raw = b"MThd\0\0\0\x06\0\0\0\x01\x01\xe0MTrk".to_vec();
        raw.extend_from_slice(&(events.len() as u32).to_be_bytes());
        raw.extend(events);
        let input = temp.path().join("held.mid");
        fs::write(&input, &raw)?;

        let err = ctl.import_midi(track, &input).unwrap_err();
        assert!(err.to_string().contains("Synth voice limit"), "{err}");
        assert_eq!(snapshot()?, original);
        assert_eq!(fs::read(input)?, raw);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), depth);
        assert_eq!(ctl.import_remaining, remaining);
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &locked));
        Ok(())
    }

    #[test]
    fn patterns_and_deferred_drums_survive_undo_save_as_and_folder_move() -> Result<()> {
        let temp = Staging::new(&std::env::temp_dir())?;
        let root = temp.path().join("Session");
        fs::create_dir(&root)?;
        let mut ctl = blank(&root)?;
        let track = ctl.project().tracks()[0].id();
        let legacy = root.join("Pattern-old.wav");
        fs::write(&legacy, b"unrelated original")?;
        ctl.append_midi(track)?;
        let first = ctl.project().clone();
        let first_path = PathBuf::from(first.media().values().next().unwrap().path_absolute());
        let first_bytes = fs::read(&first_path)?;
        ctl.save_as(&root.join("Another title.rizz"))?;
        ctl.append_midi(track)?;
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &first));
        assert!(ctl.redo()?);
        let beat = ctl.add_drum_track()?;
        let drum = ctl.project().tracks()[1].clips()[0].media();
        assert!(!Path::new(ctl.project().media()[&drum].path_absolute()).exists());
        ctl.save_as(&root.join("Final.rizz"))?;
        let folder = first_path.parent().unwrap();
        assert_eq!(folder.parent(), Some(canonical_path(&root)?.as_path()));
        assert_eq!(ctl.project().media().len(), 3);
        for media in ctl.project().media().values() {
            let path = Path::new(media.path_absolute());
            assert_eq!(path.parent(), Some(folder));
            assert_eq!(
                path,
                canonical_path(&root)?.join(media.path_relative().unwrap())
            );
            assert_eq!(
                &rizz_media::to_hex(&rizz_media::hash_file(path)?),
                media.content_hash()
            );
        }
        assert_eq!(fs::read(first_path)?, first_bytes);
        assert_eq!(fs::read(legacy)?, b"unrelated original");
        drop(ctl);
        let moved = temp.path().join("Moved");
        fs::rename(&root, &moved)?;
        let previous = DocumentController::open(moved.join("Another title.rizz"), true)?;
        assert_eq!(previous.project().media().len(), 1);
        let reopened = DocumentController::open(moved.join("Final.rizz"), true)?;
        assert_eq!(reopened.project().track(track).unwrap().clips().len(), 2);
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 121);
        Ok(())
    }

    #[test]
    fn unmarked_or_foreign_folder_rejects_edits_without_claiming_or_changing_history() -> Result<()>
    {
        let temp = Staging::new(&std::env::temp_dir())?;
        let mut ctl = blank(temp.path())?;
        let before = ctl.project().clone();
        let track = before.tracks()[0].id();
        let dir = temp.path().join(folder_name(before.meta().id));
        fs::create_dir(&dir)?;
        let marker = dir.join(MARKER);
        assert!(ctl.append_midi(track).is_err());
        assert!(!marker.exists());
        let foreign = format!("Rune generated audio v1\n{}\n", ProjectId::new());
        fs::write(&marker, &foreign)?;
        assert!(ctl.append_midi(track).is_err());
        assert!(ctl.add_drum_track().is_err());
        assert_eq!(fs::read_to_string(marker)?, foreign);
        assert_eq!(fs::read_dir(dir)?.count(), 1);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(!ctl.undo_stack().can_undo());
        Ok(())
    }

    #[test]
    fn concurrent_first_jobs_use_distinct_stages_and_one_owner() -> Result<()> {
        let temp = Staging::new(&std::env::temp_dir())?;
        let source = temp.path().join("First.rizz");
        let owner = ProjectId::new();
        let start = std::sync::Barrier::new(4);
        let paths = std::thread::scope(|scope| -> Result<Vec<PathBuf>> {
            let jobs: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| -> Result<PathBuf> {
                        start.wait();
                        let dest = Destination::new(&source, owner, "String test.wav")?;
                        let (stage, _writer) = dest.scratch()?;
                        Ok(stage.path.file_name().unwrap().into())
                    })
                })
                .collect();
            jobs.into_iter().map(|job| job.join().unwrap()).collect()
        })?;
        assert_eq!(
            paths.iter().collect::<std::collections::HashSet<_>>().len(),
            4
        );
        assert_eq!(
            fs::read_dir(temp.path().join(folder_name(owner)))?.count(),
            1
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn failed_job_does_not_remove_a_replacement_at_its_private_name() -> Result<()> {
        let temp = Staging::new(&std::env::temp_dir())?;
        let dest = Destination::new(
            &temp.path().join("Test.rizz"),
            ProjectId::new(),
            "Pattern-test.wav",
        )?;
        let (stage, writer) = dest.scratch()?;
        drop(writer);
        let path = stage.path.clone();
        fs::rename(&path, path.with_extension("old"))?;
        fs::write(&path, b"foreign")?;
        assert!(stage.verify().is_err());
        drop(stage);
        assert_eq!(fs::read(path)?, b"foreign");
        Ok(())
    }

    #[test]
    fn invalid_leaves_never_create_a_folder_or_escape_the_project() -> Result<()> {
        let temp = Staging::new(&std::env::temp_dir())?;
        let source = temp.path().join("Session.rizz");
        let owner = ProjectId::new();
        for leaf in [
            "../old.wav",
            "sub/old.wav",
            r"..\old.wav",
            "/old.wav",
            "C:old.wav",
            "old.wav:stream.wav",
        ] {
            assert!(Destination::new(&source, owner, leaf).is_err());
        }
        assert_eq!(fs::read_dir(temp.path())?.count(), 0);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_folder_or_marker_and_deferred_redirect_never_touch_external_files() -> Result<()> {
        use std::os::unix::fs::symlink;
        let temp = Staging::new(&std::env::temp_dir())?;
        let mut ctl = blank(temp.path())?;
        let owner = ctl.project().meta().id;
        let track = ctl.project().tracks()[0].id();
        let dir = temp.path().join(folder_name(owner));
        let other = temp.path().join("Other");
        fs::create_dir(&other)?;
        symlink(&other, &dir)?;
        assert!(ctl.append_midi(track).is_err());
        fs::remove_file(&dir)?;
        ctl.add_drum_track()?;
        let pending = crate::controller::drums::pending(ctl.project())?;
        let marker = dir.join(MARKER);
        fs::rename(&marker, other.join(MARKER))?;
        symlink(other.join(MARKER), &marker)?;
        assert!(ctl.append_midi(track).is_err());
        fs::rename(&dir, temp.path().join("Renamed"))?;
        symlink(&other, &dir)?;
        assert!(pending.publish().is_err());
        assert_eq!(fs::read_dir(other)?.count(), 1);
        Ok(())
    }
}
