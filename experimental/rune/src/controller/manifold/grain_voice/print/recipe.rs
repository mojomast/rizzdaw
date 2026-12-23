//! Optional provenance for a printed take. Only explicit recall reads source
//! audio into the editor; the ordinary clip and WAV remain authoritative.
use super::{Note, Published, validate};
use crate::controller::manifold::granular::GrainSource;
use anyhow::{Context, Result, ensure};
use rizz_core::{Clip, ClipId, Document, MediaId, MediaRef, Passthrough, TrackId};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

pub const KEY: &str = "org.rizzdaw.grain.v1";
const MAX_BYTES: usize = 512 * 1024;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Donor {
    pub track: TrackId,
    pub clip: ClipId,
    revision: String,
}

impl Donor {
    pub fn snapshot(track: TrackId, clip: ClipId, events: &[Note]) -> Result<Self> {
        Ok(Self {
            track,
            clip,
            revision: digest(&(track, clip, events))?,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Performance {
    // Keep the typed spelling including accents and trailing rests. Events
    // alone cannot recover either unplayed beats or implicit velocities.
    Phrase(String),
    Region(Donor),
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Recipe {
    pub source_clip: ClipId,
    pub source: GrainSource,
    pub bounds: std::ops::Range<u64>,
    pub size_ms: f32,
    pub density: f32,
    pub pitch: f32,
    pub position: f32,
    pub spray: f32,
    pub rate: u32,
    // Preserve exact timing even across decimal JSON passthrough conversions.
    pub tempo_bits: u64,
    pub tick: i64,
    pub performance: Performance,
    pub events: Vec<Note>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Take {
    schema: u32,
    renderer: u32, // v1 always starts a fresh voice with the built-in seed.
    clip: ClipId,
    media: MediaId,
    wav: String,
    digest: String,
    recipe: Recipe,
}

fn digest(value: &impl Serialize) -> Result<String> {
    Ok(blake3::hash(&serde_json::to_vec(value)?)
        .to_hex()
        .to_string())
}

pub(in crate::controller) fn optional_source(doc: &Document, id: MediaId) -> bool {
    let clips = || doc.tracks().iter().flat_map(|t| t.clips());
    !clips().any(|c| c.media() == id)
        && clips().any(|c| {
            c.passthrough()
                .as_json()
                .is_some_and(|raw| raw.contains(KEY))
                && Recipe::recall(doc, c).is_ok_and(|r| r.source.media_id() == id)
        })
}

impl Recipe {
    pub fn window(&self, doc: &Document) -> Result<GrainSource> {
        let media = doc
            .media()
            .get(&self.source.media_id())
            .context("Missing grain source")?;
        let crop = self.source.region();
        ensure!(
            self.source == GrainSource::new(media, crop.clone())?
                && self.bounds.start <= crop.start
                && crop.end <= self.bounds.end,
            "Grain source or crop changed"
        );
        GrainSource::new(media, self.bounds.clone())
    }

    fn check(&self, doc: &Document) -> Result<()> {
        self.window(doc)?;
        validate(self.rate, &self.events)?;
        let tempo = f64::from_bits(self.tempo_bits);
        ensure!(
            (20.0..=999.0).contains(&tempo)
                && self.tick >= 0
                && (1.0..=500.0).contains(&self.size_ms)
                && (4.0..=100.0).contains(&self.density)
                && (-24.0..=24.0).contains(&self.pitch)
                && (0.0..=1.0).contains(&self.position)
                && (0.0..=1.0).contains(&self.spray),
            "Invalid grain recipe"
        );
        match &self.performance {
            Performance::Phrase(text) => ensure!(
                text.len() <= 447 && !text.chars().any(char::is_control),
                "Invalid grain phrase"
            ),
            Performance::Region(d) => ensure!(
                d.revision == digest(&(d.track, d.clip, &self.events))?,
                "Grain donor snapshot changed"
            ),
        }
        Ok(())
    }

    pub(in crate::controller) fn attach(
        &self,
        doc: &Document,
        clip: Clip,
        media: &MediaRef,
    ) -> Result<Clip> {
        self.check(doc)?;
        ensure!(
            self.tick == clip.start().get()
                && self.rate == media.native_rate()
                && clip.media() == media.id()
                && clip.passthrough().is_empty(),
            "Grain import changed"
        );
        let take = Take {
            schema: 1,
            renderer: 1,
            clip: clip.id(),
            media: media.id(),
            wav: media.content_hash().as_str().to_owned(),
            digest: digest(self)?,
            recipe: self.clone(),
        };
        // Persistence reconstructs passthrough from JSON values. Normalize
        // nested field order and decimal representation before the first edit.
        let encoded = serde_json::to_vec(&std::collections::BTreeMap::from([(KEY, take)]))?;
        let raw = serde_json::from_slice::<serde_json::Value>(&encoded)?.to_string();
        ensure!(raw.len() <= MAX_BYTES, "Grain recipe too large");
        Ok(clip.with_passthrough(Passthrough::from_json(raw)))
    }

    pub fn recall(doc: &Document, clip: &Clip) -> Result<Self> {
        let raw = clip.passthrough().as_json().context("No grain recipe")?;
        ensure!(raw.len() <= MAX_BYTES, "Grain recipe too large");
        let mut fields: serde_json::Value = serde_json::from_str(raw)?;
        let take: Take =
            serde_json::from_value(fields.get_mut(KEY).context("No grain recipe")?.take())?;
        let media = doc
            .media()
            .get(&clip.media())
            .context("Missing printed media")?;
        ensure!(
            take.schema == 1
                && take.renderer == 1
                && take.clip == clip.id()
                && take.media == media.id()
                && take.wav == media.content_hash().as_str()
                && take.recipe.rate == media.native_rate()
                && take.digest == digest(&take.recipe)?,
            "Unsupported or changed grain take"
        );
        take.recipe.check(doc)?;
        Ok(take.recipe)
    }

    /// Only a fresh print, before the browser shares its receipt, can carry
    /// provenance. Use the very same schedule for rendering and recall.
    pub fn write(
        self,
        voice: super::GrainVoice,
        doc: &Document,
        project: &std::path::Path,
    ) -> Result<Published> {
        self.check(doc)?;
        let mut file = super::write(voice, self.rate, &self.events, project, doc.meta().id)?;
        Arc::get_mut(&mut file.0)
            .context("Already importing grain print")?
            .recipe = Some(self);
        Ok(file)
    }
}
