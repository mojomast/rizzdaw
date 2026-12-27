//! A drum recipe is editable metadata, but its sound comes from ordinary media.
//! Hold immutable native prints in the playback cache. Only snapshots crossing
//! a file boundary need ordinary WAV siblings for older readers.

mod prints;
mod tempo;
pub(super) use prints::{check_sources, pending, pending_ids};

use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use rizz_core::{
    Clip, ClipId, ConstantTempoMap, MediaId, PPQ, Passthrough, Rgb, Samples, Ticks, TimeMap, Track,
    TrackId,
};
use rizz_engine::rack::{Groove, Pad, Rack};
use rizz_media::DecodedBuffer;
use serde_json::Value;

use super::{DocumentController, project};

const KEY: &str = "org.rizzdaw.rack";
const BAR: i64 = 4 * PPQ;

enum Destination {
    NewTrack,
    Append(usize),
    Replace(usize, usize),
}

fn validate_printable(rack: &Rack) -> Result<()> {
    rack.validate().map_err(anyhow::Error::msg)?;
    ensure!(
        !rack.pads.iter().any(|p| p.sound.starts_with("slice:")),
        "This rack needs its original slice sample"
    );
    Ok(())
}

fn rebind(clip: &Clip, media: MediaId) -> Result<Clip> {
    Ok(Clip::new(clip.id(), media, clip.start(), clip.length())?
        .with_source_offset(clip.source_offset())?
        .with_gain_db(clip.gain_db())?
        .with_fades(clip.fade_in(), clip.fade_out(), clip.fade_shape())?
        .with_color(clip.color())
        .with_name(clip.name())
        .with_passthrough(clip.passthrough().clone()))
}

// Apply only typed changes, retaining explicit defaults and the original
// precision of untouched numbers (in particular pad levels).
fn patch_recipe(raw: &mut Value, before: &Value, after: Value) {
    if *before == after {
        return;
    }
    match (raw, before, after) {
        (Value::Object(dst), Value::Object(old), Value::Object(new)) => {
            for key in old.keys() {
                if !new.contains_key(key) {
                    dst.remove(key);
                }
            }
            for (key, value) in new {
                if let (Some(field), Some(prev)) = (dst.get_mut(&key), old.get(&key)) {
                    patch_recipe(field, prev, value);
                } else {
                    dst.insert(key, value);
                }
            }
        }
        (Value::Array(dst), Value::Array(old), Value::Array(new))
            if dst.len() == old.len() && old.len() == new.len() =>
        {
            for ((field, prev), value) in dst.iter_mut().zip(old).zip(new) {
                patch_recipe(field, prev, value);
            }
        }
        (dst, _, value) => *dst = value,
    }
}

fn unlocked(data: &Passthrough) -> Result<Value> {
    let fields: Value = serde_json::from_str(data.as_json().unwrap_or("{}"))?;
    ensure!(fields.is_object(), "Invalid drum metadata");
    ensure!(
        fields["locked"] != true && fields["org.rizzdaw.locked"] != true,
        "Track or clip is locked"
    );
    Ok(fields)
}

impl DocumentController {
    fn drum_source(&self, id: ClipId) -> Result<(usize, usize, Value, Rack)> {
        let (lane, index) = self
            .project()
            .tracks()
            .iter()
            .enumerate()
            .find_map(|(lane, t)| {
                t.clips()
                    .iter()
                    .position(|c| c.id() == id)
                    .map(|i| (lane, i))
            })
            .context("Drum clip not found")?;
        let track = &self.project().tracks()[lane];
        rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
        unlocked(track.passthrough())?;
        let fields = unlocked(track.clips()[index].passthrough())?;
        ensure!(
            fields.get("org.rizzdaw.link").is_none(),
            "Unlink this drum clip before editing"
        );
        ensure!(
            fields.get("org.rizzdaw.pattern").is_none(),
            "Conflicting instrument recipes"
        );
        let rack: Rack =
            serde_json::from_value(fields[KEY].clone()).context("Unsupported drum recipe")?;
        validate_printable(&rack)?;
        Ok((lane, index, fields, rack))
    }

    pub fn drum_rack(&self, clip: ClipId) -> Result<Rack> {
        Ok(self.drum_source(clip)?.3)
    }

    /// Create the track and its first audible bar in one history entry.
    pub fn add_drum_track(&mut self) -> Result<ClipId> {
        let rack = Rack::preset("pulse").map_err(anyhow::Error::msg)?;
        self.insert_drums(&rack, None)
    }

    /// Vary the selected recipe, not necessarily the last clip. Print the
    /// whole phrase independently of source trims, links and other metadata.
    pub fn append_drum_variation(&mut self, source: ClipId) -> Result<ClipId> {
        let (lane, _, _, mut rack) = self.drum_source(source)?;
        // Apply the same membership checks as Duplicate (including pair
        // markers on *other* clips in the lane and legacy-only metadata).
        self.copy_clip(source)?;
        rack.variation().map_err(anyhow::Error::msg)?;
        self.insert_drums(&rack, Some(lane))
    }

    fn insert_drums(&mut self, rack: &Rack, lane: Option<usize>) -> Result<ClipId> {
        ensure!(
            !self.forge_edit_active(),
            "Wait for the Forge print to finish"
        );
        validate_printable(rack)?;
        let (target, label, name, start) = if let Some(lane) = lane {
            // A long earlier clip can extend past the last clip's end.
            let mut end = 0;
            for clip in self.project().tracks()[lane].clips() {
                end = end.max(
                    clip.start()
                        .get()
                        .checked_add(clip.length().get())
                        .context("Clip end out of range")?,
                );
            }
            let start = end.checked_add(BAR - 1).context("Drum bar out of range")? / BAR * BAR;
            (
                Destination::Append(lane),
                "Append drum variation",
                "Variation",
                start,
            )
        } else {
            (Destination::NewTrack, "Add Drum Rack", "Beat", 0)
        };
        let length = i64::from(rack.bars()) * BAR;
        let end = start
            .checked_add(length)
            .context("Drum clip end out of range")?;
        ensure!(
            self.audio.map.ticks_to_samples(Ticks(end)) < Samples(i64::MAX / 2),
            "Drum clip end out of range"
        );
        let id = ClipId::new();
        let mut fields = serde_json::json!({(KEY): rack});
        fields.sort_all_objects();
        let clip = Clip::new(id, MediaId::new(), Ticks(start), Ticks(length))?
            .with_name(format!("{name} · Bar {}", start / BAR + 1))
            .with_passthrough(Passthrough::from_json(fields.to_string()));
        self.print_drums(label, rack, self.render_rate(), clip, target)?;
        Ok(id)
    }

