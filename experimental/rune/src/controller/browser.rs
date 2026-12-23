//! Place a whole resident source, independently of any edits to its existing clips.
use super::*;
use rizz_core::{Clip, ConstantTempoMap};

impl DocumentController {
    pub fn place_media(&mut self, media: MediaId, track: TrackId, tick: i64) -> Result<ClipId> {
        let doc = self.project();
        let target = doc.track(track).context("Select a track first")?;
        rizz_engine::freeze::ensure_editable(target).map_err(anyhow::Error::msg)?;
        let flags: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(target.passthrough().as_json().unwrap_or("{}"))?;
        ensure!(
            !["locked", "org.rizzdaw.locked"]
                .iter()
                .any(|key| flags.get(*key).and_then(|v| v.as_bool()) == Some(true)),
            "Track is locked"
        );
        for clip in target.clips() {
            if let Some(data) = clip.passthrough().as_json() {
                ensure!(
                    !data.contains("org.rizzdaw.comp.v1")
                        && !data.contains("org.rizzdaw.crossfade.v1"),
                    "Resolve comps and crossfades first"
                );
            }
        }

        // The cache can outlive an undone import. Require membership in this snapshot too.
        let source = doc
            .media()
            .get(&media)
            .context("Source no longer in project")?;
        ensure!(self.native_audio(media).is_some(), "Audio is not resident");
        let map = ConstantTempoMap::new(doc.tempo(), source.native_rate())?;
        let length = map.samples_to_ticks(Samples(i64::try_from(source.length_frames())?));
        let end = tick
            .checked_add(length.get())
            .context("Clip end out of range")?;
        ensure!(
            tick >= 0 && self.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
            "Placement out of range"
        );
        let name = source
            .path_relative()
            .unwrap_or(source.path_absolute())
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or("Audio");
        let id = ClipId::new();
        let clip = Clip::new(id, media, Ticks(tick), length)?.with_name(name);
        self.edit(EditCommand::AddClip { track, clip })?;
        Ok(id)
    }
}

use rizz_media::{ImportOptions, PeakCache, import::VerifiedSnapshot};
use std::io::Cursor;
use std::sync::{Arc, mpsc};

/// A browser import whose document edit was applied as one undoable gesture.
#[derive(Clone, Debug)]
pub struct BrowserImportDone {
    pub clip: ClipId,
    pub track: TrackId,
    pub created_track: bool,
    pub path: PathBuf,
    pub peaks: Option<Arc<rizz_media::PeakPyramid>>,
}

pub enum BrowserImportPoll {
    None,
    Running,
    Finished(Result<BrowserImportDone, String>),
}

pub(super) struct BrowserImport {
    #[cfg(feature = "manifold-experimental")]
    printed_grain: Option<Arc<super::manifold::grain_voice::print::Receipt>>,
    rx: mpsc::Receiver<Result<PreparedImport, String>>,
    revision: u64,
    engine_rate: u32,
    track: Option<TrackId>,
    new_track: TrackId,
    clip: ClipId,
    media: MediaId,
    tick: i64,
}

struct PreparedImport {
    output: rizz_media::ImportOutput,
    media: rizz_core::MediaRef,
    size: u64,
    name: String,
    flac: bool,
}

fn validate_browser_target(doc: &Document, extensions: &Extensions, track: TrackId) -> Result<()> {
    let target = doc.track(track).context("Select a track first")?;
    rizz_engine::freeze::ensure_editable(target).map_err(anyhow::Error::msg)?;
    super::ingest::check_placement(target.passthrough(), extensions.tracks.get(&track))?;
    for clip in target.clips() {
        super::ingest::check_placement(clip.passthrough(), extensions.clips.get(&clip.id()))?;
    }
    Ok(())
}

struct ImportSource {
    path: PathBuf,
    project_media: Option<Arc<rizz_core::MediaRef>>,
    #[cfg(feature = "manifold-experimental")]
    grain: Option<Arc<super::manifold::grain_voice::print::Receipt>>,
}

impl ImportSource {
    fn new(path: &Path) -> Self {
        Self {
            path: path.to_owned(),
            project_media: None,
            #[cfg(feature = "manifold-experimental")]
            grain: None,
        }
    }

