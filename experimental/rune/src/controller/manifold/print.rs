//! Worker-side dry backing for the normal Studio mixer. No callback, file
//! discovery, or code loading. A dropped result owns only its private stage.
use super::{
    DocumentController, Instrument, Source, Values, inspect,
    score::{Edge, Schedule},
};
use crate::controller::generated::{Destination, Pending};
use anyhow::{Context, Result, ensure};
use rizz_core::{
    Clip, ClipId, ConstantTempoMap, DeviceId, Document, MediaId, MediaRef, Ticks, TimeMap, TrackId,
};
use rizz_engine::{automation, mix::v2};
use rizz_media::{ImportOptions, MediaCache, import::VerifiedSnapshot};
use rizz_persist::paths::{MediaLocation, resolve_verified_media};
use serde::{Deserialize, Serialize};
use std::{io::BufWriter, path::PathBuf, sync::Arc};

pub const BLOCK: usize = 256;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Backing {
    clip: ClipId,
    media: MediaId,
    end_tick: i64,
    rate: u32,
    tempo_bits: u64,
    digest: rizz_core::document::Blake3Hex,
}

impl Backing {
    fn clip(&self) -> Result<Clip> {
        Ok(
            Clip::new(self.clip, self.media, Ticks(0), Ticks(self.end_tick))?
                .with_name("Plucked String · dry"),
        )
    }
}

/// A worker gets a snapshot, never a borrow of the controller or an audio handle.
pub struct Request {
    original: Arc<Document>,
    revision: u64,
    source: PathBuf,
    cache: Arc<MediaCache>,
    state: Instrument,
    rate: u32,
    end_tick: i64,
    frames: u32,
}

pub struct Prepared {
    request: Request,
    pending: Pending,
    next: Arc<Document>,
    clip: ClipId,
}

/// Recheck the exact generated media and timing before treating a reopened
/// source as current. Never infer ownership from a filename or track name.
impl Instrument {
    pub fn backing_current(&self, doc: &Document, rate: u32) -> bool {
        let Some(b) = self.backing.as_ref() else {
            return false;
        };
        let Some(media) = doc.media().get(&b.media) else {
            return false;
        };
        let Some(track) = doc.track(self.owner) else {
            return false;
        };
        let Ok(map) = ConstantTempoMap::new(doc.tempo(), rate) else {
            return false;
        };
        let Ok(expected) = b.clip() else { return false };
        b.rate == rate
            && b.tempo_bits == doc.tempo().get().to_bits()
            && media.content_hash() == &b.digest
            && media.native_rate() == rate
            && media.channels() == 2
            && u64::try_from(map.ticks_to_samples(Ticks(b.end_tick)).get()).ok()
                == Some(media.length_frames())
            && matches!(track.clips(), [only] if only.as_ref() == &expected)
    }

    /// True when the printed dry clip is still intact (or only retimed by a
    /// tempo/device-rate change) so `restore_manifold_part` can safely remove it.
    pub fn backing_restorable(&self, doc: &Document) -> bool {
        let Some(b) = self.backing.as_ref() else {
            return false;
        };
        let Some(media) = doc.media().get(&b.media) else {
            return false;
        };
        if media.content_hash() != &b.digest || media.native_rate() != b.rate {
            return false;
        }
        let Some(track) = doc.track(self.owner) else {
            return false;
        };
        let [only] = track.clips() else {
            return false;
        };
        let Ok(mut expected) = b.clip() else {
            return false;
        };
        if b.tempo_bits != doc.tempo().get().to_bits() {
            let Ok(map) = ConstantTempoMap::new(doc.tempo(), b.rate) else {
                return false;
            };
            let Ok(frames) = u64::try_from(map.ticks_to_samples(only.length()).get()) else {
                return false;
            };
            if media.length_frames() != frames {
                return false;
            }
            let Ok(retimed) = expected.with_length(only.length()) else {
                return false;
            };
            expected = retimed;
        }
        only.as_ref() == &expected
    }
}

/// Absolute edge frames. The renderer subtracts `start` for local offsets.
/// Apply controls before note events at each frame. Both channels must be written.
pub struct Block<'a> {
    pub start: i64,
    pub edges: &'a [Edge],
    pub controls: &'a [Values],
    pub left: &'a mut [f32],
    pub right: &'a mut [f32],
}

impl Request {
    pub(super) fn attack(&self) -> super::Attack {
        self.state.attack()
    }
    pub fn rate(&self) -> u32 {
        self.rate
    }
    pub fn base(&self) -> Values {
        self.state.base()
    }

