//! Direct MIDI tracks keep their clips and media references. A generated
//! track name follows the instrument in the same verified snapshot.

use super::*;
#[path = "add_live.rs"]
mod add_live;
use rizz_engine::forge_score::LIVE_MIDI_KEY as LIVE_KEY;

const NAMING: &str = "org.rizzdaw.forge.naming";

// The exact last generated text includes any collision suffix. Never infer
// ownership from a historical name, even one matching a factory preset.
#[derive(serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
struct Naming {
    version: u8,
    slot: DeviceId,
    instrument: String,
    generated: Option<String>,
}

impl Naming {
    fn read(value: &Value, slot: DeviceId) -> Option<Self> {
        // Serde also accepts positional arrays for structs. Only the named
        // v1 object written here may grant permission to update track text.
        value.get("generated")?;
        let naming: Self = serde::Deserialize::deserialize(value).ok()?;
        (naming.version == 1 && naming.slot == slot && valid_label(&naming.instrument))
            .then_some(naming)
    }
}

pub(super) fn valid_label(name: &str) -> bool {
    !name.is_empty()
        && name.trim() == name
        && !name.contains(char::is_control)
        && !name.contains(['\u{2028}', '\u{2029}'])
        && name.chars().count() <= 64
}

fn unique_name(doc: &Document, owner: Option<TrackId>, preset: &str) -> String {
    let mut name = preset.to_owned();
    for suffix in 2.. {
        if !doc
            .tracks()
            .iter()
            .any(|t| Some(t.id()) != owner && t.name().eq_ignore_ascii_case(&name))
        {
            break;
        }
        name = format!("{preset} {suffix}");
    }
    name
}

/// A confirmed Rename pins even the unchanged text. Keep an explicit null
/// in the snapshot so a reopened project's legacy extensions cannot undo it.
pub(in crate::controller) fn pin_name(track: &Track, data: &mut Map<String, Value>) -> bool {
    if let Some(slot) = track.native_instrument()
        && let Some(value) = data.get_mut(NAMING)
        && Naming::read(value, slot.id).is_some_and(|n| n.generated.is_some())
    {
        value["generated"] = Value::Null;
        return true;
    }
    false
}

/// An unlabeled user patch has a display-only file stem, never a factory
/// reference. The embedded preset, when present, is always authoritative.
pub fn instrument_name(track: &Track) -> Option<String> {
    let slot = track.native_instrument()?;
    Some(
        patch_preset(&slot.patch_json)
            .or_else(|| {
                let data = fields(track).ok()?;
                Some(Naming::read(data.get(NAMING)?, slot.id)?.instrument)
            })
            .unwrap_or_else(|| "Custom patch".into()),
    )
}

pub(super) enum NameEdit<'a> {
    Create(&'a str),
    Select(&'a str),
    Keep,
}

impl NameEdit<'_> {
    fn apply(
        self,
        doc: &Document,
        owner: &Track,
        slot: &NativeInstrumentSlot,
        mut data: Map<String, Value>,
    ) -> Result<Track> {
        let (instrument, generated) = match self {
            Self::Keep => return Ok(pack(owner, data)),
            Self::Create(name) => (name, Some(owner.name().to_owned())),
            Self::Select(name) => {
                let generated = if let Some(value) = data.get(NAMING) {
                    let Some(old) = Naming::read(value, slot.id) else {
                        // Preserve unknown versions and foreign slot metadata.
                        return Ok(pack(owner, data));
                    };
                    match old.generated {
                        Some(last) if last == owner.name() => Some(if old.instrument == name {
                            last
                        } else {
                            unique_name(doc, Some(owner.id()), name)
                        }),
                        // An external rename is also a reason to stop following.
                        _ => None,
                    }
                } else if patch_preset(&slot.patch_json).is_none() {
                    // Remember a display-only stem on an existing MIDI track.
                    None
                } else {
                    return Ok(pack(owner, data));
                };
                (name, generated)
            }
        };
        let naming = Naming {
            version: 1,
            slot: slot.id,
            instrument: instrument.to_owned(),
            generated,
        };
        data.insert(NAMING.into(), serde_json::to_value(&naming)?);
        let track = pack(owner, data);
        Ok(match naming.generated {
            Some(name) => track.with_name(name),
            None => track,
        })
    }
}