    #[cfg(feature = "manifold-experimental")]
    fn printed(file: &super::manifold::grain_voice::print::Published) -> Result<Self> {
        Ok(Self {
            path: file.import_path()?.to_owned(),
            project_media: None,
            grain: Some(Arc::clone(&file.0)),
        })
    }

    fn import_path(&self) -> Result<PathBuf> {
        if let Some(media) = &self.project_media {
            use rizz_persist::paths::{MediaLocation, resolve_verified_media};
            return match resolve_verified_media(media, Some(&self.path))? {
                MediaLocation::Relative(path) | MediaLocation::Absolute(path) => {
                    Ok(path.canonicalize()?)
                }
                MediaLocation::Missing => anyhow::bail!("Project audio missing"),
            };
        }
        let path = self.path.canonicalize()?;
        #[cfg(feature = "manifold-experimental")]
        if let Some(grain) = &self.grain {
            // Preserve the browser's canonical spelling (including verbatim
            // Windows paths), but never save a redirected media reference.
            ensure!(
                rizz_persist::paths::canonical_path(&path)? == grain.check()?,
                "Grain WAV redirected · import skipped"
            );
        }
        Ok(path)
    }

    fn expected_hash(&self, path: &Path) -> Result<blake3::Hash> {
        // A replacement after resolution must fail VerifiedSnapshot::capture,
        // not silently supply the identity of a different recording.
        if let Some(media) = &self.project_media {
            return Ok(blake3::Hash::from_hex(media.content_hash().as_str())?);
        }
        #[cfg(feature = "manifold-experimental")]
        if let Some(grain) = &self.grain {
            return Ok(grain.hash);
        }
        Ok(rizz_media::hash_file(path)?)
    }
}

fn prepare_import(
    source: ImportSource,
    media_id: MediaId,
    engine_rate: u32,
    project_dir: Option<PathBuf>,
    budget: u64,
    peaks: Option<Arc<PeakCache>>,
) -> Result<PreparedImport> {
    let path = source.import_path()?;
    let absolute = path.to_str().context("Import path must be UTF-8")?;
    let probe = super::ingest::probe_import_path(&path)?;
    ensure!(
        probe.size <= budget.min(64 << 20),
        "Import exceeds resident budget or 64 MiB per file"
    );
    // Mirror synchronous ingest's decoded-media admission check before the
    // worker captures or decodes anything. Completion repeats the full check
    // against the then-current project budget.
    let engine_frames = if engine_rate == probe.rate {
        0
    } else {
        probe
            .frames
            .checked_mul(u64::from(engine_rate))
            .context("Conversion too large")?
            .div_ceil(u64::from(probe.rate))
    };
    let decoded_cost = probe
        .frames
        .checked_add(engine_frames)
        .and_then(|n| n.checked_mul(4 * u64::from(probe.channels.min(2))))
        .context("Import too large")?;
    ensure!(decoded_cost <= budget, "Resident import budget exhausted");
    let hash = source.expected_hash(&path)?;
    let mut media = rizz_core::MediaRef::new(
        media_id,
        absolute,
        rizz_media::to_hex(&hash),
        probe.channels.min(rizz_media::decode::MAX_CHANNELS as u16),
        probe.rate,
        probe.frames,
    )?;
    if let Some(dir) = project_dir.and_then(|p| p.canonicalize().ok())
        && let Ok(relative) = path.strip_prefix(dir)
        && let Some(name) = relative.to_str()
    {
        media = media.with_path_relative(Some(name.replace(std::path::MAIN_SEPARATOR, "/")));
    }
    let snapshot = VerifiedSnapshot::capture(&path, &media, probe.size.min(budget))?;
    #[cfg(feature = "manifold-experimental")]
    if let Some(grain) = &source.grain {
        grain.check()?;
    }
    ensure!(
        snapshot.bytes().len() as u64 == probe.size
            && super::ingest::probe_matches(&probe, Cursor::new(snapshot.bytes()), probe.size),
        "Audio changed during import"
    );
    let flac = path
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("flac"));
    let output = snapshot.import(ImportOptions {
        media_id: Some(media_id),
        engine_rate: Some(engine_rate),
        cache: None,
        peaks,
    })?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .context("Invalid file name")?
        .to_owned();
    Ok(PreparedImport {
        output,
        media,
        size: probe.size,
        name,
        flac,
    })
}

