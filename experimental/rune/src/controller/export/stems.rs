//! One complete native graph pass for every source plus the optional master.

use super::{
    BLOCK, Dither, DocumentController, ExportProgress, OfflineRenderer, Scratch, Snapshot,
    StemLevels, WavDepth, WavRange, create_wav_pin, levels::Meter, remove_wav_stage,
};
use anyhow::{Context, Result, ensure};
use rizz_engine::mix::v2::{Patch, Role};
use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::thread::{self, JoinHandle};

// Keep existing graph width and aggregate output limits including pre-roll.
const MAX_TRACKS: usize = 64;
const MAX_PASS_FRAMES: usize = 512_000_000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Product {
    Stems,
    Delivery,
    TrackedDelivery,
}

/// Source identity and exact relative filename from the project, independently
/// of any files a worker reports or a directory happens to contain.
pub fn delivery_sources(doc: &rizz_core::Document) -> Result<Vec<(rizz_core::TrackId, String)>> {
    ensure!(
        doc.tracks().len() <= MAX_TRACKS,
        "Bounce stems supports up to {MAX_TRACKS} tracks including buses"
    );
    let mut sources = Vec::new();
    for (index, track) in doc.tracks().iter().enumerate() {
        if !track.clips().is_empty()
            && Patch::read(track).map_err(anyhow::Error::msg)?.role == Role::Track
        {
            sources.push((track.id(), file_name(index + 1, track.name())));
        }
    }
    ensure!(
        !sources.is_empty(),
        "Add clips to a source track before bouncing stems"
    );
    Ok(sources)
}

impl DocumentController {
    /// Bounce aligned stereo source WAVs into a fresh subfolder of `parent`.
    /// Post-inserts, duck, pan and fader (including mute/solo routing), before
    /// parent buses, returns and master processing. Not a summable master mix.
    pub fn export_stems_async_to(
        &self,
        parent: &Path,
        range: WavRange,
        depth: WavDepth,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_stems_tracked_to(parent, range, depth, ExportProgress::default())
    }

    pub fn export_stems_tracked_to(
        &self,
        parent: &Path,
        range: WavRange,
        depth: WavDepth,
        progress: ExportProgress,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_set(parent, range, depth, Product::Stems, None, progress)
    }

    /// Publish the stereo master and aligned sources together, from one
    /// immutable snapshot. A failed pass leaves no partial delivery.
    pub fn export_delivery_async_to(
        &self,
        parent: &Path,
        range: WavRange,
        depth: WavDepth,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_set(
            parent,
            range,
            depth,
            Product::Delivery,
            None,
            ExportProgress::default(),
        )
    }

    pub fn export_delivery_tracked_to(
        &self,
        parent: &Path,
        range: WavRange,
        depth: WavDepth,
        progress: ExportProgress,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_set(
            parent,
            range,
            depth,
            Product::TrackedDelivery,
            None,
            progress,
        )
    }

    /// Studio labels the set from the current project. The caller chooses
    /// only the parent; the final child is generated at publication time.
    pub fn export_project_stems_tracked_to(
        &self,
        parent: &Path,
        include_master: bool,
        range: WavRange,
        depth: WavDepth,
        progress: ExportProgress,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        let product = if include_master {
            Product::TrackedDelivery
        } else {
            Product::Stems
        };
        let label = stem_folder_label(self.source(), include_master);
        self.export_set(parent, range, depth, product, Some(label), progress)
    }

    fn export_set(
        &self,
        parent: &Path,
        range: WavRange,
        depth: WavDepth,
        product: Product,
        label: Option<String>,
        progress: ExportProgress,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        #[cfg(feature = "manifold-experimental")]
        self.check_manifold_sources()?;
        ensure!(
            !self.plugins_active() && self.offline_inserts() == 0,
            "Bounce stems requires native devices only · remove external slots first"
        );
        let snapshot = self.wav_snapshot();
        let frames = snapshot.frames(range, depth)?;
        let mut tracks: Vec<_> = delivery_sources(&snapshot.doc)?
            .into_iter()
            .map(|(id, name)| (Some(id), name))
            .collect();
        if product != Product::Stems {
            tracks.push((None, "Master.wav".into()));
        }
        ensure!(
            frames.end <= MAX_PASS_FRAMES / tracks.len(),
            "Stems exceed 512M frames including pre-roll · choose an earlier end or fewer tracks"
        );
        let parent = parent.to_owned();
        thread::Builder::new()
            .name("rune-stems".into())
            .spawn(move || {
                progress.check()?;
                let result = publish_set(&parent, label.as_deref(), &progress, |stage| {
                    snapshot.write_set(stage, frames, depth, tracks, &progress, product)
                })?;
                progress.complete();
                Ok(result)
            })
            .context("starting stem bounce")
    }
}

