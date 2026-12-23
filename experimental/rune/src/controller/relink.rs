//! A failed Open has no controller. Keep its repair draft independent of the
//! live project, and publish only through the create-new sibling writer.
use super::project;
use anyhow::{Context, Result, ensure};
use rizz_core::{MediaRef, ProjectId};
use rizz_persist::LoadedProject;
use rizz_persist::paths::{
    MediaLocation, RelocateCheck, canonical_path, check_relocated, hash_file, project_dir,
    relative_path, resolve_verified_media,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub struct Issue {
    pub media: Arc<MediaRef>,
    pub reason: &'static str,
    pub replacement: Option<PathBuf>,
}

pub struct Repair {
    source: PathBuf,
    digest: String,
    loaded: LoadedProject,
    issues: Vec<Issue>,
}

impl Repair {
    pub fn inspect(path: &Path) -> Result<Option<Self>> {
        Self::inspect_generation(path, None)
    }

    pub fn inspect_generation(path: &Path, reviewed: Option<blake3::Hash>) -> Result<Option<Self>> {
        let source = std::path::absolute(path)?;
        let name = source
            .file_name()
            .context("Missing filename")?
            .to_string_lossy()
            .to_ascii_lowercase();
        ensure!(
            source.is_file() && (name.ends_with(".rizz") || name.ends_with(".rizz.json")),
            "Expected a project file"
        );
        let (loaded, digest, generation) = project::read_generation(&source, true, reviewed)?;
        // A failed Open can lead here before a session exists. Apply the same
        // owner/content check before offering any replacements or sibling save.
        super::recovery::verify_checkpoint(&source, loaded.document.meta().id, digest.as_deref())?;
        let digest = generation.to_string();
        let mut issues = Vec::new();
        for media in loaded.document.media().values() {
            let reason = match resolve_verified_media(media, Some(&source)) {
                Ok(MediaLocation::Missing) => "Missing",
                Err(_) => "Changed or unreadable",
                Ok(_) => continue,
            };
            issues.push(Issue {
                media: media.clone(),
                reason,
                replacement: None,
            });
        }
        issues.sort_by(|a, b| a.media.path_absolute().cmp(b.media.path_absolute()));
        Ok((!issues.is_empty()).then_some(Self {
            source,
            digest,
            loaded,
            issues,
        }))
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn issues(&self) -> &[Issue] {
        &self.issues
    }

    pub fn locate(&mut self, index: usize, path: &Path) -> Result<()> {
        let issue = self.issues.get_mut(index).context("Unknown media")?;
        let path = canonical_path(path)?;
        ensure!(
            path.is_file() && path.to_str().is_some(),
            "Choose a regular file with a UTF-8 path"
        );
        ensure!(
            check_relocated(&issue.media, &path)? == RelocateCheck::Match,
            "Hash mismatch. Choose an exact copy of the original audio."
        );
        issue.replacement = Some(path);
        Ok(())
    }

    pub fn publish(&self, rate: u32) -> Result<PathBuf> {
        self.publish_reviewed(rate).map(|(path, _)| path)
    }

    /// Return the digest of the staged bytes, never a later read by path.
    /// Opening this copy can be deferred across a second dirty prompt.
    pub fn publish_reviewed(&self, rate: u32) -> Result<(PathBuf, blake3::Hash)> {
        let dir = canonical_path(&project_dir(&self.source))?;
        let mut doc = (*self.loaded.document).clone();
        for item in &self.issues {
            let path = item
                .replacement
                .as_deref()
                .context("Locate all missing audio first")?;
            let media = (*item.media)
                .clone()
                .with_path_absolute(path.to_str().context("Invalid path")?)
                .with_path_relative(relative_path(path, &dir));
            doc = doc.with_media(Arc::new(media));
        }
        let target = dir.join(format!("Rune Relinked {}.rizz", ProjectId::new()));
        // Recheck every reference (including previously healthy ones) and
        // validate native metadata from the same bytes used for decoding.
        let decoded = project::decode(&doc, &target, rate, &mut Vec::new())?;
        // Ordinary Open can leave a recipe-only dependency offline. A repair
        // must prove the selected bytes still exist at publication time.
        ensure!(
            self.issues
                .iter()
                .all(|item| decoded.native(item.media.id()).is_some()),
            "Replacement audio changed before repair · locate the original again"
        );
        ensure!(
            hash_file(&self.source)? == self.digest,
            "Project changed. Open it again."
        );
        let (path, digest) =
            project::publish_generation(&self.source, &target, &doc, &self.loaded.extensions)?;
        Ok((path, blake3::Hash::from_hex(digest)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::Controller;
    use serde_json::{Value, json};
    use std::fs;

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn repair_json_and_binary_only_with_original_bytes() -> Result<()> {
        let dir = Folder(std::env::temp_dir().join(format!("relink-{}", ProjectId::new())));
        fs::create_dir(&dir.0)?;
        let source = dir.0.join("song.rizz.json");
        let mut file: Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        let project = &mut file["project"];
        project["tracks"] = json!([project["tracks"][0]]);
        project["media"] = json!([project["media"][0]]);
        project["extensions"]["test"] = json!("keep");
        fs::write(&source, serde_json::to_vec(&file)?)?;
        let original = fs::read(&source)?;
        // The saved version changes while a dirty-session prompt is open.
        // Even a valid replacement with the same missing media must not open
        // a repair draft against the generation the musician never reviewed.
        let reviewed = blake3::hash(&original);
        assert!(Repair::inspect_generation(&source, Some(reviewed))?.is_some());
        let mut replaced = original.clone();
        replaced.push(b' ');
        fs::write(&source, &replaced)?;
        assert!(Repair::inspect(&source)?.is_some());
        assert!(Repair::inspect_generation(&source, Some(reviewed)).is_err());
        let error = Controller::open_reviewed(&source, true, reviewed)
            .err()
            .unwrap();
        assert!(error.to_string().contains("changed since review"));
        assert_eq!(fs::read(&source)?, replaced);
        fs::write(&source, &original)?;
        let wav = include_bytes!("../../../../examples/afterglow/break.wav");
        let moved = dir.0.join("renamed.wav");
        let mut repair = Repair::inspect_generation(&source, Some(reviewed))?.unwrap();
        assert!(repair.publish(48000).is_err());
        fs::write(&moved, b"wrong")?;
        assert!(repair.locate(0, &moved).is_err());
        fs::write(&moved, wav)?;
        repair.locate(0, &moved)?;
        fs::write(&moved, b"changed after selection")?;
        assert!(repair.publish(48000).is_err());
        assert_eq!(fs::read_dir(&dir.0)?.count(), 2);
        fs::write(&moved, wav)?;
        // Even after successful location, a new generation of the reviewed
        // source cannot authorize publishing the retained repair draft.
        fs::write(&source, &replaced)?;
        let error = repair.publish(48000).unwrap_err();
        assert!(error.to_string().contains("Project changed"));
        assert_eq!(fs::read_dir(&dir.0)?.count(), 2);
        assert_eq!(fs::read(&source)?, replaced);
        assert_eq!(fs::read(&moved)?.as_slice(), wav.as_slice());
        fs::write(&source, &original)?;
        let (copy, published) = repair.publish_reviewed(48000)?;
        assert!(Repair::inspect(&copy)?.is_none());
        let ctl = Controller::open(&copy, true)?;
        let id = repair.issues()[0].media.id();
        assert_eq!(ctl.native_audio(id).unwrap().frames(), 192000);
        assert_eq!(
            ctl.project().media()[&id].path_relative(),
            Some("renamed.wav")
        );
        assert_eq!(
            ctl.project().passthrough(),
            repair.loaded.document.passthrough()
        );
        drop(ctl);
        let saved = fs::read(&copy)?;
        assert_eq!(published, blake3::hash(&saved));
        fs::write(&copy, &original)?;
        assert!(Controller::open_reviewed(&copy, true, published).is_err());
        assert!(Repair::inspect_generation(&copy, Some(published)).is_err());
        assert_eq!(fs::read(&copy)?, original);
        fs::write(&copy, &saved)?;
        let confirmed = Controller::open_reviewed(&copy, true, published)?;
        assert_eq!(
            confirmed.project().meta().id,
            repair.loaded.document.meta().id
        );
        drop(confirmed);
        let second = dir.0.join("again.wav");
        fs::rename(&moved, &second)?;
        fs::write(&moved, b"different")?;
        let mut repair = Repair::inspect(&copy)?.unwrap();
        // A valid, repairable binary under a different checkpoint owner must
        // not bypass Open's identity guard via the missing-media fallback.
        let checkpoint = |owner: ProjectId, token: ProjectId| {
            dir.0
                .join(format!("song.rizz.rune_{owner}_123_{token}.rizz"))
        };
        let owner = repair.loaded.document.meta().id;
        let legacy = checkpoint(owner, ProjectId::new());
        fs::write(&legacy, &saved)?;
        assert!(Repair::inspect(&legacy)?.is_some());
        for path in [
            checkpoint(ProjectId::new(), ProjectId::new()),
            checkpoint(owner, "00000000-0000-8000-8000-000000000000".parse()?),
        ] {
            fs::write(&path, &saved)?;
            let error = Repair::inspect_generation(&path, Some(published))
                .err()
                .unwrap();
            assert!(error.to_string().contains("Checkpoint identity changed"));
            assert_eq!(fs::read(path)?, saved);
        }
        repair.locate(0, &second)?;
        let next = repair.publish(48000)?;
        assert_ne!(next, copy);
        assert!(Repair::inspect(&next)?.is_none());
        assert_eq!(fs::read(&copy)?, saved);
        assert_eq!(fs::read(&source)?, original);
        assert_eq!(fs::read(&moved)?, b"different");
        assert_eq!(fs::read(&second)?.as_slice(), wav.as_slice());
        Ok(())
    }
}