impl DocumentController {
    /// Start importing a browser file. Capture, verification, decode and
    /// resampling run on a worker; completion is collected with
    /// [`Self::poll_browser_import`] and only then mutates the document.
    pub fn start_browser_import(
        &mut self,
        path: &Path,
        track: Option<TrackId>,
        tick: i64,
        peaks: Option<Arc<PeakCache>>,
    ) -> Result<()> {
        self.dispatch_import(ImportSource::new(path), track, tick, peaks)
    }

    /// Project rows identify a document member, not a filesystem selection.
    pub fn start_project_browser_import(
        &mut self,
        media: MediaId,
        track: Option<TrackId>,
        tick: i64,
        peaks: Option<Arc<PeakCache>>,
    ) -> Result<()> {
        let mut source = ImportSource::new(self.source());
        source.project_media = Some(
            self.project()
                .media()
                .get(&media)
                .context("Source no longer in project")?
                .clone(),
        );
        self.dispatch_import(source, track, tick, peaks)
    }

    /// A printed grain always goes onto a new arrangement lane. Take the
    /// publication itself so a copied pathname cannot drop verification.
    #[cfg(feature = "manifold-experimental")]
    pub fn start_grain_import(
        &mut self,
        file: &super::manifold::grain_voice::print::Published,
        tick: i64,
        peaks: Arc<PeakCache>,
    ) -> Result<()> {
        self.dispatch_import(ImportSource::printed(file)?, None, tick, Some(peaks))
    }

    fn dispatch_import(
        &mut self,
        source: ImportSource,
        track: Option<TrackId>,
        tick: i64,
        peaks: Option<Arc<PeakCache>>,
    ) -> Result<()> {
        ensure!(
            self.browser_import.is_none(),
            "Another browser import is still running"
        );
        ensure!(tick >= 0, "Negative import position");
        ensure!(source.path.to_str().is_some(), "Import path must be UTF-8");
        self.audio.ensure_ready()?;
        if let Some(track) = track {
            validate_browser_target(self.project(), &self.extensions, track)?;
        }
        let media = MediaId::new();
        let clip = ClipId::new();
        let new_track = TrackId::new();
        let project_dir = self.source.parent().map(Path::to_path_buf);
        let rate = self.audio.map.sample_rate();
        let budget = self.import_remaining;
        #[cfg(feature = "manifold-experimental")]
        let printed_grain = source.grain.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("rune-browser-import".into())
            .spawn(move || {
                let outcome = prepare_import(source, media, rate, project_dir, budget, peaks)
                    .map_err(|e| format!("{e:#}"));
                let _ = tx.send(outcome);
            })
            .context("starting browser import worker")?;
        self.browser_import = Some(BrowserImport {
            #[cfg(feature = "manifold-experimental")]
            printed_grain,
            rx,
            revision: self.document_revision(),
            engine_rate: rate,
            track,
            new_track,
            clip,
            media,
            tick,
        });
        Ok(())
    }

    pub fn cancel_browser_import(&mut self) {
        // The verified capture/decode is bounded by the ingest file cap but is
        // not interruptible inside symphonia. Dropping the receiver abandons
        // the result before any document mutation or cache publication.
        self.browser_import = None;
    }

    pub fn browser_import_active(&self) -> bool {
        self.browser_import.is_some()
    }

    /// Follows the actual worker slot, including cancellation or collection
    /// by a floating Browser before the primary window's next frame.
    #[cfg(feature = "manifold-experimental")]
    pub fn grain_import_active(&self) -> bool {
        self.browser_import
            .as_ref()
            .is_some_and(|job| job.printed_grain.is_some())
    }