    /// Zero-based pad and sixteenth; zero velocity clears the step. A short
    /// cycle's repeated cells edit their source, retaining step expression.
    pub fn set_drum_step(
        &mut self,
        id: ClipId,
        pad: usize,
        step: usize,
        velocity: u8,
    ) -> Result<()> {
        self.edit_drums(id, "Edit drum step", |rack| {
            ensure!(
                step < rack.steps() && velocity <= 127,
                "Invalid step or velocity"
            );
            let voice = rack.pads.get_mut(pad).context("Invalid drum pad")?;
            let source = if voice.cycle == 0 {
                step
            } else {
                step % usize::from(voice.cycle)
            };
            voice.page_mut(source / 16)[source % 16] = velocity;
            Ok(())
        })
    }

    pub fn set_drum_swing(&mut self, id: ClipId, swing: u8) -> Result<()> {
        self.edit_drums(id, "Set drum swing", |rack| {
            rack.swing = swing;
            Ok(())
        })
    }

    pub fn set_drum_groove(&mut self, id: ClipId, groove: Groove) -> Result<()> {
        self.edit_drums(id, "Set drum groove", |rack| {
            rack.groove = groove;
            Ok(())
        })
    }

    /// Replace the beat and kit, repeating the preset across the existing
    /// source span so a trim or a later bar still plays the new pattern.
    pub fn set_drum_preset(&mut self, id: ClipId, name: &str) -> Result<()> {
        self.edit_drums(id, "Replace drum pattern", |rack| {
            let mut preset = Rack::preset(name).map_err(anyhow::Error::msg)?;
            if rack.version == 2 {
                preset
                    .resize(rack.pads.len(), rack.steps())
                    .map_err(anyhow::Error::msg)?;
            }
            *rack = preset;
            Ok(())
        })
    }

    pub fn edit_drum_pad(
        &mut self,
        id: ClipId,
        pad: usize,
        edit: impl FnOnce(&mut Pad),
    ) -> Result<()> {
        self.edit_drums(id, "Edit drum pad", |rack| {
            edit(rack.pads.get_mut(pad).context("Invalid drum pad")?);
            Ok(())
        })
    }

    pub fn fill_drum_pad(&mut self, id: ClipId, pad: usize) -> Result<()> {
        self.edit_drums(id, "Fill drum pad", |rack| {
            rack.fill(pad).map_err(anyhow::Error::msg)
        })
    }

    pub fn clear_drum_steps(&mut self, id: ClipId) -> Result<()> {
        self.edit_drums(id, "Clear drum steps", |rack| {
            for pad in &mut rack.pads {
                pad.clear();
            }
            Ok(())
        })
    }

    fn edit_drums(
        &mut self,
        id: ClipId,
        label: &str,
        edit: impl FnOnce(&mut Rack) -> Result<()>,
    ) -> Result<()> {
        let (lane, index, mut fields, before) = self.drum_source(id)?;
        let mut rack = before.clone();
        edit(&mut rack)?;
        if rack == before {
            return self.audio.ensure_ready();
        }
        // Keep legacy recipes for simple edits. Extended controls require
        // v2; promote without resizing or changing any other lane.
        if rack.version == 1 && rack.validate().is_err() {
            rack.version = 2;
            rack.length = 16;
        }
        validate_printable(&rack)?;
        patch_recipe(
            &mut fields[KEY],
            &serde_json::to_value(before)?,
            serde_json::to_value(&rack)?,
        );
        fields.sort_all_objects();
        ensure!(
            serde_json::from_value::<Rack>(fields[KEY].clone())? == rack,
            "Drum metadata does not match the edited pattern"
        );

        let doc = self.project();
        let track = &doc.tracks()[lane];
        let old = &track.clips()[index];
        let rate = doc
            .media()
            .get(&old.media())
            .context("Missing drum media")?
            .native_rate();
        let clip = rebind(old, MediaId::new())?
            .with_passthrough(Passthrough::from_json(fields.to_string()));
        self.print_drums(label, &rack, rate, clip, Destination::Replace(lane, index))
    }