pub(super) fn checked_marker(track: &Track) -> Result<bool> {
    rizz_engine::forge_score::checked_live_midi(track).map_err(|reason| {
        anyhow::anyhow!("{reason} on track {:?} · original preserved", track.name())
    })
}

fn factory_slot(preset: &str) -> Result<NativeInstrumentSlot> {
    factory_preset(preset).map_err(anyhow::Error::msg)?;
    Ok(NativeInstrumentSlot {
        id: DeviceId::new(),
        enabled: true,
        patch_json: rizzdaw_cli::forge_edit::patch(None, &json!({"preset":preset}))
            .map_err(anyhow::Error::msg)?,
    })
}

/// Only a stock knob still at the previous patch's inverse is a follower.
/// Compare complete resolved patches (including omitted defaults), never
/// infer a change from membership in a draft's full set or a preset label.
pub(super) fn patch_rack(track: &Track, patch: &str) -> Result<Option<Track>> {
    use rizz_engine::forge_live::patch_parameters;
    let Some(mut rack) = MusicRack::read(track).map_err(anyhow::Error::msg)? else {
        return Ok(None);
    };
    if rack != default_rack(rack.macros) {
        return Ok(None);
    }
    let mut data = fields(track).map_err(anyhow::Error::msg)?;
    let Some((mut wide, mut second, mut glide)) = data.get(RACK_KEY).and_then(stock_ranges) else {
        return Ok(None);
    };
    let inputs = RackInputs::read(track)
        .map_err(anyhow::Error::msg)?
        .context("Missing Forge rack")?;
    let protected = protected_macros(track, true, &rack)?;
    let old = track
        .native_instrument()
        .context("Missing Forge instrument")?;
    let before = patch_parameters(&old.patch_json);
    let after = patch_parameters(patch);
    let mut changed = false;
    for i in 0..7 {
        if before[i] == after[i] || protected[i] {
            continue;
        }
        let (_, start, end) = inputs
            .single_control(i + 1)
            .context("Invalid stock Forge mapping")?;
        rack.macros[i] = if (start..=end).contains(&after[i]) {
            ((after[i] - start) / (end - start)) as f32
        } else {
            // Expand only the changed follower; never shrink a saved range.
            match i {
                0 => wide = true,
                1 => second = true,
                6 => glide = FULL_GLIDE_END,
                _ => anyhow::bail!("Invalid Forge control"),
            }
            after[i] as f32
        };
        changed = true;
    }
    if !changed {
        return Ok(None);
    }
    data.insert(RACK_KEY.into(), stock_mappings(wide, second, glide));
    data.insert(MusicRack::KEY.into(), serde_json::to_value(rack)?);
    Ok(Some(pack(track, data)))
}

/// Check the same codec used for saving. A failed binding must not silently
/// commit a synth fallback or leave an unsaveable typed slot in history.
fn checked_document(
    doc: &Document,
    track: TrackId,
    slot: NativeInstrumentSlot,
    source: &Path,
    name: NameEdit<'_>,
) -> Result<Document> {
    let owner = doc.track(track).context("Missing live MIDI track")?;
    let mut data = fields(owner).map_err(anyhow::Error::msg)?;
    ensure!(
        !data.contains_key(FORGE_KEY),
        "Unverified Forge instrument · original preserved"
    );
    data.insert(LIVE_KEY.into(), json!(1));
    let replacement = name
        .apply(doc, owner, &slot, data)?
        .with_native_instrument(Some(slot));
    let next = replace_track(doc, track, replacement)?;
    let owner = next.track(track).context("Missing live MIDI track")?;
    let slot = owner
        .native_instrument()
        .context("Missing live instrument")?;
    let dsp = DspProcessorFactory::new();
    let codec = rizzdaw_cli::forge::ProjectForge::new(source, &Codec, &dsp);
    codec
        .verify(&next, owner, slot)
        .context("Unsupported live Forge patch or MIDI source")?;
    Ok(next)
}

pub(super) fn factory_rack(doc: &Document, track: TrackId, patch: &str) -> Result<Document> {
    let candidate = install_default_rack(
        doc,
        track,
        initial_macro_values(&serde_json::from_str(patch)?),
    )?;
    user_bank::prepare_rack(&candidate, track, patch, true)
}