    /// Collect a pending browser import. Document validation, cache
    /// publication, engine rebuild and undo publication happen here on the
    /// controller thread, never on the worker.
    pub fn poll_browser_import(&mut self) -> BrowserImportPoll {
        enum Outcome {
            Empty,
            Failed(String),
            Ready(Box<PreparedImport>),
        }
        let Some(pending) = &self.browser_import else {
            return BrowserImportPoll::None;
        };
        let outcome = match pending.rx.try_recv() {
            Ok(Ok(prepared)) => Outcome::Ready(Box::new(prepared)),
            Ok(Err(error)) => Outcome::Failed(error),
            Err(mpsc::TryRecvError::Empty) => Outcome::Empty,
            Err(mpsc::TryRecvError::Disconnected) => {
                Outcome::Failed("browser import worker stopped".into())
            }
        };
        if matches!(outcome, Outcome::Empty) {
            return BrowserImportPoll::Running;
        }
        let Some(pending) = self.browser_import.take() else {
            return BrowserImportPoll::Finished(Err("browser import state disappeared".into()));
        };
        let result = match outcome {
            Outcome::Ready(prepared) => self.finish_browser_import(pending, *prepared),
            Outcome::Failed(error) => Err(error),
            Outcome::Empty => Err("browser import worker stopped".into()),
        };
        BrowserImportPoll::Finished(result)
    }