// Below BufWriter: hash only accepted bytes, in batches, including PDC padding.
struct EncodedFile {
    file: File,
    hash: Option<Box<blake3::Hasher>>,
}

impl Write for EncodedFile {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let n = self.file.write(bytes)?;
        if let Some(hash) = &mut self.hash {
            hash.update(&bytes[..n]);
        }
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

struct Sink {
    source: Option<(rizz_core::TrackId, String)>,
    meter: Meter,
    out: BufWriter<EncodedFile>,
    dither: Dither,
    tap: Option<usize>,
    delay: usize,
}

impl Snapshot {
    fn write_set(
        &self,
        stage: &mut Stage,
        frames: std::ops::Range<usize>,
        depth: WavDepth,
        tracks: Vec<(Option<rizz_core::TrackId>, String)>,
        progress: &ExportProgress,
        product: Product,
    ) -> Result<()> {
        let plan = self.plan(None)?;
        let mut renderer = OfflineRenderer::new(plan.clone(), BLOCK)?;
        let mut buffers = Vec::with_capacity(tracks.len());
        let mut sinks = Vec::with_capacity(tracks.len());
        let verify = depth == WavDepth::Float32 && product == Product::TrackedDelivery;
        for (id, name) in tracks {
            progress.check()?;
            let mut out = BufWriter::new(EncodedFile {
                file: stage
                    .create(&name)
                    .with_context(|| format!("creating {name}"))?,
                hash: verify.then(|| Box::new(blake3::Hasher::new())),
            });
            depth.header(&mut out, self.rate, frames.len() as u32)?;
            let mut dither = Dither(0x5DEE_CE66_2B58_1D01);
            let (tap, delay) = if let Some(id) = id {
                let delay = plan.post_fader_delay(id).context("Missing track tap")?;
                let index = buffers.len();
                buffers.push((id, vec![[0.; 2]; BLOCK]));
                (Some(index), delay)
            } else {
                (None, 0)
            };
            // Each encoder has its own RNG. Apply compensation *before* range
            // trim, including the same initial dithered silence as single taps.
            let mut meter = Meter::default();
            for _ in frames.start..delay.min(frames.end) {
                depth.frame(&mut out, &mut dither, [0.; 2])?;
                meter.observe([0.; 2]);
            }
            sinks.push(Sink {
                source: id.map(|id| (id, name)),
                meter,
                out,
                dither,
                tap,
                delay,
            });
        }
        let mut taps: Vec<_> = buffers
            .iter_mut()
            .map(|(id, buf)| (*id, buf.as_mut_slice()))
            .collect();
        let (mut left, mut right) = ([0.; BLOCK], [0.; BLOCK]);
        let include_master = sinks.iter().any(|sink| sink.tap.is_none());
        let mut levels = rizz_engine::MasterLevels::default();
        progress.begin()?;
        for offset in (0..frames.end).step_by(BLOCK) {
            progress.check()?;
            let n = BLOCK.min(frames.end - offset);
            if include_master {
                let block = renderer
                    .render_measured_block(
                        &mut left[..n],
                        &mut right[..n],
                        &mut taps,
                        frames.start.saturating_sub(offset),
                    )
                    .map_err(anyhow::Error::msg)?;
                levels.peak = levels.peak.max(block.peak);
                levels.clipped += block.clipped;
            } else {
                renderer
                    .render_taps_block(&mut left[..n], &mut right[..n], &mut taps)
                    .map_err(anyhow::Error::msg)?;
            }
            ensure!(
                renderer.engine_mut().position_samples() == (offset + n) as i64,
                "offline engine fault"
            );
            for sink in &mut sinks {
                let at = offset + sink.delay;
                for i in frames.start.saturating_sub(at)..n.min(frames.end.saturating_sub(at)) {
                    let pair = match sink.tap {
                        Some(index) => taps[index].1[i],
                        None => [left[i], right[i]],
                    };
                    depth.frame(&mut sink.out, &mut sink.dither, pair)?;
                    sink.meter.observe(pair);
                }
            }
            progress.rendered(offset + n, frames.end);
        }
        self.check_devices(&plan)?;
        progress.flush()?;
        let mut stems = Vec::with_capacity(buffers.len());
        let mut hashes = Vec::new();
        for mut sink in sinks {
            progress.check()?;
            sink.out.flush()?;
            let encoded = sink.out.get_ref();
            encoded.file.sync_all()?;
            if let Some(hash) = &encoded.hash {
                hashes.push((sink.source.as_ref().map(|(id, _)| *id), hash.finalize()));
            }
            let delivered = sink.meter.finish(frames.len())?;
            if let Some((track, name)) = sink.source {
                stems.push(StemLevels {
                    track,
                    name,
                    levels: delivered,
                });
            } else {
                progress.master(levels, delivered);
            }
        }
        if verify {
            progress.delivery_hashes(hashes);
        }
        progress.stems(stems);
        Ok(())
    }
}

// Limit by Unicode scalar count to bound both UTF-8 and UTF-16 components.
// No dots, drive prefixes, path separators, controls or hidden stage names.
fn portable_label(name: &str, fallback: &str) -> String {
    let label: String = name
        .chars()
        .take(48)
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '_' | '-') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let label = label.trim_matches([' ', '_', '-']);
    if label.is_empty() {
        fallback.to_owned()
    } else {
        label.to_owned()
    }
}

