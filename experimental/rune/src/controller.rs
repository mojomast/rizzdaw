//! Framework-independent project and audio controller.

mod arrange;
pub use arrange::{AudioWindow, SplitConflict, SplitOptions};
mod audio;
mod automation;
mod bounce;
mod browser;
pub mod browser_index;
pub mod browser_preview;
pub use browser::{BrowserImportDone, BrowserImportPoll};
mod collect;
pub use collect::{CollectionReview, ReviewMedia, ReviewMediaState};
mod comp;
mod drums;
#[cfg(feature = "workspace-experimental")]
mod eq_panel;
pub mod export;
pub mod forge;
mod freeze;
mod fx;
pub(crate) mod generated;
pub use fx::MasterCeiling;
pub mod ideas;
mod ingest;
mod macro_lanes;
#[cfg(feature = "manifold-experimental")]
pub mod manifold;
mod mix;
pub mod monitor;
mod notes;
pub use comp::{Overlap, overlaps};
pub use notes::{Grid, MidiTransform, Note as MidiNote, NoteSpan};
pub mod plugins;
mod project;
pub mod record;
pub mod recovery;
pub mod relink;
pub mod routing;
mod sampler;
pub use sampler::playback::Playback as SamplerPlayback;
pub mod save;
mod stretch;
pub mod takes;
#[cfg(test)]
mod tests;
pub mod timing;
mod tracks;
mod transport;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rizz_core::document::MAX_CLIP_GAIN_DB;
use rizz_core::edit::{EditCommand, TrackMix, apply};
use rizz_core::engine_api::TransportCmd;
use rizz_core::undo::UndoStack;
use rizz_core::{ClipId, Db, Document, MediaId, Samples, Ticks, TimeMap, TrackId};
use rizz_media::DecodedBuffer;
use rizz_persist::Extensions;

use audio::Audio;
pub use audio::Telemetry;

/// Undo history plus the monotonic document revision used by mixer routing
/// intents. Every successful mutation of the current snapshot advances the
/// revision, including undo/redo restoration to a previously seen document.
#[derive(Debug, Clone)]
struct History {
    inner: UndoStack,
    // One per Open. Staged history clones retain the same authority through
    // Undo/Redo, independently of sample-rate-specific engine resources.
    #[cfg(any(unix, windows))]
    save_session: Arc<()>,
    revision: u64,
    restore_revision: u64,
    #[cfg(test)]
    cue_revision: Option<Arc<std::sync::atomic::AtomicU64>>,
    // Permission for initial adoption only. Later saves carry their own
    // verified generation in SaveTarget, independently of undo/redo.
    opened_digest: Option<String>,
    welcome_placeholder: bool,
}

impl History {
    fn new(doc: Arc<Document>) -> Self {
        Self {
            inner: UndoStack::new(doc),
            #[cfg(any(unix, windows))]
            save_session: Arc::new(()),
            revision: 0,
            restore_revision: 0,
            #[cfg(test)]
            cue_revision: None,
            opened_digest: None,
            welcome_placeholder: false,
        }
    }

    fn advance_if_changed(&mut self, before: &Arc<Document>) {
        if !Arc::ptr_eq(before, self.inner.current()) {
            self.revision += 1;
        }
    }

    fn push(&mut self, label: impl Into<String>, doc: Arc<Document>) {
        let before = Arc::clone(self.inner.current());
        self.inner.push(label, doc);
        self.advance_if_changed(&before);
        #[cfg(test)]
        self.publish_cue_revision();
    }

    // A staged Undo/Redo shares this observer. Only notify it on commit:
    // a rejected graph must not invalidate audio for the current document.
    #[cfg(test)]
    fn publish_cue_revision(&self) {
        if let Some(revision) = &self.cue_revision {
            revision.store(self.revision, std::sync::atomic::Ordering::Release);
        }
    }

    fn undo(&mut self) -> Option<Arc<Document>> {
        let before = Arc::clone(self.inner.current());
        let next = self.inner.undo();
        if next.is_some() {
            self.restore_revision += 1;
        }
        self.advance_if_changed(&before);
        next
    }

