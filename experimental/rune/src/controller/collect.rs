//! Portable copies. Only media paths change; never rebase the live undo stack.
use super::{DocumentController, generated, project};
use anyhow::{Context, Result, bail, ensure};
use rizz_core::{Document, MediaId, MediaRef, ProjectId};
use rizz_media::{ImportOptions, import::VerifiedSnapshot};
use rizz_persist::{
    Extensions,
    collect::{media_dir_for, project_name},
    paths::{
        MediaCheckError, MediaLocation, canonical_path, hash_file, relocate_media,
        resolve_verified_media,
    },
};
use std::{
    fs::{self, File},
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

impl DocumentController {
    /// Blocking copy of the current snapshot, including unsaved edits. The user
    /// chooses the parent, never a directory whose contents we can overwrite.
    pub fn collect_copy(&self, parent: &Path) -> Result<PathBuf> {
        ensure!(
            !self.plugin_changes_pending(),
            "Wait for pending plugin changes before collecting"
        );
        let doc = self.captured_project()?;
        let source = self.source();
        let ext = self.extensions();
        let rate = self.render_rate();
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("rune-collect".into())
                .spawn_scoped(scope, move || collect(&doc, source, ext, parent, rate))?
                .join()
                .map_err(|_| anyhow::anyhow!("Collect worker failed"))?
        })
    }
}

/// Verified, read-only state of one source media reference before a copy.
/// Produced by [`DocumentController::collection_review`]; never writes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReviewMediaState {
    /// Verified bytes at `path`, inside the project folder.
    Present { path: PathBuf },
    /// Verified bytes at `path`, outside the project folder.
    External { path: PathBuf, volume: String },
    /// A generated drum print still held in memory. Collection publishes it
    /// into the project's owned generated folder before copying.
    PendingPrint { path: PathBuf },
    /// Absent at both the project-relative and recorded absolute paths. The
    /// controller has no candidate-search facility; callers must not invent
    /// replacement candidates.
    Missing,
    /// The file exists, but its bytes differ from the recorded BLAKE3 hash.
    Changed { detail: String },
    /// The file exists, but reading it for verification failed.
    Unreadable { detail: String },
}

/// One verified media reference for the pre-collection review.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReviewMedia {
    /// Stable media identity.
    pub id: MediaId,
    /// Display filename (basename of the relative path when present).
    pub basename: String,
    /// Path the controller verified, or the recorded path when missing.
    pub source_path: String,
    /// Recorded BLAKE3 content hash.
    pub content_hash: String,
    /// Verified or failed state.
    pub state: ReviewMediaState,
    /// Proven generated-media producer when the file is at an app-owned
    /// generated location for this project family; `None` otherwise. MediaRef
    /// stores no provenance flag, so imported/recorded sources stay `None`,
    /// and a collected copy's renamed members cannot be proven generated.
    pub generated: Option<&'static str>,
}

/// Result of [`DocumentController::collection_review`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CollectionReview {
    /// Every media reference in the captured snapshot, ordered by path then id.
    pub items: Vec<ReviewMedia>,
    /// Existing admission refusal (for example the snapshot budget) when
    /// media verification itself did not fail first.
    pub admission_error: Option<String>,
}

impl DocumentController {
    /// Verify every source media reference for a collection copy without
    /// copying, publishing, adopting or mutating anything. Reads the same
    /// captured snapshot and admission rules as [`Self::collect_copy`].
    /// Hashes and reads files synchronously; callers on a UI thread accept the
    /// same blocking cost as collection itself.
    pub fn collection_review(&self) -> Result<CollectionReview> {
        ensure!(
            !self.plugin_changes_pending(),
            "Wait for pending plugin changes before collecting"
        );
        let doc = self.captured_project()?;
        let source = self.source();
        let root = source.parent().and_then(|dir| canonical_path(dir).ok());
        let pending = super::drums::pending_ids(doc.as_ref());
        let mut items = Vec::with_capacity(doc.media().len());
        for media in doc.media().values() {
            let basename = display_basename(media);
            let is_pending = pending.contains(&media.id());
            let (state, source_path, resolved) = if is_pending {
                (
                    ReviewMediaState::PendingPrint {
                        path: PathBuf::from(media.path_absolute()),
                    },
                    media.path_absolute().to_owned(),
                    None,
                )
            } else {
                match resolve_verified_media(media, Some(source)) {
                    Ok(MediaLocation::Relative(path)) | Ok(MediaLocation::Absolute(path)) => {
                        let inside = root.as_ref().is_some_and(|root| {
                            matches!(canonical_path(&path), Ok(file) if file.starts_with(root.as_path()))
                        });
                        let state = if inside {
                            ReviewMediaState::Present { path: path.clone() }
                        } else {
                            ReviewMediaState::External {
                                volume: volume_label(&path),
                                path: path.clone(),
                            }
                        };
                        (state, path.to_string_lossy().into_owned(), Some(path))
                    }
                    Ok(MediaLocation::Missing) => (
                        ReviewMediaState::Missing,
                        media.path_absolute().to_owned(),
                        None,
                    ),
                    Err(MediaCheckError::HashMismatch {
                        path,
                        expected,
                        found,
                    }) => (
                        ReviewMediaState::Changed {
                            detail: format!(
                                "content hash differs from the recorded reference (expected {}, found {})",
                                short_hash(&expected),
                                short_hash(&found)
                            ),
                        },
                        path.to_string_lossy().into_owned(),
                        Some(path),
                    ),
                    Err(MediaCheckError::Io {
                        path,
                        source: error,
                    }) => (
                        ReviewMediaState::Unreadable {
                            detail: error.to_string(),
                        },
                        path.to_string_lossy().into_owned(),
                        Some(path),
                    ),
                }
            };
            let generated =
                generated_by(doc.as_ref(), source, media, resolved.as_deref(), is_pending);
            items.push(ReviewMedia {
                id: media.id(),
                basename,
                source_path,
                content_hash: media.content_hash().as_str().to_owned(),
                state,
                generated,
            });
        }
        items.sort_by(|a, b| {
            a.source_path
                .cmp(&b.source_path)
                .then_with(|| a.id.to_string().cmp(&b.id.to_string()))
        });
        let admission_error = project::admission(doc.as_ref(), self.render_rate(), source)
            .err()
            .map(|error| format!("{error:#}"));
        Ok(CollectionReview {
            items,
            admission_error,
        })
    }
}