fn install(
    doc: &Document,
    track: TrackId,
    slot: NativeInstrumentSlot,
    source: &Path,
    name: NameEdit<'_>,
) -> Result<Document> {
    let owner = doc.track(track).context("Select a MIDI track")?;
    ensure!(
        !checked_marker(owner)? && !has_forge(owner),
        "Select a MIDI track without a Forge print or instrument"
    );
    retained::check_assignment(owner)?;
    let edited = factory_rack(doc, track, &slot.patch_json)?;
    checked_document(&edited, track, slot, source, name)
}

impl DocumentController {
    /// Add an instrument and its initial MIDI phrase in one undo step.
    pub fn add_forge_track(&mut self, preset: &str) -> Result<TrackId> {
        ensure!(
            !self.forge_edit_active(),
            "Another Forge print is still rendering"
        );
        let slot = factory_slot(preset)?;
        let source = self.source.clone();
        let name = unique_name(self.project(), None, preset);
        self.create_instrument_phrase(&name, move |doc, track| {
            install(&doc, track, slot, &source, NameEdit::Create(preset))
        })
    }

    /// First assignment or preset replacement on a live MIDI track. Never
    /// converts an existing compatibility print, even if it contains a score.
    pub fn assign_live_preset(&mut self, track: TrackId, preset: &str) -> Result<()> {
        let owner = self.project().track(track).context("Select a MIDI track")?;
        if checked_marker(owner)? {
            return self.start_forge_edit(
                track,
                ForgeEdit::ApplyPreset {
                    preset: preset.into(),
                },
            );
        }
        self.ensure_forge_editable(track)?;
        let next = install(
            self.project(),
            track,
            factory_slot(preset)?,
            self.source(),
            NameEdit::Keep,
        )?;
        self.publish_live(next, format!("Assign Forge preset {preset}"))
    }

    pub(super) fn commit_live_edit(
        &mut self,
        edited: Document,
        track: TrackId,
        slot: NativeInstrumentSlot,
        label: String,
    ) -> Result<()> {
        self.commit_live_named(edited, track, slot, label, NameEdit::Keep)
    }

    pub(super) fn commit_live_named(
        &mut self,
        edited: Document,
        track: TrackId,
        slot: NativeInstrumentSlot,
        label: String,
        name: NameEdit<'_>,
    ) -> Result<()> {
        let next = checked_document(&edited, track, slot, self.source(), name)?;
        self.publish_live(next, label)
    }

    fn publish_live(&mut self, next: Document, label: String) -> Result<()> {
        if next == **self.project() {
            return Ok(());
        }
        let next = Arc::new(next);
        self.audio.rebuild(&next)?;
        self.history.push(label, next);
        Ok(())
    }
}

#[cfg(test)]
#[test]
fn forge_naming_stale_or_unsupported_provenance_never_overwrites_a_name() -> Result<()> {
    let dir = rizzdaw_cli::Staging::new(&std::env::temp_dir())?;
    let path = DocumentController::create(&dir.path().join("Song.rizz"))?;
    let mut ctl = DocumentController::open(path, true)?;
    let id = ctl.add_forge_track("Gold Finch")?;
    let doc = ctl.project();
    let owner = doc.track(id).unwrap();
    let mut replacement = factory_slot("Ballast")?;
    replacement.id = owner.native_instrument().unwrap().id;
    let mut data = fields(owner).map_err(anyhow::Error::msg)?;
    let external = (**owner).clone().with_name("Lead");
    let changed = NameEdit::Select("Ballast").apply(doc, &external, &replacement, data.clone())?;
    assert_eq!(changed.name(), "Lead");
    assert_eq!(fields(&changed).unwrap()[NAMING]["generated"], Value::Null);

    let mut future = data[NAMING].clone();
    future["version"] = json!(2);
    let mut foreign = data[NAMING].clone();
    foreign["slot"] = json!(DeviceId::new());
    for unknown in [
        future,
        foreign,
        json!([1, replacement.id, "Gold Finch", "Gold Finch"]),
    ] {
        data.insert(NAMING.into(), unknown.clone());
        assert!(!pin_name(owner, &mut data));
        let kept = NameEdit::Select("Ballast").apply(doc, owner, &replacement, data.clone())?;
        assert_eq!(kept.name(), "Gold Finch");
        assert_eq!(fields(&kept).unwrap()[NAMING], unknown);
    }
    Ok(())
}