    fn redo(&mut self) -> Option<Arc<Document>> {
        let before = Arc::clone(self.inner.current());
        let next = self.inner.redo();
        if next.is_some() {
            self.restore_revision += 1;
        }
        self.advance_if_changed(&before);
        next
    }

    fn begin_gesture(&mut self, label: impl Into<String>) {
        self.inner.begin_gesture(label);
    }

    fn end_gesture(&mut self) {
        self.inner.end_gesture();
    }

    fn mark_saved(&mut self) {
        self.inner.mark_saved();
    }
}

impl std::ops::Deref for History {
    type Target = UndoStack;

    fn deref(&self) -> &Self::Target {
        &self.inner
    }
}

/// Non-RT owner. Keep the document private so the graph cannot fall behind edits.
pub struct DocumentController {
    auto_crossfade: bool,
    audio: Audio,
    history: History,
    source: PathBuf,
    extensions: Extensions,
    warnings: Vec<String>,
    // PCM stays resident while undo/redo can refer to an imported source.
    import_remaining: u64,
    browser_import: Option<browser::BrowserImport>,
    forge_job: Option<forge::ForgeJob>,
}

pub type Controller = DocumentController;

impl DocumentController {
    /// Publish a blank session through the same verified no-overwrite path as a copy.
    pub fn create(path: &Path) -> Result<PathBuf> {
        Self::create_reviewed(path).map(|(path, _)| path)
    }

    /// Bind automatic startup to the bytes actually published by this call.
    pub fn create_reviewed(path: &Path) -> Result<(PathBuf, blake3::Hash)> {
        let doc = Self::blank_document(path);
        let path = std::path::absolute(path)?;
        let (published, digest) = project::publish_generation(
            &path.with_file_name(".rune-new"),
            &path,
            &doc,
            &Extensions::default(),
        )?;
        Ok((published, blake3::Hash::from_hex(digest)?))
    }

    fn blank_document(path: &Path) -> Document {
        use rizz_core::{ProjectId, ProjectMeta, Track};
        let stamp = rizz_persist::autosave::format_utc_compact(std::time::SystemTime::now());
        let date = format!(
            "{}-{}-{}T{}:{}:{}.{}Z",
            &stamp[..4],
            &stamp[4..6],
            &stamp[6..8],
            &stamp[9..11],
            &stamp[11..13],
            &stamp[13..15],
            &stamp[15..18]
        );
        let title = path.file_stem().unwrap_or_default().to_string_lossy();
        Document::new(ProjectMeta::new(
            ProjectId::new(),
            title,
            date,
            env!("CARGO_PKG_VERSION"),
        ))
        .with_track(Arc::new(Track::new(
            TrackId::new(),
            "Audio 1",
            rizz_core::document::Rgb::new(94, 206, 202),
        )))
    }

    /// An unsaved Welcome backdrop. The suggested path grants no in-place
    /// save authority: history has no opened generation until Save As.
    pub fn welcome_blank(path: &Path, null_audio: bool) -> Result<Self> {
        let source = std::path::absolute(path)?;
        let document = Arc::new(Self::blank_document(&source));
        let mut warnings = Vec::new();
        let audio = Audio::start(&document, &source, null_audio, &mut warnings)?;
        let import_remaining = project::snapshot_limit(&document, audio.map.sample_rate())?;
        Ok(Self {
            auto_crossfade: false,
            audio,
            history: History {
                welcome_placeholder: true,
                ..History::new(document)
            },
            source,
            extensions: Extensions::default(),
            warnings,
            import_remaining,
            browser_import: None,
            forge_job: None,
        })
    }

    /// Adopt a new verified sibling as the saved session. Never replace an input file.
    pub fn save_as(&mut self, path: &Path) -> Result<()> {
        self.save_as_verified(path).map(drop)
    }
    pub fn save_as_verified(&mut self, path: &Path) -> Result<Option<save::SaveTarget>> {
        self.commit_plugin_changes()?;
        let saved = self.captured_project()?;
        project::admission(self.project(), self.render_rate(), self.source())?;
        let (published, digest) =
            project::publish_generation(&self.source, path, &saved, &self.extensions)?;
        self.finish_save_as(published, saved, digest)
    }

