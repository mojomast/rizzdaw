//! Native instrument project boundary. All parsing and mutation is control-thread only.
//! The existing track passthrough follows history and is preserved by older readers.
//! Never use the Forge slot: its codec and compatibility print are Forge-specific.
use super::DocumentController;
use anyhow::{Context, Result, ensure};
use rizz_core::{DeviceId, Document, Passthrough, Rgb, Track, TrackId};
use rizz_engine::automation::{self, Point};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;

pub mod grain_voice;
pub mod granular;
pub mod pattern;
pub mod print;
pub mod score;
pub mod voice;

const KEY: &str = "org.rizzdaw.experimental.manifold";
const MAX_BYTES: usize = 512 * 1024;
pub const TYPE: &str = "manifold/plucked-string";
pub const VERSION: &str = "0.1.0";

/// U 30687599: manifold-pack-synth/src/pack.rs::plucked_string_factory.
/// Stable keys in kernel ID order 1..=7. Frequency and trigger are voice-owned.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Values {
    pub decay: f32,
    pub brightness: f32,
    pub pick_position: f32,
    pub stiffness: f32,
    pub bow_pressure: f32,
    pub stereo_width: f32,
    pub level: f32,
}

impl Default for Values {
    fn default() -> Self {
        Self {
            decay: 2.5,
            brightness: 0.72,
            pick_position: 0.22,
            stiffness: 0.12,
            bow_pressure: 0.0,
            stereo_width: 0.35,
            level: 0.85,
        }
    }
}