fn display_basename(media: &MediaRef) -> String {
    let path = media
        .path_relative()
        .unwrap_or_else(|| media.path_absolute())
        .replace('\\', "/");
    path.rsplit('/')
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path.as_str())
        .to_owned()
}

fn short_hash(hash: &str) -> String {
    const KEEP: usize = 12;
    if hash.chars().count() <= KEEP {
        hash.to_owned()
    } else {
        format!("{}…", hash.chars().take(KEEP).collect::<String>())
    }
}

fn volume_label(path: &Path) -> String {
    #[cfg(windows)]
    if let Some(std::path::Component::Prefix(prefix)) = path.components().next() {
        return prefix.as_os_str().to_string_lossy().into_owned();
    }
    #[cfg(target_os = "macos")]
    {
        use std::path::Component;
        let mut parts = path.components();
        if matches!(parts.next(), Some(Component::RootDir))
            && let Some(Component::Normal(first)) = parts.next()
            && first.to_string_lossy() == "Volumes"
            && let Some(Component::Normal(volume)) = parts.next()
        {
            return volume.to_string_lossy().into_owned();
        }
    }
    let _ = path;
    "/".into()
}

/// Read-only classification for generated media that this controller can
/// prove belongs to the project family. Imported/recorded sources stay `None`.
fn generated_by(
    doc: &Document,
    source: &Path,
    media: &MediaRef,
    resolved: Option<&Path>,
    pending: bool,
) -> Option<&'static str> {
    if pending {
        return Some("drum rack print");
    }
    let stored = Path::new(media.path_absolute());
    let resolved = resolved.map(|path| canonical_path(path).unwrap_or_else(|_| path.to_path_buf()));
    let path = resolved.as_deref().unwrap_or(stored);
    let name = path.file_name()?.to_str()?;
    // Destination::owns validates the owned folder marker and relative link
    // without creating, repairing or publishing anything. A moved project can
    // resolve generated media at a new folder while keeping its relative link.
    let relocated = (path != stored).then(|| {
        (*media)
            .clone()
            .with_path_absolute(path.to_string_lossy().into_owned())
    });
    let candidate = relocated.as_ref().unwrap_or(media);
    if super::generated::Destination::owns(doc.meta().id, candidate) {
        return Some(if name.starts_with("Rune Drums ") {
            "drum rack print"
        } else if name.starts_with("Pattern-") {
            "pattern print"
        } else if name.starts_with("String ") {
            "strings print"
        } else if name.starts_with("Grain ") {
            "grain print"
        } else {
            "Rune generated audio"
        });
    }
    let project_dir = source.parent()?;
    let same_directory =
        |dir: &Path, expected: &Path| match (canonical_path(dir), canonical_path(expected)) {
            (Ok(a), Ok(b)) => a == b,
            _ => dir == expected,
        };
    let relative = media.path_relative()?;
    if relative == name {
        if !same_directory(path.parent()?, project_dir) {
            return None;
        }
        // Legacy generated files were written directly beside the project
        // before the owned folder existed. Pattern, Strings and Drums keep
        // those prefixes, so a legacy root copy must be classified too.
        if name.starts_with("Rune Drums ") {
            Some("drum rack print")
        } else if name.starts_with("Pattern-") {
            Some("pattern print")
        } else if name.starts_with("String ") {
            Some("strings print")
        } else if name.starts_with("Rune Freeze ") {
            Some("freeze render")
        } else if name.starts_with("Rune Print ") {
            Some("bounce or print")
        } else if name.starts_with("Rune Stretch ") {
            Some("stretch print")
        } else if name.starts_with("Rune Slice ") {
            Some("sampler slice print")
        } else {
            None
        }
    } else if relative.strip_prefix("Grain Prints/") == Some(name) && name.starts_with("Grain ") {
        // Legacy grain prints lived in a project-local `Grain Prints` folder.
        let grain_dir = project_dir.join("Grain Prints");
        same_directory(path.parent()?, &grain_dir).then_some("grain print")
    } else {
        None
    }
}

// The project link is published last. Skip folders without it (including
// interrupted attempts), but never reuse their contents or bypass a finished copy.
fn reserve_folder(parent: &Path, name: &str) -> Result<PathBuf> {
    let parent = canonical_path(parent)?;
    ensure!(parent.to_str().is_some(), "Collect path must be UTF-8");
    for n in 1..=1000 {
        let dir = parent.join(if n == 1 {
            format!("{name} Collected")
        } else {
            format!("{name} Collected {n}")
        });
        match fs::create_dir(&dir) {
            Ok(()) => return Ok(dir),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                ensure!(
                    plain_directory(&dir)?
                        && matches!(fs::symlink_metadata(dir.join(format!("{name}.rizz"))),
                            Err(e) if e.kind() == ErrorKind::NotFound),
                    "Destination already exists: {}",
                    dir.display()
                );
            }
            Err(e) => {
                return Err(e).with_context(|| format!("Cannot create new {}", dir.display()));
            }
        }
    }
    bail!("Too many incomplete copies · choose another parent folder")
}