    fn finish_save_as(
        &mut self,
        path: PathBuf,
        saved: Arc<Document>,
        digest: String,
    ) -> Result<Option<save::SaveTarget>> {
        // A verified backup may legitimately lack overwrite permission. A
        // replaced file, even one with the same notes but different extensions,
        // must never switch the session or clear its dirty marker.
        let target = save::SaveTarget::adopt_snapshot(self, &path, saved.clone(), &digest).ok();
        if target.is_none() {
            let (loaded, observed) = project::read_session(&path, true)?;
            ensure!(
                observed.as_ref() == Some(&digest) && loaded.document == saved,
                "Save As file changed during publication · choose another name"
            );
        }
        self.source = path;
        self.history.opened_digest = Some(digest);
        self.history.welcome_placeholder = false;
        self.history.mark_saved();
        Ok(target)
    }
    /// Blocking load. `null_audio` uses the real engine on a timed null driver.
    pub fn open(path: impl AsRef<Path>, null_audio: bool) -> Result<Self> {
        Self::load(path.as_ref(), null_audio, false, None)
    }

    /// Preserve external inserts as offline slots. Only an explicit user action
    /// in this session may bind a scanned module to one of these slots.
    pub fn open_preserving(path: &Path, null_audio: bool) -> Result<Self> {
        Self::load(path, null_audio, true, None)
    }
    pub fn open_reviewed(path: &Path, null_audio: bool, generation: blake3::Hash) -> Result<Self> {
        Self::load(path, null_audio, true, Some(generation))
    }
    fn load(
        path: &Path,
        null_audio: bool,
        allow_offline: bool,
        reviewed: Option<blake3::Hash>,
    ) -> Result<Self> {
        let source = std::path::absolute(path)?;
        let (loaded, opened_digest, _) =
            project::read_generation(&source, allow_offline, reviewed)?;
        recovery::verify_checkpoint(&source, loaded.document.meta().id, opened_digest.as_deref())?;
        let mut warnings = loaded.warnings.iter().map(|w| format!("{w:?}")).collect();
        let audio = Audio::start(&loaded.document, &source, null_audio, &mut warnings)?;
        let import_remaining = project::snapshot_limit(&loaded.document, audio.map.sample_rate())?;
        let mut history = History::new(loaded.document);
        history.opened_digest = opened_digest;
        Ok(Self {
            auto_crossfade: false,
            audio,
            history,
            source,
            extensions: loaded.extensions,
            warnings,
            import_remaining,
            browser_import: None,
            forge_job: None,
        })
    }

    pub fn project(&self) -> &Arc<Document> {
        self.history.current()
    }

    pub fn source(&self) -> &Path {
        &self.source
    }

    pub fn extensions(&self) -> &Extensions {
        &self.extensions
    }

    pub fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub fn native_audio(&self, media: MediaId) -> Option<Arc<DecodedBuffer>> {
        self.audio.cache.native(media)
    }

    pub fn undo_stack(&self) -> &UndoStack {
        &self.history
    }

    /// Monotonic document revision for draft UI intent validation.
    pub fn document_revision(&self) -> u64 {
        self.history.revision
    }

    pub fn document_restore_revision(&self) -> u64 {
        self.history.restore_revision
    }

    /// Recording admission must include an accepted Play before telemetry
    /// catches up, and an accepted Stop while its audible fade is still live.
    pub fn playback_pending_or_active(&self) -> bool {
        self.audio.playback_pending_or_active()
    }

    pub fn play(&mut self) -> Result<()> {
        #[cfg(feature = "manifold-experimental")]
        self.check_manifold_sources()?;
        self.audio.send(TransportCmd::Play)
    }

    pub fn stop(&mut self) -> Result<()> {
        self.audio.monitor.silence();
        self.audio.send(TransportCmd::Stop)
    }

