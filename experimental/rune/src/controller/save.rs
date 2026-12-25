//! Session-local permission to replace a project. A target may be adopted by
//! New, Save As, or a verified Open whose in-memory document provably matches
//! the file bytes: adoption re-reads the file, compares the parsed document
//! and pins it against outside writers. Interchange input, read-only files
//! and migrated documents fail closed and keep the explicit Save As flow.

use super::Controller;
use anyhow::Result;

#[cfg(any(unix, windows))]
pub use guarded::{SaveFlight, SaveTarget};

#[cfg(not(any(unix, windows)))]
pub enum SaveFlight {}

#[cfg(not(any(unix, windows)))]
impl SaveFlight {
    pub fn start(_: &mut Option<SaveTarget>, _: &mut Controller) -> Result<Self> {
        anyhow::bail!("Use Save As")
    }
    pub fn queue(&mut self, _: &mut Controller) {
        match *self {}
    }
    pub fn poll(&mut self, _: &mut Controller) -> Option<Result<SaveTarget>> {
        match *self {}
    }
}

// Stable std does not expose file IDs and hard-link counts everywhere.
#[cfg(not(any(unix, windows)))]
pub struct SaveTarget(());

#[cfg(not(any(unix, windows)))]
impl SaveTarget {
    pub(super) fn adopt_snapshot(
        ctl: &Controller,
        _: &std::path::Path,
        _: std::sync::Arc<rizz_core::Document>,
        _: &str,
    ) -> Result<Self> {
        Self::adopt(ctl)
    }
    pub fn adopt(_: &Controller) -> Result<Self> {
        anyhow::bail!("Cannot verify file identity here; use Save As")
    }

    pub fn save(&mut self, _: &mut Controller) -> Result<()> {
        anyhow::bail!("Use Save As")
    }
}