fn plain_directory(path: &Path) -> Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & 0x400 != 0 {
            return Ok(false); // junction or other reparse point
        }
    }
    Ok(meta.is_dir() && canonical_path(path)? == path)
}

fn independent_file(path: &Path) -> Result<bool> {
    let meta = fs::symlink_metadata(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // A hard link to the input passes a hash comparison but editing the
        // input later would also edit the supposedly independent copy.
        if meta.nlink() != 1 {
            return Ok(false);
        }
    }
    Ok(generated::regular(&meta))
}

// The staged pathname may have been replaced during verification. Only link
// or clean up the regular file whose bytes we actually decoded.
struct Stage {
    path: PathBuf,
    pin: File,
    digest: String,
    #[cfg(windows)]
    creator: Option<File>,
}

impl Stage {
    fn prepare(target: &Path, copy: &Document, ext: &Extensions) -> Result<Self> {
        let stage = Self::write_generation(target, copy, ext)?;
        stage.verify(copy, ext)?;
        Ok(stage)
    }

    fn write_generation(target: &Path, copy: &Document, ext: &Extensions) -> Result<Self> {
        // publish_generation returns a name and digest, but opening that name
        // afterwards could pin somebody else's byte-identical replacement.
        // Pin the file at exclusive creation, before any readback by name.
        let processors = rizz_engine::DspProcessorFactory::new();
        let forge = rizzdaw_cli::forge::ProjectForge::new(target, &project::Builtins, &processors);
        let bytes = rizz_persist::encode_rizz(copy, ext, &forge)?;
        let digest = blake3::hash(&bytes).to_string();
        let dir = target.parent().context("Missing collection folder")?;
        ensure!(plain_directory(dir)?, "Collection folder redirected");
        let path = dir.join(format!(".rune-{}.rizz", ProjectId::new()));
        let mut options = File::options();
        #[cfg(windows)]
        {
            // Scratch has no dev/ino on Windows. Deny delete sharing so an
            // equal-length replacement cannot inherit the old creation time.
            use std::os::windows::fs::OpenOptionsExt;
            options.share_mode(0x1 | 0x2); // FILE_SHARE_READ | FILE_SHARE_WRITE
        }
        let mut creator = options.write(true).create_new(true).open(&path)?;
        creator.write_all(&bytes)?;
        creator.sync_all()?;
        #[cfg(windows)]
        let pin = {
            let pin = File::open(&path)?;
            generated::Scratch::verify_file(&creator, &path)?;
            pin
        };
        #[cfg(not(windows))]
        let pin = creator;
        Ok(Self {
            path,
            pin,
            digest,
            #[cfg(windows)]
            creator: Some(creator),
        })
    }

    fn verify(&self, copy: &Document, ext: &Extensions) -> Result<()> {
        generated::Scratch::verify_file(&self.pin, &self.path)?;
        let (loaded, observed) = project::read_session(&self.path, true)?;
        ensure!(
            observed.as_ref() == Some(&self.digest),
            "Collected project replaced before verification"
        );
        // Retain save_atomic's wire round-trip check as well as Collect's
        // stricter snapshot equality. Opaque fields must survive on their own.
        let processors = rizz_engine::DspProcessorFactory::new();
        let forge =
            rizzdaw_cli::forge::ProjectForge::new(&self.path, &project::Builtins, &processors);
        let reencoded =
            rizz_persist::project::to_json_value(&loaded.document, &Extensions::default(), &forge)?;
        ensure!(
            *loaded.document == *copy
                && reencoded == rizz_persist::project::to_json_value(copy, ext, &forge)?,
            "Cannot preserve all project fields in the collected copy"
        );
        generated::Scratch::verify_file(&self.pin, &self.path)
    }

    fn check(&mut self) -> Result<()> {
        generated::Scratch::verify_file(&self.pin, &self.path)?;
        ensure!(
            hash_file(&self.path)? == self.digest,
            "Collected project changed during verification"
        );
        // Only release delete sharing for our own link/unlink, after the
        // slow digest check. The overlapping read pin stays open throughout.
        #[cfg(windows)]
        drop(self.creator.take());
        generated::Scratch::verify_file(&self.pin, &self.path)
    }

    fn publish(mut self, target: &Path, copy: &Document) -> Result<()> {
        let dir = target.parent().context("Missing collection folder")?;
        let media_dir = media_dir_for(target);
        ensure!(
            plain_directory(dir)? && plain_directory(&media_dir)?,
            "Collection folder redirected"
        );
        // Recheck all bytes after the last decode. Never permit absolute-path
        // fallback to hide a missing or redirected member of the portable set.
        for media in copy.media().values() {
            let relative = media
                .path_relative()
                .context("Missing portable media path")?;
            let path = dir.join(relative);
            ensure!(
                Path::new(relative).is_relative()
                    && path.parent() == Some(media_dir.as_path())
                    && path == Path::new(media.path_absolute())
                    && independent_file(&path)?
                    && hash_file(&path)? == media.content_hash().as_str(),
                "Collected media failed verification: {}",
                path.display()
            );
        }
        self.check()?;
        ensure!(
            plain_directory(dir)? && plain_directory(&media_dir)? && independent_file(&self.path)?,
            "Collection folder or project redirected during verification"
        );
        generated::Scratch::verify_file(&self.pin, &self.path)?;
        fs::hard_link(&self.path, target).context("Publishing collected project")?;
        generated::Scratch::verify_file(&self.pin, target)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.check().is_ok() {
            let _ = fs::remove_file(&self.path);
        }
    }
}