    /// Off-thread. The caller prepares one native adapter per request. A
    /// renderer error, including explicit cancellation, discards the stage.
    pub fn render(mut self, mut process: impl FnMut(Block<'_>) -> Result<()>) -> Result<Prepared> {
        let map = ConstantTempoMap::new(self.original.tempo(), self.rate)?;
        let schedule = Schedule::prepare(self.state.notes(), &map)?;
        let mut lanes = self.state.lanes().clone();
        // Same interpolation as the engine, with converted points in sample time.
        for lane in [&mut lanes.decay, &mut lanes.brightness] {
            for p in lane.iter_mut() {
                p.tick = map.ticks_to_samples(Ticks(p.tick)).get();
                ensure!((0..i64::MAX).contains(&p.tick), "Automation time overflow");
            }
            ensure!(
                lane.windows(2).all(|pair| pair[0].tick < pair[1].tick),
                "Automation points collapse at render rate"
            );
        }
        let media = MediaId::new();
        let dest = Destination::new(
            &self.source,
            self.original.meta().id,
            &format!("String {media}.wav"),
        )?;
        let name = dest.relative();
        let target = dest.absolute()?.to_owned();
        let (pending, file) = dest.stage(media, self.cache.clone())?;
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: self.rate,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut wav = hound::WavWriter::new(BufWriter::new(&file), spec)?;
        let mut controls = [self.base(); BLOCK];
        let (mut left, mut right) = ([0f32; BLOCK], [0f32; BLOCK]);
        for pos in (0..self.frames as usize).step_by(BLOCK) {
            let n = BLOCK.min(self.frames as usize - pos);
            let start = pos as i64;
            for (i, values) in controls[..n].iter_mut().enumerate() {
                let at = start + i as i64;
                if let Some(v) = automation::evaluate(&lanes.decay, at) {
                    values.decay = v as f32;
                }
                if let Some(v) = automation::evaluate(&lanes.brightness, at) {
                    values.brightness = v as f32;
                }
            }
            left[..n].fill(f32::NAN);
            right[..n].fill(f32::NAN);
            process(Block {
                start,
                edges: schedule.window(start, n as u32),
                controls: &controls[..n],
                left: &mut left[..n],
                right: &mut right[..n],
            })?;
            for i in 0..n {
                ensure!(
                    left[i].is_finite() && right[i].is_finite(),
                    "Unwritten or non-finite dry sample"
                );
                wav.write_sample(left[i])?;
                wav.write_sample(right[i])?;
            }
        }
        wav.finalize()?;
        file.sync_all()?;
        drop(file);
        let backing = Backing {
            clip: ClipId::new(),
            media,
            end_tick: self.end_tick,
            rate: self.rate,
            tempo_bits: self.original.tempo().get().to_bits(),
            digest: rizz_media::to_hex(&rizz_media::hash_file(pending.path())?),
        };
        let reference = MediaRef::new(
            media,
            target,
            backing.digest.clone(),
            2,
            self.rate,
            u64::from(self.frames),
        )?
        .with_path_relative(Some(name));
        let clip = backing.clip()?;
        let id = clip.id();
        self.state.backing = Some(backing);
        let mut tracks = self.original.tracks().to_vec();
        let track = tracks
            .iter_mut()
            .find(|t| t.id() == self.state.owner)
            .context("Missing native source")?;
        *track = Arc::new(self.state.store(track)?.with_clip(Arc::new(clip)));
        let next = self
            .original
            .as_ref()
            .clone()
            .with_tracks(tracks)
            .with_media(Arc::new(reference.clone()));
        let limit = pending.admission(&next, self.rate, &self.source)?;
        for item in self.original.media().values() {
            ensure!(
                !matches!(
                    resolve_verified_media(item, Some(&self.source))?,
                    MediaLocation::Missing
                ),
                "Missing original media"
            );
        }
        VerifiedSnapshot::capture(
            pending.path(),
            &reference,
            limit.min(u64::from(self.frames) * 8 + 128),
        )?
        .import(ImportOptions {
            media_id: Some(media),
            engine_rate: Some(self.rate),
            cache: Some(self.cache.clone()),
            ..Default::default()
        })?;
        Ok(Prepared {
            request: self,
            pending,
            next: Arc::new(next),
            clip: id,
        })
    }
}

impl DocumentController {
    /// Check the active snapshot on the control thread before playback or
    /// export. Empty instruments can still be auditioned in a new project.
    /// A normal arrangement move need not invalidate the underlying dry WAV.
    pub(in crate::controller) fn check_manifold_sources(&self) -> Result<()> {
        let doc = self.project();
        for track in doc.tracks() {
            if track.passthrough().is_empty() || !super::fields(track)?.contains_key(super::KEY) {
                continue;
            }
            let Source::Native(part) = inspect(doc, track.id(), true)? else {
                anyhow::bail!(
                    "{} · Manifold source unavailable or incompatible",
                    track.name()
                );
            };
            let Some(backing) = &part.backing else {
                ensure!(
                    part.notes().is_empty(),
                    "{} · Print to track in Notes first",
                    track.name()
                );
                continue;
            };
            let rate = self.render_rate();
            ensure!(
                backing.rate == rate && backing.tempo_bits == doc.tempo().get().to_bits(),
                "{} · Tempo or device rate changed. Restore notes and print again",
                track.name()
            );
            let map = ConstantTempoMap::new(doc.tempo(), rate)?;
            let frames = u64::try_from(map.ticks_to_samples(Ticks(backing.end_tick)).get())?;
            ensure!(
                track
                    .clips()
                    .iter()
                    .any(|clip| clip.media() == backing.media)
                    && doc
                        .media()
                        .get(&backing.media)
                        .is_some_and(|m| m.content_hash() == &backing.digest
                            && m.native_rate() == rate
                            && m.channels() == 2
                            && m.length_frames() == frames)
                    && self.audio.cache.get(backing.media, rate).is_some(),
                "{} · Missing or replaced Manifold print. Check the source media",
                track.name()
            );
        }
        Ok(())
    }