    pub fn seek(&mut self, ticks: i64) -> Result<()> {
        let pos = Ticks(ticks);
        let samples = self.audio.map.ticks_to_samples(pos);
        ensure!(
            ticks >= 0 && samples < Samples(i64::MAX / 2),
            "seek out of range"
        );
        self.audio.send(TransportCmd::Seek(pos))?;
        Ok(())
    }

    pub fn telemetry(&mut self) -> Telemetry {
        self.audio.telemetry()
    }

    pub fn begin_gesture(&mut self, label: impl Into<String>) {
        self.history.begin_gesture(label);
    }

    pub fn end_gesture(&mut self) {
        self.history.end_gesture();
    }

    pub fn set_volume(&mut self, track: TrackId, db: f32) -> Result<()> {
        let volume = Db::new(db).context("invalid track volume")?;
        if self
            .project()
            .track(track)
            .is_some_and(|t| t.volume_db() == volume)
        {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetTrackMix {
            track,
            mix: TrackMix::Volume(volume),
        })
    }

    pub fn set_pan(&mut self, track: TrackId, pan: f32) -> Result<()> {
        if self.project().track(track).is_some_and(|t| t.pan() == pan) {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetTrackMix {
            track,
            mix: TrackMix::Pan(pan),
        })
    }

    pub fn set_clip_gain(&mut self, clip: ClipId, db: f32) -> Result<()> {
        // CR-011: validate requests even if the existing level would be unchanged.
        let current = self.gain_target(clip)?;
        let gain_db = Db::new(db).context("invalid clip gain")?;
        ensure!(
            gain_db == Db::NEG_INF || (-120.0..=MAX_CLIP_GAIN_DB).contains(&db),
            "clip gain must be -120 to +{MAX_CLIP_GAIN_DB} dB or -inf"
        );
        if current.gain_db() == gain_db {
            return self.audio.ensure_ready();
        }
        self.edit(EditCommand::SetClipGain { clip, gain_db })
    }

    fn edit(&mut self, command: EditCommand) -> Result<()> {
        // Direct Forge playback schedules notes, not the clip's audio envelope.
        if let EditCommand::SetClipGain { clip, .. } | EditCommand::SetFade { clip, .. } = &command
            && self.project().tracks().iter().any(|track| {
                track.clip(*clip).is_some()
                    && track.native_instrument().is_some()
                    && forge::live_midi(track)
            })
        {
            anyhow::bail!("Live Forge uses note velocity and track volume, not clip gain or fades");
        }
        let next = apply(self.project(), &command)?;
        if !self.audio.fast_mix(&command)? {
            self.audio.rebuild(&next)?;
        }
        self.history.push(command.label(), next);
        Ok(())
    }

    pub fn undo(&mut self) -> Result<bool> {
        self.restore(History::undo)
    }

    pub fn redo(&mut self) -> Result<bool> {
        self.restore(History::redo)
    }

    fn restore(&mut self, step: fn(&mut History) -> Option<Arc<Document>>) -> Result<bool> {
        self.commit_plugin_changes()?;
        // Only commit history once the engine has accepted the replacement.
        let mut staged = self.history.clone();
        let Some(next) = step(&mut staged) else {
            // An empty undo/redo still ends an open gesture.
            self.history = staged;
            return Ok(false);
        };
        self.audio.rebuild(&next)?;
        self.history = staged;
        #[cfg(test)]
        self.history.publish_cue_revision();
        Ok(true)
    }

    /// Publish a fresh sibling; leave source path and dirty state alone.
    pub fn save_copy(&self) -> Result<PathBuf> {
        let name = format!("Rune Copy {}.rizz", rizz_core::ProjectId::new());
        self.save_copy_to(self.source.with_file_name(name))
    }

    pub fn save_copy_to(&self, path: impl AsRef<Path>) -> Result<PathBuf> {
        self.publish_snapshot(path.as_ref(), self.captured_project()?.as_ref())
    }
    fn publish_snapshot(&self, path: &Path, saved: &Document) -> Result<PathBuf> {
        project::admission(self.project(), self.render_rate(), self.source())?;
        project::publish(&self.source, path, saved, &self.extensions)
    }
}