    fn print_drums(
        &mut self,
        label: &str,
        rack: &Rack,
        rate: u32,
        clip: Clip,
        target: Destination,
    ) -> Result<()> {
        let doc = self.project().clone();
        let native = ConstantTempoMap::new(doc.tempo(), rate)?;
        let step_frames = 15. * f64::from(rate) / doc.tempo().get();
        let frames = (rack.steps() as f64 * step_frames).round() as u64;
        let offset = u64::try_from(clip.source_offset().get())?;
        let length = u64::try_from(native.ticks_to_samples(clip.length()).get())?;
        ensure!(
            offset < frames && offset.saturating_add(length) <= frames + 1,
            "Clip trim exceeds drum pattern"
        );
        let engine_rate = self.audio.map.sample_rate();
        ensure!(
            self.import_remaining >= frames * 8,
            "Insufficient drum render workspace"
        );
        self.audio.ensure_ready()?;

        let pcm = rack
            .render(doc.tempo().get(), rate, None)
            .map_err(anyhow::Error::msg)?;
        ensure!(pcm.len() as u64 == frames, "Unexpected drum print length");
        let media = prints::reference(self, &pcm, rate, clip.media())?;
        let media_id = media.id();
        let fresh = clip.media() == media_id;
        let clip = if fresh {
            clip
        } else {
            rebind(&clip, media_id)?
        };
        let clip = Arc::new(clip);
        let mut tracks = doc.tracks().to_vec();
        let mut next = (*doc).clone();
        match target {
            Destination::NewTrack => {
                let track = Track::new(TrackId::new(), "Drum Rack", Rgb::new(241, 163, 77));
                tracks.push(Arc::new(track.with_clip(clip)));
            }
            Destination::Append(lane) => {
                tracks[lane] = Arc::new((*tracks[lane]).clone().with_clip(clip));
            }
            Destination::Replace(lane, index) => {
                let mut clips = tracks[lane].clips().to_vec();
                let old = clips[index].media();
                clips[index] = clip;
                tracks[lane] = Arc::new((*tracks[lane]).clone().with_clips(clips));
                // Never prune imported/loaded assets. Only the replaced print,
                // created here and no longer used in this snapshot, can leave
                // the active media table. Undo and clipboard still own theirs.
                if old != media_id && prints::superseded(&doc.media()[&old], &tracks) {
                    next = next.without_media(old);
                }
            }
        }
        let next = Arc::new(next.with_tracks(tracks).with_media(media.clone()));
        let limit = project::snapshot_limit(&next, engine_rate)?;
        prints::check_sources(&next, self.source(), fresh.then_some(media_id), limit)?;
        if !fresh {
            self.audio.rebuild(&next)?;
            self.history.push(label, next);
            return Ok(());
        }
        let remaining = self.stage_drum(&media, pcm, self.import_remaining)?;
        if let Err(err) = self.audio.rebuild(&next) {
            self.audio.cache.evict(media_id);
            return Err(err);
        }
        self.import_remaining = remaining;
        self.history.push(label, next);
        Ok(())
    }

    // The caller owns rollback of successful inserts until the complete
    // candidate plan has been accepted. No WAV publication occurs here.
    fn stage_drum(
        &self,
        media: &Arc<rizz_core::MediaRef>,
        pcm: Vec<[f32; 2]>,
        budget: u64,
    ) -> Result<u64> {
        let rate = media.native_rate();
        let engine_rate = self.render_rate();
        let frames = pcm.len() as u64;
        let extra = if engine_rate == rate {
            0
        } else {
            (frames * u64::from(engine_rate)).div_ceil(u64::from(rate))
        };
        let cost = (frames + extra) * 8;
        let remaining = budget
            .checked_sub(cost)
            .context("Resident drum budget exhausted")?;
        ensure!(remaining >= cost + 44, "Insufficient drum render workspace");
        let (left, right) = pcm.into_iter().map(|[l, r]| (l, r)).unzip();
        let native =
            Arc::new(DecodedBuffer::new(vec![left, right], rate).context("Invalid drum print")?);
        self.audio.cache.insert_native(media.id(), native.clone());
        if let Err(err) = self.audio.cache.get_or_resample(media.id(), engine_rate) {
            self.audio.cache.evict(media.id());
            return Err(err.into());
        }
        prints::register(media, &native, &self.audio.cache);
        Ok(remaining)
    }
}

#[cfg(test)]
mod tests {
    mod variation;

    use super::*;
    use serde_json::json;
    use std::{fs, path::PathBuf};

    struct Song(PathBuf);

    impl Drop for Song {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn blank() -> Result<(Song, DocumentController)> {
        let song = Song(std::env::temp_dir().join(format!("rune-beat-{}", MediaId::new())));
        fs::create_dir(&song.0)?;
        let path = DocumentController::create(&song.0.join("Beat.rizz"))?;
        Ok((song, DocumentController::open(path, true)?))
    }