    /// Read-only eligibility for Strings controls. The actual submission also
    /// checks audio readiness and repeats these checks against the live part.
    pub fn check_manifold_print(
        &self,
        owner: TrackId,
        instance: DeviceId,
        end_tick: i64,
    ) -> Result<()> {
        self.string_print_plan(owner, instance, end_tick).map(drop)
    }

    fn string_print_plan(
        &self,
        owner: TrackId,
        instance: DeviceId,
        end_tick: i64,
    ) -> Result<(Instrument, u32)> {
        let doc = self.project();
        let Source::Native(state) = inspect(doc, owner, true)? else {
            anyhow::bail!("Missing native instrument")
        };
        ensure!(
            state.instance() == instance && !state.notes().is_empty(),
            "Choose an editable part with notes"
        );
        ensure!(
            state
                .notes()
                .iter()
                .all(|n| n.start + n.duration < end_tick),
            "Include the final release and tail"
        );
        let track = doc.track(owner).context("Track missing")?;
        ensure!(
            track.clips().is_empty() && state.backing.is_none(),
            "Restore the editable source before printing"
        );
        ensure!(
            v2::Patch::read(track).map_err(anyhow::Error::msg)?.role == v2::Role::Track,
            "Choose a source track"
        );
        ensure!(
            self.extensions().newer_schema.is_none()
                && !self.history.in_gesture()
                && !self.track_locked(owner)?,
            "Finish edits and unlock the source"
        );
        rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
        let rate = self.render_rate();
        let map = ConstantTempoMap::new(doc.tempo(), rate)?;
        let frames = u32::try_from(map.ticks_to_samples(Ticks(end_tick)).get())?;
        ensure!(
            (1..=24_000_000).contains(&frames)
                && u64::from(frames) * 16 + 128 <= self.import_remaining,
            "Insufficient dry print workspace"
        );
        Ok((state, frames))
    }

    /// `end_tick` is the explicit render range including the release tail.
    pub fn prepare_manifold_print(
        &mut self,
        owner: TrackId,
        instance: DeviceId,
        end_tick: i64,
    ) -> Result<Request> {
        self.audio.ensure_ready()?;
        let (state, frames) = self.string_print_plan(owner, instance, end_tick)?;
        Ok(Request {
            original: self.project().clone(),
            revision: self.document_revision(),
            source: self.source.clone(),
            cache: self.audio.cache.clone(),
            state,
            rate: self.render_rate(),
            end_tick,
            frames,
        })
    }

    pub fn commit_manifold_print(&mut self, job: Prepared) -> Result<ClipId> {
        let Prepared {
            request,
            pending,
            next,
            clip,
        } = job;
        ensure!(
            self.document_revision() == request.revision
                && Arc::ptr_eq(self.project(), &request.original)
                && self.source() == request.source.as_path()
                && self.render_rate() == request.rate
                && Arc::ptr_eq(&self.audio.cache, &request.cache)
                && !self.history.in_gesture()
                && !self.track_locked(request.state.owner)?,
            "Stale Manifold render"
        );
        let cost = u64::from(request.frames) * 8;
        ensure!(
            cost * 2 + 128 <= self.import_remaining,
            "Print budget changed"
        );
        let backing = request
            .state
            .backing
            .as_ref()
            .context("Missing String backing")?;
        let media = next
            .media()
            .get(&backing.media)
            .context("Missing String media")?;
        pending.publish(media, || self.audio.rebuild(&next))?;
        self.import_remaining -= cost;
        self.history.push("Print Manifold instrument", next);
        Ok(clip)
    }