impl Values {
    pub(super) fn valid(self) -> bool {
        (0.05..=20.).contains(&self.decay)
            && (0.0..=1.).contains(&self.brightness)
            && (0.05..=0.95).contains(&self.pick_position)
            && (0.0..=0.95).contains(&self.stiffness)
            && (0.0..=1.).contains(&self.bow_pressure)
            && (0.0..=1.).contains(&self.stereo_width)
            && (0.0..=2.).contains(&self.level)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Patch {
    schema: u32,
    type_id: String,
    version: String,
    values: Values,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Lanes {
    pub decay: Vec<Point>,
    pub brightness: Vec<Point>,
}

impl Lanes {
    fn valid(&self) -> bool {
        [(&self.decay, 0.05..=20.0), (&self.brightness, 0.0..=1.0)]
            .into_iter()
            .all(|(points, range)| {
                points.len() <= automation::MAX_POINTS
                    && points.windows(2).all(|pair| pair[0].tick < pair[1].tick)
                    && points
                        .iter()
                        .all(|p| p.tick >= 0 && range.contains(&p.value))
            })
    }
}

/// Host articulation is separate from the seven portable controls. An older
/// patch with nonzero pressure still means pluck plus bow, never bow-only.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Attack {
    #[default]
    Pluck,
    Bow,
}

impl Attack {
    fn legacy(&self) -> bool {
        *self == Self::Pluck
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Instrument {
    schema: u32,
    owner: TrackId,
    instance: DeviceId,
    patch: Patch,
    #[serde(default, skip_serializing_if = "Attack::legacy")]
    attack: Attack,
    lanes: Lanes,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    notes: Vec<score::Note>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backing: Option<print::Backing>,
}

impl Instrument {
    fn new(owner: TrackId) -> Self {
        Self {
            schema: 1,
            owner,
            instance: DeviceId::new(),
            attack: Attack::Pluck,
            patch: Patch {
                schema: 1,
                type_id: TYPE.into(),
                version: VERSION.into(),
                values: Values::default(),
            },
            lanes: Lanes::default(),
            notes: Vec::new(),
            backing: None,
        }
    }

    pub fn instance(&self) -> DeviceId {
        self.instance
    }
    pub fn base(&self) -> Values {
        self.patch.values
    }
    pub fn with_preview_values(mut self, values: Values) -> Self {
        self.patch.values = values;
        self
    }
    pub fn attack(&self) -> Attack {
        self.attack
    }
    pub fn lanes(&self) -> &Lanes {
        &self.lanes
    }
    pub fn notes(&self) -> &[score::Note] {
        &self.notes
    }

    /// A clip on this track is not evidence of a Strings print. A recorded
    /// backing can also outlive its clip after an arrangement edit.
    pub fn has_backing(&self) -> bool {
        self.backing.is_some()
    }

    /// UI readback uses the engine's existing interpolation semantics. Never write
    /// an automated value into the manual base or the preset snapshot.
    pub fn at_tick(&self, tick: i64) -> Values {
        let mut values = self.base();
        if let Some(n) = automation::evaluate(&self.lanes.decay, tick) {
            values.decay = n as f32;
        }
        if let Some(n) = automation::evaluate(&self.lanes.brightness, tick) {
            values.brightness = n as f32;
        }
        values
    }

    fn valid(&self, track: &Track) -> bool {
        self.schema == 1
            && self.owner == track.id()
            && !self.instance.as_uuid().is_nil()
            && self.patch.schema == 1
            && self.patch.type_id == TYPE
            && self.patch.version == VERSION
            && self.patch.values.valid()
            && self.lanes.valid()
            && score::validate(&self.notes).is_ok()
            && !super::forge::has_forge(track)
    }

    fn store(&self, track: &Track) -> Result<Track> {
        ensure!(
            self.valid(track),
            "Invalid Manifold instrument or automation"
        );
        let mut fields = fields(track)?;
        // Store the inner wire image as text so even future or malformed payloads
        // remain byte-preserving through the legacy JSON passthrough codec.
        let encoded = serde_json::to_string(self)?;
        ensure!(
            encoded.len() <= MAX_BYTES,
            "Manifold state exceeds the track budget"
        );
        fields.insert(KEY.into(), Value::String(encoded));
        Ok(track
            .clone()
            .with_passthrough(Passthrough::from_json(serde_json::to_string(&fields)?)))
    }
}

fn fields(track: &Track) -> Result<Map<String, Value>> {
    Ok(serde_json::from_str(
        track.passthrough().as_json().unwrap_or("{}"),
    )?)
}

/// A generic synth phrase would occupy the dry print slot without becoming
/// part of the Strings score. Protect unsupported versions of the slot too.
pub(super) fn ensure_phrase_target(track: &Track) -> Result<()> {
    ensure!(
        !fields(track)?.contains_key(KEY),
        "Use the Strings step grid in Notes or choose another track for MIDI clips"
    );
    Ok(())
}

#[derive(Debug, PartialEq)]
pub enum Source {
    Absent,
    Incompatible,
    Missing,
    Native(Instrument),
}

/// No resolver, plugin loading, or script evaluation. Availability belongs to
/// the host. Reject an ambiguous instance before it can acquire any note IDs.
pub fn inspect(doc: &Document, owner: TrackId, available: bool) -> Result<Source> {
    let track = doc.track(owner).context("Missing instrument track")?;
    let data = fields(track)?;
    let Some(raw) = data.get(KEY) else {
        return Ok(Source::Absent);
    };
    let Some(wire) = raw.as_str().filter(|s| s.len() <= MAX_BYTES) else {
        return Ok(Source::Incompatible);
    };
    let Ok(state) = serde_json::from_str::<Instrument>(wire) else {
        return Ok(Source::Incompatible);
    };
    // A positional array can deserialize into a serde struct. The stored v1
    // representation is strictly canonical, so do not edit alternate forms.
    if serde_json::to_string(&state)? != wire {
        return Ok(Source::Incompatible);
    }
    if !state.valid(track)
        || doc
            .master()
            .devices()
            .iter()
            .any(|d| d.id() == state.instance)
    {
        return Ok(Source::Incompatible);
    }
    for other in doc.tracks() {
        if other.devices().iter().any(|d| d.id() == state.instance)
            || other
                .native_instrument()
                .is_some_and(|slot| slot.id == state.instance)
        {
            return Ok(Source::Incompatible);
        }
        if other.id() != owner
            && let Some(text) = fields(other)?.get(KEY).and_then(Value::as_str)
            && text.len() <= MAX_BYTES
            && let Ok(second) = serde_json::from_str::<Instrument>(text)
            && second.instance == state.instance
        {
            return Ok(Source::Incompatible);
        }
    }
    Ok(if available {
        Source::Native(state)
    } else {
        Source::Missing
    })
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod transport_tests;

impl DocumentController {
    fn manifold_admit(
        &mut self,
        snapshot: &Arc<Document>,
        next: Document,
        id: TrackId,
        label: &'static str,
    ) -> Result<()> {
        ensure!(
            Arc::ptr_eq(snapshot, self.project()),
            "Stale instrument draft"
        );
        ensure!(
            self.extensions().newer_schema.is_none() && !self.history.in_gesture(),
            "Project is not editable now"
        );
        ensure!(
            matches!(inspect(&next, id, true)?, Source::Native(_)),
            "Ambiguous instrument identity"
        );
        self.audio.rebuild(&next)?;
        self.history.push(label, next.into());
        Ok(())
    }

    /// Private controller entry point. Create a separate source, never replace Forge.
    pub fn add_manifold_track(&mut self, snapshot: &Arc<Document>) -> Result<TrackId> {
        let id = TrackId::new();
        let track = Track::new(id, "Plucked String", Rgb::new(102, 190, 175));
        let track = Instrument::new(id).store(&track)?;
        let next = snapshot.as_ref().clone().with_track(Arc::new(track));
        self.manifold_admit(snapshot, next, id, "Add Manifold instrument")?;
        Ok(id)
    }

    pub fn apply_manifold_edit(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
        base: Values,
        lanes: Lanes,
    ) -> Result<()> {
        self.change_manifold(snapshot, owner, instance, |state| {
            state.patch.values = base;
            state.lanes = lanes;
        })
    }

    /// Commit timbre and attack together; leave existing notes and lanes alone.
    pub fn apply_string_patch(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
        base: Values,
        attack: Attack,
    ) -> Result<()> {
        self.change_manifold(snapshot, owner, instance, |state| {
            state.patch.values = base;
            state.attack = attack;
        })
    }

    pub fn replace_manifold_notes(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
        notes: Vec<score::Note>,
    ) -> Result<()> {
        score::validate(&notes)?;
        self.change_manifold(snapshot, owner, instance, |state| state.notes = notes)
    }

    /// Older editors could append a synth pattern to the Strings track. Keep
    /// the entire clip (including edits, identity and media) on its own track.
    /// The caller explicitly requests this move; opening a part never repairs it.
    pub fn separate_manifold_midi(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
    ) -> Result<()> {
        use rizz_core::{
            Ticks,
            edit::{EditCommand, apply},
        };
        self.ensure_midi_batch_ready()?;
        ensure!(
            Arc::ptr_eq(snapshot, self.project()),
            "Strings selection changed"
        );
        ensure!(!self.track_locked(owner)?, "Unlock the track first");
        let Source::Native(part) = inspect(snapshot, owner, true)? else {
            anyhow::bail!("Unsupported instrument")
        };
        ensure!(
            part.instance() == instance && !part.has_backing(),
            "Strings source changed"
        );
        let track = snapshot.track(owner).context("Missing track")?;
        let [clip] = track.clips() else {
            anyhow::bail!("Move the clips in Arrange first")
        };
        Self::editable_midi_grid(track, clip)?;
        // Ordinary note and arrangement edits check for literal `true`. A
        // legacy lock we cannot interpret isn't permission to relocate a clip.
        let data: Map<String, Value> = serde_json::from_str(
            clip.passthrough()
                .as_json()
                .context("Missing MIDI recipe")?,
        )?;
        for key in ["locked", "org.rizzdaw.locked"] {
            ensure!(
                data.get(key)
                    .is_none_or(|value| value.as_bool() == Some(false)),
                "Unsupported clip lock metadata"
            );
        }
        // Reuse the arrangement membership checks for pairs, locks, links and
        // metadata outside the snapshot. Nothing enters the system clipboard.
        self.copy_clip(clip.id())?;
        let id = TrackId::new();
        let staged = apply(
            snapshot,
            &EditCommand::AddTrack {
                id,
                name: "MIDI pattern".into(),
                color: Rgb::new(84, 196, 180),
                index: None,
            },
        )?;
        let next = apply(
            &staged,
            &EditCommand::MoveClip {
                clip: clip.id(),
                dx: Ticks(0),
                to_track: Some(id),
            },
        )?;
        self.manifold_admit(
            snapshot,
            (*next).clone(),
            owner,
            "Separate MIDI from Strings",
        )
    }

    fn change_manifold(
        &mut self,
        snapshot: &Arc<Document>,
        owner: TrackId,
        instance: DeviceId,
        edit: impl FnOnce(&mut Instrument),
    ) -> Result<()> {
        ensure!(
            Arc::ptr_eq(snapshot, self.project()),
            "Stale instrument draft"
        );
        ensure!(!self.track_locked(owner)?, "Unlock the track first");
        let Source::Native(mut state) = inspect(snapshot, owner, true)? else {
            anyhow::bail!("Unsupported instrument · original preserved")
        };
        ensure!(state.instance == instance, "Instrument replaced");
        let mut tracks = snapshot.tracks().to_vec();
        let track = tracks
            .iter_mut()
            .find(|t| t.id() == owner)
            .context("Missing instrument track")?;
        rizz_engine::freeze::ensure_editable(track).map_err(anyhow::Error::msg)?;
        ensure!(
            track.clips().is_empty() && state.backing.is_none(),
            "A compatibility print requires coordinated regeneration"
        );
        let previous = state.clone();
        edit(&mut state);
        if state == previous {
            return self.audio.ensure_ready();
        }
        *track = Arc::new(state.store(track)?);
        let next = snapshot.as_ref().clone().with_tracks(tracks);
        self.manifold_admit(snapshot, next, owner, "Edit Manifold instrument")
    }
}
