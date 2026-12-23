//! Snapshot-based stereo mixdown and source stems. Never borrow live processors.

mod levels;
mod progress;
#[cfg(test)]
pub(super) mod selection;
#[cfg(test)]
mod session_probe;
mod stems;
pub use levels::{StemLevels, StereoLevels};
pub use progress::ExportProgress;
pub use stems::{delivery_sources, stem_folder_label};

use std::fs::{self, File};
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use anyhow::{Context, Result, ensure};
use rizz_core::{ConstantTempoMap, Document, ProjectId, Ticks, TimeMap, TrackId};
use rizz_engine::{
    CompileIssueKind, DspProcessorFactory, EngineConfig, MediaCacheProvider, NoPlugins,
    OfflineRenderer, compile,
};

use super::{DocumentController, generated::Scratch};

const BLOCK: usize = 512;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WavRange {
    /// Tick zero through the end of the last clip, ignoring transport looping.
    #[default]
    Song,
    /// One pass over the stored loop, even if playback looping is disabled.
    Loop,
    /// Absolute start (inclusive) and end (exclusive), in project ticks.
    Ticks(i64, i64),
}

impl WavRange {
    /// The same musical bounds for the output preview and the offline renderer.
    pub fn bounds(self, doc: &Document) -> Result<(Ticks, Ticks)> {
        let (from, to) = match self {
            Self::Song => {
                let end = doc
                    .tracks()
                    .iter()
                    .flat_map(|t| t.clips())
                    .map(|c| c.end())
                    .max()
                    .context("no clips to export")?;
                (Ticks(0), end)
            }
            Self::Loop => doc.loop_range().context("no loop range to export")?,
            Self::Ticks(a, b) => (Ticks(a), Ticks(b)),
        };
        ensure!(from >= Ticks(0) && from < to, "invalid WAV range");
        Ok((from, to))
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum WavDepth {
    #[default]
    Float32,
    Pcm24,
    Pcm16,
}

impl DocumentController {
    pub fn render_rate(&self) -> u32 {
        self.audio.map.sample_rate()
    }
    /// Blocking full-song export to a new sibling WAV. Never call from audio.
    pub fn export_wav(&self) -> Result<PathBuf> {
        self.export_wav_with(WavRange::Song, WavDepth::Float32)
    }

    pub fn export_wav_with(&self, range: WavRange, depth: WavDepth) -> Result<PathBuf> {
        self.export_wav_to(&self.new_wav_path(), range, depth)
    }

    /// Render to a new file, keeping external plugin capture and hosting on the owner thread.
    pub fn export_wav_to(&self, path: &Path, range: WavRange, depth: WavDepth) -> Result<PathBuf> {
        #[cfg(feature = "manifold-experimental")]
        self.check_manifold_sources()?;
        let target = wav_target(path)?;
        let mut mix = self.wav_snapshot();
        if self.plugins_active() || self.offline_inserts() > 0 {
            mix.doc = self.captured_project()?;
            let host = self.export_host(&mix.doc)?;
            return mix.render(
                target,
                range,
                depth,
                Some(&host),
                &ExportProgress::default(),
            );
        }
        mix.render(target, range, depth, None, &ExportProgress::default())
    }

    /// Capture edits now. Poll `is_finished` before joining on the UI thread.
    pub fn export_wav_async(&self) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_wav_async_with(WavRange::Song, WavDepth::Float32)
    }

    pub fn export_wav_async_with(
        &self,
        range: WavRange,
        depth: WavDepth,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_wav_async_to(&self.new_wav_path(), range, depth)
    }

    pub fn export_wav_async_to(
        &self,
        path: &Path,
        range: WavRange,
        depth: WavDepth,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        self.export_wav_tracked_to(path, range, depth, ExportProgress::default())
    }

    pub fn export_wav_tracked_to(
        &self,
        path: &Path,
        range: WavRange,
        depth: WavDepth,
        progress: ExportProgress,
    ) -> Result<JoinHandle<Result<PathBuf>>> {
        #[cfg(feature = "manifold-experimental")]
        self.check_manifold_sources()?;
        ensure!(
            !self.plugins_active() && self.offline_inserts() == 0,
            "External effects require owner-thread export"
        );
        let target = wav_target(path)?;
        let snapshot = self.wav_snapshot();
        thread::Builder::new()
            .name("rune-wav".into())
            .spawn(move || snapshot.render(target, range, depth, None, &progress))
            .context("starting WAV export")
    }

    fn new_wav_path(&self) -> PathBuf {
        self.source()
            .with_file_name(format!("Rune Mix {}.wav", ProjectId::new()))
    }

    fn wav_snapshot(&self) -> Snapshot {
        let doc = self.project().clone();
        let rate = self.render_rate();
        // Pin the same decoded buffers across passes, even if the live cache
        // is later evicted or repopulated. No decoding or sample copies here.
        let media = rizz_media::MediaCache::new();
        for &id in doc.media().keys() {
            if let Some(buffer) = self.audio.cache.get(id, rate) {
                media.insert(id, buffer);
            }
        }
        Snapshot {
            doc,
            media: media.into(),
            rate,
        }
    }
}

fn wav_target(path: &Path) -> Result<PathBuf> {
    let name = path.file_name().context("Enter a WAV filename")?;
    // file_name skips trailing separators and `/.`. Never redirect a directory
    // selection to a sibling, or rebuild the native path from display text.
    ensure!(
        path.as_os_str()
            .as_encoded_bytes()
            .ends_with(name.as_encoded_bytes())
            && !name
                .to_str()
                .is_some_and(|n| n.trim().is_empty() || n.trim().eq_ignore_ascii_case(".wav")),
        "Enter a filename before .wav"
    );
    let target = match path.extension() {
        None if path.is_dir() => anyhow::bail!("Choose a filename inside the folder"),
        None => path.with_extension("wav"),
        Some(ext) if ext.eq_ignore_ascii_case("wav") => path.to_owned(),
        _ => anyhow::bail!("Choose a .wav filename"),
    };
    // Fail early even for a dangling symlink. publish still enforces create-new
    // atomically if the name is claimed while the renderer is working.
    match fs::symlink_metadata(&target) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(target),
        Err(e) => Err(e).context("checking WAV destination"),
        Ok(_) => anyhow::bail!("WAV destination already exists · choose a new filename"),
    }
}

struct Snapshot {
    doc: Arc<Document>,
    media: MediaCacheProvider,
    rate: u32,
}

impl Snapshot {
    fn render(
        self,
        target: PathBuf,
        range: WavRange,
        depth: WavDepth,
        host: Option<&rizz_plugin_clap::host_service::PluginHostService>,
        progress: &ExportProgress,
    ) -> Result<PathBuf> {
        let frames = self.frames(range, depth)?;
        progress.check()?;
        publish_tracked(&target, progress, |out| {
            self.write_pass(out, frames, depth, host, None, progress)
        })?;
        progress.complete();
        Ok(target)
    }

    fn frames(&self, range: WavRange, depth: WavDepth) -> Result<Range<usize>> {
        let (from, to) = range.bounds(&self.doc)?;
        let map = ConstantTempoMap::new(self.doc.tempo(), self.rate)?;
        let start = map.ticks_to_samples(from).get();
        let end = map.ticks_to_samples(to).get();
        ensure!(end > start, "WAV range shorter than one frame");
        // Bound work including pre-roll, and reject RIFF overflow before any I/O.
        let limit = (u32::MAX - 50) / u32::from(depth.frame_bytes());
        ensure!(end <= i64::from(limit), "WAV range exceeds RIFF limit");
        Ok(start as usize..end as usize)
    }