fn collect(
    doc: &Document,
    source: &Path,
    ext: &Extensions,
    parent: &Path,
    rate: u32,
) -> Result<PathBuf> {
    let name = project_name(source);
    // Admission verifies the complete table, accounting for session-owned
    // deferred prints without publishing them on an invalid request.
    let limit = project::admission(doc, rate, source)?;
    let dir = reserve_folder(parent, &name)?;
    let target = dir.join(format!("{name}.rizz"));
    let media_dir = media_dir_for(&target);
    (|| -> Result<()> {
        ensure!(plain_directory(&dir)?, "Collection folder redirected");
        fs::create_dir(&media_dir)?;
        super::drums::pending(doc)?.publish()?;
        let mut copy = doc.clone();
        for media in doc.media().values() {
            let path = match resolve_verified_media(media, Some(source))? {
                MediaLocation::Relative(p) | MediaLocation::Absolute(p) => p,
                MediaLocation::Missing => bail!("Missing media: {}", media.path_absolute()),
            };
            // Capture again after preflight. Only write the exact verified bytes,
            // never re-encode PCM or reopen a path between the check and the copy.
            let snapshot = VerifiedSnapshot::capture(&path, media, limit)?;
            let mut dest = media_dir.join(media.id().to_string());
            if let Some(suffix) = path.extension() {
                dest.set_extension(suffix);
            }
            ensure!(dest.to_str().is_some(), "Media path must be UTF-8");
            ensure!(
                plain_directory(&media_dir)?,
                "Collection media folder redirected"
            );
            let mut file = File::create_new(&dest)?;
            file.write_all(snapshot.bytes())?;
            file.sync_all()?;
            drop(snapshot);
            generated::Scratch::verify_file(&file, &dest)?;
            // A matching hash alone does not prove the saved frame count,
            // channels or rate can be reopened. Exercise the real import path
            // one member at a time, without populating a second project cache.
            VerifiedSnapshot::capture(&dest, media, limit)?
                .import(ImportOptions {
                    engine_rate: Some(rate),
                    ..Default::default()
                })
                .with_context(|| format!("Cannot reopen collected audio: {}", dest.display()))?;
            copy = relocate_media(&copy, media.id(), &dest, Some(&target));
        }
        #[cfg(unix)]
        File::open(&media_dir)?.sync_all()?;

        ensure!(plain_directory(&dir)?, "Collection folder redirected");
        Stage::prepare(&target, &copy, ext)?.publish(&target, &copy)
    })()
    .with_context(|| {
        format!(
            "Incomplete copy in {} · retry to use a new folder",
            dir.display()
        )
    })?;
    #[cfg(unix)]
    for folder in [dir.as_path(), parent] {
        let _ = File::open(folder).and_then(|f| f.sync_all());
    }
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};
    use std::sync::Arc;

    struct Folder(PathBuf);

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fixture() -> Result<(Folder, DocumentController)> {
        let folder = Folder(std::env::temp_dir().join(format!("collect-{}", ProjectId::new())));
        fs::create_dir(&folder.0)?;
        let mut file: Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        let p = &mut file["project"];
        p["media"] = json!([p["media"][0]]);
        p["tracks"] = json!([p["tracks"][0]]);
        p["extensions"]["future"] = json!({"draft":[9007199254740993_u64]});
        p["media"][0]["extra"] = json!([true, null, "keep"]);
        p["media"][0]["abs_path"] = json!(folder.0.join("break.wav"));
        p["tracks"][0]["clips"][0]["unknown"] = json!({"key":"value"});
        fs::write(
            folder.0.join("break.wav"),
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        let path = folder.0.join("song.rizz.json");
        fs::write(&path, serde_json::to_vec(&file)?)?;
        let ctl = DocumentController::open(path, true)?;
        Ok((folder, ctl))
    }

    #[test]
    fn independent_movable_copy_keeps_unsaved_mix_and_opaque_data() -> Result<()> {
        let (folder, mut ctl) = fixture()?;
        let original = fs::read(ctl.source())?;
        let track = ctl.project().tracks()[0].id();
        ctl.set_pan(track, 0.25)?;
        let before = ctl.project().clone();
        let target = ctl.collect_copy(&folder.0)?;
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(ctl.undo_stack().is_dirty());
        assert!(ctl.undo()?);
        assert_eq!(fs::read(ctl.source())?, original);
        let bytes = fs::read(&target)?;
        assert!(ctl.collect_copy(&folder.0).is_err());
        assert_eq!(fs::read(&target)?, bytes);

        let moved = folder.0.join("moved");
        fs::rename(target.parent().unwrap(), &moved)?;
        fs::write(folder.0.join("break.wav"), b"changed original")?;
        let reopened = DocumentController::open(moved.join("song.rizz"), true)?;
        assert_eq!(reopened.extensions(), ctl.extensions());
        assert_eq!(reopened.project().tracks(), before.tracks());
        for (id, media) in reopened.project().media() {
            let path = moved.join(media.path_relative().unwrap());
            assert!(path.starts_with(moved.join("song Media")));
            assert_eq!(
                hash_file(&path)?,
                before.media()[id].content_hash().as_str()
            );
        }
        Ok(())
    }

    #[test]
    fn refuses_stale_or_missing_audio_despite_resident_pcm() -> Result<()> {
        let (folder, ctl) = fixture()?;
        let path = folder.0.join("break.wav");
        let mut bytes = fs::read(&path)?;
        bytes[100] ^= 1;
        fs::write(&path, bytes)?;
        assert!(ctl.collect_copy(&folder.0).is_err());
        fs::remove_file(path)?;
        assert!(ctl.collect_copy(&folder.0).is_err());
        assert!(!folder.0.join("song Collected").exists());
        Ok(())
    }

    #[test]
    fn retry_skips_partial_folder_and_preserves_its_contents() -> Result<()> {
        let (folder, mut ctl) = fixture()?;
        ctl.extensions.project.insert("stale".into(), json!(true));
        let error = ctl.collect_copy(&folder.0).unwrap_err();
        assert!(error.to_string().contains("song Collected"));
        let partial = folder.0.join("song Collected");
        let unrelated = partial.join("notes.txt");
        fs::write(&unrelated, b"keep")?;
        ctl.extensions.project.remove("stale");
        let target = ctl.collect_copy(&folder.0)?;
        assert!(target.ends_with("song Collected 2/song.rizz"));
        DocumentController::open(target, true)?;
        assert_eq!(fs::read(unrelated)?, b"keep");
        assert!(!partial.join("song.rizz").exists());
        assert!(ctl.collect_copy(&folder.0).is_err());
        Ok(())
    }

    #[test]
    fn refuses_extension_merge_that_would_change_snapshot() -> Result<()> {
        let (folder, mut ctl) = fixture()?;
        ctl.extensions.project.insert("stale".into(), json!(true));
        assert!(ctl.collect_copy(&folder.0).is_err());
        assert!(!folder.0.join("song Collected/song.rizz").exists());
        Ok(())
    }

    #[test]
    fn matching_hash_with_wrong_geometry_leaves_only_an_incomplete_copy() -> Result<()> {
        let (folder, ctl) = fixture()?;
        let source = ctl.project().media().values().next().unwrap();
        let mismatch = rizz_core::MediaRef::new(
            source.id(),
            source.path_absolute(),
            source.content_hash().clone(),
            source.channels(),
            source.native_rate(),
            source.length_frames() + 1,
        )?;
        let draft = ctl.project().as_ref().clone().with_media(mismatch.into());
        let err = collect(
            &draft,
            ctl.source(),
            ctl.extensions(),
            &folder.0,
            ctl.render_rate(),
        )
        .unwrap_err();
        assert!(
            format!("{err:#}").contains("Cannot reopen collected audio"),
            "{err:#}"
        );
        let partial = folder.0.join("song Collected");
        assert!(!partial.join("song.rizz").exists());
        let member = fs::read_dir(partial.join("song Media"))?
            .next()
            .unwrap()?
            .path();
        assert_eq!(hash_file(&member)?, source.content_hash().as_str());
        let retry = ctl.collect_copy(&folder.0)?;
        assert!(retry.ends_with("song Collected 2/song.rizz"));
        DocumentController::open(retry, true)?;
        assert_eq!(hash_file(&member)?, source.content_hash().as_str());
        Ok(())
    }

    #[test]
    #[cfg(unix)]
    fn identical_hard_link_substitution_cannot_publish_a_portable_copy() -> Result<()> {
        let (folder, ctl) = fixture()?;
        let input = folder.0.join("break.wav");
        let original = fs::read(&input)?;
        let dir = reserve_folder(&folder.0, "song")?;
        let target = dir.join("song.rizz");
        let media_dir = media_dir_for(&target);
        fs::create_dir(&media_dir)?;
        let member = media_dir.join("break.wav");
        fs::copy(&input, &member)?;
        let id = ctl.project().media().values().next().unwrap().id();
        let copy = relocate_media(ctl.project(), id, &member, Some(&target));
        let stage = Stage::prepare(&target, &copy, ctl.extensions())?;
        fs::rename(&member, dir.join("displaced.wav"))?;
        fs::hard_link(&input, &member)?;
        assert!(stage.publish(&target, &copy).is_err());
        assert!(!target.exists());
        assert_eq!(fs::read(&input)?, original);
        assert_eq!(fs::read(&member)?, original);
        let retry = ctl.collect_copy(&folder.0)?;
        assert!(retry.ends_with("song Collected 2/song.rizz"));
        DocumentController::open(retry, true)?;
        Ok(())
    }

    #[test]
    fn valid_replacement_before_stage_readback_is_not_owned_or_deleted() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let source = DocumentController::create(&folder.path().join("Song.rizz"))?;
        let ctl = DocumentController::open(source, true)?;
        let dir = reserve_folder(folder.path(), "Song")?;
        let target = dir.join("Song.rizz");
        let stage = Stage::write_generation(&target, ctl.project(), ctl.extensions())?;
        let path = stage.path.clone();
        let digest = stage.digest.clone();
        let displaced = dir.join("displaced.rizz");
        let replacement = DocumentController::create(&dir.join("Other.rizz"))?;
        let other = fs::read(&replacement)?;
        #[cfg(not(windows))]
        {
            fs::rename(&path, &displaced)?;
            fs::rename(replacement, &path)?;
        }
        #[cfg(windows)]
        {
            assert!(fs::rename(&path, &displaced).is_err());
            fs::write(&displaced, fs::read(&path)?)?;
            fs::write(&path, &other)?;
        }
        assert!(stage.verify(ctl.project(), ctl.extensions()).is_err());
        drop(stage);
        assert_eq!(fs::read(&path)?, other);
        assert_eq!(hash_file(&displaced)?, digest);
        assert!(!target.exists());
        let retry = ctl.collect_copy(folder.path())?;
        assert!(retry.ends_with("Song Collected 2/Song.rizz"));
        assert_eq!(fs::read(path)?, other);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn identical_independent_replacement_is_never_adopted_linked_or_deleted() -> Result<()> {
        use std::os::unix::fs::MetadataExt;

        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let source = DocumentController::create(&folder.path().join("Song.rizz"))?;
        let ctl = DocumentController::open(source, true)?;
        for before_readback in [true, false] {
            let dir = reserve_folder(folder.path(), "Song")?;
            let target = dir.join("Song.rizz");
            fs::create_dir(media_dir_for(&target))?;
            let stage = if before_readback {
                Stage::write_generation(&target, ctl.project(), ctl.extensions())?
            } else {
                Stage::prepare(&target, ctl.project(), ctl.extensions())?
            };
            let path = stage.path.clone();
            let displaced = dir.join("displaced.rizz");
            fs::rename(&path, &displaced)?;
            fs::copy(&displaced, &path)?;
            // Every check except the creator's identity would admit this file.
            let replacement = fs::metadata(&path)?;
            assert_ne!(replacement.ino(), fs::metadata(&displaced)?.ino());
            assert!(independent_file(&path)?);
            let (loaded, observed) = project::read_session(&path, true)?;
            assert_eq!(&loaded.document, ctl.project());
            assert_eq!(observed.as_ref(), Some(&stage.digest));
            if before_readback {
                assert!(stage.verify(ctl.project(), ctl.extensions()).is_err());
                drop(stage);
            } else {
                assert!(stage.publish(&target, ctl.project()).is_err());
            }
            assert!(!target.exists());
            assert_eq!(fs::metadata(&path)?.ino(), replacement.ino());
            assert_eq!(fs::read(&path)?, fs::read(&displaced)?);
        }
        let retry = ctl.collect_copy(folder.path())?;
        assert!(retry.ends_with("Song Collected 3/Song.rizz"));
        DocumentController::open(retry, true)?;
        Ok(())
    }

    #[test]
    fn same_file_and_document_with_different_generation_fails_readback() -> Result<()> {
        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let source = DocumentController::create(&folder.path().join("Song.rizz"))?;
        let ctl = DocumentController::open(source, true)?;
        let target = reserve_folder(folder.path(), "Song")?.join("Song.rizz");
        let stage = Stage::write_generation(&target, ctl.project(), ctl.extensions())?;
        let path = stage.path.clone();
        let mut json = rizz_persist::container::decode(&fs::read(&path)?)?;
        json.push(b' ');
        let changed = rizz_persist::container::encode(&json)?;
        fs::write(&path, &changed)?;
        generated::Scratch::verify_file(&stage.pin, &path)?;
        let (loaded, observed) = project::read_session(&path, true)?;
        assert_eq!(&loaded.document, ctl.project());
        assert_ne!(observed.as_ref(), Some(&stage.digest));
        assert!(stage.verify(ctl.project(), ctl.extensions()).is_err());
        drop(stage);
        assert_eq!(fs::read(path)?, changed);
        assert!(!target.exists());
        Ok(())
    }

    #[test]
    fn interrupted_collection_drops_only_its_private_project() -> Result<()> {
        let (folder, ctl) = fixture()?;
        let dir = reserve_folder(&folder.0, "song")?;
        let target = dir.join("song.rizz");
        let media_dir = media_dir_for(&target);
        fs::create_dir(&media_dir)?;
        let member = media_dir.join("break.wav");
        fs::copy(folder.0.join("break.wav"), &member)?;
        let media = ctl.project().media().values().next().unwrap();
        let copy = relocate_media(ctl.project(), media.id(), &member, Some(&target));
        let stage = Stage::prepare(&target, &copy, ctl.extensions())?;
        let private = stage.path.clone();
        drop(stage);
        assert!(!private.exists() && !target.exists());
        assert_eq!(hash_file(&member)?, media.content_hash().as_str());
        assert!(
            ctl.collect_copy(&folder.0)?
                .ends_with("song Collected 2/song.rizz")
        );
        assert_eq!(hash_file(&member)?, media.content_hash().as_str());
        Ok(())
    }

    #[test]
    fn changed_stage_is_neither_published_nor_removed_on_retry() -> Result<()> {
        let folder = Folder(std::env::temp_dir().join(format!("collect-{}", ProjectId::new())));
        fs::create_dir(&folder.0)?;
        let source = DocumentController::create(&folder.0.join("Empty.rizz"))?;
        let ctl = DocumentController::open(source, true)?;
        let dir = reserve_folder(&folder.0, "Empty")?;
        let target = dir.join("Empty.rizz");
        fs::create_dir(media_dir_for(&target))?;
        let stage = Stage::prepare(&target, ctl.project(), ctl.extensions())?;
        let path = stage.path.clone();
        // Same file identity and length, different bytes after project readback.
        let mut changed = fs::read(&path)?;
        changed[0] ^= 1;
        fs::write(&path, &changed)?;
        assert!(stage.publish(&target, ctl.project()).is_err());
        assert!(!target.exists());
        let retry = ctl.collect_copy(&folder.0)?;
        assert!(retry.ends_with("Empty Collected 2/Empty.rizz"));
        DocumentController::open(retry, true)?;
        assert_eq!(fs::read(path)?, changed);
        Ok(())
    }

    #[test]
    fn pending_drum_print_retries_moves_and_reopens_alongside_imported_audio() -> Result<()> {
        let (folder, mut ctl) = fixture()?;
        let original = fs::read(ctl.source())?;
        let imported = folder.0.join("break.wav");
        let imported_bytes = fs::read(&imported)?;
        let beat = ctl.add_drum_track()?;
        let protected = ctl.save_copy_to(folder.0.join("Protected.rizz"))?;
        let protected_bytes = fs::read(&protected)?;
        let previous = ctl.project().tracks().last().unwrap().clips()[0].media();
        let protected_wave = PathBuf::from(ctl.project().media()[&previous].path_absolute());
        let previous_bytes = fs::read(&protected_wave)?;
        ctl.set_drum_step(beat, 0, 0, 55)?;
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        let print = before.tracks().last().unwrap().clips()[0].media();
        assert_ne!(print, previous);
        let pending = Path::new(before.media()[&print].path_absolute());
        assert!(!pending.exists());

        // Refusing a completed destination must not flush deferred audio.
        let occupied = folder.0.join("occupied/song Collected");
        fs::create_dir_all(&occupied)?;
        let other = occupied.join("song.rizz");
        fs::write(&other, b"keep this project")?;
        assert!(ctl.collect_copy(occupied.parent().unwrap()).is_err());
        assert!(!pending.exists());
        assert_eq!(fs::read(&other)?, b"keep this project");

        let partial = folder.0.join("song Collected/song Media");
        fs::create_dir_all(&partial)?;
        let interrupted = partial.join(format!("{print}.wav"));
        fs::write(&interrupted, b"incomplete")?;
        let target = ctl.collect_copy(&folder.0)?;
        assert!(target.ends_with("song Collected 2/song.rizz"));
        assert_eq!(fs::read(&interrupted)?, b"incomplete");
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert_eq!(ctl.document_revision(), revision);
        assert!(ctl.undo_stack().is_dirty());
        let native = ctl.native_audio(print).context("Missing generated PCM")?;
        let moved = folder.0.join("Portable 曲");
        fs::rename(target.parent().unwrap(), &moved)?;
        let portable = moved.join("song.rizz");
        let reopened = DocumentController::open(&portable, true)?;
        assert_eq!(reopened.project().tracks(), before.tracks());
        // Newly authored rack metadata also enters the compatibility map on
        // load. Compare the original opaque project and media entries directly.
        assert_eq!(
            reopened.extensions().extensions,
            ctl.extensions().extensions
        );
        assert_eq!(reopened.extensions().media, ctl.extensions().media);
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 55);
        assert_eq!(reopened.project().media().len(), before.media().len());
        for (id, media) in reopened.project().media() {
            assert!(!Path::new(media.path_absolute()).exists());
            let MediaLocation::Relative(path) = resolve_verified_media(media, Some(&portable))?
            else {
                bail!("Relocated member did not resolve relatively");
            };
            assert_eq!(path.parent(), Some(moved.join("song Media").as_path()));
            assert_eq!(
                hash_file(&path)?,
                before.media()[id].content_hash().as_str()
            );
        }
        let decoded = reopened
            .native_audio(print)
            .context("Missing relocated PCM")?;
        for channel in 0..2 {
            assert_eq!(decoded.channel(channel), native.channel(channel));
        }
        assert_eq!(fs::read(ctl.source())?, original);
        assert_eq!(fs::read(imported)?, imported_bytes);
        assert_eq!(fs::read(protected)?, protected_bytes);
        assert_eq!(fs::read(protected_wave)?, previous_bytes);
        Ok(())
    }

    #[test]
    fn review_classifies_media_without_mutating_project_or_files() -> Result<()> {
        fn item(review: &CollectionReview, id: MediaId) -> &ReviewMedia {
            review.items.iter().find(|item| item.id == id).unwrap()
        }

        let (folder, mut ctl) = fixture()?;
        let beat = ctl.add_drum_track()?;
        let pending = ctl.project().tracks()[1].clips()[0].media();
        assert_eq!(ctl.project().tracks()[1].clips()[0].id(), beat);
        let pending_path = PathBuf::from(ctl.project().media()[&pending].path_absolute());
        assert!(!pending_path.exists());

        let outside =
            Folder(std::env::temp_dir().join(format!("collect-outside-{}", ProjectId::new())));
        fs::create_dir(&outside.0)?;
        let external = outside.0.join("break.wav");
        let wav = include_bytes!("../../../../examples/afterglow/break.wav");
        fs::write(&external, wav)?;
        let external_canon = canonical_path(&external)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_audio(&external, track, 7680)?;
        let before_doc = ctl.project().clone();
        let inside_path = folder.0.join("break.wav");
        let inside_id = before_doc
            .media()
            .values()
            .find(|media| Path::new(media.path_absolute()) == inside_path.as_path())
            .context("missing inside fixture media")?
            .id();
        let external_id = before_doc
            .media()
            .values()
            .find(|media| Path::new(media.path_absolute()) == external_canon.as_path())
            .context("missing external fixture media")?
            .id();
        let revision = ctl.document_revision();
        let undo = ctl.undo_stack().undo_len();
        let source_bytes = fs::read(ctl.source())?;
        let inside_bytes = fs::read(&inside_path)?;
        let review = ctl.collection_review()?;
        assert_eq!(review.items.len(), 3);
        assert_eq!(review.admission_error, None);
        assert!(Arc::ptr_eq(ctl.project(), &before_doc));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(ctl.undo_stack().undo_len(), undo);
        assert_eq!(fs::read(ctl.source())?, source_bytes);
        assert_eq!(fs::read(&inside_path)?, inside_bytes);
        assert!(!pending_path.exists());
        let inside = item(&review, inside_id);
        assert_eq!(inside.basename, "break.wav");
        assert!(matches!(inside.state, ReviewMediaState::Present { .. }));
        assert_eq!(inside.generated, None);
        assert_eq!(
            inside.content_hash,
            before_doc.media()[&inside_id].content_hash().as_str()
        );
        let ext = item(&review, external_id);
        assert_eq!(ext.basename, "break.wav");
        match &ext.state {
            ReviewMediaState::External { path, volume } => {
                assert!(path.ends_with("break.wav"));
                assert!(!volume.is_empty());
            }
            other => panic!("expected external, got {other:?}"),
        }
        assert_eq!(ext.generated, None);
        let print = item(&review, pending);
        assert!(matches!(print.state, ReviewMediaState::PendingPrint { .. }));
        assert_eq!(print.generated, Some("drum rack print"));

        fs::write(&inside_path, b"changed bytes")?;
        fs::remove_file(&external_canon)?;
        let review = ctl.collection_review()?;
        assert!(matches!(
            &item(&review, inside_id).state,
            ReviewMediaState::Changed { detail } if detail.contains("content hash differs")
        ));
        assert!(matches!(
            item(&review, external_id).state,
            ReviewMediaState::Missing
        ));
        assert!(matches!(
            item(&review, pending).state,
            ReviewMediaState::PendingPrint { .. }
        ));
        assert!(review.admission_error.is_some());
        assert!(Arc::ptr_eq(ctl.project(), &before_doc));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(fs::read(ctl.source())?, source_bytes);
        assert!(!pending_path.exists());
        assert!(!folder.0.join("song Collected").exists());
        Ok(())
    }

    #[test]
    fn review_classifies_owned_and_legacy_generated_media_without_repair() -> Result<()> {
        let (folder, mut ctl) = fixture()?;
        let wav = include_bytes!("../../../../examples/afterglow/break.wav");
        let track = ctl.project().tracks()[0].id();
        let owner = ctl.project().meta().id;
        let owned_dir = folder.0.join(format!("Rune Media {owner}"));
        fs::create_dir(&owned_dir)?;
        let marker = owned_dir.join(".rune-owner");
        let foreign = format!("Rune generated audio v1\n{}\n", ProjectId::new());
        fs::write(&marker, &foreign)?;
        let owned = owned_dir.join("Rune Drums owned.wav");
        fs::write(&owned, wav)?;
        let legacy_root = folder.0.join("Pattern-old.wav");
        fs::write(&legacy_root, wav)?;
        let legacy_drums = folder.0.join("Rune Drums legacy.wav");
        fs::write(&legacy_drums, wav)?;
        let legacy_print = folder.0.join("Rune Print old.wav");
        fs::write(&legacy_print, wav)?;
        let grain_dir = folder.0.join("Grain Prints");
        fs::create_dir(&grain_dir)?;
        let legacy_grain = grain_dir.join("Grain old-0.wav");
        fs::write(&legacy_grain, wav)?;
        for (path, tick) in [
            (&owned, 960_i64),
            (&legacy_root, 1920),
            (&legacy_drums, 2880),
            (&legacy_print, 3840),
            (&legacy_grain, 4800),
        ] {
            ctl.import_audio(path, track, tick)?;
        }
        let doc = ctl.project().clone();
        let id_of = |relative: &str| -> MediaId {
            doc.media()
                .values()
                .find(|media| media.path_relative() == Some(relative))
                .unwrap()
                .id()
        };
        let owned_id = id_of(&format!("Rune Media {owner}/Rune Drums owned.wav"));
        let root_id = id_of("Pattern-old.wav");
        let drums_id = id_of("Rune Drums legacy.wav");
        let print_id = id_of("Rune Print old.wav");
        let grain_id = id_of("Grain Prints/Grain old-0.wav");
        let foreign_bytes = fs::read(&marker)?;
        let source_bytes = fs::read(ctl.source())?;
        let revision = ctl.document_revision();

        // A foreign marker is not ownership: review must neither claim the
        // folder nor repair the marker.
        let review = ctl.collection_review()?;
        fn item(review: &CollectionReview, id: MediaId) -> &ReviewMedia {
            review.items.iter().find(|item| item.id == id).unwrap()
        }
        assert_eq!(item(&review, owned_id).generated, None);
        assert_eq!(item(&review, root_id).generated, Some("pattern print"));
        assert_eq!(item(&review, drums_id).generated, Some("drum rack print"));
        assert_eq!(item(&review, print_id).generated, Some("bounce or print"));
        assert_eq!(item(&review, grain_id).generated, Some("grain print"));
        assert_eq!(fs::read(&marker)?, foreign_bytes);

        // The matching owner marker admits owned-folder classification while
        // collection review stays read-only.
        fs::write(&marker, format!("Rune generated audio v1\n{owner}\n"))?;
        let marker_bytes = fs::read(&marker)?;
        let review = ctl.collection_review()?;
        assert_eq!(item(&review, owned_id).generated, Some("drum rack print"));
        assert!(Arc::ptr_eq(ctl.project(), &doc));
        assert_eq!(ctl.document_revision(), revision);
        assert_eq!(fs::read(ctl.source())?, source_bytes);
        assert_eq!(fs::read(&marker)?, marker_bytes);
        assert_eq!(fs::read(&owned)?, wav.as_slice());
        Ok(())
    }
}
