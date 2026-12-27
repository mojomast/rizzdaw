//! One draft per editor binding. Keep it on the document thread, send only
//! the job to a worker, and admit its completion against the live selection.
use super::{
    ClipId, DocumentController, FIRST_KEY, MidiNote, PADS, Ranges, SliceBank, check_native,
    check_references, project_native_ranges,
};
use anyhow::{Context, Result, ensure};
use rizz_core::{Document, MediaId, Ticks, TimeMap, document::Blake3Hex};
use rizz_media::DecodedBuffer;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Weak};
use uuid::Uuid;

/// Source coordinates are absolute, end-exclusive native frames. Paths are
/// deliberately absent: relinking must still satisfy the expected digest.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BankSource {
    pub clip: ClipId,
    pub media: MediaId,
    pub digest: Blake3Hex,
    pub native_rate: u32,
    pub channels: u16,
    pub frames: u64,
    pub region: Range<usize>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NativeSlice {
    pub id: Uuid,
    pub range: Range<usize>,
    pub choke: u8,
}

pub struct BankDraft {
    source: BankSource,
    ticks: Option<Range<i64>>,
    slots: [Option<NativeSlice>; PADS],
    cuts: u64,
    pending: Option<Uuid>,
}

/// A worker result is deliberately unplayable until admitted. Even a failed
/// job carries its identity so a late failure cannot replace a newer result.
pub struct BankCompletion {
    request: Uuid,
    cuts: u64,
    document: Weak<Document>,
    project_path: PathBuf,
    revision: u64,
    resident: Weak<DecodedBuffer>,
    rate: u32,
    result: Result<SliceBank>,
}

impl BankSource {
    fn capture(ctl: &DocumentController, id: ClipId, ticks: Option<Range<i64>>) -> Result<Self> {
        let (audio, region) = ctl.sampler_selection(id, ticks)?;
        let clip = ctl.gain_target(id)?;
        let media = ctl
            .project()
            .media()
            .get(&clip.media())
            .context("Missing media")?;
        ensure!(
            media.id() == clip.media()
                && audio.sample_rate() == media.native_rate()
                && audio.num_channels() == usize::from(media.channels())
                && (1..=2).contains(&media.channels())
                && u64::try_from(audio.frames())? == media.length_frames(),
            "Sampler source format changed · relink the audio first"
        );
        Ok(Self {
            clip: id,
            media: clip.media(),
            digest: media.content_hash().clone(),
            native_rate: media.native_rate(),
            channels: media.channels(),
            frames: media.length_frames(),
            region,
        })
    }
}

impl DocumentController {
    /// Start an empty draft. Supply absolute native cuts with `recut`.
    pub fn sampler_bank_draft(&self, id: ClipId, ticks: Option<Range<i64>>) -> Result<BankDraft> {
        Ok(BankDraft {
            source: BankSource::capture(self, id, ticks.clone())?,
            ticks,
            slots: std::array::from_fn(|_| None),
            cuts: 0,
            pending: None,
        })
    }

    /// Compatibility worker for dense, selection-relative native cuts.
    /// The caller remains responsible for the original installation checks.
    pub fn sampler_native_bank_job(
        &self,
        id: ClipId,
        ticks: Option<Range<i64>>,
        ranges: [Range<usize>; PADS],
        choke: [u8; PADS],
    ) -> Result<impl FnOnce() -> Result<SliceBank> + Send + 'static + use<>> {
        let mut draft = self.sampler_bank_draft(id, ticks)?;
        let region = &draft.source.region;
        ensure!(
            ranges
                .iter()
                .all(|r| !r.is_empty() && r.end <= region.len()),
            "Choose slices inside the native selection"
        );
        let absolute = ranges.map(|r| Some(region.start + r.start..region.start + r.end));
        draft.recut(absolute, choke, &[])?;
        let job = draft.prepare(self)?;
        Ok(move || job().result)
    }
}

impl BankDraft {
    pub fn source(&self) -> &BankSource {
        &self.source
    }

    pub fn cut_revision(&self) -> u64 {
        self.cuts
    }

    pub fn slices(&self) -> impl Iterator<Item = (u8, &NativeSlice)> {
        self.slots
            .iter()
            .enumerate()
            .filter_map(|(i, s)| Some((FIRST_KEY + i as u8, s.as_ref()?)))
    }