    fn wave_count(song: &Song) -> Result<usize> {
        let mut count = 0;
        for entry in fs::read_dir(&song.0)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                for item in fs::read_dir(entry.path())? {
                    if item?.path().extension().is_some_and(|e| e == "wav") {
                        count += 1;
                    }
                }
            } else if entry.path().extension().is_some_and(|e| e == "wav") {
                count += 1;
            }
        }
        Ok(count)
    }

    #[test]
    fn repeated_four_bar_print_retimes_once_and_keeps_the_previous_save() -> Result<()> {
        let (song, mut ctl) = blank()?;
        let mut rack = Rack::preset("empty").unwrap();
        rack.resize(4, 64).unwrap();
        rack.pads[0].page_mut(3)[15] = 127;
        let first = ctl.insert_drums(&rack, None)?;
        let second = ctl.duplicate_clip(first)?;
        ctl.set_clip_gain(second, -3.)?;
        let before = ctl.project().clone();
        let old = before.tracks()[1].clips()[0].media();
        let previous = ctl.save_copy()?;
        let path = before.media()[&old].path_absolute();
        let bytes = fs::read(path)?;
        assert_eq!(before.media()[&old].length_frames(), 384_000);
        let budget = ctl.import_remaining;
        ctl.set_tempo(118.)?;
        let slower = ctl.project().clone();
        let clips = slower.tracks()[1].clips();
        let new = clips[0].media();
        assert_ne!(old, new);
        assert_eq!(clips[1].media(), new);
        assert_eq!(clips[1].gain_db().get(), -3.);
        assert_eq!(slower.media()[&new].length_frames(), 390_508);
        assert_eq!(budget - ctl.import_remaining, 390_508 * 8);
        assert_eq!(wave_count(&song)?, 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &slower));
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert_eq!(reopened.drum_rack(first)?, rack);
        // Last sixteenth at 118 BPM is beyond the old file. Check both
        // placements in the reopened mix, including absolute endpoint rounding.
        let mix = rizz_media::decode_file(&reopened.export_wav()?)?.buffer;
        assert_eq!(mix.frames(), 781_017);
        for on in [384_407, 774_915] {
            assert!(mix.channel(0)[on - 400..on].iter().all(|&x| x == 0.));
            assert!(mix.channel(0)[on..on + 600].iter().any(|x| x.abs() > 0.01));
        }
        reopened.set_tempo(114.)?;
        let final_doc = DocumentController::open(reopened.save_copy()?, true)?;
        assert!(
            final_doc.warnings().is_empty(),
            "{:?}",
            final_doc.warnings()
        );
        let id = final_doc.project().tracks()[1].clips()[0].media();
        assert_eq!(final_doc.native_audio(id).unwrap().frames(), 404_211);
        assert_eq!(fs::read(path)?, bytes);
        let original = DocumentController::open(previous, true)?;
        assert_eq!(original.project().tempo().get(), 120.);
        assert_eq!(original.project().tracks()[1].clips()[0].media(), old);
        Ok(())
    }

    #[test]
    fn mismatched_recipe_wrong_length_and_plain_pcm_keep_only_the_played_span() -> Result<()> {
        let (_song, mut ctl) = blank()?;
        ctl.add_drum_track()?;
        let saved = ctl.save_copy()?;
        let mut doc = (*project::load(&saved)?.document).clone();
        let mut track = (*doc.tracks()[1]).clone();
        let old = track.clips()[0].media();
        let mut wrong = Rack::preset("empty").unwrap();
        for (bar, bars) in [(1, 1), (2, 2), (4, 1)] {
            let mut clip = Clip::new(ClipId::new(), old, Ticks(bar * BAR), Ticks(bars * BAR))?;
            if bar != 4 {
                if bars == 2 {
                    wrong.resize(4, 32).unwrap();
                }
                clip =
                    clip.with_passthrough(Passthrough::from_json(json!({(KEY):wrong}).to_string()));
            }
            track = track.with_clip(Arc::new(clip));
        }
        doc = doc.with_tracks(vec![Arc::new(track)]);
        let target = saved.with_file_name("mixed.rizz");
        let mixed = project::publish(&saved, &target, &doc, &Default::default())?;
        let mut opened = DocumentController::open(mixed, true)?;
        opened.set_tempo(118.)?;
        let reopened = DocumentController::open(opened.save_copy()?, true)?;
        let clips = reopened.project().tracks()[0].clips();
        assert_ne!(clips[0].media(), old);
        assert_eq!(clips[0].length(), Ticks(BAR));
        // Even the two-bar placement only played 96,000 source frames.
        assert!(
            clips[1..]
                .iter()
                .all(|c| c.media() == old && c.length() == Ticks(3776))
        );
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert!(
            !reopened
                .audio
                .plan
                .report()
                .warnings
                .iter()
                .any(|w| w.kind == rizz_engine::CompileIssueKind::SourceClamped)
        );
        Ok(())
    }

    #[test]
    fn insufficient_budget_for_second_reprint_rolls_back_the_whole_tempo_edit() -> Result<()> {
        let (song, mut ctl) = blank()?;
        let first = ctl.add_drum_track()?;
        ctl.append_drum_variation(first)?;
        let original = ctl.project().clone();
        let revision = ctl.document_revision();
        ctl.import_remaining = 2 * 97_627 * 8 + 44;
        assert!(ctl.set_tempo(118.).is_err());
        assert_eq!(ctl.document_revision(), revision);
        assert!(Arc::ptr_eq(ctl.project(), &original));
        assert_eq!(ctl.audio.map.tempo().get(), 120.);
        assert_eq!(ctl.import_remaining, 2 * 97_627 * 8 + 44);
        assert_eq!(wave_count(&song)?, 0);
        ctl.import_remaining = 16 << 20;
        ctl.set_tempo(118.)?;
        assert_eq!(ctl.import_remaining, (16 << 20) - 2 * 97_627 * 8);
        Ok(())
    }

    // The timed null driver accepts a bounded queue of plans. Fast machines
    // can finish a burst of edits before the next callback drains the queue.
    fn burst_step(ctl: &mut DocumentController, beat: ClipId, velocity: u8) -> Result<()> {
        use rizz_core::engine_api::SinkError;
        use std::time::{Duration, Instant};
        let start = Instant::now();
        loop {
            match ctl.set_drum_step(beat, 0, 0, velocity) {
                Err(err)
                    if matches!(err.downcast_ref::<SinkError>(), Some(SinkError::QueueFull))
                        && start.elapsed() < Duration::from_secs(2) =>
                {
                    std::thread::sleep(Duration::from_millis(5));
                }
                result => return result,
            }
        }
    }

    #[test]
    fn repeated_steps_reuse_two_prints_and_exact_undo_snapshots() -> Result<()> {
        let (song, mut ctl) = blank()?;
        let beat = ctl.add_drum_track()?;
        let original = ctl.project().clone();
        let first = original.tracks()[1].clips()[0].media();
        let saved = ctl.save_copy()?;
        ctl.set_drum_step(beat, 0, 0, 0)?;
        let second = ctl.project().tracks()[1].clips()[0].media();
        assert_ne!(first, second);
        let remaining = ctl.import_remaining;
        for n in 1..39 {
            let on = n % 2 == 1;
            burst_step(&mut ctl, beat, if on { 121 } else { 0 })?;
            assert!(ctl.project().media().len() <= 2);
            assert_eq!(
                ctl.project().tracks()[1].clips()[0].media(),
                if on { first } else { second }
            );
        }
        assert_eq!(ctl.import_remaining, remaining);
        let final_doc = ctl.project().clone();
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(wave_count(&song)?, 2);
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 0);
        assert_eq!(reopened.native_audio(second), ctl.native_audio(second));
        assert_eq!(
            DocumentController::open(saved, true)?.drum_rack(beat)?.pads[0].steps[0],
            121
        );
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().tracks()[1].clips()[0].media(), first);
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &final_doc));
        Ok(())
    }

    #[test]
    fn clipboard_pins_previous_print_for_paste_and_reopen() -> Result<()> {
        let (_song, mut ctl) = blank()?;
        let beat = ctl.add_drum_track()?;
        let copied = ctl.copy_clip(beat)?;
        ctl.set_drum_step(beat, 0, 0, 18)?;
        let pasted = ctl.paste_clip(&copied, ctl.project().tracks()[1].id(), BAR)?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 18);
        assert_eq!(reopened.drum_rack(pasted)?.pads[0].steps[0], 121);
        Ok(())
    }

    #[test]
    fn detached_snapshot_pins_pcm_and_does_not_replace_an_occupied_name() -> Result<()> {
        let (song, ctl) = blank()?;
        let pcm = [[0.25, -0.5]; 16];
        let native =
            Arc::new(DecodedBuffer::new(vec![vec![0.25; 16], vec![-0.5; 16]], 48_000).unwrap());
        let media = prints::reference(&ctl, &pcm, 48_000, MediaId::new())?;
        prints::register(&media, &native, &ctl.audio.cache);
        let snapshot = (**ctl.project()).clone().with_media(media.clone());
        let checkpoint = pending(&snapshot)?;
        let save = pending(&snapshot)?;
        let other = prints::reference(&ctl, &pcm, 44_100, MediaId::new())?;
        let other_native =
            Arc::new(DecodedBuffer::new(vec![vec![0.25; 16], vec![-0.5; 16]], 44_100).unwrap());
        prints::register(&other, &other_native, &ctl.audio.cache);
        let occupied = pending(&(**ctl.project()).clone().with_media(other.clone()))?;
        fs::write(other.path_absolute(), b"unrelated audio")?;
        drop((ctl, native, other_native));
        let worker = std::thread::spawn(move || checkpoint.publish());
        save.publish()?;
        worker.join().unwrap()?;
        assert_eq!(
            rizz_media::to_hex(&rizz_media::hash_file(std::path::Path::new(
                media.path_absolute()
            ))?),
            *media.content_hash()
        );
        assert!(occupied.publish().is_err());
        assert_eq!(fs::read(other.path_absolute())?, b"unrelated audio");
        assert_eq!(fs::read_dir(&song.0)?.count(), 2); // project and owned folder
        assert_eq!(wave_count(&song)?, 2);
        Ok(())
    }

    #[test]
    fn different_edits_retain_only_current_print_and_independent_variations() -> Result<()> {
        let (song, mut ctl) = blank()?;
        let beat = ctl.add_drum_track()?;
        for velocity in 1..=39 {
            burst_step(&mut ctl, beat, velocity)?;
            assert_eq!(ctl.project().media().len(), 1);
        }
        assert_eq!(wave_count(&song)?, 0, "editing does not publish WAVs");
        // Other instruments and imports also use admission. They must not
        // accidentally turn an intermediate beat into a permanent sibling.
        project::admission(ctl.project(), ctl.render_rate(), ctl.source())?;
        assert_eq!(wave_count(&song)?, 0);
        let first = ctl.append_drum_variation(beat)?;
        let budget = ctl.import_remaining;
        let second = ctl.append_drum_variation(beat)?;
        assert_eq!(ctl.import_remaining, budget);
        let pair = ctl.project().clone();
        let clips = pair.tracks()[1].clips();
        assert_eq!(clips[1].media(), clips[2].media());
        let shared = clips[1].media();
        ctl.set_drum_step(second, 0, 0, 97)?;
        assert_eq!(ctl.project().media().len(), 3);
        assert!(ctl.project().media().contains_key(&shared));
        assert_eq!(ctl.drum_rack(first)?.pads[0].steps[0], 39);
        let saved = ctl.save_copy()?;
        let files = wave_count(&song)?;
        assert_eq!(files, 3);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &pair));
        assert!(ctl.redo()?);
        let mut reopened = DocumentController::open(saved, true)?;
        assert_eq!(reopened.drum_rack(second)?.pads[0].steps[0], 97);
        assert_eq!(reopened.native_audio(shared), ctl.native_audio(shared));
        reopened.set_drum_step(second, 0, 0, 39)?;
        assert_eq!(reopened.project().tracks()[1].clips()[2].media(), shared);
        assert_eq!(wave_count(&song)?, files);
        Ok(())
    }

    #[test]
    fn blank_to_beat_and_variation_are_independent_history_entries() -> Result<()> {
        let (_song, mut ctl) = blank()?;
        let empty = ctl.project().clone();
        let beat = ctl.add_drum_track()?;
        let first = ctl.project().clone();
        assert_eq!(first.tracks().len(), 2);
        assert!(Arc::ptr_eq(&empty.tracks()[0], &first.tracks()[0]));
        let track = &first.tracks()[1];
        assert_eq!(track.name(), "Drum Rack");
        let clip = &track.clips()[0];
        assert_eq!(
            (clip.id(), clip.start(), clip.length()),
            (beat, Ticks(0), Ticks(3840))
        );
        assert_eq!(clip.name(), "Beat · Bar 1");
        let audio = ctl.native_audio(clip.media()).unwrap();
        assert!(audio.channel(0).iter().any(|v| v.abs() > 0.1));
        let variation = ctl.append_drum_variation(beat)?;
        let pair = ctl.project().clone();
        let clips = pair.tracks()[1].clips();
        assert!(Arc::ptr_eq(clip, &clips[0]));
        assert_ne!(beat, variation);
        assert_ne!(clip.media(), clips[1].media());
        assert_eq!(
            (clips[1].start(), clips[1].length()),
            (Ticks(3840), Ticks(3840))
        );
        assert_eq!(clips[1].name(), "Variation · Bar 2");
        assert_eq!(ctl.drum_rack(variation)?.seed, 1);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&first, ctl.project()));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&empty, ctl.project()));
        assert!(ctl.redo()?);
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&pair, ctl.project()));

        ctl.set_drum_step(variation, 0, 0, 33)?;
        assert_eq!(ctl.drum_rack(beat)?.pads[0].steps[0], 121);
        ctl.set_drum_step(beat, 0, 0, 99)?;
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 99);
        assert_eq!(reopened.drum_rack(variation)?.pads[0].steps[0], 33);
        reopened.set_drum_step(variation, 0, 0, 0)?;
        assert_eq!(reopened.drum_rack(beat)?.pads[0].steps[0], 99);
        Ok(())
    }

    #[test]
    fn variation_of_earlier_beat_starts_at_next_free_bar_and_respects_budget() -> Result<()> {
        let (song, mut ctl) = blank()?;
        let beat = ctl.add_drum_track()?;
        let second = ctl.append_drum_variation(beat)?;
        ctl.move_clip(second, 1)?;
        ctl.set_drum_step(beat, 0, 0, 56)?;
        let third = ctl.append_drum_variation(beat)?;
        let clip = &ctl.project().tracks()[1].clips()[2];
        assert_eq!((clip.id(), clip.start()), (third, Ticks(11520)));
        assert_eq!(clip.name(), "Variation · Bar 4");
        assert_eq!(ctl.drum_rack(third)?.pads[0].steps[0], 56);
        assert_eq!(ctl.drum_rack(second)?.pads[0].steps[0], 121);
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        let files = fs::read_dir(&song.0)?.count();
        ctl.import_remaining = 0;
        assert!(ctl.append_drum_variation(beat).is_err());
        assert!(ctl.add_drum_track().is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(fs::read_dir(&song.0)?.count(), files);
        assert!(ctl.redo()?);
        Ok(())
    }

    fn fixture(change: impl FnOnce(&mut Value)) -> Result<(Song, DocumentController)> {
        let dir = std::env::temp_dir().join(format!("rune-drums-{}", MediaId::new()));
        fs::create_dir(&dir)?;
        let song = Song(dir.clone());
        let path = dir.join("drums.rizz.json");
        let mut file: Value = serde_json::from_str(include_str!(
            "../../../../examples/afterglow/Afterglow.rizz.json"
        ))?;
        let project = &mut file["project"];
        project["media"] = json!([project["media"][0]]);
        project["tracks"] = json!([project["tracks"][0]]);
        let track = &mut project["tracks"][0];
        let clip = &mut track["clips"][0];
        clip["length_ticks"] = json!(3840);
        clip["future"] = json!({"preserve":[3,4]});
        clip[KEY] = json!(Rack::preset("empty").unwrap());
        change(track);
        fs::write(
            dir.join("break.wav"),
            include_bytes!("../../../../examples/afterglow/break.wav"),
        )?;
        fs::write(&path, serde_json::to_vec(&file)?)?;
        Ok((song, DocumentController::open(path, true)?))
    }

    #[test]
    fn imported_break_with_a_full_rack_recipe_is_still_fixed_audio() -> Result<()> {
        let (song, mut ctl) = fixture(|track| {
            let mut rack = Rack::preset("pulse").unwrap();
            rack.resize(4, 32).unwrap();
            let clip = &mut track["clips"][0];
            clip.as_object_mut().unwrap().remove("future");
            clip["length_ticks"] = json!(7680);
            clip[KEY] = json!(rack);
        })?;
        let before = ctl.project().clone();
        let original = fs::read(song.0.join("break.wav"))?;
        ctl.set_tempo(118.)?;
        for (clip, old) in ctl.project().tracks()[0]
            .clips()
            .iter()
            .zip(before.tracks()[0].clips())
        {
            assert_eq!(clip.length(), Ticks(7552));
            assert_eq!(clip.start(), old.start());
            assert_eq!(clip.passthrough(), old.passthrough());
        }
        assert_eq!(ctl.project().media(), before.media());
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
        assert_eq!(reopened.project().tracks(), ctl.project().tracks());
        assert_eq!(fs::read(song.0.join("break.wav"))?, original);
        assert_eq!(wave_count(&song)?, 1);
        Ok(())
    }

    #[test]
    fn fixed_audio_tempo_keeps_trim_fades_and_rendered_pcm_in_both_directions() -> Result<()> {
        let (song, mut ctl) = fixture(|track| {
            let clips = track["clips"].as_array_mut().unwrap();
            clips.truncate(1);
            let c = &mut clips[0];
            c.as_object_mut().unwrap().remove(KEY);
            c["source_offset_frames"] = json!(24000);
            c["length_ticks"] = json!(1920);
            c["fade_in_ticks"] = json!(120);
            c["fade_out_ticks"] = json!(240);
        })?;
        let before = ctl.project().clone();
        let original = fs::read(song.0.join("break.wav"))?;
        let saved = ctl.save_copy()?;
        let saved_bytes = fs::read(&saved)?;
        let reference = rizz_media::decode_file(&ctl.export_wav()?)?.buffer;
        assert_eq!(reference.frames(), 48_000);
        assert!(reference.channel(0)[46_000..].iter().any(|x| *x != 0.));
        for (bpm, ticks, head, tail) in [(60., 960, 60, 120), (180., 2880, 180, 360)] {
            ctl.set_tempo(bpm)?;
            let edited = ctl.project().clone();
            let c = &edited.tracks()[0].clips()[0];
            assert_eq!(
                (c.length(), c.fade_in(), c.fade_out()),
                (Ticks(ticks), Ticks(head), Ticks(tail))
            );
            assert_eq!(c.source_offset(), Samples(24_000));
            assert_eq!(c.passthrough(), before.tracks()[0].clips()[0].passthrough());
            assert_eq!(edited.media(), before.media());
            assert!(ctl.undo()?);
            assert!(Arc::ptr_eq(ctl.project(), &before));
            assert!(ctl.redo()?);
            assert!(Arc::ptr_eq(ctl.project(), &edited));
            let reopened = DocumentController::open(ctl.save_copy()?, true)?;
            assert!(reopened.warnings().is_empty(), "{:?}", reopened.warnings());
            let rendered = rizz_media::decode_file(&reopened.export_wav()?)?.buffer;
            assert_eq!(rendered.channel(0), reference.channel(0));
            assert_eq!(rendered.channel(1), reference.channel(1));
            assert!(ctl.undo()?);
        }
        assert_eq!(fs::read(saved)?, saved_bytes);
        assert_eq!(fs::read(song.0.join("break.wav"))?, original);
        Ok(())
    }

    #[test]
    fn fixed_audio_tempo_refuses_fractional_tick_loss_without_an_edit() -> Result<()> {
        let (song, mut ctl) = fixture(|track| {
            let c = &mut track["clips"][0];
            c.as_object_mut().unwrap().remove(KEY);
            c["length_ticks"] = json!(961); // 24,025 frames: neither 480.5 nor 1441.5 ticks fits.
        })?;
        let before = ctl.project().clone();
        let original = fs::read(song.0.join("break.wav"))?;
        let revision = ctl.document_revision();
        for bpm in [60., 180.] {
            let reason = ctl.set_tempo(bpm).unwrap_err().to_string();
            assert!(
                reason.contains("Fixed audio") && reason.contains("trim"),
                "{reason}"
            );
            assert!(Arc::ptr_eq(ctl.project(), &before));
            assert_eq!(ctl.audio.map.tempo(), before.tempo());
            assert_eq!(ctl.document_revision(), revision);
            assert!(!ctl.undo_stack().can_undo());
        }
        assert_eq!(fs::read(song.0.join("break.wav"))?, original);
        assert_eq!(wave_count(&song)?, 1);
        Ok(())
    }

    #[test]
    fn fixed_audio_tempo_checks_absolute_endpoints_at_nonzero_start() -> Result<()> {
        let (_song, mut ctl) = fixture(|track| {
            let c = &mut track["clips"][0];
            c.as_object_mut().unwrap().remove(KEY);
            c["start_ticks"] = json!(2);
            c["length_ticks"] = json!(1);
            c["source_offset_frames"] = json!(191975);
        })?;
        // One tick alone rounds to 25 frames at all three tempi. But [2,3)
        // covers [50,76) at 119 BPM and [50,74) at 121 BPM, vs [50,75).
        let before = ctl.project().clone();
        for (bpm, why) in [(119., "past the source"), (121., "shortened")] {
            let reason = ctl.set_tempo(bpm).unwrap_err().to_string();
            assert!(reason.contains(why), "{reason}");
            assert!(Arc::ptr_eq(ctl.project(), &before));
        }
        Ok(())
    }

    #[test]
    fn step_print_is_audible_isolated_undoable_and_persistent() -> Result<()> {
        let (_song, mut ctl) = fixture(|_| {})?;
        let before = ctl.project().clone();
        let original = before.tracks()[0].clips()[0].clone();
        let id = original.id();
        ctl.set_drum_step(id, 0, 0, 117)?;
        let edited = ctl.project().clone();
        let clips = edited.tracks()[0].clips();
        assert_ne!(clips[0].media(), original.media());
        assert!(Arc::ptr_eq(&clips[1], &before.tracks()[0].clips()[1]));
        let audio = ctl.native_audio(clips[0].media()).unwrap();
        assert_eq!(audio.frames(), 96000);
        assert!(audio.channel(0).iter().any(|v| v.abs() > 0.1));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        ctl.set_drum_step(id, 0, 0, 0)?;
        assert!(ctl.redo()?);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.drum_rack(id)?.pads[0].steps[0], 117);
        let data: Value = serde_json::from_str(
            reopened.project().tracks()[0].clips()[0]
                .passthrough()
                .as_json()
                .unwrap(),
        )?;
        assert_eq!(data["future"], json!({"preserve":[3,4]}));
        ctl.set_drum_step(id, 0, 0, 0)?;
        let silent = ctl
            .native_audio(ctl.project().tracks()[0].clips()[0].media())
            .unwrap();
        assert!(silent.channel(0).iter().all(|v| *v == 0.));
        Ok(())
    }

    #[test]
    fn swing_and_pad_mix_reprint_legacy_audio_and_undo_atomically() -> Result<()> {
        let (_song, mut ctl) = fixture(|track| {
            let rack = &mut track["clips"][0][KEY];
            rack["pads"][0]["steps"][1] = json!(127);
            rack["pads"][1]["gain_db"] = json!(-1.23456789);
            rack["pads"][1]["mute"] = json!(false);
        })?;
        let id = ctl.project().tracks()[0].clips()[0].id();
        ctl.set_drum_swing(id, 50)?;
        let swung = ctl.project().clone();
        assert_eq!(ctl.drum_rack(id)?.version, 1);
        let audio = ctl
            .native_audio(swung.tracks()[0].clips()[0].media())
            .unwrap();
        // 120 bpm / 48 kHz: one sixteenth plus half a step is 9000 frames.
        assert!(audio.channel(0)[..9000].iter().all(|&x| x == 0.));
        assert!(audio.channel(0)[9000..9600].iter().any(|x| x.abs() > 0.1));
        ctl.edit_drum_pad(id, 0, |p| {
            p.sound = "snare".into();
            p.pan = 100;
            p.gain_db = -3.;
            p.pitch = -2;
            p.solo = true;
        })?;
        let clip = &ctl.project().tracks()[0].clips()[0];
        let audio = ctl.native_audio(clip.media()).unwrap();
        assert!(audio.channel(0).iter().all(|&x| x == 0.));
        assert!(audio.channel(1).iter().any(|x| x.abs() > 0.1));
        assert!(audio.channel(1)[..9000].iter().all(|&x| x == 0.));
        assert!(audio.channel(1)[9000..9600].iter().any(|x| x.abs() > 0.1));
        let data: Value = serde_json::from_str(clip.passthrough().as_json().unwrap())?;
        assert_eq!(data[KEY]["pads"][1]["gain_db"], json!(-1.23456789));
        assert_eq!(data[KEY]["pads"][1]["mute"], json!(false));
        let edited = ctl.drum_rack(id)?;
        assert_eq!((edited.version, edited.length), (2, 16));
        assert_eq!(edited.pads[0].steps[1], 127);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &swung));
        ctl.set_drum_swing(id, 50)?;
        assert!(ctl.redo()?);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(reopened.drum_rack(id)?, edited);
        let reopened_clip = &reopened.project().tracks()[0].clips()[0];
        let reopened_audio = reopened.native_audio(reopened_clip.media()).unwrap();
        assert_eq!(reopened_audio.channel(0), audio.channel(0));
        assert_eq!(reopened_audio.channel(1), audio.channel(1));
        assert!(reopened_audio.channel(1)[..9000].iter().all(|&x| x == 0.));
        assert!(
            reopened_audio.channel(1)[9000..9600]
                .iter()
                .any(|x| x.abs() > 0.1)
        );
        Ok(())
    }

    #[test]
    fn preset_repeats_across_source_and_clear_keeps_kit_and_groove() -> Result<()> {
        let (_song, mut ctl) = fixture(|track| {
            let mut rack = Rack::preset("empty").unwrap();
            rack.resize(8, 32).unwrap();
            rack.pads[7].solo = true;
            track["clips"][0][KEY] = json!(rack);
            track["clips"][0]["length_ticks"] = json!(7680);
        })?;
        let id = ctl.project().tracks()[0].clips()[0].id();
        ctl.set_drum_preset(id, "house")?;
        let rack = ctl.drum_rack(id)?;
        assert_eq!((rack.pads.len(), rack.steps(), rack.swing), (8, 32, 8));
        assert_eq!(rack.pads[0].page(1)[0], 125);
        assert!(!rack.pads[7].solo);
        ctl.set_drum_groove(id, Groove::Pocket)?;
        ctl.fill_drum_pad(id, 7)?;
        let filled = ctl.drum_rack(id)?;
        assert_eq!(filled.pads[7].expression[1].ratchets[15], 3);
        ctl.clear_drum_steps(id)?;
        let cleared = ctl.drum_rack(id)?;
        assert_eq!(cleared.groove, Groove::Pocket);
        assert_eq!(cleared.pads[1].sound, "clap");
        assert_eq!(cleared.pads[7].expression[1].ratchets[15], 1);
        assert!(
            cleared
                .pads
                .iter()
                .all(|p| p.steps == [0; 16] && p.extra == [[0; 16]; 3])
        );
        assert!(ctl.undo()?);
        assert_eq!(ctl.drum_rack(id)?, filled);
        Ok(())
    }

    #[test]
    fn invalid_and_noop_controls_leave_files_budget_and_history_untouched() -> Result<()> {
        let (song, mut ctl) = fixture(|_| {})?;
        let id = ctl.project().tracks()[0].clips()[0].id();
        let budget = ctl.import_remaining;
        assert!(ctl.set_drum_swing(id, 61).is_err());
        assert!(ctl.set_drum_preset(id, "unknown").is_err());
        assert!(ctl.edit_drum_pad(id, 4, |_| {}).is_err());
        assert!(ctl.edit_drum_pad(id, 0, |p| p.pan = 101).is_err());
        assert!(ctl.edit_drum_pad(id, 0, |p| p.gain_db = f32::NAN).is_err());
        assert!(
            ctl.edit_drum_pad(id, 0, |p| p.sound = "slice:1".into())
                .is_err()
        );
        ctl.edit_drum_pad(id, 0, |p| p.mute = false)?;
        ctl.clear_drum_steps(id)?;
        assert_eq!(ctl.import_remaining, budget);
        assert!(!ctl.undo_stack().can_undo());
        assert_eq!(fs::read_dir(&song.0)?.count(), 2);
        Ok(())
    }

    #[test]
    fn variation_respects_pair_markers_on_other_clips() -> Result<()> {
        let (song, mut ctl) = fixture(|_| {})?;
        let clips = ctl.project().tracks()[0].clips();
        let (id, other) = (clips[0].id(), clips[1].id());
        ctl.extensions
            .clips
            .entry(other)
            .or_default()
            .insert("org.rizzdaw.crossfade.v1".into(), json!(id.to_string()));
        assert!(ctl.drum_rack(id).is_ok());
        assert!(ctl.append_drum_variation(id).is_err());
        assert!(!ctl.undo_stack().can_undo());
        assert_eq!(fs::read_dir(&song.0)?.count(), 2);
        Ok(())
    }

    #[test]
    fn rejects_locked_frozen_and_unsupported_recipes_before_printing() -> Result<()> {
        for case in 0..7 {
            let (song, mut ctl) = fixture(|track| match case {
                0 => track["locked"] = json!(true),
                1 => track["clips"][0]["org.rizzdaw.locked"] = json!(true),
                2 => track["clips"][1]["org.rizzdaw.freeze"] = json!({}),
                3 => track["clips"][0]["org.rizzdaw.link"] = json!({}),
                4 => track["clips"][0]["org.rizzdaw.pattern"] = json!({}),
                5 => track["clips"][0][KEY]["pads"][0]["sound"] = json!("slice:1"),
                _ => track["clips"][0][KEY]["future"] = json!(true),
            })?;
            let id = ctl.project().tracks()[0].clips()[0].id();
            assert!(ctl.append_drum_variation(id).is_err());
            assert!(ctl.set_drum_step(id, 0, 0, 127).is_err());
            assert!(ctl.set_drum_preset(id, "house").is_err());
            assert!(ctl.edit_drum_pad(id, 1, |pad| pad.solo = true).is_err());
            assert!(!ctl.undo_stack().can_undo());
            assert_eq!(fs::read_dir(&song.0)?.count(), 2);
        }
        Ok(())
    }

    #[test]
    fn extended_pages_and_repeating_lanes_keep_expression() -> Result<()> {
        let (_song, mut ctl) = fixture(|track| {
            let mut rack = Rack::preset("empty").unwrap();
            rack.resize(8, 32).unwrap();
            rack.pads[6].cycle = 20;
            rack.pads[6].expression[1].ratchets[2] = 3;
            track["clips"][0][KEY] = json!(rack);
            track["clips"][0]["length_ticks"] = json!(7680);
        })?;
        let id = ctl.project().tracks()[0].clips()[0].id();
        assert!(ctl.set_drum_step(id, 6, 32, 127).is_err());
        assert!(ctl.set_drum_step(id, 6, 18, 128).is_err());
        ctl.set_drum_step(id, 6, 18, 72)?;
        ctl.set_drum_step(id, 6, 21, 35)?;
        let rack = ctl.drum_rack(id)?;
        assert_eq!(rack.pads[6].extra[0][2], 72);
        assert_eq!(rack.pads[6].steps[1], 35);
        assert_eq!(rack.pads[6].expression[1].ratchets[2], 3);
        Ok(())
    }
}
