//! Read-only projection. Decode only local, verified audio needed by the arrangement.
use rizz_core::{Clip, ClipId, Document, MediaId};
use rizz_media::PeakPyramid;
use rizzdaw_rune::{
    controller::Controller,
    timeline::{ClipIndex, ClipSpan},
};
use serde_json::{Map, Value};
use std::{collections::BTreeMap, path::Path, sync::Arc};

pub const BAR: f32 = rizz_core::PPQ as f32 * 4.;
const BINS: usize = 96;
pub struct Score {
    pub ctl: Controller,
    pub index: ClipIndex,
    pub clips: usize,
    pub end: f32,
    pub activity: [f32; BINS],
    /// One waveform per distinct resident audio source in the arrangement.
    /// The Arrange footer displays this map's length, including offscreen clips.
    pub peaks: BTreeMap<MediaId, Arc<PeakPyramid>>,
    // Reuse worker-built peaks on undo/redo without counting removed clips.
    inactive_peaks: BTreeMap<MediaId, Arc<PeakPyramid>>,
    patterns: BTreeMap<ClipId, Vec<Note>>,
}

pub struct Note {
    pub start: f32,
    pub len: f32,
    pub key: u8,
    pub velocity: u8,
}

fn notes(fields: &Map<String, Value>) -> Vec<Note> {
    if let Some(rows) = fields
        .get("org.rizzdaw.pattern")
        .and_then(|v| v.pointer("/midi/notes"))
        .and_then(Value::as_array)
    {
        return rows
            .iter()
            .filter_map(|n| {
                let key = u8::try_from(n.get("key")?.as_u64()?).ok()?;
                let velocity = u8::try_from(n.get("velocity")?.as_u64()?).ok()?;
                (key < 128 && velocity <= 127).then_some(Note {
                    start: n.get("start")?.as_u64()? as f32,
                    len: n.get("duration")?.as_u64()? as f32,
                    key,
                    velocity,
                })
            })
            .collect();
    }
    let mut out = Vec::new();
    if let Some(pads) = fields
        .get("org.rizzdaw.rack")
        .and_then(|v| v.get("pads"))
        .and_then(Value::as_array)
    {
        for (i, pad) in pads.iter().take(16).enumerate() {
            if let Some(steps) = pad.get("steps").and_then(Value::as_array) {
                for (j, v) in steps.iter().take(16).enumerate() {
                    if let Some(velocity) = v.as_u64().filter(|n| (1..=127).contains(n)) {
                        out.push(Note {
                            start: j as f32 * BAR / 16.,
                            len: BAR / 25.,
                            key: i as u8,
                            velocity: velocity as u8,
                        });
                    }
                }
            }
        }
    }
    out
}

impl Score {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        // Tests must be hermetic: they never touch real audio hardware.
        Self::load(
            path,
            cfg!(test) || std::env::var("RIZZ_AUDIO").as_deref() == Ok("0"),
        )
    }

    pub fn load(path: &Path, null: bool) -> anyhow::Result<Self> {
        Self::load_generation(path, null, None)
    }

    pub(super) fn load_generation(
        path: &Path,
        null: bool,
        reviewed: Option<blake3::Hash>,
    ) -> anyhow::Result<Self> {
        // Pass the path exactly as selected: canonicalizing here would strip
        // the difference between an alias and its referent before the
        // controller's adoption eligibility check can see it. The controller
        // resolves and verifies the path internally.
        let ctl = match reviewed {
            Some(generation) => Controller::open_reviewed(path, null, generation)?,
            None => Controller::open_preserving(path, null)?,
        };
        Ok(Self::from_controller(ctl))
    }

    pub(super) fn welcome_blank(path: &Path) -> anyhow::Result<Self> {
        let null = cfg!(test) || std::env::var("RIZZ_AUDIO").as_deref() == Ok("0");
        Ok(Self::from_controller(Controller::welcome_blank(
            path, null,
        )?))
    }

    fn from_controller(ctl: Controller) -> Self {
        let mut song = Self {
            ctl,
            index: ClipIndex::new(std::iter::empty()),
            clips: 0,
            end: BAR,
            activity: [0.; BINS],
            peaks: BTreeMap::new(),
            inactive_peaks: BTreeMap::new(),
            patterns: BTreeMap::new(),
        };
        song.reindex();
        song
    }

    pub fn reindex(&mut self) {
        let ctl = &self.ctl;
        let doc = ctl.project();
        let index = ClipIndex::new(doc.tracks().iter().enumerate().flat_map(|(track, t)| {
            t.clips().iter().enumerate().map(move |(clip, c)| ClipSpan {
                track,
                clip,
                start: c.start().get(),
                end: c.end().get(),
            })
        }));
        let mut peaks = BTreeMap::new();
        let mut patterns = BTreeMap::new();
        let mut clips = 0;
        let mut end = BAR;
        for clip in doc.tracks().iter().flat_map(|t| t.clips()) {
            clips += 1;
            end = end.max(clip.end().get() as f32);
            // As in the Audio inspector, the recipe identifies a pattern,
            // even before the first note or after clearing the last step.
            // Its compatibility WAV isn't an arrangement audio source.
            if let Some(fields) = clip
                .passthrough()
                .as_json()
                .and_then(|json| serde_json::from_str::<Map<String, Value>>(json).ok())
                && (fields.contains_key("org.rizzdaw.pattern")
                    || fields.contains_key("org.rizzdaw.rack"))
            {
                patterns.insert(clip.id(), notes(&fields));
                continue;
            }
            let id = clip.media();
            if peaks.contains_key(&id) {
                continue;
            }
            if let Some(audio) = ctl.native_audio(id) {
                let pyramid = self
                    .peaks
                    .remove(&id)
                    .or_else(|| self.inactive_peaks.remove(&id))
                    .filter(|p| {
                        p.frames() == audio.frames() as u64
                            && usize::from(p.channels()) == audio.num_channels()
                    })
                    .unwrap_or_else(|| Arc::new(PeakPyramid::from_buffer(&audio)));
                peaks.insert(id, pyramid);
            }
        }
        self.inactive_peaks.append(&mut self.peaks);
        self.peaks = peaks;
        let end = (end / BAR).ceil() * BAR;
        // Project clip occupancy once, independent of zoom and of waveform gain.
        let mut edges = [0_i64; BINS + 1];
        let bin = |tick: i64| (tick as f64 * BINS as f64 / end as f64).clamp(0., BINS as f64);
        for c in doc.tracks().iter().flat_map(|t| t.clips()) {
            edges[bin(c.start().get()).floor() as usize] += 1;
            edges[bin(c.end().get()).ceil() as usize] -= 1;
        }
        let mut count = 0;
        let mut activity: [f32; BINS] = std::array::from_fn(|i| {
            count += edges[i];
            count as f32
        });
        let peak = activity.iter().copied().fold(1., f32::max);
        for v in &mut activity {
            *v /= peak;
        }
        self.index = index;
        self.clips = clips;
        self.end = end;
        self.activity = activity;
        self.patterns = patterns;
    }

    pub fn doc(&self) -> &Arc<Document> {
        self.ctl.project()
    }

    pub fn events(&self, c: &Clip) -> &[Note] {
        self.patterns.get(&c.id()).map_or(&[], Vec::as_slice)
    }
}

#[cfg(test)]
#[path = "score/waveforms.rs"]
mod waveforms;