#[cfg(any(unix, windows))]
mod guarded {
    use std::fs::{self, File, Metadata};
    use std::io::{Read, Seek};
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Weak};

    use anyhow::{Context, ensure};
    use rizz_core::{Document, ProjectId};
    use rizz_persist::paths::hash_file;

    use super::super::{generated::Scratch, project};
    use super::{Controller, Result};

    const STALE: &str = "Project changed, moved or linked; use Save As";

    // Exact backups must stay beside their relative media. Group by the source
    // filename *and* project (Save As keeps the ID), then sort by capture UTC.
    // The short fingerprint is a display hint only, never ownership or permission.
    pub(super) fn backup_path(source: &Path, id: ProjectId, now: std::time::SystemTime) -> PathBuf {
        let mut family = blake3::Hasher::new();
        family.update(id.as_uuid().as_bytes());
        family.update(source.file_name().unwrap_or_default().as_encoded_bytes());
        let key = family.finalize().to_hex();

        // Leave room in a 255-byte component for a checkpoint of the backup
        // itself. Never interpolate path separators or control characters.
        let mut label = String::new();
        for c in source
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
        {
            let c = if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            };
            if label.len() + c.len_utf8() > 32 {
                break;
            }
            label.push(c);
        }
        let stamp = rizz_persist::autosave::format_utc_compact(now);
        source.with_file_name(format!(
            "Rune Backup {} [{}] {stamp} {}.rizz",
            label.trim(),
            &key[..12],
            ProjectId::new()
        ))
    }

    /// Open the target so it stays verifiable for the session.
    ///
    /// Unix pins the inode: an open handle keeps it from being recycled, and
    /// dev/ino plus link count, timestamps and content digest detect any
    /// outside interference after the fact.
    ///
    /// Windows instead *prevents* interference: sharing the file for reading
    /// only means no other open can write it and the name cannot be renamed,
    /// deleted or replaced while the pin is held. NTFS hard links cannot
    /// weaken this because sharing is enforced per file object, not per
    /// name. Filesystems that ignore share modes (some network drives) fall
    /// back to the same detection as Unix through the digest checks.
    #[cfg(unix)]
    fn pin(path: &Path) -> Result<File> {
        Ok(File::open(path)?)
    }

    #[cfg(windows)]
    fn pin(path: &Path) -> Result<File> {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        Ok(fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(path)?)
    }

    pub struct SaveTarget {
        path: PathBuf,
        // The output device may replace the cache without reopening the song.
        session: Weak<()>,
        saved: Arc<Document>,
        generation: Generation,
        #[cfg(test)]
        fail_final_digest: bool,
        // Dropped only inside the rename critical section; see save().
        #[cfg(windows)]
        pin: Option<File>,
    }

    // The disk owner must never borrow a Controller or a live plugin. The
    // history pointer can differ from the serialized live-plugin snapshot.
    struct CapturedSave {
        #[cfg(test)]
        fail_after_rename: bool,
        history: Arc<Document>,
        serialized: Arc<Document>,
        extensions: rizz_persist::Extensions,
        rate: u32,
        dirty: bool,
    }

    type Completion = Result<(SaveTarget, Arc<Document>)>;

    /// The worker exclusively owns the pin. Only its private reply channel
    /// can return that authority; a failed generation is never retried.
    pub struct SaveFlight {
        owner: Weak<()>,
        path: PathBuf,
        reply: std::sync::mpsc::Receiver<Completion>,
        queued: Option<Result<CapturedSave>>,
    }

    impl SaveFlight {
        pub fn start(slot: &mut Option<SaveTarget>, ctl: &mut Controller) -> Result<Self> {
            let capture = slot.as_ref().context(STALE)?.capture(ctl)?;
            Self::spawn(slot.take().context(STALE)?, capture)
        }

        fn spawn(mut target: SaveTarget, capture: CapturedSave) -> Result<Self> {
            let (send, reply) = std::sync::mpsc::channel();
            let flight = Self {
                owner: target.session.clone(),
                path: target.path.clone(),
                reply,
                queued: None,
            };
            std::thread::Builder::new()
                .name("rune-save".into())
                .spawn(move || {
                    let result = target.publish(capture).map(|doc| (target, doc));
                    let _ = send.send(result);
                })
                .context("Cannot start save worker")?;
            Ok(flight)
        }

        fn owns(&self, ctl: &Controller) -> bool {
            self.path == ctl.source()
                && self
                    .owner
                    .ptr_eq(&Arc::downgrade(&ctl.history.save_session))
        }

        /// Keep only the last explicit request, never edits made after it.
        pub fn queue(&mut self, ctl: &mut Controller) {
            self.queued = Some(if self.owns(ctl) {
                CapturedSave::new(ctl)
            } else {
                Err(anyhow::anyhow!(STALE))
            });
        }

        /// None means still pending. Consume the flight on either terminal result.
        pub fn poll(&mut self, ctl: &mut Controller) -> Option<Result<SaveTarget>> {
            use std::sync::mpsc::TryRecvError;
            let result = match self.reply.try_recv() {
                Ok(result) => result,
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => {
                    Err(anyhow::anyhow!("Save worker stopped unexpectedly"))
                }
            };
            let (target, committed) = match result {
                Ok(pair) => pair,
                Err(error) => {
                    // Failure may follow rename. Even an undo to the old
                    // saved marker can no longer prove the disk contents.
                    if self.owns(ctl) {
                        ctl.history.inner.mark_unsaved();
                    }
                    return Some(Err(error));
                }
            };
            if let Err(error) = target.acknowledge(ctl, &committed) {
                return Some(Err(error));
            }
            let Some(next) = self.queued.take() else {
                return Some(Ok(target));
            };
            let mut next = match next {
                Ok(next) => next,
                Err(error) => return Some(Err(error)),
            };
            // Rebase the no-op check on the newly acknowledged generation.
            next.dirty = !Arc::ptr_eq(&next.history, &committed);
            match Self::spawn(target, next) {
                Ok(flight) => {
                    *self = flight;
                    None
                }
                Err(error) => Some(Err(error)),
            }
        }
    }

    impl CapturedSave {
        fn new(ctl: &mut Controller) -> Result<Self> {
            ctl.commit_plugin_changes()?;
            Ok(Self {
                #[cfg(test)]
                fail_after_rename: false,
                history: ctl.project().clone(),
                serialized: ctl.captured_project()?,
                extensions: ctl.extensions().clone(),
                rate: ctl.render_rate(),
                dirty: ctl.undo_stack().is_dirty(),
            })
        }
    }

    struct Generation {
        // Pin the inode: deleting and recreating identical bytes must not pass
        // even if the filesystem would otherwise recycle its inode number.
        // Windows prevents writes through the target pin instead, so staged
        // generations only need the metadata and digest.
        #[cfg(unix)]
        file: File,
        stamp: Metadata,
        digest: String,
        // At most one retry receipt. Replacing the source generation forgets
        // it automatically. Never discover candidates by scanning filenames.
        #[cfg(unix)]
        retry: Option<BackupReceipt>,
    }

    // Stable Windows std cannot establish independent file IDs and link
    // counts. Keep making fresh copies there rather than guessing ownership.
    #[cfg(unix)]
    struct BackupReceipt {
        path: PathBuf,
        stamp: Metadata,
    }

    #[cfg(unix)]
    impl BackupReceipt {
        fn matches(&self) -> bool {
            use std::os::unix::fs::MetadataExt;
            fs::symlink_metadata(&self.path).is_ok_and(|m| {
                m.is_file()
                    && m.nlink() == 1
                    && m.dev() == self.stamp.dev()
                    && m.ino() == self.stamp.ino()
                    && m.len() == self.stamp.len()
                    && m.ctime() == self.stamp.ctime()
                    && m.ctime_nsec() == self.stamp.ctime_nsec()
            })
        }
    }

    impl Generation {
        fn capture(path: &Path, saved: &Arc<Document>) -> Result<Self> {
            ensure!(fs::symlink_metadata(path)?.is_file(), STALE);
            #[cfg(unix)]
            let file = pin(path)?;
            #[cfg(unix)]
            let stamp = file.metadata()?;
            // Generations are pinned through the target's share-pin instead;
            // the staged file is short-lived and verified by digest.
            #[cfg(windows)]
            let stamp = fs::metadata(path)?;
            let (loaded, digest) = project::read_session(path, true)?;
            ensure!(loaded.document == *saved, STALE);
            let generation = Self {
                #[cfg(unix)]
                file,
                stamp,
                digest: digest.context(STALE)?,
                #[cfg(unix)]
                retry: None,
            };
            generation.check(path)?;
            Ok(generation)
        }

        fn check_identity(&self, path: &Path) -> Result<()> {
            let m = fs::symlink_metadata(path)?;
            ensure!(
                m.is_file()
                    && !m.permissions().readonly()
                    && m.len() == self.stamp.len()
                    && m.modified()? == self.stamp.modified()?
                    && self.platform_identity(&m)
                    && rizz_persist::paths::canonical_path(path)? == path,
                STALE
            );
            Ok(())
        }

        #[cfg(unix)]
        fn platform_identity(&self, m: &Metadata) -> bool {
            use std::os::unix::fs::MetadataExt;
            m.nlink() == 1
                && m.dev() == self.stamp.dev()
                && m.ino() == self.stamp.ino()
                && m.ctime() == self.stamp.ctime()
                && m.ctime_nsec() == self.stamp.ctime_nsec()
        }

        // The share-pin prevents modification, hard-link aliased or not, so a
        // link count adds nothing; size and mtime remain as defense in depth
        // for filesystems that do not enforce sharing.
        #[cfg(windows)]
        fn platform_identity(&self, _: &Metadata) -> bool {
            true
        }

        fn check(&self, path: &Path) -> Result<()> {
            self.check_identity(path)?;
            ensure!(hash_file(path)? == self.digest, STALE);
            self.check_identity(path)
        }
    }

    impl SaveTarget {
        // A current-schema container can have different JSON whitespace or
        // compression from our writer. Back up the exact generation we opened,
        // not a re-encoding. Copy to a new inode so old handles cannot change it.
        fn backup(&mut self) -> Result<PathBuf> {
            #[cfg(unix)]
            if let Some(receipt) = &self.generation.retry
                && receipt.matches()
                && hash_file(&receipt.path).is_ok_and(|d| d == self.generation.digest)
                && receipt.matches()
            {
                return Ok(receipt.path.clone());
            }
            let destination = backup_path(
                &self.path,
                self.saved.meta().id,
                std::time::SystemTime::now(),
            );
            #[cfg(unix)]
            let mut input = &self.generation.file;
            #[cfg(windows)]
            let mut input = self.pin.as_ref().context(STALE)?;
            input.rewind()?;
            let (stage, mut output) = Scratch::create(
                self.path
                    .with_file_name(format!(".rune-backup-{}.tmp", ProjectId::new())),
            )?;
            let len = self.generation.stamp.len();
            ensure!(
                std::io::copy(&mut input.take(len), &mut output)? == len,
                STALE
            );
            output.sync_all()?;
            #[cfg(unix)]
            let published = output.metadata().ok();
            drop(output);
            ensure!(hash_file(&stage.path)? == self.generation.digest, STALE);
            stage.verify()?;
            fs::hard_link(&stage.path, &destination).context("Publishing project backup")?;
            stage.verify_at(&destination)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                // Removing the scratch link changes ctime. Record the new
                // stamp only if it still names the published scratch inode.
                drop(stage);
                self.generation.retry = published.and_then(|original| {
                    let stamp = fs::symlink_metadata(&destination).ok()?;
                    (stamp.is_file()
                        && stamp.nlink() == 1
                        && stamp.dev() == original.dev()
                        && stamp.ino() == original.ino()
                        && stamp.len() == len)
                        .then(|| BackupReceipt {
                            path: destination.clone(),
                            stamp,
                        })
                });
            }
            Ok(destination)
        }

        /// Call only when the in-memory document verifiably matches the file
        /// bytes: after create-new publication or a freshly verified open.
        pub fn adopt(ctl: &Controller) -> Result<Self> {
            let opened = ctl.history.opened_digest.as_ref().context(STALE)?;
            ensure!(!ctl.undo_stack().is_dirty(), STALE);
            Self::adopt_snapshot(ctl, ctl.source(), ctl.project().clone(), opened)
        }
        pub(in crate::controller) fn adopt_snapshot(
            ctl: &Controller,
            path: &Path,
            saved: Arc<Document>,
            digest: &str,
        ) -> Result<Self> {
            // A successful Save As must not grant in-place permission to a
            // recovery, backup or interrupted stage name rejected on reopen.
            let name = path.file_name().and_then(|s| s.to_str()).context(STALE)?;
            let name = name.to_ascii_lowercase();
            // project::publish can leave a complete verified.rizz inside its
            // private directory if interrupted before the public link.
            let interrupted = name == "verified.rizz"
                && path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(|s| s.to_str())
                    .is_some_and(|folder| folder.to_ascii_lowercase().starts_with(".rune-"));
            ensure!(
                !interrupted
                    && !name.contains(".rune_")
                    && !name.starts_with(".rune-")
                    && !name.starts_with("rune backup ")
                    && !name.starts_with("autosave-"),
                STALE
            );
            ensure!(
                path.extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("rizz")),
                STALE
            );
            // On Windows pin before capture so even an equal-size replacement
            // cannot slip between the last digest check and acquiring the pin.
            #[cfg(windows)]
            let pin = Some(pin(path).context(STALE)?);
            let generation = Generation::capture(path, &saved).context(STALE)?;
            ensure!(generation.digest == digest, STALE);
            Ok(Self {
                path: path.to_owned(),
                session: Arc::downgrade(&ctl.history.save_session),
                generation,
                #[cfg(test)]
                fail_final_digest: false,
                #[cfg(windows)]
                pin,
                saved,
            })
        }

        fn check_owner(&self, ctl: &Controller) -> Result<()> {
            ensure!(
                self.path == ctl.source()
                    && self
                        .session
                        .ptr_eq(&Arc::downgrade(&ctl.history.save_session)),
                STALE
            );
            Ok(())
        }

        fn capture(&self, ctl: &mut Controller) -> Result<CapturedSave> {
            self.check_owner(ctl)?;
            CapturedSave::new(ctl)
        }

        pub fn save(&mut self, ctl: &mut Controller) -> Result<()> {
            let capture = self.capture(ctl)?;
            // Once rename succeeds, Undo cannot safely restore the previous
            // clean marker, even if sync, re-pinning or verification fails.
            let committed = self.publish_with(capture, || ctl.history.inner.mark_unsaved())?;
            self.acknowledge(ctl, &committed)
        }

        fn acknowledge(&self, ctl: &mut Controller, committed: &Arc<Document>) -> Result<()> {
            self.check_owner(ctl)?;
            ctl.history.inner.mark_saved_snapshot(committed);
            Ok(())
        }

        // Exclusive access to the target serializes disk generations. Return
        // the committed history identity only after all verification succeeds.
        fn publish(&mut self, capture: CapturedSave) -> Result<Arc<Document>> {
            // The worker has no controller; SaveFlight::poll handles errors.
            self.publish_with(capture, || {})
        }

        fn publish_with(
            &mut self,
            capture: CapturedSave,
            on_replaced: impl FnOnce(),
        ) -> Result<Arc<Document>> {
            let CapturedSave {
                history,
                serialized: saved,
                extensions,
                rate,
                dirty,
                #[cfg(test)]
                fail_after_rename,
            } = capture;
            let path = &self.path;
            project::admission(&history, rate, path)?;
            self.generation.check(path).context(STALE)?;
            if !dirty && saved == self.saved {
                return Ok(history);
            }

            // Both generations are verified and published create-new as
            // siblings so relative media still resolves.
            let backup = self.backup()?;
            let path = &self.path;
            project::admission(&history, rate, path)?;
            let staged = project::publish(
                path,
                &path.with_file_name(format!(".rune-save-{}.rizz", ProjectId::new())),
                &saved,
                &extensions,
            )?;
            #[cfg(windows)]
            let staged_pin = pin(&staged)?;
            let mut next = Generation::capture(&staged, &saved)?;
            // Only final verification reads this digest after capture. Leave the
            // staged bytes, identity checks and real replacement untouched.
            #[cfg(test)]
            if std::mem::take(&mut self.fail_final_digest) {
                next.digest.clear();
            }
            #[cfg(unix)]
            let dir = File::open(path.parent().context(STALE)?)?;
            #[cfg(unix)]
            dir.sync_all()?;

            // std rename is not compare-and-swap. Keep all slow work outside
            // the final check/rename window. Never unlink an untrusted path on
            // failure: a verified staged copy may remain for recovery.
            ensure!(hash_file(&backup)? == self.generation.digest, STALE);
            #[cfg(unix)]
            if let Some(receipt) = &self.generation.retry {
                ensure!(receipt.matches(), STALE);
            }
            let _guard = rizz_persist::save::try_guard_replacement(path, &self.generation.digest)
                .context(STALE)?;
            next.check_identity(&staged)?;
            self.generation.check_identity(path)?;
            #[cfg(windows)]
            {
                // The pin blocks our own replace: renaming over the target and
                // renaming the pinned staged file both need delete sharing.
                // The window is microscopic, the staged content is verified
                // above and the digest is re-verified on the re-pinned target.
                drop(staged_pin);
                drop(self.pin.take());
            }
            fs::rename(&staged, path)?;
            on_replaced();
            #[cfg(windows)]
            {
                self.pin = Some(pin(path)?);
                // Rename keeps the staged file's own write time, so refresh the
                // identity stamp before trusting comparisons again.
                next.stamp = fs::metadata(path)?;
                next.check(path).context(STALE)?;
            }
            #[cfg(unix)]
            {
                dir.sync_all()?;
                // Rename changes ctime. Refresh only from the pinned staged file.
                next.stamp = next.file.metadata()?;
                next.check(path).context(STALE)?;
            }
            // Per-capture fault: real replacement, no successful worker reply.
            #[cfg(test)]
            ensure!(!fail_after_rename, "injected post-rename failure");
            self.generation = next;
            self.saved = saved;
            Ok(history)
        }
    }

    #[cfg(test)]
    #[test]
    fn failed_final_verification_keeps_undo_to_old_snapshot_dirty() -> Result<()> {
        let dir = super::tests::Folder::new()?;
        let path = Controller::create(&dir.0.join("verification.rizz"))?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        let original = ctl.project().clone();
        assert!(!ctl.undo_stack().is_dirty());
        ctl.set_tempo(147.)?;
        let replacement = ctl.project().clone();
        target.fail_final_digest = true;
        assert!(target.save(&mut ctl).is_err());
        assert!(ctl.undo_stack().is_dirty());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &original));
        // Prove the fault happened after replacement, not during staging.
        assert_eq!(
            Controller::open_preserving(&path, true)?.project(),
            &replacement
        );
        assert!(
            ctl.undo_stack().is_dirty(),
            "Undo must not authorize a clean close"
        );
        assert!(ctl.redo()? && ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[cfg(all(test, unix))]
    #[test]
    fn blocked_replacement_preserves_the_known_clean_snapshot() -> Result<()> {
        let dir = super::tests::Folder::new()?;
        let path = Controller::create(&dir.0.join("busy.rizz"))?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        let digest = hash_file(&path)?;
        let busy = rizz_persist::save::try_guard_replacement(&path, &digest)?;
        ctl.set_tempo(147.)?;
        assert!(target.save(&mut ctl).is_err());
        drop(busy);
        assert_eq!(hash_file(&path)?, digest);
        assert!(ctl.undo()? && !ctl.undo_stack().is_dirty());
        assert!(ctl.redo()?);
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn queued_save_failure_preserves_newer_edits_and_only_proven_clean_markers() -> Result<()> {
        use std::time::{Duration, Instant};

        #[derive(Clone, Copy, Debug)]
        enum Fault {
            FirstPublication,
            QueuedPublication,
            QueuedCapture,
        }
        for fault in [
            Fault::FirstPublication,
            Fault::QueuedPublication,
            Fault::QueuedCapture,
        ] {
            let dir = super::tests::Folder::new()?;
            let path = Controller::create(&dir.0.join("queued.rizz"))?;
            let mut ctl = Controller::open_preserving(&path, true)?;
            let target = SaveTarget::adopt(&ctl)?;
            let original = ctl.project().clone();
            let track = original.tracks()[0].id();
            ctl.rename_track(track, "First")?;
            let first = ctl.project().clone();
            let mut capture = target.capture(&mut ctl)?;
            capture.fail_after_rename = matches!(fault, Fault::FirstPublication);
            let mut flight = SaveFlight::spawn(target, capture)?;

            // Only poll can start the second writer, even if the first already finished.
            ctl.rename_track(track, "Queued")?;
            let queued = ctl.project().clone();
            flight.queue(&mut ctl);
            match fault {
                Fault::FirstPublication => (),
                Fault::QueuedPublication => {
                    flight
                        .queued
                        .as_mut()
                        .unwrap()
                        .as_mut()
                        .unwrap()
                        .fail_after_rename = true;
                }
                Fault::QueuedCapture => {
                    flight.queued = Some(Err(anyhow::anyhow!("injected capture failure")));
                }
            }
            ctl.rename_track(track, "Still editing")?;
            let newer = ctl.project().clone();
            let deadline = Instant::now() + Duration::from_secs(10);
            let error = loop {
                if let Some(result) = flight.poll(&mut ctl) {
                    break result.err().context("unexpected successful save")?;
                }
                ensure!(Instant::now() < deadline, "save timed out: {fault:?}");
                std::thread::yield_now();
            };
            let capture_failed = matches!(fault, Fault::QueuedCapture);
            assert_eq!(
                error.to_string(),
                if capture_failed {
                    "injected capture failure"
                } else {
                    "injected post-rename failure"
                }
            );
            let disk = Controller::open_preserving(&path, true)?;
            let expected = if matches!(fault, Fault::QueuedPublication) {
                &queued
            } else {
                &first
            };
            assert_eq!(disk.project(), expected, "{fault:?}");
            assert!(Arc::ptr_eq(ctl.project(), &newer) && ctl.undo_stack().is_dirty());
            for snapshot in [&queued, &first, &original] {
                assert!(ctl.undo()? && Arc::ptr_eq(ctl.project(), snapshot));
                // A failed capture never started worker two. Only then does
                // the first acknowledgement still describe a proven save.
                let clean = capture_failed && Arc::ptr_eq(snapshot, &first);
                assert_eq!(ctl.undo_stack().is_dirty(), !clean, "{fault:?}");
            }
        }
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn disconnected_worker_invalidates_only_its_own_saved_marker() -> Result<()> {
        let dir = super::tests::Folder::new()?;
        let path = Controller::create(&dir.0.join("disconnect.rizz"))?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut other = Controller::open_preserving(&path, true)?;
        let disconnected = || SaveFlight {
            owner: Arc::downgrade(&ctl.history.save_session),
            path: path.clone(),
            reply: std::sync::mpsc::channel().1,
            queued: None,
        };
        assert!(disconnected().poll(&mut other).unwrap().is_err());
        assert!(!other.undo_stack().is_dirty());
        let mut job = disconnected();
        assert!(job.poll(&mut ctl).unwrap().is_err());
        assert!(ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[cfg(test)]
    #[test]
    fn worker_commit_keeps_later_edit_dirty_and_refuses_another_session() -> Result<()> {
        use std::sync::mpsc;
        let dir = super::tests::Folder::new()?;
        let path = Controller::create(&dir.0.join("song.rizz"))?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_tempo(147.)?;
        let snapshot = target.capture(&mut ctl)?;
        let (allow, wait) = mpsc::sync_channel(0);
        let worker = std::thread::spawn(move || -> Result<_> {
            wait.recv()?;
            let committed = target.publish(snapshot)?;
            Ok((target, committed))
        });
        ctl.set_tempo(151.)?;
        allow.send(())?;
        let (mut target, committed) = worker.join().expect("save worker")?;
        let mut other = Controller::open_preserving(&path, true)?;
        assert_eq!(other.project().tempo().get(), 147.);
        other.set_tempo(162.)?;
        assert!(target.acknowledge(&mut other, &committed).is_err());
        assert!(other.undo_stack().is_dirty());
        drop(other);
        target.acknowledge(&mut ctl, &committed)?;
        assert_eq!(ctl.project().tempo().get(), 151.);
        assert!(ctl.undo_stack().is_dirty());
        assert!(ctl.undo()? && !ctl.undo_stack().is_dirty());
        assert!(ctl.redo()? && ctl.undo_stack().is_dirty());
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        assert_eq!(Controller::open(&path, true)?.project().tempo().get(), 151.);
        Ok(())
    }
}

#[cfg(all(test, any(unix, windows)))]
mod tests {
    mod probe;

    use super::*;
    use rizz_core::ProjectId;
    use std::fs;
    use std::path::PathBuf;

    pub(super) struct Folder(pub(super) PathBuf);

    impl Folder {
        pub(super) fn new() -> Result<Self> {
            let dir = std::env::temp_dir().join(format!("rune-save-{}", ProjectId::new()));
            fs::create_dir(&dir)?;
            Ok(Self(dir))
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn save_as_replaced_before_adoption_keeps_dirty_original() -> Result<()> {
        let folder = Folder::new()?;
        let original = Controller::create(&folder.0.join("original.rizz"))?;
        let mut ctl = Controller::open_preserving(&original, true)?;
        ctl.set_tempo(149.)?;
        let snapshot = ctl.captured_project()?;
        let (path, digest) = crate::controller::project::publish_generation(
            &original,
            &folder.0.join("copy.rizz"),
            &snapshot,
            ctl.extensions(),
        )?;
        // Same document, different valid container bytes. A parsed document
        // comparison alone cannot establish the writer's generation.
        let mut json = rizz_persist::container::decode(&fs::read(&path)?)?;
        json.push(b' ');
        fs::write(&path, rizz_persist::container::encode_with_level(&json, 1)?)?;
        assert!(ctl.finish_save_as(path, snapshot, digest).is_err());
        assert_eq!(ctl.source(), original);
        assert!(ctl.undo_stack().is_dirty());
        assert!(
            ctl.save_as_verified(&folder.0.join("retry.rizz"))?
                .is_some()
        );
        assert!(!ctl.undo_stack().is_dirty());
        Ok(())
    }

    #[test]
    fn backup_names_group_long_save_as_siblings_and_leave_checkpoint_room() {
        use std::time::{Duration, UNIX_EPOCH};
        let id = ProjectId::new();
        let stem = format!("Take\n{}", "音".repeat(60));
        let source = PathBuf::from("Songs").join(format!("{stem}A.rizz"));
        let other = source.with_file_name(format!("{stem}B.rizz"));
        let a = guarded::backup_path(&source, id, UNIX_EPOCH);
        let b = guarded::backup_path(&source, id, UNIX_EPOCH + Duration::from_millis(1));
        assert_eq!(a.parent(), source.parent());
        assert!(a < b);
        assert_ne!(a, guarded::backup_path(&source, id, UNIX_EPOCH));
        let name = a.file_name().unwrap().to_str().unwrap();
        assert!(name.starts_with("Rune Backup Take_音"));
        assert!(name.contains("19700101T000000000Z"));
        assert!(format!("{name}.rune_{id}_{}_{id}.rizz", u128::MAX).len() <= 255);
        let group = |p: &std::path::Path| p.to_str().unwrap().split_once(']').unwrap().0.to_owned();
        assert_eq!(group(&a), group(&b));
        assert_ne!(
            group(&a),
            group(&guarded::backup_path(&other, id, UNIX_EPOCH))
        );
        assert_ne!(
            group(&a),
            group(&guarded::backup_path(&source, ProjectId::new(), UNIX_EPOCH))
        );
    }

    #[cfg(unix)]
    fn backups(folder: &Folder) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for entry in fs::read_dir(&folder.0)? {
            let entry = entry?;
            if entry
                .file_name()
                .to_string_lossy()
                .starts_with("Rune Backup ")
            {
                paths.push(entry.path());
            }
        }
        Ok(paths)
    }

    #[cfg(unix)]
    #[test]
    fn busy_writer_retries_share_one_backup_until_commit() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("original.rizz"))?;
        let original = fs::read(&path)?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_tempo(151.)?;
        let digest = rizz_persist::paths::hash_file(&path)?;
        let busy = rizz_persist::save::try_guard_replacement(&path, &digest)?;
        for _ in 0..3 {
            assert!(target.save(&mut ctl).is_err());
            assert!(ctl.undo_stack().is_dirty());
            assert_eq!(fs::read(&path)?, original);
        }
        drop(busy);
        target.save(&mut ctl)?;
        let first = backups(&folder)?;
        assert_eq!(first.len(), 1);
        assert_eq!(fs::read(&first[0])?, original);
        let next = fs::read(&path)?;
        assert_ne!(next, original);
        ctl.set_tempo(155.)?;
        target.save(&mut ctl)?;
        let all = backups(&folder)?;
        assert_eq!(all.len(), 2);
        assert_eq!(
            fs::read(all.iter().find(|p| !first.contains(p)).unwrap())?,
            next
        );
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn retry_ignores_linked_and_modified_backups_without_cleanup() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("original.rizz"))?;
        let original = fs::read(&path)?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_tempo(151.)?;
        let digest = rizz_persist::paths::hash_file(&path)?;
        let busy = rizz_persist::save::try_guard_replacement(&path, &digest)?;
        assert!(target.save(&mut ctl).is_err());
        let first = backups(&folder)?.pop().unwrap();
        let alias = folder.0.join("other.rizz");
        fs::hard_link(&first, &alias)?;
        assert!(target.save(&mut ctl).is_err());
        let second = backups(&folder)?.into_iter().find(|p| p != &first).unwrap();
        let altered = vec![0; original.len()];
        fs::write(&second, &altered)?;
        drop(busy);
        target.save(&mut ctl)?;
        assert_eq!(fs::read(&first)?, original);
        assert_eq!(fs::read(alias)?, original);
        assert_eq!(fs::read(&second)?, altered);
        let third = backups(&folder)?
            .into_iter()
            .find(|p| p != &first && p != &second)
            .unwrap();
        assert_eq!(fs::read(third)?, original);
        Ok(())
    }

    #[test]
    fn noncanonical_container_saves_with_exact_independent_backup() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("original.rizz"))?;
        let mut json = rizz_persist::container::decode(&fs::read(&path)?)?;
        // Legal whitespace guarantees re-encoding cannot reproduce this input.
        json.extend_from_slice(b"\n   \n");
        let original = rizz_persist::container::encode_with_level(&json, 1)?;
        fs::write(&path, &original)?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        let before = ctl.project().clone();
        let old = fs::File::open(&path)?;
        ctl.set_tempo(151.)?;
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        let backup = fs::read_dir(&folder.0)?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
            .unwrap()
            .path();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_ne!(old.metadata()?.ino(), fs::metadata(&backup)?.ino());
        }
        drop(old);
        assert_eq!(fs::read(&backup)?, original);
        assert!(
            backup
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("Rune Backup original [")
        );
        let recovered = Controller::open(&backup, true)?;
        assert_eq!(recovered.project(), &before);
        assert!(SaveTarget::adopt(&recovered).is_err());
        assert_eq!(Controller::open(&path, true)?.project(), ctl.project());
        Ok(())
    }

    #[test]
    fn interrupted_save_as_preserves_edit_and_cannot_adopt_reserved_name() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("original.rizz"))?;
        let original = fs::read(&path)?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        ctl.set_tempo(159.)?;
        let edit = ctl.project().clone();
        let collision = path.with_file_name("Occupied.rizz");
        fs::write(&collision, b"another writer")?;
        let stage = folder.0.join(format!(".rune-{}", ProjectId::new()));
        fs::create_dir(&stage)?;
        let interrupted = stage.join("verified.rizz");
        fs::write(&interrupted, &original)?;
        let recovered = Controller::open_preserving(&interrupted, true)?;
        assert!(SaveTarget::adopt(&recovered).is_err());
        assert!(ctl.save_as_verified(&collision).is_err());
        assert_eq!(ctl.source(), path);
        assert!(ctl.undo_stack().is_dirty());
        assert!(std::sync::Arc::ptr_eq(ctl.project(), &edit));
        let reserved = path.with_file_name("Rune Backup My mix.rizz");
        assert!(ctl.save_as_verified(&reserved)?.is_none());
        assert_eq!(Controller::open(&reserved, true)?.project(), &edit);
        assert_eq!(fs::read(&path)?, original);
        assert_eq!(fs::read(&collision)?, b"another writer");
        assert_eq!(fs::read(&interrupted)?, original);
        Ok(())
    }

    #[test]
    fn competing_save_as_publishers_leave_one_complete_copy_and_one_dirty_session() -> Result<()> {
        let folder = Folder::new()?;
        let source = Controller::create(&folder.0.join("source.rizz"))?;
        let original = fs::read(&source)?;
        let dest = source.with_file_name("mix.rizz");
        let gate = std::sync::Barrier::new(2);
        let save = |tempo| -> Result<bool> {
            // Rendezvous before any fallible work can leave a peer waiting.
            gate.wait();
            let mut ctl = Controller::open_preserving(&source, true)?;
            ctl.set_tempo(tempo)?;
            let published = ctl.save_as(&dest).is_ok();
            assert_eq!(ctl.undo_stack().is_dirty(), !published);
            assert_eq!(ctl.source(), if published { &dest } else { &source });
            Ok(published)
        };
        let (first, second) = std::thread::scope(|scope| {
            let first = scope.spawn(|| save(123.));
            let second = save(156.);
            (first.join().unwrap(), second)
        });
        let first = first?;
        assert_ne!(first, second?);
        let reopened = Controller::open_preserving(&dest, true)?;
        assert_eq!(
            reopened.project().tempo().get(),
            if first { 123. } else { 156. }
        );
        assert_eq!(fs::read(&source)?, original);
        Ok(())
    }

    #[test]
    fn reopened_original_respects_busy_writer_then_saves_and_reopens() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("song.rizz"))?;
        let original = fs::read(&path)?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_pan(ctl.project().tracks()[0].id(), 0.5)?;
        let digest = rizz_persist::paths::hash_file(&path)?;
        let writer = rizz_persist::save::try_guard_replacement(&path, &digest)?;
        assert!(target.save(&mut ctl).is_err(), "overrode the active writer");
        assert!(ctl.undo_stack().is_dirty());
        assert_eq!(fs::read(&path)?, original);
        drop(writer);
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        assert_eq!(Controller::open(&path, true)?.project(), ctl.project());
        assert!(ctl.save_as(&path).is_err());
        Ok(())
    }

    #[test]
    fn reopened_recovery_and_backup_inputs_are_never_save_targets() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("song.rizz"))?;
        let owner = Controller::open_preserving(&path, true)?
            .project()
            .meta()
            .id;
        let id = ProjectId::new();
        // A legacy v4 token is valid, but a different owner is not. Refusing
        // Open must not be mistaken for testing refusal of in-place Save.
        let wrong = folder
            .0
            .join(format!("song.rizz.rune_{id}_172800_{id}.rizz"));
        fs::copy(&path, &wrong)?;
        let error = Controller::open_preserving(&wrong, true)
            .err()
            .expect("a mislabeled checkpoint must fail before adoption");
        assert!(error.to_string().contains("Checkpoint identity changed"));
        assert_eq!(fs::read(&wrong)?, fs::read(&path)?);
        for name in [
            format!("song.rizz.rune_{owner}_172800_{id}.rizz"),
            format!("Rune Backup {id}.rizz"),
            format!(".rune-save-{id}.rizz"),
            "autosave-20261217T201500000Z.rizz".into(),
        ] {
            let copy = folder.0.join(&name);
            fs::copy(&path, &copy)?;
            let ctl = Controller::open_preserving(&copy, true)?;
            assert_eq!(ctl.project().meta().id, owner);
            assert!(SaveTarget::adopt(&ctl).is_err(), "adopted {name}");
            assert_eq!(fs::read(&copy)?, fs::read(&path)?);
        }
        Ok(())
    }

    #[test]
    fn reopened_equal_document_different_bytes_does_not_gain_permission() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("song.rizz"))?;
        let original = fs::read(&path)?;
        let ctl = Controller::open(&path, true)?;
        let json = rizz_persist::project::to_json_bytes(
            ctl.project(),
            ctl.extensions(),
            &super::super::project::Builtins,
            true,
        )?;
        fs::write(&path, json)?;
        let changed = Controller::open_preserving(&path, true)?;
        assert_eq!(changed.project(), ctl.project());
        assert!(SaveTarget::adopt(&ctl).is_err(), "adopted different bytes");
        fs::write(&path, original)?;
        assert!(SaveTarget::adopt(&changed).is_err());
        Ok(())
    }

    #[test]
    fn save_as_keeps_original_and_independent_backup_and_advances_history() -> Result<()> {
        let folder = Folder::new()?;
        let original = Controller::create(&folder.0.join("original.rizz"))?;
        let before = fs::read(&original)?;
        let mut ctl = Controller::open(&original, true)?;
        ctl.save_as(&folder.0.join("working.rizz"))?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_pan(ctl.project().tracks()[0].id(), 0.5)?;
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        assert_eq!(
            super::super::project::load(ctl.source())?.document,
            *ctl.project()
        );
        let backup = fs::read_dir(&folder.0)?
            .flatten()
            .find(|e| e.file_name().to_string_lossy().starts_with("Rune Backup "))
            .unwrap();
        assert_eq!(fs::read(backup.path())?, before);
        assert!(ctl.undo()? && ctl.undo_stack().is_dirty());
        target.save(&mut ctl)?;
        assert_eq!(fs::read(ctl.source())?, before);
        assert_eq!(fs::read(original)?, before);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn same_length_external_edit_keeps_disk_and_dirty_history() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("new.rizz"))?;
        let mut ctl = Controller::open(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_pan(ctl.project().tracks()[0].id(), 0.25)?;
        let mut changed = fs::read(&path)?;
        changed[0] ^= 1;
        fs::write(&path, &changed)?;
        assert!(target.save(&mut ctl).is_err());
        assert!(ctl.undo_stack().is_dirty());
        assert_eq!(fs::read(&path)?, changed);
        Ok(())
    }

    // The share-pin prevents the outside write itself, so the save goes
    // through: nothing about the file ever changed.
    #[cfg(windows)]
    #[test]
    fn pinned_target_blocks_external_edit_and_save_proceeds() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("new.rizz"))?;
        let mut ctl = Controller::open(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        ctl.set_pan(ctl.project().tracks()[0].id(), 0.25)?;
        assert!(fs::write(&path, b"corrupted").is_err());
        assert!(fs::rename(&path, path.with_file_name("moved.rizz")).is_err());
        assert!(fs::remove_file(&path).is_err());
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        assert_eq!(super::super::project::load(&path)?.document, *ctl.project());
        Ok(())
    }

    #[test]
    fn guarded_save_survives_output_clock_replacement_but_not_reopen() -> Result<()> {
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("session.rizz"))?;
        let mut ctl = Controller::open_preserving(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        assert_eq!(ctl.render_rate(), 48_000);
        let old = std::sync::Arc::downgrade(&ctl.audio.cache);
        let backend = FakeBackend::new();
        backend.add_device(FakeDevice::new("usb", "USB"));
        backend.set_default(Some("usb"));
        backend.set_device_rate("usb", 44_100);
        ctl.replace_output(
            Some(rizz_audio_io::AudioSettings {
                sample_rate: Some(44_100),
                ..Default::default()
            }),
            Box::new(backend),
        )?;
        assert_eq!(ctl.render_rate(), 44_100);
        assert!(!old.ptr_eq(&std::sync::Arc::downgrade(&ctl.audio.cache)));
        let id = ctl.project().tracks()[0].id();
        ctl.set_pan(id, 0.25)?;
        assert!(ctl.undo()? && ctl.redo()?);
        target.save(&mut ctl)?;
        assert!(!ctl.undo_stack().is_dirty());
        let mut reopened = Controller::open_preserving(&path, true)?;
        assert_eq!(reopened.project().track(id).unwrap().pan(), 0.25);
        reopened.set_pan(id, -0.5)?;
        assert!(target.save(&mut reopened).is_err());
        assert!(reopened.undo_stack().is_dirty());
        assert_eq!(Controller::open(&path, true)?.project(), ctl.project());
        Ok(())
    }

    #[test]
    fn reject_reopened_session_and_dirty_adoption() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("new.rizz"))?;
        let mut ctl = Controller::open(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        let mut reopened = Controller::open(&path, true)?;
        assert!(target.save(&mut reopened).is_err());
        ctl.set_pan(ctl.project().tracks()[0].id(), -0.5)?;
        assert!(SaveTarget::adopt(&ctl).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn reject_missing_alias_and_replacement() -> Result<()> {
        let folder = Folder::new()?;
        let path = Controller::create(&folder.0.join("new.rizz"))?;
        let mut ctl = Controller::open(&path, true)?;
        let mut target = SaveTarget::adopt(&ctl)?;
        // A refused save must preserve a real pending change. Adopting a new
        // document starts clean and the filesystem operations below aren't edits.
        assert!(!ctl.undo_stack().is_dirty());
        ctl.set_pan(ctl.project().tracks()[0].id(), 0.25)?;
        assert!(ctl.undo_stack().is_dirty());
        let edited = ctl.project().clone();
        let moved = path.with_file_name("moved.rizz");
        fs::rename(&path, &moved)?;
        assert!(target.save(&mut ctl).is_err());
        assert!(ctl.undo_stack().is_dirty());
        assert!(!path.exists());
        std::os::unix::fs::symlink(&moved, &path)?;
        assert!(target.save(&mut ctl).is_err());
        assert!(ctl.undo_stack().is_dirty());
        fs::remove_file(&path)?;
        fs::hard_link(&moved, &path)?;
        assert!(target.save(&mut ctl).is_err());
        assert!(ctl.undo_stack().is_dirty());
        fs::remove_file(&path)?;
        fs::copy(&moved, &path)?;
        assert!(target.save(&mut ctl).is_err());
        assert_eq!(fs::read(&path)?, fs::read(moved)?);
        assert!(std::sync::Arc::ptr_eq(ctl.project(), &edited));
        assert!(ctl.undo_stack().is_dirty());
        Ok(())
    }
}