/// The visible part of Studio's folder pattern. Even 48 four-byte scalars
/// plus " Mix + Stems " and a full UUID fit in a 255-byte component.
pub fn stem_folder_label(source: &Path, include_master: bool) -> String {
    let title = portable_label(&rizz_persist::collect::project_name(source), "Untitled");
    let kind = if include_master {
        "Mix + Stems"
    } else {
        "Stems"
    };
    format!("{title} {kind}")
}

fn file_name(number: usize, name: &str) -> String {
    // A numeric prefix also disambiguates case folds and reserved device names.
    let label = portable_label(name, "Track");
    format!("{number:02} - {label}.wav")
}

struct Stage {
    path: PathBuf,
    directory: Option<File>,
    files: BTreeMap<OsString, File>,
}

impl Stage {
    fn check_directory(&self, path: &Path) -> Result<()> {
        let current = fs::symlink_metadata(path)?;
        let pin = self
            .directory
            .as_ref()
            .context("Released stem stage")?
            .metadata()?;
        ensure!(current.is_dir() && pin.is_dir(), "Unsafe stem stage");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            ensure!(
                (current.dev(), current.ino()) == (pin.dev(), pin.ino()),
                "Stem folder replaced"
            );
        }
        #[cfg(windows)]
        {
            use std::os::windows::fs::MetadataExt;
            ensure!(
                current.file_attributes() & 0x400 == 0 && pin.file_attributes() & 0x400 == 0,
                "Redirected stem folder"
            );
        }
        #[cfg(not(unix))]
        ensure!(current.created()? == pin.created()?, "Stem folder replaced");
        Ok(())
    }

    fn create(&mut self, name: &str) -> Result<File> {
        self.check_directory(&self.path)?;
        let pin = create_wav_pin(&self.path.join(name))?;
        let writer = pin.try_clone();
        self.files.insert(name.into(), pin);
        Ok(writer?)
    }

    // A directory rename publishes every entry, including unrequested ones.
    fn verify(&self, path: &Path) -> Result<()> {
        self.check_directory(path)?;
        let mut count = 0;
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            let pin = self
                .files
                .get(&entry.file_name())
                .context("Unexpected stem stage entry")?;
            Scratch::verify_file(pin, &entry.path())?;
            count += 1;
        }
        ensure!(
            count > 0 && count == self.files.len(),
            "Incomplete stem stage"
        );
        self.check_directory(path)
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        if self.directory.is_none() {
            return;
        }
        // Unknown children belong to someone else. Never follow a moved
        // folder, recursively remove a tree, or unlink a public destination.
        for (name, pin) in std::mem::take(&mut self.files) {
            if self.check_directory(&self.path).is_err() {
                return;
            }
            remove_wav_stage(&self.path.join(name), pin);
        }
        if self.check_directory(&self.path).is_ok() {
            #[cfg(windows)]
            drop(self.directory.take());
            let _ = fs::remove_dir(&self.path);
        }
    }
}