    fn plan(
        &self,
        host: Option<&rizz_plugin_clap::host_service::PluginHostService>,
    ) -> Result<Arc<rizz_engine::RenderPlan>> {
        // Fresh processor state for every pass. Never solo or remove tracks:
        // sidechains, modulation and compensation need the original graph.
        let doc = (*self.doc).clone().with_loop(None, false)?;
        let external = host.map(rizz_engine::plugin_node::ClapPluginProvider::new);
        let provider: &dyn rizz_engine::PluginProvider = match &external {
            Some(p) => p,
            None => &NoPlugins,
        };
        let plan = compile(
            &doc,
            &self.media,
            &DspProcessorFactory::new(),
            provider,
            EngineConfig::new(self.rate, BLOCK),
        )
        .context("compiling WAV mix")?;
        for warning in &plan.report().warnings {
            ensure!(
                !matches!(
                    warning.kind,
                    CompileIssueKind::MediaUnavailable
                        | CompileIssueKind::DeviceUnavailable
                        | CompileIssueKind::SynthBudgetExceeded
                ),
                "incomplete WAV mix: {}",
                warning.message
            );
        }
        Ok(Arc::new(plan))
    }

    fn write_pass(
        &self,
        out: &mut impl Write,
        frames: Range<usize>,
        depth: WavDepth,
        host: Option<&rizz_plugin_clap::host_service::PluginHostService>,
        track: Option<TrackId>,
        progress: &ExportProgress,
    ) -> Result<()> {
        let plan = self.plan(host)?;
        let mut renderer = OfflineRenderer::new(plan.clone(), BLOCK)?;
        progress.begin()?;
        let delay = match track {
            Some(id) => plan.post_fader_delay(id).context("Missing track tap")?,
            None => 0,
        };
        depth.header(out, self.rate, frames.len() as u32)?;
        let mut dither = Dither(0x5DEE_CE66_2B58_1D01);
        let (mut left, mut right) = ([0.0; BLOCK], [0.0; BLOCK]);
        let mut post = [[0.0; 2]; BLOCK];
        let mut levels = rizz_engine::MasterLevels::default();
        let mut meter = levels::Meter::default();
        // Delay the tap on the master clock *before* trimming. Only the
        // intersection of the leading silence and requested range is written.
        for _ in frames.start..delay.min(frames.end) {
            depth.frame(out, &mut dither, [0.; 2])?;
            meter.observe([0.; 2]);
        }
        // Run from zero so effects and automation match a trim of the full mix.
        for offset in (0..frames.end).step_by(BLOCK) {
            progress.check()?;
            let n = BLOCK.min(frames.end - offset);
            if let Some(id) = track {
                renderer
                    .render_with_track_into(id, &mut left[..n], &mut right[..n], &mut post[..n])
                    .map_err(anyhow::Error::msg)?;
            } else {
                let block = renderer
                    .render_measured_block(
                        &mut left[..n],
                        &mut right[..n],
                        &mut [],
                        frames.start.saturating_sub(offset),
                    )
                    .map_err(anyhow::Error::msg)?;
                levels.peak = levels.peak.max(block.peak);
                levels.clipped += block.clipped;
            }
            let engine = renderer.engine_mut();
            ensure!(
                !engine.is_faulted() && engine.position_samples() == (offset + n) as i64,
                "offline engine fault"
            );
            let at = offset + delay;
            for i in frames.start.saturating_sub(at)..n.min(frames.end.saturating_sub(at)) {
                let pair = if track.is_some() {
                    post[i]
                } else {
                    [left[i], right[i]]
                };
                depth.frame(out, &mut dither, pair)?;
                meter.observe(pair);
            }
            progress.rendered(offset + n, frames.end);
        }
        self.check_devices(&plan)?;
        if track.is_none() {
            progress.master(levels, meter.finish(frames.len())?);
        }
        progress.flush()
    }

    fn check_devices(&self, plan: &rizz_engine::RenderPlan) -> Result<()> {
        // Native instruments scrub invalid samples before the post-fader tap.
        // Reject a fault in both delivery modes, even if the WAV looks finite.
        for track in self.doc.tracks() {
            if let Some(slot) = track.native_instrument()
                && let Some(count) = plan.device_nonfinite_count(slot.id)
            {
                ensure!(
                    count == 0,
                    "{}: instrument returned {count} non-finite samples; export discarded",
                    track.name()
                );
            }
        }
        for device in super::plugins::slots(&self.doc) {
            ensure!(
                plan.device_nonfinite_count(device.id()).unwrap_or_default() == 0,
                "Device returned non-finite audio; WAV discarded"
            );
        }
        Ok(())
    }
}

impl WavDepth {
    fn frame(self, out: &mut impl Write, dither: &mut Dither, pair: [f32; 2]) -> Result<()> {
        for sample in pair {
            ensure!(sample.is_finite(), "non-finite WAV sample");
            match self {
                Self::Float32 => out.write_all(&sample.to_le_bytes())?,
                Self::Pcm24 => out.write_all(&dither.pcm(sample, 24).to_le_bytes()[..3])?,
                Self::Pcm16 => out.write_all(&dither.pcm(sample, 16).to_le_bytes()[..2])?,
            }
        }
        Ok(())
    }

    fn frame_bytes(self) -> u16 {
        match self {
            Self::Float32 => 8,
            Self::Pcm24 => 6,
            Self::Pcm16 => 4,
        }
    }

    // Stereo RIFF/WAVE. The frame count is known, so no seeking or header rewrite.
    fn header(self, out: &mut impl Write, rate: u32, frames: u32) -> Result<()> {
        let align = self.frame_bytes();
        let data = frames * u32::from(align);
        let float = self == Self::Float32;
        let (tag, fmt_size, overhead) = if float {
            (3u16, 18u32, 50)
        } else {
            (1, 16, 36)
        };
        out.write_all(b"RIFF")?;
        out.write_all(&(data + overhead).to_le_bytes())?;
        out.write_all(b"WAVEfmt ")?;
        out.write_all(&fmt_size.to_le_bytes())?;
        out.write_all(&tag.to_le_bytes())?;
        out.write_all(&2u16.to_le_bytes())?;
        out.write_all(&rate.to_le_bytes())?;
        out.write_all(&(rate * u32::from(align)).to_le_bytes())?;
        out.write_all(&align.to_le_bytes())?;
        out.write_all(&(align * 4).to_le_bytes())?;
        if float {
            out.write_all(&0u16.to_le_bytes())?; // cbSize
            out.write_all(b"fact\x04\0\0\0")?;
            out.write_all(&frames.to_le_bytes())?;
        }
        out.write_all(b"data")?;
        out.write_all(&data.to_le_bytes())?;
        Ok(())
    }
}

// Same deterministic xorshift64* TPDF stream as the CLI, across both channels.
struct Dither(u64);

impl Dither {
    fn uniform(&mut self) -> f64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let bits = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11;
        bits as f64 / (1u64 << 53) as f64 - 0.5
    }

    fn pcm(&mut self, sample: f32, bits: u32) -> i32 {
        let scale = f64::from(1u32 << (bits - 1));
        let noise = self.uniform() + self.uniform();
        (f64::from(sample).clamp(-1.0, 1.0) * scale + noise)
            .round()
            .clamp(-scale, scale - 1.0) as i32
    }
}

#[cfg(test)]
fn publish(target: &Path, write: impl FnOnce(&mut BufWriter<File>) -> Result<()>) -> Result<()> {
    let progress = ExportProgress::default();
    progress.begin()?;
    progress.flush()?;
    publish_tracked(target, &progress, write)
}

