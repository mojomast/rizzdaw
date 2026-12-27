//! One draft per editor binding. Keep it on the document thread, send only
//! the job to a worker, and admit its completion against the live selection.
use super::{
    ClipId, DocumentController, FIRST_KEY, MidiNote, PADS, Ranges, SliceBank, check_native,
    check_references, project_native_ranges,
};
use anyhow::{Context, Result, ensure};
use rizz_core::{Document, MediaId, Ticks, TimeMap, document::Blake3Hex};
use rizz_media::DecodedBuffer;
use rizz_persist::paths::{MediaLocation, resolve_verified_media};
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
    // Only one preparation or publication check can be current.
    pending: Option<Uuid>,
    admitted: Option<(Uuid, BankContext)>,
}

/// A worker result is deliberately unplayable until admitted. Even a failed
/// job carries its identity so a late failure cannot replace a newer result.
pub struct BankCompletion {
    request: Uuid,
    cuts: u64,
    context: BankContext,
    result: Result<SliceBank>,
}

/// Single-use evidence of a completed digest check, not a file lock.
#[must_use]
pub struct PublicationReceipt(Uuid);

struct BankContext {
    document: Weak<Document>,
    project_path: PathBuf,
    revision: u64,
    resident: Weak<DecodedBuffer>,
    rate: u32,
}

impl BankContext {
    fn current(&self, ctl: &DocumentController, media: MediaId) -> bool {
        self.document.ptr_eq(&Arc::downgrade(ctl.project()))
            && self.project_path == ctl.source()
            && self.revision == ctl.document_revision()
            && self.rate == ctl.render_rate()
            && ctl
                .audio
                .cache
                .get(media, self.rate)
                .is_some_and(|pcm| self.resident.ptr_eq(&Arc::downgrade(&pcm)))
    }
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
            admitted: None,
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

    /// Call on every deselection, even when returning to the same selection.
    /// Abandon both outstanding work and any right to publish the old bank.
    pub fn cancel(&mut self) {
        self.pending = None;
        self.admitted = None;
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
        let context = BankContext {
            resident: Arc::downgrade(&audio),
            document: Arc::downgrade(ctl.project()),
            project_path: ctl.source().to_owned(),
            revision: ctl.document_revision(),
            rate,
        };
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
                context,
                result,
            }
        })
    }

    /// In-memory admission only. Durable publication requires a fresh worker
    /// check and `accept_receipt` at the host's publication boundary.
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
                && done.context.current(ctl, self.source.media),
            "Sampler session, source, selection or output changed"
        );
        let bank = done.result?;
        check_references(&bank.ranges(), references)?;
        self.admitted = Some((bank.revision, done.context));
        Ok(bank)
    }

    pub(in crate::controller::sampler) fn check_admitted(
        &self,
        ctl: &DocumentController,
        bank: &SliceBank,
    ) -> Result<()> {
        ensure!(
            self.admitted.as_ref().is_some_and(|(revision, context)| {
                *revision == bank.revision && context.current(ctl, self.source.media)
            }),
            "Bank admission expired · prepare again"
        );
        Ok(())
    }

    /// Run the returned job on a worker as late as possible. Starting another
    /// check supersedes earlier receipts even if the new verification fails.
    pub fn revalidate_for_publication(
        &mut self,
        ctl: &DocumentController,
        bank: &SliceBank,
    ) -> Result<impl FnOnce() -> Result<PublicationReceipt> + Send + 'static + use<>> {
        self.check_admitted(ctl, bank)?;
        self.pending = None;
        let media = ctl
            .project()
            .media()
            .get(&self.source.media)
            .context("Missing media")?
            .clone();
        ensure!(
            media.content_hash() == &self.source.digest,
            "Sampler source changed"
        );
        let path = ctl.source().to_owned();
        let request = Uuid::new_v4();
        self.pending = Some(request);
        Ok(move || {
            ensure!(
                !matches!(
                    resolve_verified_media(&media, Some(&path))?,
                    MediaLocation::Missing
                ),
                "Sampler source missing · relink the audio first"
            );
            Ok(PublicationReceipt(request))
        })
    }

    /// Consume immediately before publication. No file I/O here: later external
    /// writes remain possible. If publication is deferred, revalidate again.
    pub fn accept_receipt(
        &mut self,
        ctl: &DocumentController,
        bank: &SliceBank,
        clip: ClipId,
        ticks: Option<Range<i64>>,
        references: &[MidiNote],
        receipt: PublicationReceipt,
    ) -> Result<()> {
        ensure!(self.pending == Some(receipt.0), "Stale bank receipt");
        self.pending = None;
        self.check_admitted(ctl, bank)?;
        ensure!(
            self.source.clip == clip && self.ticks == ticks,
            "Sampler selection changed"
        );
        check_references(&bank.ranges(), references)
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