fn publish_set(
    parent: &Path,
    label: Option<&str>,
    progress: &ExportProgress,
    write: impl FnOnce(&mut Stage) -> Result<()>,
) -> Result<PathBuf> {
    let path = parent.join(format!(".rune-{}.tmp", rizz_core::ProjectId::new()));
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
        .create(&path)
        .context("creating temporary stem folder")?;
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options
            .share_mode(3)
            .custom_flags(0x0200_0000 | 0x0020_0000); // BACKUP_SEMANTICS | OPEN_REPARSE_POINT
    }
    let mut stage = Stage {
        directory: Some(options.read(true).open(&path)?),
        path,
        files: BTreeMap::new(),
    };
    stage.check_directory(&stage.path)?;
    write(&mut stage)?;
    stage.verify(&stage.path)?;
    // Generate an independent destination only once every writer has synced.
    // Do not accept or preview a caller-selected name here: the check below
    // cannot prevent fs::rename from replacing a racing empty directory on
    // Unix or modern Windows. Named sets require atomic no-replace directory
    // rename; create_dir followed by hard links exposes an incomplete set.
    // Existing machine callers retain their established `Rune Stems *` glob.
    let label = label.unwrap_or("Rune Stems");
    let target = parent.join(format!("{label} {}", rizz_core::ProjectId::new()));
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e).context("checking stem destination"),
        Ok(_) => anyhow::bail!("Stem folder already exists · retry bounce"),
    }
    progress.commit()?;
    #[cfg(windows)]
    {
        // Windows needs the delete-denying handles closed to rename. If it
        // fails, leave the stage rather than resume cleanup from names alone.
        stage.files.clear();
        drop(stage.directory.take());
    }
    fs::rename(&stage.path, &target).context("publishing stem folder")?;
    #[cfg(not(windows))]
    {
        let result = stage.verify(&target);
        drop(stage.directory.take());
        result?;
    }
    Ok(target)
}

#[cfg(test)]
mod sidechain;

#[cfg(test)]
mod tests {
    use super::super::tests::Folder;
    use super::*;
    use rizz_core::TrackId;
    use rizz_media::decode_file;

    const STEM: &str = "01 - Audio 1.wav";
    const TRIM: WavRange = WavRange::Ticks(3840, 4080);

    #[test]
    fn studio_stem_labels_are_portable_even_for_hostile_or_long_project_names() {
        assert_eq!(
            stem_folder_label(Path::new("demo/Café 演奏.RIZZ.JSON"), true),
            "Café 演奏 Mix + Stems"
        );
        assert_eq!(
            stem_folder_label(Path::new("../CON.rizz"), false),
            "CON Stems"
        );
        assert_eq!(
            stem_folder_label(Path::new("???.rizz"), false),
            "Untitled Stems"
        );
        let hostile = stem_folder_label(Path::new("../bad:mix?*\n\u{202e}name.rizz"), false);
        assert_eq!(hostile, "bad_mix____name Stems");
        let title = "𐐀".repeat(200);
        let label = stem_folder_label(Path::new(&title), true);
        let component = format!("{label} {}", rizz_core::ProjectId::new());
        assert!(component.len() <= 255 && component.encode_utf16().count() <= 255);
        assert_eq!(Path::new(&component).components().count(), 1);
    }