    /// Supply every bound note. Moving an edge keeps the ID; deleting and
    /// later filling a hole creates a new slice at the same permanent key.
    pub fn recut(
        &mut self,
        ranges: Ranges,
        choke: [u8; PADS],
        references: &[MidiNote],
    ) -> Result<()> {
        check_references(&ranges, references)?;
        check_native(&self.source.region, &ranges)?;
        let cuts = self.cuts.checked_add(1).context("Too many cut revisions")?;
        self.slots = std::array::from_fn(|i| {
            Some(NativeSlice {
                range: ranges[i].clone()?,
                id: self.slots[i].as_ref().map_or_else(Uuid::new_v4, |s| s.id),
                choke: choke[i],
            })
        });
        self.cuts = cuts;
        self.cancel();
        Ok(())
    }

    /// Invalidate on deselection, including a switch away and back.
    pub fn cancel(&mut self) {
        self.pending = None;
    }

    /// Each request supersedes the last, even for identical cuts and rates.
    pub fn prepare(
        &mut self,
        ctl: &DocumentController,
    ) -> Result<impl FnOnce() -> BankCompletion + Send + 'static + use<>> {
        self.cancel();
        let (region, ranges) = self.project(ctl)?;
        let pcm = ctl.sampler_pcm_job(self.source.clip, self.ticks.clone())?;
        let rate = ctl.render_rate();
        let audio = ctl
            .audio
            .cache
            .get(self.source.media, rate)
            .context("Sampler source offline")?;
        let resident = Arc::downgrade(&audio);
        let document = Arc::downgrade(ctl.project());
        let project_path = ctl.source().to_owned();
        let revision = ctl.document_revision();
        let cuts = self.cuts;
        let ids = self.slots.each_ref().map(|s| s.as_ref().map(|s| s.id));
        let choke = self
            .slots
            .each_ref()
            .map(|s| s.as_ref().map_or(0, |s| s.choke));
        let request = Uuid::new_v4();
        self.pending = Some(request);
        Ok(move || {
            let result = pcm().and_then(|pcm| {
                ensure!(pcm.len() == region.len(), "Sampler PCM window changed");
                SliceBank::build_identified(Arc::new(pcm), rate, ranges, choke, ids)
            });
            BankCompletion {
                request,
                cuts,
                document,
                project_path,
                revision,
                resident,
                rate,
                result,
            }
        })
    }

    /// Document thread only. Recheck current notes before handing the bank
    /// to plan admission. This does not install a bank or mutate history.
    pub fn admit(
        &mut self,
        ctl: &DocumentController,
        clip: ClipId,
        ticks: Option<Range<i64>>,
        references: &[MidiNote],
        done: BankCompletion,
    ) -> Result<SliceBank> {
        ensure!(
            self.pending == Some(done.request) && self.cuts == done.cuts,
            "Stale bank job"
        );
        self.cancel();
        ensure!(
            self.source.clip == clip
                && self.ticks == ticks
                && done.document.ptr_eq(&Arc::downgrade(ctl.project()))
                && done.project_path == ctl.source()
                && done.revision == ctl.document_revision()
                && done.rate == ctl.render_rate()
                && ctl
                    .audio
                    .cache
                    .get(self.source.media, done.rate)
                    .is_some_and(|pcm| done.resident.ptr_eq(&Arc::downgrade(&pcm))),
            "Sampler session, source, selection or output changed"
        );
        let bank = done.result?;
        check_references(&bank.ranges(), references)?;
        Ok(bank)
    }

    /// The absolute resident window and sparse cuts relative to its start.
    /// Derive the actual PCM bounds on the same timeline as sampler_pcm_job.
    pub fn project(&self, ctl: &DocumentController) -> Result<(Range<usize>, Ranges)> {
        let source = &self.source;
        ensure!(
            BankSource::capture(ctl, source.clip, self.ticks.clone())? == *source,
            "Sampler source or selection changed"
        );
        let clip = ctl.gain_target(source.clip)?;
        let window = ctl.audio_window(clip).context("Sampler source offline")?;
        let map = ctl.audio.plan.time_map();
        ensure!(
            map.sample_rate() == ctl.render_rate(),
            "Output rate changed"
        );
        let ticks = self
            .ticks
            .clone()
            .unwrap_or(clip.start().get()..clip.end().get());
        let origin = map.ticks_to_samples(clip.start()).get();
        let edge = |tick| -> Result<usize> {
            let delta = map
                .ticks_to_samples(Ticks(tick))
                .get()
                .checked_sub(origin)
                .context("Sampler timeline overflow")?;
            Ok(usize::try_from(
                window
                    .offset
                    .checked_add(delta.min(window.played))
                    .context("Sampler source offset overflow")?,
            )?)
        };
        let region = edge(ticks.start)?..edge(ticks.end)?;
        let native = self
            .slots
            .each_ref()
            .map(|s| s.as_ref().map(|s| s.range.clone()));
        let ranges = project_native_ranges(
            &source.region,
            source.native_rate,
            &region,
            map.sample_rate(),
            &native,
        )?;
        Ok((region, ranges))
    }
}