// Pin the exclusive create, never a subsequent open of the staging name.
// As in Collect, Windows also needs to deny delete sharing during rendering:
// creation time and length alone can't identify a replacement there.
fn create_wav_pin(path: &Path) -> Result<File> {
    let mut options = File::options();
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.share_mode(1); // FILE_SHARE_READ
    }
    Ok(options.write(true).create_new(true).open(path)?)
}

fn remove_wav_stage(path: &Path, pin: File) {
    if Scratch::verify_file(&pin, path).is_ok() {
        #[cfg(windows)]
        drop(pin);
        let _ = fs::remove_file(path);
    }
}

fn publish_tracked(
    target: &Path,
    progress: &ExportProgress,
    write: impl FnOnce(&mut BufWriter<File>) -> Result<()>,
) -> Result<()> {
    let stage = target.with_file_name(format!(".rune-{}.tmp", ProjectId::new()));
    #[cfg_attr(not(windows), allow(unused_mut))]
    let mut pin = create_wav_pin(&stage).context("creating temporary WAV")?;
    let mut moved = false;
    let result = (|| -> Result<()> {
        let mut out = BufWriter::new(pin.try_clone()?);
        write(&mut out)?;
        out.flush()?;
        out.get_ref().sync_all()?;
        drop(out);
        progress.commit()?;
        #[cfg(windows)]
        {
            // Overlap the creator with a read pin while releasing delete
            // sharing for publication, as in collect::Stage.
            Scratch::verify_file(&pin, &stage)?;
            pin = File::open(&stage)?;
        }
        Scratch::verify_file(&pin, &stage)?;
        // Atomic create-new, even when a competing writer has claimed the name.
        moved = rizz_persist::publish::publish_new(&stage, target)
            .with_context(|| format!("publishing {}", target.display()))?
            == rizz_persist::publish::Publication::Moved;
        Scratch::verify_file(&pin, target)
    })();
    if !moved {
        remove_wav_stage(&stage, pin);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_media::decode_file;
    use serde_json::{Value, json};

    pub(super) struct Folder(pub(super) PathBuf);

    impl Folder {
        pub(super) fn new() -> Result<Self> {
            let path = std::env::temp_dir().join(format!("rune-wav-{}", ProjectId::new()));
            fs::create_dir(&path)?;
            Ok(Self(path))
        }

        fn open(&self) -> Result<DocumentController> {
            let source = self.0.join("song.rizz.json");
            let mut file: Value = serde_json::from_str(include_str!(
                "../../../../examples/afterglow/Afterglow.rizz.json"
            ))?;
            let project = &mut file["project"];
            project["media"] = json!([project["media"][0]]);
            project["tracks"] = json!([project["tracks"][0]]);
            project["loop"] = json!({"enabled":true, "start_ticks":240, "end_ticks":480});
            let clips = &mut project["tracks"][0]["clips"];
            clips[0]["length_ticks"] = json!(960);
            clips[1]["start_ticks"] = json!(1920);
            clips[1]["length_ticks"] = json!(960);
            fs::write(
                self.0.join("break.wav"),
                include_bytes!("../../../../examples/afterglow/break.wav"),
            )?;
            fs::write(&source, serde_json::to_vec(&file)?)?;
            DocumentController::open(source, true)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn full_song_uses_resident_snapshot_and_ignores_playback_loop() -> Result<()> {
        let folder = Folder::new()?;
        let mut ctl = folder.open()?;
        let source = ctl.source().to_owned();
        let original = fs::read(&source)?;
        fs::remove_file(folder.0.join("break.wav"))?;
        let track = ctl.project().tracks()[0].id();
        ctl.set_pan(track, -1.0)?;
        let edited = ctl.project().clone();
        let job = ctl.export_wav_async()?;
        ctl.set_pan(track, 1.0)?;
        let first = job.join().expect("worker panicked")?;
        assert_eq!(first.parent(), source.parent());
        assert_eq!(first.extension().unwrap(), "wav");
        let audio = decode_file(&first)?.buffer;
        assert_eq!((audio.sample_rate(), audio.num_channels()), (48_000, 2));
        assert_eq!(audio.frames(), 72_000);
        assert!(audio.channel(0)[24_000..48_000].iter().all(|x| *x == 0.0));
        assert!(audio.channel(0)[48_000..].iter().any(|x| x.abs() > 0.01));
        assert!(audio.channel(1).iter().all(|x| x.abs() < 0.0001));
        assert!(ctl.undo()?);
        let second = ctl.export_wav()?;
        assert_ne!(first, second);
        assert_eq!(fs::read(first)?, fs::read(second)?);
        assert!(Arc::ptr_eq(ctl.project(), &edited));
        assert!(ctl.undo_stack().is_dirty() && ctl.undo_stack().can_redo());
        assert_eq!(ctl.source(), source);
        assert_eq!(fs::read(source)?, original);
        Ok(())
    }

    #[test]
    fn loop_is_a_trim_and_integer_exports_are_deterministic() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = folder.open()?;
        let song = decode_file(&ctl.export_wav()?)?.buffer;
        let region = decode_file(&ctl.export_wav_with(WavRange::Loop, WavDepth::Float32)?)?.buffer;
        assert_eq!(region.frames(), 6_000);
        assert_eq!(region.channel(0), &song.channel(0)[6_000..12_000]);
        for (depth, bits) in [(WavDepth::Pcm16, 16u16), (WavDepth::Pcm24, 24)] {
            let first = ctl.export_wav_with(WavRange::Ticks(240, 480), depth)?;
            let second = ctl.export_wav_with(WavRange::Loop, depth)?;
            let bytes = fs::read(&first)?;
            assert_eq!(&bytes[34..36], &bits.to_le_bytes());
            assert_eq!(bytes, fs::read(second)?);
            let pcm = decode_file(&first)?.buffer;
            assert_eq!(pcm.frames(), 6_000);
            let tolerance = 1.5 / (1u32 << (bits - 1)) as f32;
            for (&a, &b) in pcm.channel(0).iter().zip(region.channel(0)) {
                assert!((a - b).abs() <= tolerance);
            }
        }
        Ok(())
    }

    #[test]
    fn named_exports_use_chosen_directory_range_and_depth() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = folder.open()?;
        let output = folder.0.join("Other folder");
        fs::create_dir(&output)?;
        let source = ctl.source().to_owned();
        let original = ctl.project().clone();
        let path = output.join("Loop mix.WAV");
        assert_eq!(
            ctl.export_wav_to(&path, WavRange::Loop, WavDepth::Pcm24)?,
            path
        );
        let clip = ctl.project().tracks()[0].clips()[1].as_ref();
        let job = ctl.export_wav_async_to(
            &output.join("Second clip"),
            WavRange::Ticks(clip.start().get(), clip.end().get()),
            WavDepth::Pcm16,
        )?;
        let rendered = job.join().expect("worker panicked")?;
        assert_eq!(rendered, output.join("Second clip.wav"));
        for (file, frames, bits) in [(path, 6_000, 24), (rendered, 24_000, 16)] {
            let wav = hound::WavReader::open(file)?;
            assert_eq!(wav.duration(), frames);
            assert_eq!(wav.spec().bits_per_sample, bits);
        }
        assert!(Arc::ptr_eq(&original, ctl.project()));
        assert_eq!(ctl.source(), source);
        Ok(())
    }

    #[test]
    fn single_pass_matches_independent_graphs_with_pdc_duck_trim_and_dither() -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let folder = Folder::new()?;
        let mut ctl = folder.open()?;
        let key = ctl.project().tracks()[0].id();
        let clip = ctl.copy_clip(ctl.project().tracks()[0].clips()[0].id())?;
        let bed = ctl.add_track("Bed")?;
        ctl.paste_clip(&clip, bed, 0)?;
        ctl.set_pan(key, -0.75)?;
        ctl.set_pan(bed, 0.5)?;
        ctl.set_mix_duck(bed, Some(key), 18.)?;
        ctl.insert_builtin(DeviceTarget::Master, 0, BuiltinKind::Shaper)?;
        ctl.set_master_volume(-6.)?;
        let snapshot = ctl.wav_snapshot();
        for (range, depth) in [
            (WavRange::Ticks(0, 961), WavDepth::Float32),
            (WavRange::Ticks(1, 481), WavDepth::Pcm24),
            (WavRange::Ticks(249, 935), WavDepth::Pcm16),
        ] {
            let progress = ExportProgress::default();
            let set = ctl
                .export_delivery_tracked_to(&folder.0, range, depth, progress.clone())?
                .join()
                .expect("delivery worker")?;
            assert_eq!(progress.percent(), 100);
            assert!(!progress.cancel());
            for (tap, name) in [
                (Some(key), "01 - Carbon break.wav"),
                (Some(bed), "02 - Bed.wav"),
                (None, "Master.wav"),
            ] {
                let mut expected = Vec::new();
                snapshot.write_pass(
                    &mut expected,
                    snapshot.frames(range, depth)?,
                    depth,
                    None,
                    tap,
                    &ExportProgress::default(),
                )?;
                let actual = fs::read(set.join(name))?;
                assert_eq!(actual.len(), expected.len());
                assert_eq!(
                    actual.iter().zip(&expected).position(|(a, b)| a != b),
                    None,
                    "{name} {depth:?}"
                );
            }
        }
        Ok(())
    }

    #[test]
    fn stereo_delivery_measures_the_float_files_after_pdc_trim_and_before_pcm_clamp() -> Result<()>
    {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let folder = Folder::new()?;
        let path = DocumentController::create(&folder.0.join("Levels.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        ctl.set_tempo(120.)?;
        let source = folder.0.join("Stereo.wav");
        let mut wav = hound::WavWriter::create(
            &source,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample: 32,
                sample_format: hound::SampleFormat::Float,
            },
        )?;
        for _ in 0..12_000 {
            wav.write_sample(0.95_f32)?;
            wav.write_sample(-0.125_f32)?;
        }
        wav.finalize()?;
        let track = ctl.add_track("Hot")?; // Leave an empty track before the source.
        ctl.import_audio(&source, track, 0)?;
        ctl.set_volume(track, 6.)?;
        ctl.insert_builtin(DeviceTarget::Master, 0, BuiltinKind::Shaper)?;
        let render = |depth| -> Result<_> {
            let progress = ExportProgress::default();
            let set = ctl
                .export_delivery_tracked_to(
                    &folder.0,
                    WavRange::Ticks(1, 241),
                    depth,
                    progress.clone(),
                )?
                .join()
                .expect("delivery worker")?;
            Ok((set, progress))
        };
        let (set, float) = render(WavDepth::Float32)?;
        let stems = float.completed_stems().unwrap();
        assert_eq!(stems.len(), 1);
        assert_eq!(stems[0].track, track);
        assert_eq!(stems[0].name, "02 - Hot.wav");
        let stem = stems[0].levels;
        assert!(stem.clipped[0] > 0 && stem.clipped[1] == 0);
        let master = float.completed_master_stereo().unwrap();
        for (name, levels) in [("02 - Hot.wav", stem), ("Master.wav", master)] {
            let samples = hound::WavReader::open(set.join(name))?
                .into_samples::<f32>()
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(samples.len(), 12_000);
            assert_eq!(levels.frames, 6_000);
            if name != "Master.wav" {
                // 120 frames compensation minus the 25 frames trimmed at start.
                assert!(samples[..95 * 2].iter().all(|v| *v == 0.));
            }
            for ch in 0..2 {
                let channel = samples.iter().skip(ch).step_by(2).copied();
                let peak = channel.clone().map(f32::abs).fold(0., f32::max);
                let clips = channel.clone().filter(|v| v.abs() > 1.).count();
                let energy: f64 = channel.map(|v| f64::from(v).powi(2)).sum();
                assert_eq!(levels.peak[ch], peak);
                assert_eq!(levels.clipped[ch], clips as u64);
                assert!((levels.rms[ch] - (energy / 6_000.).sqrt()).abs() < 1e-12);
            }
        }
        let (_, pcm) = render(WavDepth::Pcm16)?;
        assert_eq!(pcm.completed_stems(), Some(stems));
        assert_eq!(pcm.completed_master_stereo(), Some(master));
        Ok(())
    }

    #[test]
    fn master_gain_after_limiter_reports_only_delivered_samples() -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let folder = Folder::new()?;
        let mut ctl = folder.open()?;
        let target = DeviceTarget::Master;
        let id = ctl.insert_builtin(target, 0, BuiltinKind::Limiter)?;
        ctl.set_builtin_param(target, id, "drive_db", 24.)?;
        ctl.set_builtin_param(target, id, "ceiling_db", -1.)?;
        ctl.set_master_volume(0.)?;
        let measure = |ctl: &DocumentController, name: &str, range| -> Result<_> {
            let progress = ExportProgress::default();
            let job = ctl.export_wav_tracked_to(
                &folder.0.join(name),
                range,
                WavDepth::Float32,
                progress.clone(),
            )?;
            let path = job.join().expect("export worker")?;
            Ok((path, progress.completed_master().context("no master peak")?))
        };
        let range = WavRange::Ticks(1, 961);
        let (_, unity) = measure(&ctl, "unity.wav", range)?;
        assert_eq!(
            ctl.master_ceiling(),
            crate::controller::MasterCeiling::Fixed(-1.)
        );
        assert_eq!(unity.clipped, 0);
        assert!(unity.peak > 0.51 && unity.peak < 1., "{unity:?}");
        ctl.set_master_volume(6.)?;
        let (wav, raised) = measure(&ctl, "raised.wav", range)?;
        assert_eq!(
            ctl.master_ceiling(),
            crate::controller::MasterCeiling::Fixed(-1.)
        );
        assert!(raised.clipped > 0 && raised.peak > 1., "{raised:?}");
        assert!((raised.peak - unity.peak * 10_f32.powf(6. / 20.)).abs() < 0.001);
        let progress = ExportProgress::default();
        let set = ctl
            .export_delivery_tracked_to(&folder.0, range, WavDepth::Float32, progress.clone())?
            .join()
            .expect("delivery worker")?;
        assert_eq!(progress.completed_master(), Some(raised));
        let delivered = progress.completed_master_stereo().unwrap();
        assert_eq!(delivered.peak.into_iter().fold(0., f32::max), 1.);
        assert_eq!(delivered.clipped, [0; 2]);
        assert_eq!(fs::read(wav)?, fs::read(set.join("Master.wav"))?);
        // Middle gap, after the limiter's lookahead. Earlier loud audio is
        // still processed for state but is not part of this measurement.
        let (_, gap) = measure(&ctl, "gap.wav", WavRange::Ticks(1001, 1801))?;
        assert_eq!(gap, rizz_engine::MasterLevels::default());
        Ok(())
    }

    #[test]
    fn cancelled_mix_and_set_never_publish_even_after_flush() -> Result<()> {
        let folder = Folder::new()?;
        let path = folder.0.join("late.wav");
        let progress = ExportProgress::default();
        let result = publish_tracked(&path, &progress, |out| {
            progress.begin()?;
            out.write_all(b"staging")?;
            let mut meter = levels::Meter::default();
            meter.observe([1., 0.]);
            progress.master(
                rizz_engine::MasterLevels {
                    peak: 1.5,
                    clipped: 1,
                },
                meter.finish(1)?,
            );
            progress.flush()?;
            assert!(progress.cancel());
            Ok(())
        });
        assert!(result.is_err());
        assert_eq!(progress.completed_master(), None);
        assert_eq!(progress.completed_master_stereo(), None);
        assert_eq!(fs::read_dir(&folder.0)?.count(), 0);
        let ctl = folder.open()?;
        let count = fs::read_dir(&folder.0)?.count();
        let cancelled = ExportProgress::default();
        assert!(cancelled.cancel());
        let job =
            ctl.export_delivery_tracked_to(&folder.0, WavRange::Song, WavDepth::Pcm24, cancelled)?;
        assert!(job.join().expect("worker").is_err());
        assert_eq!(fs::read_dir(&folder.0)?.count(), count);
        Ok(())
    }

    #[test]
    fn stems_keep_ducking_without_key_bleed_and_preserve_track_numbers() -> Result<()> {
        let folder = Folder::new()?;
        let mut ctl = folder.open()?;
        let key = ctl.project().tracks()[0].id();
        let clip = ctl.copy_clip(ctl.project().tracks()[0].clips()[0].id())?;
        ctl.add_mix_bus(rizz_engine::mix::Role::Group)?;
        let bed = ctl.add_track("../Carbon break:*?")?;
        ctl.paste_clip(&clip, bed, 0)?;
        ctl.set_volume(key, 0.)?;
        ctl.set_pan(key, -1.)?;
        ctl.set_pan(bed, 1.)?;
        ctl.set_mix_duck(bed, Some(key), 24.)?;
        let snapshot = ctl.project().clone();
        let job =
            ctl.export_stems_async_to(&folder.0, WavRange::Ticks(0, 960), WavDepth::Float32)?;
        ctl.set_mute(key, true)?;
        let set = job.join().expect("stem worker panicked")?;
        assert_eq!(fs::read_dir(&set)?.count(), 2);
        let left = decode_file(&set.join("01 - Carbon break.wav"))?.buffer;
        let right = decode_file(&set.join("03 - Carbon break.wav"))?.buffer;
        assert_eq!((left.frames(), right.frames()), (24_000, 24_000));
        assert!(left.channel(1).iter().all(|&x| x.abs() < 1e-6));
        assert!(right.channel(0).iter().all(|&x| x.abs() < 1e-6));
        // Same mono clip, unity faders. Ducking should reduce only the bed.
        let energy = |samples: &[f32]| samples.iter().map(|x| x * x).sum::<f32>();
        let ducked = energy(right.channel(1));
        assert!(ducked > 0. && ducked < 0.9 * energy(left.channel(0)));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&snapshot, ctl.project()));
        let mix = decode_file(&ctl.export_wav()?)?.buffer;
        assert_eq!(left.channel(0), &mix.channel(0)[..24_000]);
        for (&stem, &master) in right.channel(1).iter().zip(&mix.channel(1)[..24_000]) {
            assert!((stem - master).abs() < 1e-6);
        }
        Ok(())
    }

    #[test]
    fn stems_align_before_trimming_and_exclude_master_processing() -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        let folder = Folder::new()?;
        let mut ctl = folder.open()?;
        let dry = decode_file(&ctl.export_wav()?)?.buffer;
        ctl.insert_builtin(DeviceTarget::Master, 0, BuiltinKind::Shaper)?;
        ctl.set_master_volume(-24.)?;
        let bounce = |range| {
            ctl.export_stems_async_to(&folder.0, range, WavDepth::Float32)?
                .join()
                .expect("stem worker panicked")
        };
        let first = bounce(WavRange::Song)?;
        let second = bounce(WavRange::Ticks(240, 480))?;
        assert_ne!(first, second);
        let full = decode_file(&first.join("01 - Carbon break.wav"))?.buffer;
        let trim = decode_file(&second.join("01 - Carbon break.wav"))?.buffer;
        assert_eq!(full.frames(), 72_000);
        // Shaper has 120 samples of fixed latency, but its coloration and
        // the master fader must not appear in a source tap.
        for ch in 0..2 {
            assert!(full.channel(ch)[..120].iter().all(|&x| x == 0.));
            assert_eq!(&full.channel(ch)[120..], &dry.channel(ch)[..71_880]);
            assert_eq!(trim.channel(ch), &full.channel(ch)[6_000..12_000]);
        }
        Ok(())
    }

    #[test]
    fn nested_group_pdc_preserves_parallel_duck_and_delayed_range_edges() -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        use rizz_engine::mix::Role;
        let dir = Folder::new()?;
        let mut ctl = dir.open()?;
        let key = ctl.project().tracks()[0].id();
        let clip = ctl.copy_clip(ctl.project().tracks()[0].clips()[0].id())?;
        let bed = ctl.add_track("Bed")?;
        ctl.paste_clip(&clip, bed, 0)?;
        let inner = ctl.add_mix_bus(Role::Group)?;
        let outer = ctl.add_mix_bus(Role::Group)?;
        ctl.set_mix_output(key, Some(inner))?;
        ctl.set_mix_output(inner, Some(outer))?;
        ctl.set_volume(key, -6.)?;
        ctl.set_volume(bed, -6.)?;
        ctl.set_pan(key, -1.)?;
        ctl.set_pan(bed, 1.)?;
        // The right channel takes a parallel path keyed by the delayed group.
        // Duck gain must travel with the source, including at partial blocks.
        ctl.set_mix_duck(bed, Some(inner), 18.)?;
        let bounce = |ctl: &DocumentController, range| {
            ctl.export_delivery_async_to(&dir.0, range, WavDepth::Float32)?
                .join()
                .expect("delivery worker")
        };
        let dry = bounce(&ctl, WavRange::Song)?;
        let track = DeviceTarget::Track(inner);
        let shaper = ctl.insert_builtin(track, 0, BuiltinKind::Shaper)?;
        // Keep the 120-frame delay but remove nonlinear coloration, so the
        // reference is an independent time shift of the undelayed graph.
        ctl.set_builtin_param(track, shaper, "mix", 0.)?;
        let plan = ctl.wav_snapshot().plan(None)?;
        assert_eq!(plan.output_latency(), 120);
        assert_eq!(plan.post_fader_delay(key), Some(120));
        let full = bounce(&ctl, WavRange::Song)?;
        let early = bounce(&ctl, WavRange::Ticks(1, 337))?;
        let late = bounce(&ctl, WavRange::Ticks(577, 959))?;
        for name in ["Master.wav", "01 - Carbon break.wav", "02 - Bed.wav"] {
            let reference = decode_file(&dry.join(name))?.buffer;
            let delayed = decode_file(&full.join(name))?.buffer;
            let first = decode_file(&early.join(name))?.buffer;
            let last = decode_file(&late.join(name))?.buffer;
            assert!((0..2).any(|ch| reference.channel(ch).iter().any(|x| x.abs() > 1e-4)));
            for ch in 0..2 {
                let samples = delayed.channel(ch);
                assert!(samples[..120].iter().all(|&x| x == 0.), "{name}");
                let mismatch = samples[120..]
                    .iter()
                    .zip(reference.channel(ch))
                    .position(|(a, b)| a != b);
                assert_eq!(mismatch, None, "shifted {name} channel {ch}");
                for (trim, from, to) in [(&first, 1, 337), (&last, 577, 959)] {
                    let expected = &samples[from * 25..to * 25];
                    assert_eq!(trim.frames(), expected.len());
                    assert_eq!(
                        trim.channel(ch)
                            .iter()
                            .zip(expected)
                            .position(|(a, b)| a != b),
                        None,
                        "{name} trim {from} channel {ch}"
                    );
                }
            }
        }
        Ok(())
    }

    struct Fanout {
        dir: Folder,
        ctl: DocumentController,
        source: TrackId,
        bus: TrackId,
        left: TrackId,
        right: TrackId,
    }

    fn split_fixture(
        dir: &Folder,
        sample_rate: u32,
        frames: i32,
    ) -> Result<(DocumentController, PathBuf)> {
        let path = DocumentController::create(&dir.0.join("Cut clock.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        ctl.set_tempo(120.)?;
        let wav = dir.0.join("Phase.wav");
        let mut writer = hound::WavWriter::create(
            &wav,
            hound::WavSpec {
                channels: 2,
                sample_rate,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        // Distinct slopes and signs expose a repeated frame even near EOF.
        for i in 0..frames {
            writer.write_sample((4000 + i % 997 * 9) as i16)?;
            writer.write_sample((-3000 - i % 571 * 13) as i16)?;
        }
        writer.finalize()?;
        Ok((ctl, wav))
    }

    fn split_device(ctl: &mut DocumentController, rate: u32) -> Result<()> {
        use crate::controller::Audio;
        use rizz_audio_io::fake::{FakeBackend, FakeDevice};

        let backend = FakeBackend::new();
        let mut device = FakeDevice::new("split", "Split");
        device.rates = vec![rate];
        device.current_rate = rate;
        backend.add_device(device);
        backend.set_default(Some("split"));
        ctl.audio = Audio::with_backend(
            ctl.project(),
            ctl.source(),
            false,
            &mut vec![],
            Box::new(backend),
        )?;
        assert_eq!(ctl.render_rate(), rate);
        Ok(())
    }

    #[test]
    fn split_print_one_frame_release_loss_is_specific_to_44100() -> Result<()> {
        use rizz_core::{FadeShape, edit::TrimEdge};
        let dir = Folder::new()?;
        let (mut ctl, wav) = split_fixture(&dir, 48_000, 1600)?;
        let clip = ctl.import_audio(&wav, ctl.project().tracks()[0].id(), 0)?;
        ctl.trim_clip(clip, TrimEdge::End, 1)?;
        ctl.set_fade(clip, 0, 48, FadeShape::Linear)?;
        // 64 ticks of PCM, 65 written. At 44.1 kHz the absolute outer
        // endpoints [17,65) span 1493 - 390 = 1103 frames. Only 1470 -
        // 368 = 1102 playable frames remain after an aligned tick-16 cut.
        for rate in [48_000, 44_100, 96_000] {
            if ctl.render_rate() != rate {
                split_device(&mut ctl, rate)?;
            }
            let source = ctl.project().tracks()[0].clip(clip).unwrap();
            let options = ctl.split_options(source, 16);
            assert_eq!(options.conflict, None);
            assert_eq!(options.release_loss, Some((44_100, 1)));
            assert_eq!(options.candidates[3], Some(15));
            let print = |ctl: &DocumentController| -> Result<_> {
                let file = ctl.export_wav_with(WavRange::Ticks(0, 70), WavDepth::Float32)?;
                Ok(decode_file(&file)?.buffer)
            };
            let original = print(&ctl)?;
            for at in [16, 15] {
                ctl.split_clip(clip, at)?;
                let split = print(&ctl)?;
                for ch in 0..2 {
                    assert_eq!(
                        original.channel(ch) != split.channel(ch),
                        rate == 44_100 && at == 16,
                        "rate {rate}, cut {at}, channel {ch}"
                    );
                }
                assert!(ctl.undo()?);
            }
        }
        Ok(())
    }

    #[test]
    fn split_print_keeps_the_playable_release_before_virtual_silence() -> Result<()> {
        use rizz_core::{FadeShape, edit::TrimEdge};
        let dir = Folder::new()?;
        let (mut ctl, wav) = split_fixture(&dir, 48_000, 1600)?;
        let track = ctl.project().tracks()[0].id();
        let clip = ctl.import_audio(&wav, track, 0)?;
        ctl.trim_clip(clip, TrimEdge::End, 16)?;
        ctl.set_fade(clip, 8, 32, FadeShape::EqualPower)?;
        // 64 ticks of PCM, then 16 ticks of silence. Tick 48 retains the
        // written fade, but only half the original audible release fits.
        for rate in [48_000, 44_100, 96_000] {
            if ctl.render_rate() != rate {
                split_device(&mut ctl, rate)?;
            }
            let source = ctl.project().tracks()[0].clip(clip).unwrap();
            assert_eq!(source.end().get(), 80);
            let [_, _, nearest, intact] = ctl.split_candidates(source, 48);
            assert_eq!((nearest, intact), (Some(48), Some(32)));
            assert_eq!(ctl.split_candidates(source, 70)[3], Some(32));
            let original = decode_file(&ctl.export_wav()?)?.buffer;
            ctl.split_clip(clip, 48)?;
            let shortened = decode_file(&ctl.export_wav()?)?.buffer;
            for ch in 0..2 {
                assert_ne!(original.channel(ch), shortened.channel(ch));
            }
            assert!(ctl.undo()?);
            ctl.split_clip(clip, intact.unwrap())?;
            let preserved = decode_file(&ctl.export_wav()?)?.buffer;
            assert_eq!(original.channels(), preserved.channels(), "rate {rate}");
            assert!(ctl.undo()?);
        }
        Ok(())
    }

    #[test]
    fn split_print_needs_96k_to_reject_a_device_aligned_cut() -> Result<()> {
        let dir = Folder::new()?;
        let (mut ctl, wav) = split_fixture(&dir, 44_100, 1470)?; // 64 ticks at 120 BPM
        let track = ctl.project().tracks()[0].id();
        let clip = ctl.import_audio(&wav, track, 0)?;
        assert_eq!(ctl.render_rate(), 48_000);
        // At 1920 ticks/s, tick 7 rounds to 161 native frames, converting
        // to 175 and 350. Tick 8 rounds to 184, converting to 200 and 401.
        let source = ctl.project().tracks()[0].clip(clip).unwrap();
        assert_eq!(source.source_offset().get(), 0);
        assert_eq!(ctl.split_candidates(source, 8)[2], Some(7));
        assert_eq!(ctl.split_options(source, 7).conflict, None);
        let conflict = ctl.split_options(source, 8).conflict.unwrap();
        assert_eq!((conflict.rate, conflict.delta), (96_000, Some(1)));
        for (rate, seam, offset) in [
            (48_000, 200_usize, 200),
            (44_100, 184, 184),
            (96_000, 400, 401),
        ] {
            if ctl.render_rate() != rate {
                split_device(&mut ctl, rate)?;
            }
            let before = decode_file(&ctl.export_wav()?)?.buffer;
            assert_eq!(before.sample_rate(), rate);
            assert!(before.channel(0)[seam].abs() > 0.01);
            ctl.split_clip(clip, 7)?;
            let aligned = decode_file(&ctl.export_wav()?)?.buffer;
            assert_eq!(aligned.channels(), before.channels(), "tick 7 at {rate}");
            assert!(ctl.undo()?);

            let right = ctl.split_clip(clip, 8)?;
            let right = ctl.project().tracks()[0].clip(right).unwrap();
            assert_eq!(right.source_offset().get(), 184);
            assert_eq!(ctl.audio_window(right).unwrap().offset, offset);
            let cut = decode_file(&ctl.export_wav()?)?.buffer;
            assert_eq!(cut.frames(), before.frames());
            for ch in 0..2 {
                let x = before.channel(ch);
                let y = cut.channel(ch);
                let first_diff = x.iter().zip(y).position(|(a, b)| a != b);
                assert_eq!(
                    first_diff,
                    (rate == 96_000).then_some(seam),
                    "tick 8 at {rate}, channel {ch}"
                );
            }
            assert!(ctl.undo()?);
        }
        Ok(())
    }

    #[test]
    fn split_print_tracks_stereo_phase_through_repeat_skip_and_aligned_undo() -> Result<()> {
        use rizz_core::edit::TrimEdge;

        let dir = Folder::new()?;
        let (mut ctl, wav) = split_fixture(&dir, 48_000, 192_000)?;
        let track = ctl.project().tracks()[0].id();
        let original = fs::read(&wav)?;
        let clip = ctl.import_audio(&wav, track, 17)?;
        ctl.trim_clip(clip, TrimEdge::End, -7663)?;
        ctl.slip_clip(clip, 7663)?;
        split_device(&mut ctl, 44_100)?;
        let print = |ctl: &DocumentController| -> Result<_> {
            let file = ctl.export_wav_with(WavRange::Ticks(0, 36), WavDepth::Float32)?;
            Ok(decode_file(&file)?.buffer)
        };
        // 425 native frames remain. Both placements play 390 frames. At
        // tick 17 the extra scheduled frame was silent before the split.
        for (start, cut, seam, delta) in [(17, 18, 413, 0_i64), (17, 19, 436, -1), (16, 17, 390, 1)]
        {
            if start == 16 {
                ctl.move_clip(clip, -1)?;
            }
            let doc = ctl.project().clone();
            let depth = ctl.undo_stack().undo_len();
            let before = print(&ctl)?;
            let (left, right) = ctl.preview_split(clip, cut)?;
            let a = ctl.audio_window(&left).unwrap();
            let b = ctl.audio_window(&right).unwrap();
            assert_eq!(a.splice_delta(b), Some(delta));
            ctl.split_clip(clip, cut)?;
            let after = print(&ctl)?;
            assert_eq!(ctl.undo_stack().undo_len(), depth + 1);
            assert_eq!(before.frames(), 827);
            assert_eq!(after.frames(), before.frames());
            for ch in 0..2 {
                let x = before.channel(ch);
                let y = after.channel(ch);
                assert_eq!(&x[..seam], &y[..seam]);
                assert!(x[seam].abs() > 0.01);
                if delta != 0 {
                    assert_ne!(x[seam], y[seam]);
                }
                for (i, &sample) in y.iter().enumerate().skip(seam) {
                    let expected = x
                        .get(i.checked_add_signed(delta as isize).unwrap())
                        .copied()
                        .unwrap_or(0.);
                    assert_eq!(sample, expected, "tick {cut}, channel {ch}, frame {i}");
                }
            }
            assert!(ctl.undo()?);
            assert!(Arc::ptr_eq(&doc, ctl.project()));
            assert_eq!(print(&ctl)?.channels(), before.channels());
        }
        assert_eq!(fs::read(&wav)?, original);
        Ok(())
    }

    fn fanout(pulses: &[usize]) -> Result<Fanout> {
        use crate::mixer::{Action, ReturnKind, SendSlot};
        use rizz_core::edit::DeviceTarget;
        let dir = Folder::new()?;
        let path = DocumentController::create(&dir.0.join("Parallel.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        assert_eq!(ctl.render_rate(), 48_000);
        ctl.set_tempo(120.)?;
        let source = ctl.project().tracks()[0].id();
        ctl.rename_track(source, "Pulse")?;
        // Signed stereo impulses make channel swaps, double compensation
        // and trimming before DSP visible.
        let wav = dir.0.join("Impulse.wav");
        let mut writer = hound::WavWriter::create(
            &wav,
            hound::WavSpec {
                channels: 2,
                sample_rate: 48_000,
                bits_per_sample: 16,
                sample_format: hound::SampleFormat::Int,
            },
        )?;
        for frame in 0..24_000 {
            let pulse = pulses.contains(&frame);
            writer.write_sample(if pulse { 8192i16 } else { 0 })?;
            writer.write_sample(if pulse { -4096i16 } else { 0 })?;
        }
        writer.finalize()?;
        ctl.import_audio(&wav, source, 0)?;
        let bus = ctl.add_return(ReturnKind::Group)?;
        ctl.set_mix_output(source, Some(bus))?;
        let left = ctl.add_return(ReturnKind::Delay)?;
        let right = ctl.add_return(ReturnKind::Delay)?;
        for (index, target) in [left, right].into_iter().enumerate() {
            let track = DeviceTarget::Track(target);
            let delay = ctl.project().track(target).unwrap().devices()[0].id();
            ctl.set_builtin_param(track, delay, "division", if index == 0 { 0. } else { 2. })?;
            ctl.set_builtin_param(track, delay, "feedback", 0.)?;
            ctl.set_pan(target, if index == 0 { -1. } else { 1. })?;
            let intent = ctl
                .mixer_strips()
                .iter()
                .find(|strip| strip.track == bus)
                .unwrap()
                .intent(Action::Send {
                    index,
                    value: Some(SendSlot {
                        target,
                        db: 0.,
                        pre: false,
                    }),
                })
                .expect("independent post-fader sends");
            ctl.apply_mixer_intent(intent)?;
        }
        Ok(Fanout {
            dir,
            ctl,
            source,
            bus,
            left,
            right,
        })
    }

    fn fanout_bounce(dir: &Folder, ctl: &DocumentController, range: WavRange) -> Result<PathBuf> {
        ctl.export_delivery_async_to(&dir.0, range, WavDepth::Float32)?
            .join()
            .expect("delivery worker")
    }

    fn add_fanout_latency(
        ctl: &mut DocumentController,
        bus: TrackId,
        right: TrackId,
    ) -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        // Group costs 120 frames before the fork. Only the right delay has
        // another 120 frames; compensation must delay both remaining paths.
        for (id, index) in [(bus, 0), (right, 1)] {
            let track = DeviceTarget::Track(id);
            let shaper = ctl.insert_builtin(track, index, BuiltinKind::Shaper)?;
            ctl.set_builtin_param(track, shaper, "mix", 0.)?;
        }
        Ok(())
    }

    #[test]
    fn fanout_pdc_aligns_dry_stem_and_keeps_two_wet_clocks_after_reopen() -> Result<()> {
        let Fanout {
            dir,
            mut ctl,
            source,
            bus,
            left,
            right,
        } = fanout(&[137])?;
        let bounce = |ctl: &DocumentController, range| fanout_bounce(&dir, ctl, range);
        let reference = bounce(&ctl, WavRange::Song)?;
        add_fanout_latency(&mut ctl, bus, right)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let plan = reopened.wav_snapshot().plan(None)?;
        assert_eq!(plan.output_latency(), 240);
        for (id, delay) in [(source, 240), (bus, 120), (left, 120), (right, 0)] {
            assert_eq!(plan.post_fader_delay(id), Some(delay));
        }
        let full = bounce(&reopened, WavRange::Song)?;
        // Start 152 frames before the first wet hit, after all dry signal.
        let trim = bounce(&reopened, WavRange::Ticks(249, 502))?;
        for name in ["Master.wav", "01 - Pulse.wav"] {
            let original = decode_file(&reference.join(name))?.buffer;
            let rendered = decode_file(&full.join(name))?.buffer;
            let cut = decode_file(&trim.join(name))?.buffer;
            assert_eq!(rendered.frames(), 24_000);
            for ch in 0..2 {
                let data = rendered.channel(ch);
                assert!(data[..240].iter().all(|&x| x == 0.));
                assert_eq!(&data[240..], &original.channel(ch)[..23_760]);
                assert_eq!(cut.channel(ch), &data[6225..12_550]);
                let sign = if ch == 0 { 1. } else { -1. };
                assert!(data[377] * sign > 0.01);
                let first = cut.channel(ch).iter().position(|x| x.abs() > 1e-5);
                if name == "Master.wav" {
                    let onset = if ch == 0 { 152 } else { 6152 };
                    assert_eq!(first, Some(onset));
                    assert!(cut.channel(ch)[onset] * sign > 0.001);
                } else {
                    assert!(first.is_none(), "wet return leaked into source tap");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn fanout_pdc_return_envelopes_follow_wet_time_across_block_edges() -> Result<()> {
        use crate::controller::routing::MixAutomationLane;
        use rizz_engine::mix::Point;
        // Probe both sides of the left processing boundary as well as the
        // delivery boundary: the final summing delay separates them by 120
        // frames. The right return has zero additional summing delay.
        assert_eq!(BLOCK, 512);
        let Fanout {
            dir,
            mut ctl,
            bus,
            left,
            right,
            ..
        } = fanout(&[137, 415, 416, 535, 536, 559, 560])?;
        add_fanout_latency(&mut ctl, bus, right)?;
        let baseline = fanout_bounce(&dir, &ctl, WavRange::Song)?;
        // Each one-tick ramp is 25 frames. The wet effect's musical delay
        // counts towards timeline time. Only the path's technical latency
        // is removed. Opposite slopes also expose swapped return clocks.
        for (id, first, second, low, high) in
            [(left, 245, 256, -18., -3.), (right, 485, 502, -2., -22.)]
        {
            let mut points = [
                (first, low),
                (first + 1, high),
                (second, high),
                (second + 1, low),
            ]
            .map(|(tick, value)| Point { tick, value })
            .to_vec();
            if id == left {
                points.extend([
                    Point {
                        tick: 261,
                        value: low,
                    },
                    Point {
                        tick: 262,
                        value: high,
                    },
                ]);
            }
            ctl.replace_mix_points(
                &ctl.project().clone(),
                ctl.document_revision(),
                id,
                MixAutomationLane::Volume,
                points,
            )?;
        }
        let live = fanout_bounce(&dir, &ctl, WavRange::Song)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let trim = fanout_bounce(&dir, &reopened, WavRange::Ticks(249, 515))?;
        let master = decode_file(&live.join("Master.wav"))?.buffer;
        let original = decode_file(&baseline.join("Master.wav"))?.buffer;
        let cut = decode_file(&trim.join("Master.wav"))?.buffer;
        let dry = decode_file(&baseline.join("01 - Pulse.wav"))?.buffer;
        let stem = decode_file(&live.join("01 - Pulse.wav"))?.buffer;
        for ch in 0..2 {
            assert_eq!(dry.channel(ch), stem.channel(ch));
            assert_eq!(&master.channel(ch)[..6000], &original.channel(ch)[..6000]);
            assert_eq!(cut.channel(ch), &master.channel(ch)[6225..12875]);
        }
        // Independent analytic points at absolute delivered frames. Each
        // adjacent pair must gain/lose exactly one 25th of the dB ramp.
        for (ch, frame, db) in [
            (0, 6377, -10.8),
            (0, 6655, -12.),
            (0, 6656, -12.6),
            (0, 6775, -12.),
            (0, 6776, -11.4),
            (1, 12377, -11.6),
            (1, 12799, -14.8),
            (1, 12800, -14.),
        ] {
            let reference = f64::from(original.channel(ch)[frame]);
            let actual = f64::from(cut.channel(ch)[frame - 6225]);
            assert!(reference.abs() > 1e-4 && actual * reference > 0.);
            let measured = 20. * (actual / reference).log10();
            assert!(
                (measured - db).abs() < 0.001,
                "channel {ch} frame {frame}: {measured} dB vs {db}"
            );
        }
        Ok(())
    }

    #[test]
    fn stem_limits_include_pre_roll_and_failures_leave_no_set() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = folder.open()?;
        let before = fs::read_dir(&folder.0)?.count();
        let late = WavRange::Ticks(20_480_000, 20_480_001);
        assert!(
            ctl.export_stems_async_to(&folder.0, late, WavDepth::Pcm16)
                .is_err()
        );
        let id = ctl.project().tracks()[0].clips()[0].media();
        ctl.audio.cache.evict(id);
        let job = ctl.export_stems_async_to(&folder.0, WavRange::Loop, WavDepth::Float32)?;
        assert!(job.join().expect("stem worker panicked").is_err());
        assert_eq!(fs::read_dir(&folder.0)?.count(), before);
        Ok(())
    }

    #[test]
    fn named_exports_reject_invalid_names_and_competing_writers() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = folder.open()?;
        let media = folder.0.join("break.wav");
        let original = fs::read(&media)?;
        fs::create_dir(folder.0.join("dir"))?;
        let before = fs::read_dir(&folder.0)?.count();
        for name in [
            "break",
            "break.wav",
            "song.rizz.json",
            "mix.mp3",
            ".wav",
            "  ",
            "dir",
            "dir/",
            "dir/.",
        ] {
            let path = folder.0.join(name);
            assert!(
                ctl.export_wav_to(&path, WavRange::Loop, WavDepth::Float32)
                    .is_err()
            );
            assert!(
                ctl.export_wav_async_to(&path, WavRange::Loop, WavDepth::Float32)
                    .is_err()
            );
        }
        assert_eq!(fs::read(media)?, original);
        let target = wav_target(&folder.0.join("race.wav"))?;
        assert!(
            publish(&target, |out| {
                out.write_all(b"staged")?;
                fs::write(&target, b"competing writer")?;
                Ok(())
            })
            .is_err()
        );
        assert_eq!(fs::read(target)?, b"competing writer");
        assert_eq!(fs::read_dir(&folder.0)?.count(), before + 1);
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn substituted_wav_is_neither_linked_nor_removed_on_success_or_error() -> Result<()> {
        for fail in [false, true] {
            let folder = Folder::new()?;
            let target = folder.0.join("mix.wav");
            let moved = folder.0.join("moved");
            let mut stage = PathBuf::new();
            let result = publish(&target, |out| {
                out.write_all(b"render")?;
                out.flush()?;
                stage = fs::read_dir(&folder.0)?
                    .next()
                    .context("missing stage")??
                    .path();
                fs::rename(&stage, &moved)?;
                fs::write(&stage, b"theirs")?; // same size, different inode
                ensure!(!fail, "simulated encoder failure");
                Ok(())
            });
            assert!(result.is_err());
            assert!(!target.try_exists()?);
            assert_eq!(fs::read(&stage)?, b"theirs");
            assert_eq!(fs::read(&moved)?, b"render");
        }
        Ok(())
    }

    #[test]
    fn failures_leave_no_partial_output_or_replacement() -> Result<()> {
        let folder = Folder::new()?;
        let ctl = folder.open()?;
        let count = || fs::read_dir(&folder.0).unwrap().count();
        let before = count();
        for (a, b) in [(-1, 2), (1, 1), (2, 1), (0, i64::MAX)] {
            assert!(
                ctl.export_wav_with(WavRange::Ticks(a, b), WavDepth::Float32)
                    .is_err()
            );
        }
        let target = folder.0.join("break.wav");
        let original = fs::read(&target)?;
        assert!(publish(&target, |_| Ok(())).is_err());
        assert_eq!(fs::read(target)?, original);
        assert!(
            publish(&folder.0.join("new.wav"), |out| {
                out.write_all(b"incomplete")?;
                anyhow::bail!("simulated failure")
            })
            .is_err()
        );
        assert_eq!(count(), before);
        Ok(())
    }
}