    #[test]
    fn repeat_studio_exports_keep_full_unique_ids_and_machine_delivery_naming() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = trim_session(&folder)?;
        let parent = folder.0.join("Output");
        let claimed = parent.join("Trim Stems");
        fs::create_dir_all(&claimed)?;
        fs::write(claimed.join(STEM), b"keep")?;
        let render = || {
            ctl.export_project_stems_tracked_to(
                &parent,
                false,
                TRIM,
                WavDepth::Float32,
                ExportProgress::default(),
            )
        };
        let first = render()?;
        let second = render()?;
        let a = first.join().expect("first worker")?;
        let b = second.join().expect("second worker")?;
        let machine = ctl
            .export_delivery_tracked_to(
                &parent,
                TRIM,
                WavDepth::Float32,
                ExportProgress::default(),
            )?
            .join()
            .expect("machine delivery")?;
        assert_ne!(a, b);
        for (set, prefix) in [
            (&a, "Trim Stems "),
            (&b, "Trim Stems "),
            (&machine, "Rune Stems "),
        ] {
            assert_eq!(set.parent(), Some(parent.as_path()));
            let suffix = set
                .file_name()
                .unwrap()
                .to_str()
                .unwrap()
                .strip_prefix(prefix)
                .unwrap();
            assert_eq!(suffix.len(), 36);
            let id = suffix.parse::<rizz_core::ProjectId>()?;
            assert_eq!(id.as_uuid().get_version_num(), 4);
            assert!(set.join(STEM).is_file());
        }
        assert_eq!(fs::read(claimed.join(STEM))?, b"keep");
        assert_eq!(fs::read_dir(&parent)?.count(), 4);
        Ok(())
    }

    fn trim_session(folder: &Folder) -> Result<DocumentController> {
        let path = DocumentController::create(&folder.0.join("Trim.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        ctl.set_tempo(120.)?;
        assert_eq!(ctl.render_rate(), 48_000);
        let id = ctl.project().tracks()[0].id();
        // The pattern synth bounds the release to the first clip. Keep the
        // second bar empty so the trim is inside the song, on the same track.
        ctl.append_midi(id)?;
        let clip = ctl.project().track(id).unwrap().clips()[0].clone();
        ctl.insert_note(&clip, 3600, 60, 240, 100)?;
        ctl.append_midi(id)?;
        Ok(ctl)
    }

    #[test]
    fn silent_stems_exclude_pre_roll_even_in_the_first_delivered_block() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = trim_session(&folder)?;
        let deliver = |range| -> Result<_> {
            let progress = ExportProgress::default();
            let set = ctl
                .export_delivery_tracked_to(&folder.0, range, WavDepth::Float32, progress.clone())?
                .join()
                .expect("delivery worker")?;
            Ok((set, progress))
        };
        let (full, audible) = deliver(WavRange::Ticks(3600, 4080))?;
        assert!(audible.completed_silent_stems().unwrap().is_empty());
        assert!(audible.completed_master().unwrap().peak > 1e-4);
        let (trim, silent) = deliver(TRIM)?;
        assert_eq!(silent.completed_silent_stems().unwrap(), &[STEM]);
        assert_eq!(
            silent.completed_master(),
            Some(rizz_engine::MasterLevels::default())
        );
        for name in [STEM, "Master.wav"] {
            let original = decode_file(&full.join(name))?.buffer;
            let delivered = decode_file(&trim.join(name))?.buffer;
            assert_eq!((original.frames(), delivered.frames()), (12_000, 6_000));
            for ch in 0..2 {
                // Frame 96,000 is halfway through a 512-frame engine block.
                // Prove that the discarded half actually contained signal.
                let samples = original.channel(ch);
                assert!(
                    samples[5_744..6_000].iter().any(|x| x.abs() > 1e-5),
                    "{name} ch {ch}"
                );
                assert!(samples[6_000..].iter().all(|&x| x == 0.));
                assert!(delivered.channel(ch).iter().all(|&x| x == 0.));
            }
        }
        Ok(())
    }

    #[test]
    fn silent_stems_ignore_pcm16_dither_and_never_list_the_master() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = trim_session(&folder)?;
        let progress = ExportProgress::default();
        let set = ctl
            .export_delivery_tracked_to(&folder.0, TRIM, WavDepth::Pcm16, progress.clone())?
            .join()
            .expect("PCM16 delivery worker")?;
        assert_eq!(progress.completed_silent_stems().unwrap(), &[STEM]);
        let measured = progress.completed_stems().unwrap()[0].levels;
        assert!(progress.completed_delivery_hashes().is_none());
        assert_eq!(measured.frames, 6_000);
        assert_eq!(measured.peak, [0.; 2]);
        assert_eq!(measured.rms, [0.; 2]);
        assert_eq!(progress.completed_master_stereo(), Some(measured));
        assert_eq!(
            progress.completed_master(),
            Some(rizz_engine::MasterLevels::default())
        );
        for name in [STEM, "Master.wav"] {
            let pcm = decode_file(&set.join(name))?.buffer;
            assert_eq!((pcm.frames(), pcm.num_channels()), (6_000, 2));
            for ch in 0..2 {
                let samples = pcm.channel(ch);
                assert!(
                    samples.iter().any(|&x| x != 0.),
                    "missing dither: {name} ch {ch}"
                );
                assert!(samples.iter().all(|x| x.abs() <= 1. / 32_768.));
            }
        }
        let mix = ExportProgress::default();
        ctl.export_wav_tracked_to(
            &folder.0.join("Mix.wav"),
            TRIM,
            WavDepth::Pcm16,
            mix.clone(),
        )?
        .join()
        .expect("master worker")?;
        assert_eq!(mix.completed_master(), progress.completed_master());
        assert_eq!(mix.completed_master_stereo(), Some(measured));
        assert!(mix.completed_stems().is_none());
        assert!(mix.completed_silent_stems().is_none());
        Ok(())
    }

    #[test]
    fn silent_stems_stay_private_on_cancel_or_failure_after_flush() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = trim_session(&folder)?;
        let parent = folder.0.join("Output");
        fs::create_dir(&parent)?;
        let snapshot = ctl.wav_snapshot();
        let id = snapshot.doc.tracks()[0].id();
        let depth = WavDepth::Float32;
        for cancel in [true, false] {
            let progress = ExportProgress::default();
            let observer = progress.clone();
            let result = publish_set(&parent, Some("Trim Mix + Stems"), &progress, |stage| {
                snapshot.write_set(
                    stage,
                    snapshot.frames(TRIM, depth)?,
                    depth,
                    vec![(Some(id), STEM.into()), (None, "Master.wav".into())],
                    &progress,
                    Product::TrackedDelivery,
                )?;
                assert!(stage.path.join(STEM).is_file() && stage.path.join("Master.wav").is_file());
                assert!(observer.completed_silent_stems().is_none());
                assert!(observer.completed_master().is_none());
                assert!(observer.completed_stems().is_none());
                assert!(observer.completed_master_stereo().is_none());
                assert!(observer.completed_delivery_hashes().is_none());
                if cancel {
                    assert!(observer.cancel());
                } else {
                    anyhow::bail!("simulated error after audio sync");
                }
                Ok(())
            });
            let error = result.unwrap_err();
            assert_eq!(observer.cancelled(), cancel);
            if !cancel {
                assert_eq!(error.to_string(), "simulated error after audio sync");
            }
            assert!(observer.completed_silent_stems().is_none());
            assert!(observer.completed_master().is_none());
            assert!(observer.completed_stems().is_none());
            assert!(observer.completed_master_stereo().is_none());
            assert!(observer.completed_delivery_hashes().is_none());
            assert!(observer.completed_phases().is_none());
            assert_eq!(fs::read_dir(&parent)?.count(), 0);
        }
        Ok(())
    }

    // At 120 BPM and 48 kHz, trim 6,000 frames of pre-roll. The C4 gate
    // occupies frames 6,000..30,000 of the delivered second, away from the
    // transport start ramp. No master processing or other audible sources.
    const RANGE: WavRange = WavRange::Ticks(240, 2160);

    fn gold_finch(folder: &Folder) -> Result<(DocumentController, TrackId, TrackId)> {
        let path = DocumentController::create(&folder.0.join("Session.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        ctl.set_tempo(120.)?;
        ctl.set_master_volume(0.)?;
        // Track 1 has no clips. Track 2 has a real but muted note, so the
        // document ordinal, compact tap index and track ID are distinct.
        let other = ctl.add_forge_track("Ballast")?;
        let clip = ctl.project().track(other).unwrap().clips()[0].clone();
        ctl.insert_note(&clip, 0, 48, 1920, 100)?;
        ctl.set_mute(other, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let clip = ctl.project().track(id).unwrap().clips()[0].clone();
        ctl.insert_note(&clip, 480, 60, 960, 96)?;
        let saved = ctl.save_copy()?;
        drop(ctl);
        let ctl = DocumentController::open(saved, true)?;
        assert_eq!(ctl.render_rate(), 48_000);
        let track = ctl.project().track(id).unwrap();
        assert_eq!(ctl.project().tracks()[2].id(), id);
        assert!(rizz_engine::forge_score::live_midi(track));
        assert!(track.native_instrument().unwrap().enabled);
        assert!(!track.mute() && !ctl.project().tracks().iter().any(|t| t.solo()));
        assert_eq!(track.clips()[0].start().get(), 0);
        let grid = DocumentController::midi_grid(&track.clips()[0])?;
        assert_eq!(grid.notes.len(), 1);
        let note = &grid.notes[0];
        assert_eq!(
            (note.start, note.key, note.duration, note.velocity),
            (480, 60, 960, 96)
        );
        Ok((ctl, id, other))
    }

    #[test]
    fn gold_finch_live_c4_matches_master_and_stem_after_reopen() -> Result<()> {
        let folder = Folder::new()?;
        let (mut ctl, id, _) = gold_finch(&folder)?;
        let reference = decode_file(&ctl.export_wav_with(RANGE, WavDepth::Float32)?)?.buffer;
        let progress = ExportProgress::default();
        assert!(progress.completed_silent_stems().is_none());
        let job =
            ctl.export_delivery_tracked_to(&folder.0, RANGE, WavDepth::Float32, progress.clone())?;
        // A subsequent live mute must not silence the captured snapshot.
        ctl.set_mute(id, true)?;
        let set = job.join().expect("delivery worker")?;
        assert_eq!(
            progress.completed_silent_stems().unwrap(),
            &["02 - Ballast.wav"]
        );
        assert_eq!(fs::read_dir(&set)?.count(), 3);
        let master = decode_file(&set.join("Master.wav"))?.buffer;
        let stem = decode_file(&set.join("03 - Gold Finch.wav"))?.buffer;
        let muted = decode_file(&set.join("02 - Ballast.wav"))?.buffer;
        for audio in [&reference, &master, &stem, &muted] {
            assert_eq!(
                (audio.sample_rate(), audio.num_channels(), audio.frames()),
                (48_000, 2, 48_000)
            );
        }
        for ch in 0..2 {
            assert!(muted.channel(ch).iter().all(|&x| x == 0.));
            let signal = stem.channel(ch);
            assert!(signal.iter().all(|x| x.is_finite()));
            assert!(signal[..6000].iter().all(|&x| x == 0.));
            for (name, audio) in [
                ("standalone master", &reference),
                ("delivery master", &master),
                ("Gold Finch stem", &stem),
            ] {
                let samples = audio.channel(ch);
                let gate = &samples[6_000..30_000];
                let peak = gate.iter().map(|x| x.abs()).fold(0_f32, f32::max);
                let rms = (gate.iter().map(|x| x * x).sum::<f32>() / gate.len() as f32).sqrt();
                assert!(
                    peak > 1e-4 && rms > 1e-5,
                    "{name} C4 channel {ch}: peak {peak}, RMS {rms}"
                );
            }
            // Report the first divergence instead of dumping 48,000 samples.
            for (frame, &sample) in signal.iter().enumerate() {
                assert_eq!(
                    sample,
                    master.channel(ch)[frame],
                    "delivery channel {ch} frame {frame}"
                );
                assert_eq!(
                    sample,
                    reference.channel(ch)[frame],
                    "standalone channel {ch} frame {frame}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn gold_finch_live_c4_stem_respects_mute_and_unrelated_solo() -> Result<()> {
        let folder = Folder::new()?;
        let (mut ctl, id, other) = gold_finch(&folder)?;
        let render = |ctl: &DocumentController, expected: &[&str]| -> Result<PathBuf> {
            let progress = ExportProgress::default();
            let set = ctl
                .export_stems_tracked_to(&folder.0, RANGE, WavDepth::Float32, progress.clone())?
                .join()
                .expect("stems worker")?;
            assert_eq!(progress.completed_silent_stems().unwrap(), expected);
            assert!(progress.completed_master().is_none());
            Ok(set)
        };
        ctl.set_mute(id, true)?;
        let muted = render(&ctl, &["02 - Ballast.wav", "03 - Gold Finch.wav"])?;
        ctl.set_mute(id, false)?;
        ctl.set_mute(other, false)?;
        ctl.set_solo(other, true)?;
        let solo = render(&ctl, &["03 - Gold Finch.wav"])?;
        ctl.set_solo(other, false)?;
        let both = render(&ctl, &[])?;
        for set in [&muted, &solo] {
            let track = decode_file(&set.join("03 - Gold Finch.wav"))?.buffer;
            assert_eq!(track.frames(), 48_000);
            for ch in 0..2 {
                assert!(track.channel(ch).iter().all(|&x| x == 0.));
            }
        }
        let bass = decode_file(&solo.join("02 - Ballast.wav"))?.buffer;
        let finch = decode_file(&both.join("03 - Gold Finch.wav"))?.buffer;
        assert!(bass.channel(0).iter().any(|x| x.abs() > 1e-4));
        assert!(finch.channel(0)[6000..30000].iter().any(|x| x.abs() > 1e-4));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn substituted_folder_with_same_pinned_child_is_not_published_or_cleaned() -> Result<()> {
        for fail in [false, true] {
            let folder = Folder::new()?;
            let moved = folder.0.join("moved");
            let mut path = PathBuf::new();
            let progress = ExportProgress::default();
            progress.begin()?;
            let result = publish_set(&folder.0, None, &progress, |stage| {
                path = stage.path.clone();
                stage.create(STEM)?.write_all(b"audio")?;
                fs::rename(&path, &moved)?;
                fs::create_dir(&path)?;
                // Even an exact inventory with matching file identity cannot
                // authorize publishing or cleaning someone else's directory.
                fs::hard_link(moved.join(STEM), path.join(STEM))?;
                assert!(stage.create("Master.wav").is_err());
                progress.flush()?;
                ensure!(!fail, "simulated encoder failure");
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(fs::read(path.join(STEM))?, b"audio");
            assert_eq!(fs::read(moved.join(STEM))?, b"audio");
            assert_eq!(fs::read_dir(&folder.0)?.count(), 2);
        }
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn replaced_stem_blocks_rename_and_only_the_owned_sibling_is_removed() -> Result<()> {
        for symlink in [false, true] {
            let folder = Folder::new()?;
            let moved = folder.0.join("moved");
            let mut path = PathBuf::new();
            let progress = ExportProgress::default();
            progress.begin()?;
            let result = publish_set(&folder.0, None, &progress, |stage| {
                path = stage.path.clone();
                stage.create(STEM)?.write_all(b"audio")?;
                stage.create("Master.wav")?.write_all(b"mix")?;
                fs::rename(path.join(STEM), &moved)?;
                if symlink {
                    std::os::unix::fs::symlink(&moved, path.join(STEM))?;
                } else {
                    fs::write(path.join(STEM), b"audio")?; // byte-identical, foreign inode
                }
                progress.flush()
            });
            assert!(result.is_err());
            assert_eq!(fs::read(path.join(STEM))?, b"audio");
            assert_eq!(path.join(STEM).is_symlink(), symlink);
            assert!(!path.join("Master.wav").try_exists()?);
            assert_eq!(fs::read(&moved)?, b"audio");
            assert_eq!(fs::read_dir(&folder.0)?.count(), 2);
        }
        Ok(())
    }

    #[test]
    fn unregistered_subtree_survives_both_verification_and_writer_failure() -> Result<()> {
        for fail in [false, true] {
            let folder = Folder::new()?;
            let mut path = PathBuf::new();
            let progress = ExportProgress::default();
            progress.begin()?;
            let result = publish_set(&folder.0, None, &progress, |stage| {
                path = stage.path.clone();
                stage.create(STEM)?.write_all(b"audio")?;
                fs::create_dir(path.join("other"))?;
                fs::write(path.join("other/keep"), b"user data")?;
                progress.flush()?;
                ensure!(!fail, "simulated encoder failure");
                Ok(())
            });
            assert!(result.is_err());
            assert_eq!(fs::read(path.join("other/keep"))?, b"user data");
            assert!(!path.join(STEM).try_exists()?);
            assert_eq!(fs::read_dir(&folder.0)?.count(), 1);
        }
        Ok(())
    }

    #[test]
    fn failed_second_file_discards_the_entire_stage_and_keeps_existing_files() -> Result<()> {
        let parent = std::env::temp_dir().join(format!("stem-set-{}", rizz_core::ProjectId::new()));
        fs::create_dir(&parent)?;
        let name = file_name(1, "../../CON");
        assert_eq!(name, "01 - CON.wav");
        let original = parent.join(&name);
        fs::write(&original, b"keep")?;
        let result = publish_set(&parent, None, &ExportProgress::default(), |stage| {
            stage.create(&name)?.write_all(b"first completed")?;
            stage
                .create(&file_name(2, "?"))?
                .write_all(b"second partial")?;
            anyhow::bail!("simulated write failure")
        });
        assert_eq!(result.unwrap_err().to_string(), "simulated write failure");
        assert_eq!(fs::read_dir(&parent)?.count(), 1);
        assert_eq!(fs::read(&original)?, b"keep");
        fs::remove_dir_all(parent)?;
        Ok(())
    }
}