    fn finish_browser_import(
        &mut self,
        pending: BrowserImport,
        prepared: PreparedImport,
    ) -> Result<BrowserImportDone, String> {
        (|| -> Result<BrowserImportDone> {
            // Drag/drop and browser rows do not own a Ctrl+I path entry.
            // A late decode must not close a new gesture or erase Redo after
            // Undo, even when the original track is still a valid target.
            ensure!(
                self.document_revision() == pending.revision && !self.undo_stack().in_gesture(),
                "Project changed while importing · finish edits and retry the import"
            );
            // Changing the device on a freshly opened project can replace the
            // engine and its cache without changing the document revision.
            ensure!(
                self.audio.map.sample_rate() == pending.engine_rate,
                "Output rate changed while importing · retry at the new rate"
            );
            let created_track = pending.track.is_none();
            let track = pending.track.unwrap_or(pending.new_track);
            let mut staged = if created_track {
                let count = self.project().tracks().len();
                apply(
                    self.project(),
                    &EditCommand::AddTrack {
                        id: track,
                        name: format!("Audio {}", count + 1),
                        color: rizz_core::document::Rgb::new(84, 196, 180),
                        index: None,
                    },
                )?
            } else {
                self.project().clone()
            };
            validate_browser_target(&staged, &self.extensions, track)?;
            let media = prepared.media;
            ensure!(media.id() == pending.media, "browser import id mismatch");
            let native = ConstantTempoMap::new(staged.tempo(), media.native_rate())?;
            let duration = native.samples_to_ticks(Samples(i64::try_from(media.length_frames())?));
            let end = pending
                .tick
                .checked_add(duration.get())
                .context("Clip end out of range")?;
            ensure!(
                self.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
                "Clip end out of range"
            );
            let clip = Clip::new(pending.clip, media.id(), Ticks(pending.tick), duration)?
                .with_name(&prepared.name);
            // Bind to the verified import IDs before the single AddClip transaction.
            #[cfg(feature = "manifold-experimental")]
            let clip = match pending
                .printed_grain
                .as_ref()
                .and_then(|r| r.recipe.as_ref())
            {
                Some(recipe) => recipe.attach(&staged, clip, &media)?,
                None => clip,
            };
            staged = apply(
                &staged,
                &EditCommand::AddMedia {
                    media: media.clone(),
                },
            )?;
            let next = apply(&staged, &EditCommand::AddClip { track, clip })?;
            let rate = self.audio.map.sample_rate();
            let limit = project::admission(&next, rate, self.source())?;
            let frames = media.length_frames();
            let engine_frames = if rate == media.native_rate() {
                0
            } else {
                frames
                    .checked_mul(rate.into())
                    .context("Conversion too large")?
                    .div_ceil(media.native_rate().into())
            };
            let cost = frames
                .checked_add(engine_frames)
                .and_then(|n| n.checked_mul(4 * u64::from(media.channels())))
                .context("Import too large")?;
            let remaining = self
                .import_remaining
                .checked_sub(cost)
                .context("Resident import budget exhausted")?;
            ensure!(
                remaining >= prepared.size && (engine_frames == 0 || remaining >= cost),
                "Insufficient conversion workspace"
            );
            if prepared.flac {
                let scratch = 4 * prepared.size.min(16 << 20);
                ensure!(
                    remaining.min(limit) >= prepared.size + scratch,
                    "Insufficient FLAC workspace"
                );
            }

            // The worker may have finished before this poll. Retain the file
            // pin through the final identity check before cache publication.
            #[cfg(feature = "manifold-experimental")]
            if let Some(receipt) = &pending.printed_grain {
                receipt.check()?;
                ensure!(
                    receipt.hash == prepared.output.hash,
                    "Grain WAV changed · import skipped"
                );
            }
            self.audio
                .cache
                .insert_native(media.id(), prepared.output.native.clone());
            if let Some(resampled) = &prepared.output.resampled {
                self.audio.cache.insert(media.id(), resampled.clone());
            }
            if let Err(error) = self.audio.rebuild(&next) {
                self.audio.cache.evict(media.id());
                return Err(error);
            }
            self.warnings
                .extend(prepared.output.warnings.iter().map(ToString::to_string));
            self.import_remaining = remaining;
            self.history.push("Import audio", next);
            Ok(BrowserImportDone {
                clip: pending.clip,
                track,
                created_track,
                path: prepared.output.path.clone(),
                peaks: prepared.output.peaks.clone(),
            })
        })()
        .map_err(|e| format!("{e:#}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "manifold-experimental")]
    #[test]
    fn grain_handoff_verifies_the_print_after_the_publisher_drops() -> Result<()> {
        use crate::controller::manifold::grain_voice::{GrainVoice, print};
        use std::fs;

        let folder = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let project = DocumentController::create(&folder.path().join("Print.rizz"))?;
        let rate = 48_000;
        let voice = GrainVoice::prepare([0.25, -0.125].repeat(4_800), rate, rate)?;
        let published = print::write(
            voice,
            rate,
            &[print::Note {
                start: 0,
                end: 12_000,
                pitch: 60,
                velocity: 0.5,
            }],
            &project,
            rizz_core::ProjectId::new(),
        )?;
        let path = published.import_path()?.to_owned();
        assert!(ImportSource::new(&path).grain.is_none());
        let bytes = fs::read(&path)?;
        let original = blake3::hash(&bytes);
        // Split dispatch and worker entry deterministically, without a sleep.
        let intact = ImportSource::printed(&published)?;
        let changed = ImportSource::printed(&published)?;
        let swapped = ImportSource::printed(&published)?;
        drop(published);
        let prepare = |source| prepare_import(source, MediaId::new(), rate, None, 64 << 20, None);
        assert_eq!(prepare(intact)?.output.hash, original);

        // Same object, valid stereo WAV, same size and restored write time.
        // The metadata guard alone must not authorize this content.
        let modified = fs::metadata(&path)?.modified()?;
        let mut other = bytes.clone();
        let last = other.len() - 4;
        other[last..].copy_from_slice(&0.25_f32.to_le_bytes());
        assert_ne!(other, bytes);
        fs::write(&path, &other)?;
        fs::File::options()
            .write(true)
            .open(&path)?
            .set_modified(modified)?;
        changed.grain.as_ref().unwrap().check()?;
        let error = prepare(changed).err().context("accepted altered print")?;
        assert!(
            error.to_string().contains("Content hash changed"),
            "{error:#}"
        );

        fs::rename(&path, folder.path().join("moved.wav"))?;
        fs::write(&path, &other)?;
        assert!(prepare(swapped).is_err());
        // A later ordinary import of that filename has no stale approval.
        let ordinary = ImportSource::new(&path);
        assert!(ordinary.grain.is_none());
        assert_eq!(prepare(ordinary)?.output.hash, blake3::hash(&other));
        assert_eq!(fs::read(path)?, other);
        Ok(())
    }

    fn write_import_wav(path: &Path, frames: usize) {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 48_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for i in 0..frames {
            let sample = ((i as f32 / 40.0).sin() * 9_000.0) as i16;
            writer.write_sample(sample).unwrap();
            writer.write_sample(-sample).unwrap();
        }
        writer.finalize().unwrap();
    }

    #[test]
    fn filesystem_import_decodes_off_thread_and_finishes_as_one_undoable_placement() -> Result<()> {
        let base = std::env::temp_dir().join(format!("rune-browser-import-{}", std::process::id()));
        std::fs::create_dir_all(&base)?;
        let project_path = base.join("browser-import.rizz");
        DocumentController::create(&project_path)?;
        let mut ctl = DocumentController::open(&project_path, true)?;
        let wav = base.join("import-me.wav");
        write_import_wav(&wav, 4_800);
        let track = ctl.add_track("Browser target")?;
        let peak_cache = Arc::new(PeakCache::new(base.join("peak-cache")));
        ctl.start_browser_import(&wav, Some(track), 0, Some(peak_cache.clone()))?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let done = loop {
            match ctl.poll_browser_import() {
                BrowserImportPoll::Finished(result) => break result.map_err(anyhow::Error::msg)?,
                BrowserImportPoll::None => anyhow::bail!("browser import disappeared"),
                BrowserImportPoll::Running => {
                    anyhow::ensure!(std::time::Instant::now() < deadline, "import timed out");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        assert_eq!(done.track, track);
        assert!(!done.created_track);
        assert!(done.peaks.is_some());
        assert_eq!(peak_cache.build_count(), 1);
        let target = ctl.project().track(track).unwrap();
        assert_eq!(target.clips().len(), 1);
        assert_eq!(target.clips()[0].id(), done.clip);
        assert_eq!(ctl.project().media().len(), 1);
        assert!(ctl.native_audio(target.clips()[0].media()).is_some());
        assert!(ctl.undo()?);
        let target = ctl.project().track(track).unwrap();
        assert!(target.clips().is_empty());
        assert!(ctl.project().media().is_empty());
        drop(ctl);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn late_browser_import_rejects_old_rate_and_retries_on_the_new_device() -> Result<()> {
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};
        let base = std::env::temp_dir().join(format!("rune-import-rate-{}", TrackId::new()));
        std::fs::create_dir(&base)?;
        let path = DocumentController::create(&base.join("Session.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let before = ctl.project().clone();
        let id = before.tracks()[0].id();
        let wav = base.join("rate.wav");
        write_import_wav(&wav, 4_800);
        let finish = |ctl: &mut DocumentController| -> Result<BrowserImportDone> {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
            loop {
                match ctl.poll_browser_import() {
                    BrowserImportPoll::Finished(result) => {
                        return result.map_err(anyhow::Error::msg);
                    }
                    BrowserImportPoll::None => anyhow::bail!("missing import"),
                    BrowserImportPoll::Running => {
                        ensure!(std::time::Instant::now() < deadline, "import timed out");
                        std::thread::sleep(std::time::Duration::from_millis(2));
                    }
                }
            }
        };
        assert_eq!(ctl.render_rate(), 48_000);
        ctl.start_browser_import(&wav, Some(id), 0, None)?;
        let backend = FakeBackend::new();
        backend.add_device(FakeDevice::new("alternate", "Alternate"));
        backend.set_default(Some("alternate"));
        backend.set_device_rate("alternate", 44_100);
        ctl.replace_output(
            Some(rizz_audio_io::AudioSettings {
                sample_rate: Some(44_100),
                ..Default::default()
            }),
            Box::new(backend),
        )?;
        assert_eq!(ctl.render_rate(), 44_100);
        let err = finish(&mut ctl).unwrap_err();
        assert!(err.to_string().contains("Output rate changed"), "{err}");
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(!ctl.undo_stack().is_dirty());
        ctl.start_browser_import(&wav, Some(id), 0, None)?;
        assert_eq!(finish(&mut ctl)?.track, id);
        assert_eq!(ctl.project().track(id).unwrap().clips().len(), 1);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        drop(ctl);
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[test]
    fn late_browser_import_cannot_destroy_redo_on_a_surviving_track() -> Result<()> {
        let base = std::env::temp_dir().join(format!("rune-import-undo-{}", TrackId::new()));
        std::fs::create_dir(&base)?;
        let path = DocumentController::create(&base.join("Session.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].id();
        ctl.set_pan(id, 0.5)?;
        let panned = ctl.project().clone();
        let wav = base.join("take.wav");
        write_import_wav(&wav, 4_800);
        ctl.start_browser_import(&wav, Some(id), 0, None)?;
        // Only poll publishes. Undo therefore always precedes publication,
        // regardless of whether decoding is already complete.
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            match ctl.poll_browser_import() {
                BrowserImportPoll::Finished(Err(e)) => {
                    assert!(e.contains("Project changed"), "{e}");
                    break;
                }
                BrowserImportPoll::Running => {
                    ensure!(std::time::Instant::now() < deadline, "import timed out");
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
                _ => anyhow::bail!("expected stale import refusal"),
            }
        }
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.project().media().is_empty());
        assert!(ctl.redo()? && Arc::ptr_eq(&panned, ctl.project()));
        drop(ctl);
        std::fs::remove_dir_all(base)?;
        Ok(())
    }

    #[test]
    fn corrupt_import_fails_without_a_partial_document_edit() -> Result<()> {
        let base = std::env::temp_dir().join(format!(
            "rune-browser-corrupt-import-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)?
                .as_nanos()
        ));
        std::fs::create_dir_all(&base)?;
        let project_path = base.join("browser-corrupt.rizz");
        DocumentController::create(&project_path)?;
        let mut ctl = DocumentController::open(&project_path, true)?;
        let track = ctl.add_track("Browser target")?;
        let undo_len_before = ctl.undo_stack().undo_len();
        let wav = base.join("broken.wav");
        std::fs::write(&wav, b"not audio")?;
        ctl.start_browser_import(&wav, Some(track), 0, None)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let error = loop {
            match ctl.poll_browser_import() {
                BrowserImportPoll::Finished(Err(error)) => break error,
                BrowserImportPoll::Finished(Ok(_)) => anyhow::bail!("corrupt import succeeded"),
                BrowserImportPoll::None => anyhow::bail!("browser import disappeared"),
                BrowserImportPoll::Running => {
                    anyhow::ensure!(std::time::Instant::now() < deadline, "import timed out");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        assert!(!error.is_empty());
        assert!(ctl.project().track(track).unwrap().clips().is_empty());
        assert!(ctl.project().media().is_empty());
        assert_eq!(ctl.undo_stack().undo_len(), undo_len_before);
        drop(ctl);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn empty_arrangement_import_creates_track_in_the_same_undo_step() -> Result<()> {
        let base =
            std::env::temp_dir().join(format!("rune-browser-new-track-{}", std::process::id()));
        std::fs::create_dir_all(&base)?;
        let project_path = base.join("browser-new-track.rizz");
        DocumentController::create(&project_path)?;
        let mut ctl = DocumentController::open(&project_path, true)?;
        let wav = base.join("new-track.wav");
        write_import_wav(&wav, 1_200);
        let initial_tracks = ctl.project().tracks().len();
        ctl.start_browser_import(&wav, None, 0, None)?;
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let done = loop {
            match ctl.poll_browser_import() {
                BrowserImportPoll::Finished(result) => break result.map_err(anyhow::Error::msg)?,
                BrowserImportPoll::None => anyhow::bail!("browser import disappeared"),
                BrowserImportPoll::Running => {
                    anyhow::ensure!(std::time::Instant::now() < deadline, "import timed out");
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
            }
        };
        assert!(done.created_track);
        assert_eq!(ctl.project().tracks().len(), initial_tracks + 1);
        assert_eq!(
            ctl.project()
                .tracks()
                .iter()
                .find(|track| track.id() == done.track)
                .unwrap()
                .clips()
                .len(),
            1
        );
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().tracks().len(), initial_tracks);
        assert!(ctl.project().media().is_empty());
        drop(ctl);
        let _ = std::fs::remove_dir_all(base);
        Ok(())
    }

    #[test]
    fn placement_reuses_resident_audio_in_one_undo_step() -> Result<()> {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../examples/afterglow/Afterglow.rizz.json");
        let mut ctl = Controller::open(path, true)?;
        let before = ctl.project().clone();
        let track = before.tracks()[0].id();
        let media = before.tracks()[0].clips()[0].media();
        let pcm = ctl.native_audio(media).unwrap();
        assert!(ctl.place_media(media, track, i64::MAX).is_err());
        assert!(ctl.place_media(MediaId::new(), track, 0).is_err());
        assert!(!ctl.undo_stack().can_undo());
        let id = ctl.place_media(media, track, 960)?;
        let clip = ctl.project().track(track).unwrap().clip(id).unwrap();
        assert_eq!(
            (clip.media(), clip.start(), clip.length()),
            (media, Ticks(960), Ticks(7680))
        );
        assert_eq!(before.media().len(), ctl.project().media().len());
        assert!(Arc::ptr_eq(&pcm, &ctl.native_audio(media).unwrap()));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }
}