    /// Undoable restoration after reopen. A moved, trimmed, processed or
    /// otherwise edited clip is never silently removed. Media remains for undo.
    pub fn restore_manifold_part(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
    ) -> Result<()> {
        ensure!(
            Arc::ptr_eq(snapshot, self.project()) && !self.track_locked(owner)?,
            "Stale or locked source"
        );
        let Source::Native(mut state) = inspect(snapshot, owner, true)? else {
            anyhow::bail!("Unsupported instrument")
        };
        ensure!(state.instance() == instance, "Instrument changed");
        let backing = state.backing.take().context("No backing to restore")?;
        ensure!(
            snapshot
                .media()
                .get(&backing.media)
                .is_some_and(
                    |m| m.content_hash() == &backing.digest && m.native_rate() == backing.rate
                ),
            "Backing media changed · keep original"
        );
        let mut tracks = snapshot.tracks().to_vec();
        let track = tracks
            .iter_mut()
            .find(|t| t.id() == owner)
            .context("Missing track")?;
        rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
        let mut expected = backing.clip()?;
        // Studio retimes fixed audio on a tempo change. Only accept the new
        // tick length if it exactly represents the same complete dry WAV.
        if backing.tempo_bits != snapshot.tempo().get().to_bits()
            && let [only] = track.clips()
        {
            let map = ConstantTempoMap::new(snapshot.tempo(), backing.rate)?;
            let frames = u64::try_from(map.ticks_to_samples(only.length()).get())?;
            ensure!(
                snapshot
                    .media()
                    .get(&backing.media)
                    .is_some_and(|m| m.length_frames() == frames),
                "Backing was trimmed · keep the edited clip"
            );
            expected = expected.with_length(only.length())?;
        }
        ensure!(
            track.clips().len() == 1
                && track.clips()[0].as_ref() == &expected
                && self
                    .extensions()
                    .clips
                    .get(&backing.clip)
                    .is_none_or(|m| m.is_empty()),
            "Backing changed · preserve the edited clip"
        );
        *track = Arc::new(state.store(track)?.with_clips(Vec::new()));
        self.manifold_admit(
            snapshot,
            snapshot.as_ref().clone().with_tracks(tracks),
            owner,
            "Restore Manifold notes",
        )
    }
}

#[cfg(test)]
#[path = "print/parity.rs"]
mod parity;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controller::manifold::score::Note;
    use std::fs;

    #[test]
    fn competing_string_jobs_preserve_an_occupied_destination_and_publish_only_the_winner()
    -> Result<()> {
        let root = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
        let path = DocumentController::create(&root.path().join("Strings.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let before = ctl.project().clone();
        let owner = ctl.add_manifold_track(&before)?;
        let snapshot = ctl.project().clone();
        let Source::Native(part) = inspect(&snapshot, owner, true)? else {
            anyhow::bail!("Missing native part")
        };
        ctl.replace_manifold_notes(
            &snapshot,
            owner,
            part.instance(),
            vec![Note {
                occurrence: 1,
                channel: 0,
                key: 60,
                velocity: 110,
                start: 0,
                duration: 480,
            }],
        )?;
        let before = ctl.project().clone();
        let prepare = |ctl: &mut DocumentController| {
            ctl.prepare_manifold_print(owner, part.instance(), 960)?
                .render(|block| {
                    block.left.fill(0.25);
                    block.right.fill(-0.25);
                    Ok(())
                })
        };
        let occupied = prepare(&mut ctl)?;
        let target = PathBuf::from(
            occupied
                .next
                .media()
                .values()
                .next()
                .unwrap()
                .path_absolute(),
        );
        fs::write(&target, b"user audio")?;
        assert!(ctl.commit_manifold_print(occupied).is_err());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        let winner = prepare(&mut ctl)?;
        let stale = prepare(&mut ctl)?;
        ctl.commit_manifold_print(winner)?;
        assert!(ctl.commit_manifold_print(stale).is_err());
        let folder = target.parent().unwrap();
        assert_eq!(folder.parent(), ctl.source().parent());
        assert_eq!(fs::read(&target)?, b"user audio");
        assert_eq!(
            fs::read_dir(folder)?.count(),
            3,
            "marker, occupant and committed print only"
        );
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let media = reopened.project().media().values().next().unwrap();
        assert_eq!(
            folder.join(
                std::path::Path::new(media.path_absolute())
                    .file_name()
                    .unwrap()
            ),
            ctl.source()
                .parent()
                .unwrap()
                .join(media.path_relative().unwrap())
        );
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(std::path::Path::new(media.path_absolute()).is_file());
        Ok(())
    }
}
