//! Live MIDI instruments, verified print jobs and track macro state.
//!
//! Marked live tracks keep ordinary MIDI clips and publish edits synchronously.
//! For a compatibility print the worker returns a
//! complete document plus decoded replacement media; only the poll completion
//! publishes cache entries, rebuilds the engine and pushes one undo entry.
//! The CR-014 wrapper owns the editable MIDI source, exposed by `forge_midi_sources`.

#[cfg(test)]
mod freeze_probe;
mod live;
mod matrix_depth;
pub use live::instrument_name;
pub(super) use live::pin_name;
mod retained;
pub mod user_bank;
pub use rizz_engine::forge_score::live_midi;

use super::*;
use rizz_core::{ClipId, DeviceId, NativeInstrumentSlot, Passthrough, Track};
use rizz_engine::DspProcessorFactory;
use rizz_engine::forge_node::lanes::{Mappings, RACK_KEY, RackInputs};
use rizz_engine::mix::{MusicRack, RackChain};
use rizz_media::{ImportOptions, import::VerifiedSnapshot};
use rizz_persist::ParamCodec;
use rizz_persist::paths::{MediaLocation, resolve_verified_media};
use rizzdaw_cli::forge::PendingPrint;
use serde_json::{Map, Value, json};
use std::sync::mpsc;

pub const FORGE_KEY: &str = "org.rizzdaw.forge";
const PRINT_LIMIT: u64 = 64 << 20;

/// One UI-requested Forge mutation. Drafts carry the shared v1 wire values;
/// the single-control shortcut and rack macros use normalized values.
#[derive(Clone, Debug)]
pub enum ForgeEdit {
    ApplyDraft(rizz_vm::forge::Request),
    ApplyPreset { preset: String },
    SetPatchValue { key: String, value: f64 },
    SetMacro { index: usize, value: f32 },
}

#[derive(Clone, Debug)]
pub struct ForgeEditDone {
    pub track: TrackId,
    pub clip: ClipId,
    pub media: MediaId,
    pub label: String,
    pub path: PathBuf,
    pub peaks: Option<Arc<rizz_media::PeakPyramid>>,
}

pub enum ForgeEditPoll {
    None,
    Running,
    Finished(Result<ForgeEditDone, String>),
}

pub(super) struct ForgeJob {
    rx: mpsc::Receiver<Result<PreparedForge, String>>,
    original: Arc<Document>,
    source: PathBuf,
    revision: u64,
    track: TrackId,
    label: String,
}

struct PreparedForge {
    receipt: PendingPrint,
    doc: Document,
    media: rizz_core::MediaRef,
    clip: ClipId,
    output: rizz_media::ImportOutput,
}

/// The forge slot either in its typed live form or as the opaque v1 track
/// extension left in place when verification did not admit it.
#[derive(Clone, Debug, PartialEq)]
pub struct ForgeSlotView {
    pub id: DeviceId,
    pub enabled: bool,
    pub patch_json: String,
    pub opaque: bool,
}

impl ForgeSlotView {
    fn slot(&self) -> NativeInstrumentSlot {
        NativeInstrumentSlot {
            id: self.id,
            enabled: self.enabled,
            patch_json: self.patch_json.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ForgeRackView {
    pub labels: [String; 8],
    pub macros: [f32; 8],
    pub mapped: [bool; 8],
    pub bypass: bool,
}

fn fields(track: &Track) -> Result<Map<String, Value>, String> {
    serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))
        .map_err(|e| format!("Invalid track extensions: {e}"))
}

fn pack(track: &Track, fields: Map<String, Value>) -> Track {
    track
        .clone()
        .with_passthrough(Passthrough::from_json(Value::Object(fields).to_string()))
}

fn wire_slot(slot: &NativeInstrumentSlot) -> Result<Value, String> {
    let patch: Value = serde_json::from_str(&slot.patch_json).map_err(|e| e.to_string())?;
    Ok(json!({"version":1,"id":slot.id,"enabled":slot.enabled,"patch":patch}))
}

fn decode_wire(value: &Value) -> Option<NativeInstrumentSlot> {
    let fields = value.as_object()?;
    if fields.len() != 4 || fields.get("version")?.as_u64()? != 1 {
        return None;
    }
    let id = fields.get("id")?.as_str()?.parse::<DeviceId>().ok()?;
    let enabled = fields.get("enabled")?.as_bool()?;
    let patch = fields.get("patch")?;
    if patch.get("version")?.as_u64()? != 1 || !patch.get("set")?.is_object() {
        return None;
    }
    let patch_json = serde_json::to_string(patch).ok()?;
    (patch_json.len() <= NativeInstrumentSlot::MAX_PATCH_BYTES).then_some(NativeInstrumentSlot {
        id,
        enabled,
        patch_json,
    })
}

/// Read the slot without resolving or trusting its backing print.
pub fn read_forge_slot(track: &Track) -> Result<Option<ForgeSlotView>, String> {
    if let Some(slot) = track.native_instrument() {
        return Ok(Some(ForgeSlotView {
            id: slot.id,
            enabled: slot.enabled,
            patch_json: slot.patch_json.clone(),
            opaque: false,
        }));
    }
    let data = fields(track)?;
    let Some(raw) = data.get(FORGE_KEY) else {
        return Ok(None);
    };
    let Some(slot) = decode_wire(raw) else {
        return Err("Unsupported Forge instrument · original preserved".into());
    };
    Ok(Some(ForgeSlotView {
        id: slot.id,
        enabled: slot.enabled,
        patch_json: slot.patch_json,
        opaque: true,
    }))
}

// Only check clips entering Forge. Preserve existing projects and undo snapshots.
pub(super) fn check_source_levels(clip: &rizz_core::Clip) -> Result<()> {
    ensure!(
        clip.gain_db() == Db::UNITY
            && clip.fade_in() == Ticks::ZERO
            && clip.fade_out() == Ticks::ZERO,
        "Reset clip gain to 0 dB and remove fades before assigning MIDI to Forge"
    );
    Ok(())
}

pub fn has_forge(track: &Track) -> bool {
    if track.native_instrument().is_some() {
        return true;
    }
    fields(track)
        .ok()
        .is_some_and(|data| data.contains_key(FORGE_KEY))
}

pub fn forge_rack(track: &Track) -> Result<Option<ForgeRackView>, String> {
    let Some(rack) = MusicRack::read(track)? else {
        return Ok(None);
    };
    let mappings = Mappings::read(track)?;
    let mapped = std::array::from_fn(|i| mappings.as_ref().is_some_and(|m| m.uses(i)));
    Ok(Some(ForgeRackView {
        labels: rack.labels,
        macros: rack.macros,
        mapped,
        bypass: rack.bypass,
    }))
}

pub fn patch_preset(patch_json: &str) -> Option<String> {
    serde_json::from_str::<Value>(patch_json)
        .ok()?
        .get("preset")?
        .as_str()
        .map(str::to_owned)
}

// Only explicit selections require the factory. Saved custom patches are
// self-contained, even if their original preset is no longer in the bank.
pub(super) fn factory_preset(
    name: &str,
) -> Result<&'static rizz_dsp::forge::presets::Preset, String> {
    rizz_dsp::forge::presets::find(name).ok_or_else(|| {
        format!("Unknown Forge preset {name:?}. Choose an available sound in the Forge browser.")
    })
}

/// Match CLI render admission before starting Studio audio. An unlifted v1
/// live slot has no print. Without a typed slot the neutral rack would play
/// the clip synth instead. Keep unmarked compatibility prints playable.
pub(super) fn check_live_patches(doc: &Document) -> Result<()> {
    for track in doc.tracks() {
        rizz_engine::forge_score::checked_live_slot(track).map_err(anyhow::Error::msg)?;
    }
    Ok(())
}

pub fn patch_control(patch_json: &str, key: &str) -> Option<f64> {
    serde_json::from_str::<Value>(patch_json)
        .ok()?
        .get("set")?
        .get(key)?
        .as_f64()
}

fn replace_track(doc: &Document, track: TrackId, replacement: Track) -> Result<Document> {
    let mut tracks = doc.tracks().to_vec();
    let index = tracks
        .iter()
        .position(|t| t.id() == track)
        .context("Forge track removed")?;
    tracks[index] = Arc::new(replacement);
    Ok(doc.clone().with_tracks(tracks))
}

fn opaque_track(track: &Track, slot: &NativeInstrumentSlot) -> Result<Track, String> {
    let mut data = fields(track)?;
    data.insert(FORGE_KEY.into(), wire_slot(slot)?);
    Ok(pack(track, data).with_native_instrument(None))
}

fn opaque_document(
    doc: &Document,
    owner: TrackId,
    slot: &NativeInstrumentSlot,
) -> Result<Document, String> {
    let track = doc.track(owner).ok_or("Missing Forge track")?;
    let replacement = opaque_track(track, slot)?;
    let mut tracks = doc.tracks().to_vec();
    let index = tracks
        .iter()
        .position(|t| t.id() == owner)
        .ok_or("Missing Forge track")?;
    tracks[index] = Arc::new(replacement);
    Ok(doc.clone().with_tracks(tracks))
}

fn macro_value(patch: &Value, target: &str, start: f64, end: f64) -> f32 {
    let Some(desc) = rizz_dsp::forge::params::V1::get(target) else {
        return 0.;
    };
    let default = desc.normalize(f64::from(desc.default)).unwrap_or(0.);
    let target_n = patch
        .get("set")
        .and_then(|set| set.get(target))
        .and_then(Value::as_f64)
        .unwrap_or(default)
        .clamp(0., 1.);
    let (Some(start_n), Some(end_n)) = (desc.normalize(start), desc.normalize(end)) else {
        return 0.;
    };
    let width = end_n - start_n;
    if width.abs() < 1e-9 {
        return 0.;
    }
    (((target_n - start_n) / width).clamp(0., 1.)) as f32
}

const DEFAULT_GLIDE_END: f64 = 0.25;
const FULL_GLIDE_END: f64 = 2.;

fn initial_macro_values(patch: &Value) -> [f32; 8] {
    [
        macro_value(patch, "filter1.cutoff", 80., 8000.),
        macro_value(patch, "filter2.cutoff", 200., 12000.),
        macro_value(patch, "osc1.pos", 0., 1.),
        macro_value(patch, "osc2.pos", 0., 1.),
        macro_value(patch, "osc1.level", 0., 1.),
        macro_value(patch, "osc2.level", 0., 1.),
        macro_value(patch, "glide.time", 0., DEFAULT_GLIDE_END),
        0.5,
    ]
}

fn default_rack(macros: [f32; 8]) -> MusicRack {
    let mut labels: [String; 8] = std::array::from_fn(|i| format!("Macro {}", i + 1));
    for (label, name) in labels.iter_mut().zip([
        "Cutoff", "Filter 2", "Table 1", "Table 2", "Osc 1", "Osc 2", "Glide",
    ]) {
        *label = name.into();
    }
    MusicRack {
        version: 1,
        name: "Forge".into(),
        bypass: false,
        instrument: true,
        labels,
        macros,
        chains: vec![RackChain {
            name: "Forge".into(),
            mute: false,
            gain_db: 0.,
            pan: 0.,
            tone: rizz_engine::inspire::Tone::SILK,
            keys: [0, 127],
            velocities: [1, 127],
            transpose: 0,
            swing: 0.,
            beats: 1,
            stages: vec![],
        }],
    }
}

fn default_mappings(glide_end: f64) -> Value {
    stock_mappings(false, false, glide_end)
}

fn stock_mappings(wide_cutoff: bool, wide_second: bool, glide_end: f64) -> Value {
    let (low2, high2) = if wide_second {
        (20., 20000.)
    } else {
        (200., 12000.)
    };
    let (low, high) = if wide_cutoff {
        (20., 20000.)
    } else {
        (80., 8000.)
    };
    json!({"version":1,"mappings":[
        {"macro":1,"target":"forge.filter1.cutoff","start":low,"end":high},
        {"macro":2,"target":"forge.filter2.cutoff","start":low2,"end":high2},
        {"macro":3,"target":"forge.osc1.pos","start":0.0,"end":1.0},
        {"macro":4,"target":"forge.osc2.pos","start":0.0,"end":1.0},
        {"macro":5,"target":"forge.osc1.level","start":0.0,"end":1.0},
        {"macro":6,"target":"forge.osc2.level","start":0.0,"end":1.0},
        {"macro":7,"target":"forge.glide.time","start":0.0,"end":glide_end}
    ]})
}

// Only recognize complete stock layouts. Never infer ownership from one
// knob on a custom rack, or change a saved mapping while opening a project.
fn stock_ranges(mapping: &Value) -> Option<(bool, bool, f64)> {
    let wide = mapping["mappings"][0]["start"].as_f64()? == 20.;
    let second = mapping["mappings"][1]["start"].as_f64()? == 20.;
    let end = mapping["mappings"][6]["end"].as_f64()?;
    ((end == DEFAULT_GLIDE_END || end == FULL_GLIDE_END)
        && mapping == &stock_mappings(wide, second, end))
        .then_some((wide, second, end))
}

/// On a recognized stock layout only, a stored manual value different
/// from the previous patch's exact f32 inverse owns its own base. Never
/// rescale a lane, even if it happens to pass through the patch value.
fn protected_macros(track: &Track, stock: bool, rack: &MusicRack) -> Result<[bool; 8]> {
    use rizz_engine::rack::macro_lanes;
    let mut protected = [false; 8];
    for lane in macro_lanes::Lanes::read(track)
        .map_err(anyhow::Error::msg)?
        .lanes
    {
        let index = macro_lanes::index(&lane.target).map_err(anyhow::Error::msg)?;
        protected[index] = true;
    }
    if stock && let Some(slot) = track.native_instrument() {
        let inputs = RackInputs::read(track)
            .map_err(anyhow::Error::msg)?
            .context("Missing Forge rack")?;
        let previous = rizz_engine::forge_live::patch_parameters(&slot.patch_json);
        for i in 0..7 {
            let (_, start, end) = inputs
                .single_control(i + 1)
                .context("Invalid stock Forge mapping")?;
            protected[i] |= !(start..=end).contains(&previous[i])
                || rack.macros[i] != ((previous[i] - start) / (end - start)) as f32;
        }
    }
    Ok(protected)
}

fn install_default_rack(doc: &Document, owner: TrackId, macros: [f32; 8]) -> Result<Document> {
    let track = doc.track(owner).context("Missing Forge track")?;
    let mut data: Map<String, Value> =
        serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))?;
    if !data.contains_key(MusicRack::KEY) && !data.contains_key(RACK_KEY) {
        data.insert(
            MusicRack::KEY.into(),
            serde_json::to_value(default_rack(macros))?,
        );
        data.insert(RACK_KEY.into(), default_mappings(DEFAULT_GLIDE_END));
    }
    let replacement = pack(track, data);
    RackInputs::read(&replacement).map_err(anyhow::Error::msg)?;
    replace_track(doc, owner, replacement)
}

/// Speculative renders use exactly the same stock base edits as Apply,
/// without mutating the session snapshot or the saved rack.
pub fn preview_rack(track: &Track, patch: &str) -> Result<Option<RackInputs>, String> {
    let updated = live::patch_rack(track, patch).map_err(|e| e.to_string())?;
    RackInputs::read(updated.as_ref().unwrap_or(track))
}

fn set_macro(doc: &Document, owner: TrackId, index: usize, value: f32) -> Result<Document> {
    ensure!(index < 8, "Forge macro must be 1–8");
    ensure!((0.0..=1.0).contains(&value), "Forge macro must be 0–1");
    let track = doc.track(owner).context("Missing Forge track")?;
    let mappings = Mappings::read(track)
        .map_err(anyhow::Error::msg)?
        .context("Forge track has no macro mappings")?;
    ensure!(
        mappings.uses(index),
        "Macro {} is not mapped to a Forge control",
        index + 1
    );
    let mut rack = MusicRack::read(track)
        .map_err(anyhow::Error::msg)?
        .context("Forge track has no macro rack")?;
    if rack.macros[index] == value {
        return Ok(doc.clone());
    }
    rack.macros[index] = value;
    let mut data: Map<String, Value> =
        serde_json::from_str(track.passthrough().as_json().unwrap_or("{}"))?;
    data.insert(MusicRack::KEY.into(), serde_json::to_value(&rack)?);
    let replacement = pack(track, data);
    RackInputs::read(&replacement).map_err(anyhow::Error::msg)?;
    replace_track(doc, owner, replacement)
}

struct Codec;

impl ParamCodec for Codec {
    fn models_number(&self, ty: &str, key: &str) -> bool {
        rizz_core::BuiltinKind::from_type_str(ty)
            .is_some_and(|kind| rizz_dsp::builtin_params(kind).iter().any(|p| p.key == key))
    }

    fn choices(&self, ty: &str, key: &str) -> Option<&'static [&'static str]> {
        let desc = rizz_dsp::builtin_params(rizz_core::BuiltinKind::from_type_str(ty)?)
            .iter()
            .find(|p| p.key == key)?;
        desc.is_discrete().then_some(desc.choices)
    }
}

struct Work {
    source: PathBuf,
    original: Document,
    edited: Document,
    owner: TrackId,
    new_slot: NativeInstrumentSlot,
    input: PrintInput,
    rate: u32,
}

enum PrintInput {
    Assignment,
    Midi,
    Reprint {
        old: NativeInstrumentSlot,
        patch: Option<(Value, bool)>,
    },
}

fn check_budget(frames: i64) -> Result<(), String> {
    let bytes = (frames as u64)
        .checked_mul(8)
        .and_then(|n| n.checked_add(4096))
        .ok_or("Forge print is too large")?;
    if bytes > PRINT_LIMIT {
        return Err(format!(
            "Forge print exceeds 64 MiB ({:.1} MiB)",
            bytes as f64 / f64::from(1 << 20)
        ));
    }
    Ok(())
}

fn render_forge(work: Work) -> Result<PreparedForge, String> {
    let dsp = DspProcessorFactory::new();
    let codec = Codec;
    let host = rizzdaw_cli::forge::ProjectForge::new(&work.source, &codec, &dsp);
    let (next, receipt) = match work.input {
        PrintInput::Midi => retained::stage(
            &host,
            &work.original,
            &work.edited,
            work.owner,
            work.new_slot,
        )
        .map_err(|e| format!("Edit Forge MIDI: {e:#}"))?,
        PrintInput::Assignment => {
            let plan = host
                .plan_conversion(&work.edited, work.owner, &work.new_slot, work.rate)
                .map_err(|e| e.to_string())?;
            check_budget(plan.span().frames)?;
            host.stage_conversion(&work.edited, work.owner, work.new_slot, work.rate)
                .map_err(|e| e.to_string())?
        }
        PrintInput::Reprint { old, patch } => {
            if !old.enabled {
                return Err("Enable Forge before editing its print".into());
            }
            let original = opaque_document(&work.original, work.owner, &old)?;
            let edited = opaque_document(&work.edited, work.owner, &old)?;
            let score = rizzdaw_cli::forge::RecipeScore::read(&host, &original, work.owner, &old)
                .map_err(|e| e.to_string())?;
            let plan = score
                .plan(&host, &edited, &work.new_slot)
                .map_err(|e| e.to_string())?;
            check_budget(plan.span().frames)?;
            if let Some((body, replace)) = patch {
                // Use the typed track, including any staged post-instrument Grit
                // change. stage_patch verifies the old backing and pins both WAVs.
                host.stage_patch(&work.edited, work.owner, old.id, &body, replace)
                    .map_err(|e| format!("Verify Forge source and stage patch: {e}"))?
            } else {
                // The edited rack changes the render key. Only RecipeScore can
                // validate the old rack while rendering the new one.
                score
                    .stage(&host, &edited, &work.new_slot)
                    .map_err(|e| e.to_string())?
            }
        }
    };
    let (media_id, clip) = {
        let track = next
            .track(work.owner)
            .ok_or("Forge conversion lost its track")?;
        let [wrapper] = track.clips() else {
            return Err("Forge conversion did not produce exactly one print".into());
        };
        (wrapper.media(), wrapper.id())
    };
    let media = (**next
        .media()
        .get(&media_id)
        .ok_or("Forge conversion lost its media reference")?)
    .clone();
    let path =
        match resolve_verified_media(&media, Some(&work.source)).map_err(|e| e.to_string())? {
            MediaLocation::Relative(path) | MediaLocation::Absolute(path) => path,
            MediaLocation::Missing => return Err("Forge print file is missing".into()),
        };
    let output = VerifiedSnapshot::capture(&path, &media, PRINT_LIMIT)
        .and_then(|snapshot| {
            snapshot.import(ImportOptions {
                media_id: Some(media_id),
                engine_rate: Some(work.rate),
                cache: None,
                peaks: None,
            })
        })
        .map_err(|e| format!("Decode Forge print: {e}"))?;
    Ok(PreparedForge {
        receipt,
        doc: next,
        media,
        clip,
        output,
    })
}

impl DocumentController {
    /// Read-only source check for directing the user to Browser's first
    /// assignment. Not permission to edit: the chosen preset still goes
    /// through `assign_live_preset` and full document/codec verification.
    pub fn check_forge_assignment(&self, track: TrackId) -> Result<()> {
        let owner = self.project().track(track).context("Select a MIDI track")?;
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !has_forge(owner) && !live::checked_marker(owner)?,
            "Existing Forge data"
        );
        ensure!(!self.track_locked(track)?, "Unlock the track first");
        rizz_engine::freeze::ensure_editable(owner).map_err(anyhow::Error::msg)?;
        retained::check_assignment(owner)
    }

    fn ensure_forge_editable(&mut self, track: TrackId) -> Result<()> {
        ensure!(
            self.forge_job.is_none(),
            "Another Forge print is still rendering"
        );
        ensure!(!self.history.in_gesture(), "Finish the current edit first");
        ensure!(
            self.extensions.newer_schema.is_none(),
            "Newer project is read-only"
        );
        ensure!(
            !self.plugin_changes_pending(),
            "Finish pending plugin edits first"
        );
        ensure!(!self.track_locked(track)?, "Unlock the track first");
        self.audio.ensure_ready()?;
        let source = self
            .project()
            .track(track)
            .context("Select a Forge track first")?;
        rizz_engine::freeze::ensure_editable(source).map_err(anyhow::Error::msg)
    }

    /// Live MIDI edits commit immediately, without a print job. Use the
    /// document revision to distinguish a committed edit from a no-op.
    /// Legacy conversion and verified reprint jobs commit only on completion.
    pub fn start_forge_edit(&mut self, track: TrackId, edit: ForgeEdit) -> Result<()> {
        self.ensure_forge_editable(track)?;
        let source_track = self
            .project()
            .track(track)
            .context("Select a Forge track first")?;
        let live = live::checked_marker(source_track)?;
        if live {
            ensure!(
                source_track.native_instrument().is_some(),
                "Unverified live Forge instrument · original preserved"
            );
        }
        let current = read_forge_slot(source_track).map_err(anyhow::Error::msg)?;
        let mut edited = (**self.project()).clone();
        let mut patch = None;
        let mut selection = None;
        let (old_slot, new_slot, label) = match edit {
            ForgeEdit::ApplyDraft(request) => {
                let slot = current.context("Track has no Forge instrument")?;
                ensure!(
                    request.target.track == track
                        && request.target.slot == slot.id
                        && request.target.revision == self.document_revision(),
                    "The project changed. Reopen Forge to edit this track."
                );
                ensure!(slot.enabled, "Enable Forge before editing its patch");
                ensure!(!slot.opaque, "Unverified Forge sources cannot be reprinted");
                let previous = (!request.replace).then_some(slot.patch_json.as_str());
                let patch_json = rizzdaw_cli::forge_edit::patch(previous, &request.body)
                    .map_err(anyhow::Error::msg)?;
                // Stage the local insert before adjusting mapped bases.
                if let Some(grit) = request.grit
                    && let Some(updated) = rizzdaw_cli::forge_edit::shaper_grit(source_track, grit)
                        .map_err(anyhow::Error::msg)?
                    && updated.devices() != source_track.devices()
                {
                    edited = replace_track(&edited, track, updated)?;
                } else if patch_json == slot.patch_json {
                    return Ok(());
                }
                let mut new_slot = slot.slot();
                new_slot.patch_json = patch_json;
                selection = request.body["preset"].as_str().map(str::to_owned);
                patch = Some((request.body, request.replace));
                (Some(slot.slot()), new_slot, "Apply Forge draft".to_owned())
            }
            ForgeEdit::ApplyPreset { preset } => {
                let factory = factory_preset(&preset).map_err(anyhow::Error::msg)?;
                selection = Some(factory.name.to_owned());
                if let Some(slot) = current {
                    ensure!(slot.enabled, "Enable Forge before applying a preset");
                    ensure!(!slot.opaque, "Unverified Forge sources cannot be reprinted");
                    let patch_json = rizzdaw_cli::forge_edit::patch(
                        Some(&slot.patch_json),
                        &json!({"preset":preset}),
                    )
                    .map_err(anyhow::Error::msg)?;
                    edited = live::factory_rack(&edited, track, &patch_json)?;
                    let mut new_slot = slot.slot();
                    new_slot.patch_json = patch_json;
                    (
                        Some(slot.slot()),
                        new_slot,
                        format!("Apply Forge preset {preset}"),
                    )
                } else {
                    retained::check_assignment(source_track)?;
                    let patch_json =
                        rizzdaw_cli::forge_edit::patch(None, &json!({"preset":preset}))
                            .map_err(anyhow::Error::msg)?;
                    edited = live::factory_rack(&edited, track, &patch_json)?;
                    (
                        None,
                        NativeInstrumentSlot {
                            id: DeviceId::new(),
                            enabled: true,
                            patch_json,
                        },
                        format!("Apply Forge preset {preset}"),
                    )
                }
            }
            ForgeEdit::SetPatchValue { key, value } => {
                let slot = current.context("Track has no Forge instrument")?;
                ensure!(slot.enabled, "Enable Forge before editing its patch");
                ensure!(!slot.opaque, "Unverified Forge sources cannot be reprinted");
                ensure!((0.0..=1.0).contains(&value), "Forge control must be 0–1");
                let body = json!({"set":{key.clone():value}});
                let patch_json = rizzdaw_cli::forge_edit::patch(Some(&slot.patch_json), &body)
                    .map_err(anyhow::Error::msg)?;
                patch = Some((body, false));
                if patch_json == slot.patch_json {
                    return self.audio.ensure_ready();
                }
                let mut new_slot = slot.slot();
                new_slot.patch_json = patch_json;
                (Some(slot.slot()), new_slot, format!("Adjust Forge {key}"))
            }
            ForgeEdit::SetMacro { index, value } => {
                let slot = current.context("Track has no Forge instrument")?;
                ensure!(slot.enabled, "Enable Forge before editing macros");
                ensure!(!slot.opaque, "Unverified Forge sources cannot be reprinted");
                edited = set_macro(&edited, track, index, value)?;
                if edited == **self.project() {
                    return self.audio.ensure_ready();
                }
                (
                    Some(slot.slot()),
                    slot.slot(),
                    format!("Adjust Forge macro {}", index + 1),
                )
            }
        };

        if patch.is_some()
            && let Some(updated) = live::patch_rack(
                edited.track(track).context("Missing Forge track")?,
                &new_slot.patch_json,
            )?
        {
            edited = replace_track(&edited, track, updated)?;
            // The original print belongs to the original rack. Reuse the
            // verified RecipeScore path for a combined patch + rack edit.
            patch = None;
        }
        if live {
            let name = selection
                .as_deref()
                .map_or(live::NameEdit::Keep, live::NameEdit::Select);
            return self.commit_live_named(edited, track, new_slot, label, name);
        }
        let input = match old_slot {
            None => PrintInput::Assignment,
            Some(old) => PrintInput::Reprint { old, patch },
        };
        self.queue_forge_edit(track, edited, new_slot, input, label)
    }

    fn queue_forge_edit(
        &mut self,
        track: TrackId,
        edited: Document,
        new_slot: NativeInstrumentSlot,
        input: PrintInput,
        label: String,
    ) -> Result<()> {
        let work = Work {
            source: self.source.clone(),
            original: (**self.project()).clone(),
            edited,
            owner: track,
            new_slot,
            input,
            rate: self.audio.map.sample_rate(),
        };
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("rune-forge-print".into())
            .spawn(move || {
                let outcome = render_forge(work);
                let _ = tx.send(outcome);
            })
            .context("starting Forge print worker")?;
        self.forge_job = Some(ForgeJob {
            rx,
            original: self.project().clone(),
            source: self.source.clone(),
            revision: self.document_revision(),
            track,
            label,
        });
        Ok(())
    }

    pub fn forge_edit_active(&self) -> bool {
        self.forge_job.is_some()
    }

    pub fn cancel_forge_edit(&mut self) {
        self.forge_job = None;
    }

    pub fn poll_forge_edit(&mut self) -> ForgeEditPoll {
        enum Outcome {
            Empty,
            Failed(String),
            Ready(Box<PreparedForge>),
        }
        let Some(pending) = &self.forge_job else {
            return ForgeEditPoll::None;
        };
        // A gesture can begin without advancing the revision. Leave the
        // result (including its receipt) queued until it has its own undo.
        if self.history.in_gesture() {
            return ForgeEditPoll::Running;
        }
        let outcome = match pending.rx.try_recv() {
            Ok(Ok(prepared)) => Outcome::Ready(Box::new(prepared)),
            Ok(Err(error)) => Outcome::Failed(error),
            Err(mpsc::TryRecvError::Empty) => Outcome::Empty,
            Err(mpsc::TryRecvError::Disconnected) => {
                Outcome::Failed("Forge print worker stopped".into())
            }
        };
        if matches!(outcome, Outcome::Empty) {
            return ForgeEditPoll::Running;
        }
        let Some(pending) = self.forge_job.take() else {
            return ForgeEditPoll::Finished(Err("Forge print state disappeared".into()));
        };
        let result = match outcome {
            Outcome::Ready(prepared) => self.finish_forge_edit(pending, *prepared),
            Outcome::Failed(error) => Err(error),
            Outcome::Empty => Err("Forge print worker stopped".into()),
        };
        ForgeEditPoll::Finished(result)
    }

    fn finish_forge_edit(
        &mut self,
        pending: ForgeJob,
        prepared: PreparedForge,
    ) -> Result<ForgeEditDone, String> {
        let result = (|| -> Result<ForgeEditDone> {
            ensure!(
                self.document_revision() == pending.revision
                    && Arc::ptr_eq(self.project(), &pending.original)
                    && self.source == pending.source,
                "Project changed while Forge rendered · print discarded"
            );
            let next = Arc::new(prepared.doc);
            let rate = self.audio.map.sample_rate();
            let media = prepared.media;
            project::admission(&next, rate, self.source())?;
            let frames = media.length_frames();
            let engine_frames = if rate == media.native_rate() {
                0
            } else {
                frames
                    .checked_mul(u64::from(rate))
                    .context("Conversion too large")?
                    .div_ceil(u64::from(media.native_rate()))
            };
            let cost = frames
                .checked_add(engine_frames)
                .and_then(|n| n.checked_mul(4 * u64::from(media.channels())))
                .context("Forge print too large")?;
            let remaining = self
                .import_remaining
                .checked_sub(cost)
                .context("Resident audio budget exhausted")?;
            ensure!(
                prepared.receipt.current(),
                "Forge media changed during render · print discarded"
            );
            self.audio
                .cache
                .insert_native(media.id(), prepared.output.native.clone());
            if let Some(resampled) = &prepared.output.resampled {
                self.audio.cache.insert(media.id(), resampled.clone());
            }
            if let Err(error) = self.audio.rebuild(&next) {
                self.audio.cache.evict(media.id());
                return Err(error);
            }
            self.warnings
                .extend(prepared.output.warnings.iter().map(ToString::to_string));
            self.import_remaining = remaining;
            self.history.push(pending.label.clone(), next);
            prepared.receipt.keep();
            Ok(ForgeEditDone {
                track: pending.track,
                clip: prepared.clip,
                media: media.id(),
                label: pending.label,
                path: prepared.output.path.clone(),
                peaks: prepared.output.peaks.clone(),
            })
        })();
        result.map_err(|e| format!("{e:#}"))
    }

    /// Toggle the source selector. Only legacy prints have a backing WAV.
    pub fn set_forge_enabled(&mut self, track: TrackId, enabled: bool) -> Result<()> {
        let current = self
            .project()
            .track(track)
            .context("Select a Forge track")?;
        let view = read_forge_slot(current)
            .map_err(anyhow::Error::msg)?
            .context("Track has no Forge instrument")?;
        if view.enabled == enabled {
            return self.audio.ensure_ready();
        }
        if live::checked_marker(current)? {
            ensure!(!view.opaque, "Cannot toggle an unverified live instrument");
            // A direct MIDI lane has no backing WAV. Older saves may already
            // be disabled; allow those to return through normal verification.
            ensure!(
                enabled,
                "PRINT unavailable: no verified audio print. Live MIDI remains active."
            );
            let mut slot = view.slot();
            slot.enabled = true;
            self.ensure_forge_editable(track)?;
            return self.commit_live_edit(
                (**self.project()).clone(),
                track,
                slot,
                "Enable Forge".into(),
            );
        }
        if !view.opaque {
            let mut slot = view.slot();
            slot.enabled = enabled;
            return self.edit(EditCommand::SetNativeInstrument {
                track,
                slot: Some(slot),
            });
        }
        let mut data: Map<String, Value> =
            serde_json::from_str(current.passthrough().as_json().unwrap_or("{}"))?;
        let value = wire_slot(&NativeInstrumentSlot {
            id: view.id,
            enabled,
            patch_json: view.patch_json.clone(),
        })
        .map_err(anyhow::Error::msg)?;
        data.insert(FORGE_KEY.into(), value);
        let replacement = pack(current, data);
        let next = Arc::new(replace_track(self.project(), track, replacement)?);
        self.audio.rebuild(&next)?;
        self.history.push(
            if enabled {
                "Enable Forge"
            } else {
                "Disable Forge"
            },
            next,
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rizz_core::ProjectId;
    use std::fs;
    use std::time::Duration;

    struct Folder(PathBuf);
    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn folder(label: &str) -> Result<Folder> {
        let path = std::env::temp_dir().join(format!("rune-forge-{label}-{}", ProjectId::new()));
        fs::create_dir(&path)?;
        Ok(Folder(path))
    }

    fn midi_file(dir: &Path) -> Result<PathBuf> {
        let path = dir.join("phrase.mid");
        // Type 1, 480 PPQ, two bars including silence, one C4 quarter note.
        let raw = b"MThd\0\0\0\x06\0\x01\0\x02\x01\xe0MTrk\0\0\0\x05\x9e\0\xff\x2f\0MTrk\0\0\0\x0d\x81\x70\x92\x40\x60\x83\x60\x40\0\0\xff\x2f\0";
        fs::write(&path, raw)?;
        Ok(path)
    }

    fn finish(ctl: &mut DocumentController) -> Result<ForgeEditDone> {
        for _ in 0..2_000 {
            match ctl.poll_forge_edit() {
                ForgeEditPoll::Finished(result) => return result.map_err(anyhow::Error::msg),
                ForgeEditPoll::Running => std::thread::sleep(Duration::from_millis(2)),
                ForgeEditPoll::None => anyhow::bail!("Forge job disappeared"),
            }
        }
        anyhow::bail!("Forge job did not finish")
    }

    // Requeue the actual completed worker result so polling, cancellation and
    // file replacement below never depend on racing the render thread.
    fn ready(ctl: &mut DocumentController) -> Result<(PathBuf, MediaId)> {
        let job = ctl.forge_job.as_mut().context("Missing Forge job")?;
        let prepared = job
            .rx
            .recv_timeout(Duration::from_secs(30))?
            .map_err(anyhow::Error::msg)?;
        let result = (prepared.output.path.clone(), prepared.media.id());
        let (tx, rx) = mpsc::channel();
        job.rx = rx;
        tx.send(Ok(prepared))
            .map_err(|_| anyhow::anyhow!("Cannot queue Forge result"))?;
        Ok(result)
    }

    fn assert_audible(ctl: &DocumentController) -> Result<()> {
        use rizz_engine::{EngineConfig, MediaCacheProvider, NoPlugins, OfflineRenderer, compile};
        let rate = ctl.render_rate();
        let plan = compile(
            ctl.project(),
            &MediaCacheProvider::new(ctl.audio.cache.clone()),
            &DspProcessorFactory::new(),
            &NoPlugins,
            EngineConfig::new(rate, 256),
        )
        .map_err(|e| anyhow::anyhow!("{:?}", e.errors))?;
        let (l, r) = OfflineRenderer::new(Arc::new(plan), 256)?.render(rate as usize * 2);
        assert!(l.iter().chain(&r).any(|x| x.abs() > 1e-5));
        Ok(())
    }

    #[test]
    fn live_midi_refuses_print_without_silencing_or_history() -> Result<()> {
        let dir = folder("live-print")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        let clip = ctl.project().track(track).unwrap().clips()[0].clone();
        ctl.insert_note(&clip, 0, 60, 240, 100)?;
        assert_audible(&ctl)?;
        let before = ctl.project().clone();
        let depth = ctl.undo_stack().undo_len();
        let err = ctl.set_forge_enabled(track, false).unwrap_err();
        assert!(err.to_string().contains("PRINT unavailable"));
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert_eq!(depth, ctl.undo_stack().undo_len());
        assert_audible(&ctl)?;
        assert_audible(&DocumentController::open(ctl.save_copy()?, true)?)
    }

    #[test]
    fn backing_print_stays_audible_after_toggle_history_and_reopen() -> Result<()> {
        let dir = folder("backed-print")?;
        let (mut ctl, print, _) = draft_fixture(&dir.0)?;
        ctl.set_forge_enabled(print.track, false)?;
        assert_audible(&ctl)?;
        assert!(ctl.undo()?);
        assert!(ctl.redo()?);
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(
            !reopened
                .project()
                .track(print.track)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        assert_audible(&reopened)?;
        reopened.set_forge_enabled(print.track, true)?;
        assert_audible(&reopened)
    }

    fn draft_fixture(
        dir: &Path,
    ) -> Result<(DocumentController, ForgeEditDone, rizz_vm::forge::Request)> {
        use rizz_vm::forge::{Draft, Mapping, Target};

        let source = DocumentController::create(&dir.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(source, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_midi(track, &midi_file(dir)?)?;
        ctl.start_forge_edit(
            track,
            ForgeEdit::ApplyPreset {
                preset: rizz_dsp::forge::presets::ALL[0].name.into(),
            },
        )?;
        let print = finish(&mut ctl)?;
        ctl.insert_builtin(
            rizz_core::edit::DeviceTarget::Track(track),
            0,
            rizz_core::BuiltinKind::Shaper,
        )?;
        let slot = ctl
            .project()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap();
        let target = Target {
            track,
            slot: slot.id,
            revision: ctl.document_revision(),
        };
        let mut draft = Draft::new(target, serde_json::from_str(&slot.patch_json)?)
            .map_err(anyhow::Error::msg)?;
        draft
            .set("filter1.resonance", json!(0.375))
            .map_err(anyhow::Error::msg)?;
        draft
            .performance(
                &Mapping {
                    label: "Grit".into(),
                    key: "filter1.drive".into(),
                },
                9.,
            )
            .map_err(anyhow::Error::msg)?;
        Ok((ctl, print, draft.request().unwrap()))
    }

    #[test]
    fn completed_draft_waits_for_an_independent_undo_entry() -> Result<()> {
        let dir = folder("draft-gesture")?;
        let (mut ctl, original, request) = draft_fixture(&dir.0)?;
        let before = ctl.project().clone();
        let depth = ctl.history.undo_len();
        ctl.start_forge_edit(original.track, ForgeEdit::ApplyDraft(request))?;
        let (path, media) = ready(&mut ctl)?;
        ctl.begin_gesture("Unrelated control");
        assert!(matches!(ctl.poll_forge_edit(), ForgeEditPoll::Running));
        assert!(path.is_file() && ctl.native_audio(media).is_none());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        ctl.end_gesture();
        assert_eq!(finish(&mut ctl)?.media, media);
        assert_eq!(ctl.history.undo_len(), depth + 1);
        assert_eq!(ctl.history.undo_label(), Some("Apply Forge draft"));
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(path.is_file(), "redo still owns the accepted print");
        Ok(())
    }

    #[test]
    fn cancelling_completed_draft_reclaims_only_the_new_print() -> Result<()> {
        let dir = folder("draft-cancel")?;
        let (mut ctl, original, request) = draft_fixture(&dir.0)?;
        let before = ctl.project().clone();
        let revision = ctl.document_revision();
        ctl.start_forge_edit(original.track, ForgeEdit::ApplyDraft(request))?;
        let (path, media) = ready(&mut ctl)?;
        assert!(path.is_file());
        ctl.cancel_forge_edit();
        assert!(!path.exists());
        assert!(original.path.is_file());
        assert!(ctl.native_audio(media).is_none());
        assert_eq!(ctl.document_revision(), revision);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rack_reprint_never_deletes_a_substituted_file_on_cancellation() -> Result<()> {
        let dir = folder("rack-cancel")?;
        let (mut ctl, original, _) = draft_fixture(&dir.0)?;
        let before = ctl.project().clone();
        let track = original.track;
        let rack = forge_rack(before.track(track).unwrap())
            .map_err(anyhow::Error::msg)?
            .context("missing rack")?;
        let value = if rack.macros[0] < 0.5 { 0.75 } else { 0.25 };
        ctl.start_forge_edit(track, ForgeEdit::SetMacro { index: 0, value })?;
        let (path, media) = ready(&mut ctl)?;
        let displaced = dir.0.join("displaced.wav");
        fs::rename(&path, &displaced)?;
        fs::write(&path, b"replacement owned by someone else")?;
        ctl.cancel_forge_edit();
        assert_eq!(fs::read(&path)?, b"replacement owned by someone else");
        assert!(original.path.is_file() && displaced.is_file());
        assert!(ctl.native_audio(media).is_none());
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn completed_draft_rejects_same_bytes_on_a_replaced_inode() -> Result<()> {
        for replace_input in [false, true] {
            let dir = folder("draft-substitution")?;
            let (mut ctl, original, request) = draft_fixture(&dir.0)?;
            let before = ctl.project().clone();
            let revision = ctl.document_revision();
            let remaining = ctl.import_remaining;
            ctl.start_forge_edit(original.track, ForgeEdit::ApplyDraft(request))?;
            let (path, media) = ready(&mut ctl)?;
            let target = if replace_input { &original.path } else { &path };
            // Admission checks content, so only the pending receipt can catch
            // this identical copy replacing the verified input or output.
            let copy = dir.0.join("replacement.wav");
            fs::copy(target, &copy)?;
            fs::rename(&copy, target)?;
            let error = finish(&mut ctl).unwrap_err();
            assert!(error.to_string().contains("Forge media changed"), "{error}");
            assert!(target.is_file(), "never remove the replacement");
            assert_eq!(path.exists(), !replace_input);
            assert!(ctl.native_audio(media).is_none());
            assert_eq!(ctl.import_remaining, remaining);
            assert_eq!(ctl.document_revision(), revision);
            assert!(Arc::ptr_eq(&before, ctl.project()));
        }
        Ok(())
    }

    #[test]
    fn draft_applies_patch_and_grit_in_one_verified_undo_step() -> Result<()> {
        let dir = folder("draft")?;
        let (mut ctl, original, mut request) = draft_fixture(&dir.0)?;
        let owner = original.track;
        let before = ctl.project().clone();
        let sources = ctl.forge_midi_sources(owner)?;
        let old = before.track(owner).unwrap();
        let rack = forge_rack(old).map_err(anyhow::Error::msg)?.unwrap();
        let insert = old.devices()[0].id();
        assert_ne!(old.devices()[0].params().get("drive_db"), Some(18.));
        ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request.clone()))?;
        assert!(ctl.forge_edit_active());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let result = finish(&mut ctl)?;
        assert_eq!(result.clip, original.clip);
        assert_ne!(result.media, original.media);
        assert!(result.path.is_file() && original.path.is_file());
        assert!(ctl.native_audio(result.media).is_some());
        let after = ctl.project().clone();
        assert_eq!(ctl.forge_midi_sources(owner)?, sources);
        let track = after.track(owner).unwrap();
        let slot = track.native_instrument().unwrap();
        assert_eq!(slot.id, request.target.slot);
        assert!(slot.enabled);
        assert_eq!(track.clips()[0].media(), result.media);
        assert_eq!(
            patch_control(&slot.patch_json, "filter1.resonance"),
            Some(0.375)
        );
        assert_eq!(patch_control(&slot.patch_json, "filter1.drive"), Some(0.25));
        assert_eq!(track.devices()[0].id(), insert);
        assert_eq!(track.devices()[0].params().get("drive_db"), Some(18.));
        assert_eq!(forge_rack(track).map_err(anyhow::Error::msg)?, Some(rack));

        // An exact replay with a fresh binding is an explicit no-op.
        request.target.revision = ctl.document_revision();
        ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request.clone()))?;
        assert!(!ctl.forge_edit_active());
        assert_eq!(ctl.document_revision(), request.target.revision);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &after));
        // Same document pointer after redo, but the editor lease is stale.
        assert!(
            ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request))
                .is_err()
        );
        assert!(!ctl.forge_edit_active());
        Ok(())
    }

    #[test]
    fn explicit_preset_restores_manual_oscillator_level_in_one_edit() -> Result<()> {
        let dir = folder("preset-manual-level")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Ballast")?;
        ctl.start_forge_edit(
            id,
            ForgeEdit::SetMacro {
                index: 4,
                value: 0.,
            },
        )?;
        let muted = ctl.project().clone();
        assert_eq!(ctl.music_rack(id)?.unwrap().macros[4], 0.);
        ctl.assign_live_preset(id, "Gold Finch")?;
        let level = ctl.music_rack(id)?.unwrap().macros[4];
        let patch = rizz_dsp::forge::presets::find("Gold Finch")
            .unwrap()
            .patch_json();
        assert!(level > 0.);
        assert_eq!(
            level,
            rizz_engine::forge_live::patch_parameters(&patch)[4] as f32
        );
        assert!(ctl.undo()? && Arc::ptr_eq(&muted, ctl.project()));
        assert!(ctl.redo()?);
        assert_eq!(ctl.music_rack(id)?.unwrap().macros[4], level);
        Ok(())
    }

    #[test]
    fn factory_range_all_presets_reach_their_manual_bases() -> Result<()> {
        let dir = folder("factory-ranges")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].id();
        let mut expanded = [0, 0];
        for preset in rizz_dsp::forge::presets::ALL {
            let patch = preset.patch_json();
            let doc = live::factory_rack(ctl.project(), id, &patch)?;
            let track = doc.track(id).unwrap();
            let inputs = RackInputs::read(track)
                .map_err(anyhow::Error::msg)?
                .unwrap();
            let knobs = MusicRack::read(track)
                .map_err(anyhow::Error::msg)?
                .unwrap()
                .macros;
            let bases = rizz_engine::forge_live::patch_parameters(&patch);
            for i in 0..7 {
                let (_, start, end) = inputs.single_control(i + 1).unwrap();
                let actual = start + (end - start) * f64::from(knobs[i]);
                assert!(
                    (actual - bases[i]).abs() <= f64::from(f32::EPSILON) * 0.5,
                    "{} M{}: {actual} vs {}",
                    preset.name,
                    i + 1,
                    bases[i]
                );
            }
            expanded[0] += usize::from(inputs.single_control(1).unwrap().2 == 1.);
            expanded[1] += usize::from(inputs.single_control(7).unwrap().2 == 1.);
        }
        assert_eq!(expanded, [13, 1]);
        Ok(())
    }

    #[test]
    fn factory_range_replacement_guards_automation_and_preserves_reopen() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};
        let dir = folder("factory-range-history")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Ballast")?;
        ctl.edit_rack_macro_lane(
            id,
            1,
            None,
            Some(Point {
                tick: 0,
                value: 0.45,
                shape: Shape::Step,
            }),
        )?;
        let automated = ctl.project().clone();
        assert!(ctl.assign_live_preset(id, "Scoreboard").is_err());
        assert!(Arc::ptr_eq(&automated, ctl.project()));
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        ctl.assign_live_preset(id, "Scoreboard")?;
        let after = ctl.project().clone();
        assert_eq!(ctl.music_rack(id)?.unwrap().macros[0], 0.96);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()? && Arc::ptr_eq(&after, ctl.project()));
        ctl.assign_live_preset(id, "Long Chute")?;
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        let track = reopened.project().track(id).unwrap();
        let inputs = RackInputs::read(track)
            .map_err(anyhow::Error::msg)?
            .unwrap();
        assert_eq!(inputs.single_control(1).unwrap().2, 1.);
        assert_eq!(inputs.single_control(7).unwrap().2, 1.);
        let rack = reopened.music_rack(id)?.unwrap();
        assert_eq!(rack.macros[6], 0.14);
        assert_eq!(rack.macros, ctl.music_rack(id)?.unwrap().macros);
        Ok(())
    }

    #[test]
    fn live_factory_replacement_follows_custom_oscillator_mapping() -> Result<()> {
        let dir = folder("custom-mapping")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Ballast")?;
        let track = ctl.project().track(id).unwrap();
        let slot = track.native_instrument().unwrap().clone();
        let mut data = fields(track).map_err(anyhow::Error::msg)?;
        data.get_mut(MusicRack::KEY).unwrap()["macros"][5] = json!(0.75);
        data.get_mut(RACK_KEY).unwrap()["mappings"] = json!([
            {"macro":6,"target":"forge.osc1.level","start":0,"end":1}
        ]);
        let custom = replace_track(ctl.project(), id, pack(track, data))?;
        ctl.commit_live_edit(custom, id, slot, "Custom mapping".into())?;
        let before = ctl.project().clone();
        ctl.assign_live_preset(id, "Wobble 1/8T")?;
        let after = ctl.project().clone();
        assert_eq!(ctl.music_rack(id)?.unwrap().macros[5], 0.45);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()? && Arc::ptr_eq(&after, ctl.project()));
        Ok(())
    }

    #[test]
    fn live_preset_identity_survives_custom_reopen_and_failed_replacement() -> Result<()> {
        let dir = folder("live-preset")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let owner = ctl.project().tracks()[0].id();
        let clip = ctl.import_midi(owner, &midi_file(&dir.0)?)?;
        ctl.assign_live_preset(owner, "Wobble 1/8T")?;
        let track = ctl.project().track(owner).unwrap();
        let original = track.native_instrument().unwrap();
        let dsp = DspProcessorFactory::new();
        let codec = rizzdaw_cli::forge::ProjectForge::new(ctl.source(), &Codec, &dsp);
        let mut saved =
            rizz_persist::project::to_json_value(ctl.project(), ctl.extensions(), &codec)?;
        let name = "My missing reed";
        let wire = &mut saved["project"]["tracks"][0][FORGE_KEY];
        let label = wire["patch"]
            .get_mut("preset")
            .context("expected factory label")?;
        assert_eq!(label.as_str(), Some("Wobble 1/8T"));
        *label = json!(name);
        wire["patch"]["set"]["osc1.pos"] = json!(0.125);
        let custom = dir.0.join("Custom.rizz.json");
        fs::write(&custom, saved.to_string())?;
        let mut session = DocumentController::open_preserving(&custom, true)?;
        let before = session.project().clone();
        let reopened = before.track(owner).unwrap();
        let slot = reopened.native_instrument().unwrap();
        assert_eq!(slot.id, original.id);
        assert_eq!(patch_preset(&slot.patch_json).as_deref(), Some(name));
        assert_eq!(patch_control(&slot.patch_json, "osc1.pos"), Some(0.125));
        assert_eq!(reopened.clip(clip), track.clip(clip));
        assert_eq!(session.audio.plan.device_available(slot.id), Some(true));
        let revision = session.document_revision();
        let error = session
            .assign_live_preset(owner, name)
            .unwrap_err()
            .to_string();
        assert!(error.contains(name) && error.contains("browser"), "{error}");
        assert_eq!(revision, session.document_revision());
        assert!(Arc::ptr_eq(&before, session.project()));
        assert!(!session.forge_edit_active());

        // A label alone isn't a patch. Never synthesize the MIDI via Silk
        // when the loader cannot lift this explicit live instrument.
        let broken = dir.0.join("Broken.rizz.json");
        let marker = rizz_engine::forge_score::LIVE_MIDI_KEY;
        let mut empty = saved.clone();
        let patch = &mut empty["project"]["tracks"][0][FORGE_KEY]["patch"];
        assert_eq!(patch["preset"], name);
        let settings = patch.get_mut("set").context("expected saved settings")?;
        assert_eq!(settings["osc1.pos"], 0.125);
        *settings = json!({});
        assert_ne!(empty, saved);
        let bytes = serde_json::to_vec(&empty)?;
        fs::write(&broken, &bytes)?;
        for result in [project::load(&broken), project::read_preserving(&broken)] {
            let error = result
                .err()
                .context("accepted empty named sound")?
                .to_string();
            assert!(
                error.contains(name)
                    && error.contains(track.name())
                    && error.contains("embedded settings"),
                "{error}"
            );
        }
        assert_eq!(fs::read(&broken)?, bytes);
        for unsupported in [json!(true), json!("1"), json!(1.0), json!(2), Value::Null] {
            let mut invalid = saved.clone();
            let field = invalid["project"]["tracks"][0]
                .get_mut(marker)
                .context("expected live marker")?;
            assert_eq!(field.as_u64(), Some(1));
            *field = unsupported;
            let bytes = serde_json::to_vec(&invalid)?;
            fs::write(&broken, &bytes)?;
            let err = project::load(&broken)
                .err()
                .context("accepted bad marker")?;
            assert!(err.to_string().contains("Unsupported live MIDI"), "{err:#}");
            assert!(project::read_preserving(&broken).is_err());
            assert_eq!(fs::read(&broken)?, bytes);
        }
        for replacement in [
            None,
            Some(json!(false)),
            Some(json!({"version":1,"set":{"osc1.pos":"bad"}})),
        ] {
            let mut invalid = saved.clone();
            let slot = invalid["project"]["tracks"][0][FORGE_KEY]
                .as_object_mut()
                .unwrap();
            assert!(slot.remove("patch").is_some());
            if let Some(patch) = replacement {
                slot.insert("patch".into(), patch);
            }
            let bytes = serde_json::to_vec(&invalid)?;
            fs::write(&broken, &bytes)?;
            assert!(project::load(&broken).is_err());
            assert!(project::read_preserving(&broken).is_err());
            assert_eq!(fs::read(&broken)?, bytes);
        }
        let row = &mut saved["project"]["tracks"][0];
        assert!(
            row[FORGE_KEY]["patch"]
                .as_object_mut()
                .unwrap()
                .remove("set")
                .is_some()
        );
        let bytes = serde_json::to_vec(&saved)?;
        fs::write(&broken, &bytes)?;
        let error = project::load(&broken)
            .err()
            .context("expected rejection")?
            .to_string();
        assert!(
            error.contains(name) && error.contains(track.name()) && error.contains("backup"),
            "{error}"
        );
        assert_eq!(fs::read(&broken)?, bytes);
        assert!(
            saved["project"]["tracks"][0]
                .as_object_mut()
                .unwrap()
                .remove(FORGE_KEY)
                .is_some()
        );
        fs::write(&broken, saved.to_string())?;
        assert!(project::read_preserving(&broken).is_err());
        Ok(())
    }

    #[test]
    fn live_midi_edits_keep_the_roll_and_round_trip_without_prints() -> Result<()> {
        use rizz_vm::forge::{Draft, Target};
        let dir = folder("live-midi")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let owner = ctl.project().tracks()[0].id();
        let id = ctl.import_midi(owner, &midi_file(&dir.0)?)?;
        let before = ctl.project().clone();
        let original = before.track(owner).unwrap().clip(id).unwrap();
        let remaining = ctl.import_remaining;
        let first = rizz_dsp::forge::presets::ALL[0].name;
        let second = rizz_dsp::forge::presets::ALL[1].name;
        ctl.assign_live_preset(owner, first)?;
        let assigned = ctl.project().clone();
        let track = assigned.track(owner).unwrap();
        assert!(live_midi(track));
        assert!(Arc::ptr_eq(original, track.clip(id).unwrap()));
        assert!(matches!(ctl.poll_forge_edit(), ForgeEditPoll::None));
        let slot = track.native_instrument().unwrap();
        assert_eq!(ctl.audio.plan.device_available(slot.id), Some(true));
        let opaque = opaque_track(track, slot).map_err(anyhow::Error::msg)?;
        assert!(live_midi(&opaque));
        assert!(
            read_forge_slot(&opaque)
                .map_err(anyhow::Error::msg)?
                .unwrap()
                .opaque
        );
        for unsupported in [json!(true), json!("1"), json!(1.0), json!(2)] {
            let mut data = fields(track).map_err(anyhow::Error::msg)?;
            data.insert("org.rizzdaw.live-midi".into(), unsupported);
            let future = pack(track, data);
            assert!(!live_midi(&future));
            assert!(live::checked_marker(&future).is_err());
        }
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(&assigned, ctl.project()));

        ctl.assign_live_preset(owner, second)?;
        let track = ctl.project().track(owner).unwrap();
        let view = read_forge_slot(track).map_err(anyhow::Error::msg)?.unwrap();
        assert!(!view.opaque && view.enabled);
        assert_eq!(view.id, slot.id);
        assert_eq!(patch_preset(&view.patch_json).as_deref(), Some(second));
        let mut draft = Draft::new(
            Target {
                track: owner,
                slot: view.id,
                revision: ctl.document_revision(),
            },
            serde_json::from_str(&view.patch_json)?,
        )
        .map_err(anyhow::Error::msg)?;
        draft
            .set("filter1.resonance", json!(0.375))
            .map_err(anyhow::Error::msg)?;
        let request = draft.request().context("Missing live draft")?;
        let depth = ctl.history.undo_len();
        ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request.clone()))?;
        assert!(!ctl.forge_edit_active());
        assert_eq!(ctl.history.undo_len(), depth + 1);
        assert!(
            ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request))
                .is_err()
        );
        ctl.start_forge_edit(
            owner,
            ForgeEdit::SetMacro {
                index: 0,
                value: 0.25,
            },
        )?;
        ctl.start_forge_edit(
            owner,
            ForgeEdit::SetPatchValue {
                key: "filter1.drive".into(),
                value: 0.625,
            },
        )?;
        assert!(!ctl.forge_edit_active());
        // Use the original Arc with the ordinary MIDI API: no score projection.
        ctl.transpose_midi(original, 1)?;
        assert_eq!(ctl.import_remaining, remaining);
        assert_eq!(ctl.project().media(), before.media());
        let path = dir.0.join("Live.rizz");
        ctl.save_as(&path)?;
        let mut reopened = DocumentController::open(path, true)?;
        let track = reopened.project().track(owner).unwrap();
        assert!(live_midi(track));
        let view = read_forge_slot(track).map_err(anyhow::Error::msg)?.unwrap();
        assert!(!view.opaque && view.enabled);
        assert_eq!(view.id, slot.id);
        assert_eq!(reopened.audio.plan.device_available(view.id), Some(true));
        assert_eq!(
            patch_control(&view.patch_json, "filter1.resonance"),
            Some(0.375)
        );
        assert_eq!(
            patch_control(&view.patch_json, "filter1.drive"),
            Some(0.625)
        );
        assert_eq!(
            forge_rack(track)
                .map_err(anyhow::Error::msg)?
                .unwrap()
                .macros[0],
            0.25
        );
        let clip = track.clip(id).unwrap().clone();
        assert_eq!(clip.media(), original.media());
        assert_eq!(DocumentController::midi_grid(&clip)?.notes[0].key, 65);
        reopened.transpose_midi(&clip, -1)?;
        assert!(
            !fs::read_dir(&dir.0)?
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("forge-"))
        );
        Ok(())
    }

    #[test]
    fn gold_finch_cutoff_changes_e4_export_and_restores_exact_audio() -> Result<()> {
        use crate::controller::export::{WavDepth, WavRange};
        use rizz_vm::forge::{Draft, Target};
        let dir = folder("gold-finch")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.add_forge_track("Gold Finch")?;
        ctl.record_midi(
            track,
            0,
            vec![MidiNote {
                start: 0,
                duration: 960,
                key: 64,
                velocity: 90,
            }],
        )?;
        let render = |ctl: &DocumentController| -> Result<Vec<f32>> {
            let path = ctl.export_wav_with(WavRange::Ticks(0, 1440), WavDepth::Float32)?;
            Ok(rizz_media::decode_file(&path)?.buffer.channel(0).to_vec())
        };
        let before = render(&ctl)?;
        assert!(before.iter().any(|s| s.abs() > 1e-3));
        let slot = ctl
            .project()
            .track(track)
            .unwrap()
            .native_instrument()
            .unwrap();
        assert_eq!(
            patch_control(&slot.patch_json, "filter1.cutoff"),
            Some(0.73)
        );
        let target = Target {
            track,
            slot: slot.id,
            revision: ctl.document_revision(),
        };
        let mut draft = Draft::new(target, serde_json::from_str(&slot.patch_json)?)
            .map_err(anyhow::Error::msg)?;
        draft
            .set("filter1.cutoff", json!(0.8300000429153442))
            .map_err(anyhow::Error::msg)?;
        let depth = ctl.history.undo_len();
        ctl.start_forge_edit(track, ForgeEdit::ApplyDraft(draft.request().unwrap()))?;
        assert_eq!(ctl.history.undo_len(), depth + 1);
        let after = render(&ctl)?;
        let rms = (before
            .iter()
            .zip(&after)
            .map(|(a, b)| f64::from(a - b).powi(2))
            .sum::<f64>()
            / before.len() as f64)
            .sqrt();
        assert!(rms > 1e-5, "cutoff difference RMS {rms}");
        assert!(ctl.undo()? && render(&ctl)? == before);
        assert!(ctl.redo()? && render(&ctl)? == after);
        let reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert!(render(&reopened)? == after);
        Ok(())
    }

    #[test]
    fn stock_followers_expand_both_filters_and_preserve_independent_owners() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};
        let dir = folder("followers")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let edit = |key: &str, value| ForgeEdit::SetPatchValue {
            key: key.into(),
            value,
        };
        for (i, (key, value)) in [
            ("filter1.cutoff", 0.99),
            ("filter2.cutoff", 0.01),
            ("osc1.pos", 0.31),
            ("osc2.pos", 0.62),
            ("osc1.level", 0.29),
            ("osc2.level", 0.19),
            ("glide.time", 0.7),
        ]
        .into_iter()
        .enumerate()
        {
            ctl.start_forge_edit(id, edit(key, value))?;
            assert_eq!(
                ctl.music_rack(id)?.unwrap().macros[i],
                value as f32,
                "{key}"
            );
        }
        ctl.start_forge_edit(
            id,
            ForgeEdit::SetMacro {
                index: 0,
                value: 0.37,
            },
        )?;
        ctl.edit_rack_macro_lane(
            id,
            2,
            None,
            Some(Point {
                tick: 0,
                value: 0.28,
                shape: Shape::Step,
            }),
        )?;
        let before = ctl.project().clone();
        ctl.start_forge_edit(id, edit("filter1.cutoff", 0.51))?;
        ctl.start_forge_edit(id, edit("filter2.cutoff", 0.64))?;
        assert_eq!(
            before.track(id).unwrap().passthrough(),
            ctl.project().track(id).unwrap().passthrough()
        );
        let track = ctl.project().track(id).unwrap();
        let mut data = fields(track).map_err(anyhow::Error::msg)?;
        data.get_mut(RACK_KEY).unwrap()["mappings"][2]["end"] = json!(0.95);
        let custom = replace_track(ctl.project(), id, pack(track, data))?;
        ctl.commit_live_edit(
            custom,
            id,
            track.native_instrument().unwrap().clone(),
            "Custom".into(),
        )?;
        let before = ctl.project().clone();
        ctl.start_forge_edit(id, edit("osc1.level", 0.82))?;
        assert_eq!(
            before.track(id).unwrap().passthrough(),
            ctl.project().track(id).unwrap().passthrough()
        );
        Ok(())
    }

    #[test]
    fn mapped_cutoff_reprints_changed_pcm_and_undo_restores_backing() -> Result<()> {
        let dir = folder("mapped-print")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.project().tracks()[0].id();
        ctl.import_midi(track, &midi_file(&dir.0)?)?;
        ctl.start_forge_assignment(track, "Gold Finch")?;
        let first = finish(&mut ctl)?;
        let original = ctl.project().clone();
        ctl.start_forge_edit(
            track,
            ForgeEdit::SetPatchValue {
                key: "filter1.cutoff".into(),
                value: 0.83,
            },
        )?;
        let next = finish(&mut ctl)?;
        let a = ctl.native_audio(first.media).context("first print")?;
        let b = ctl.native_audio(next.media).context("next print")?;
        assert!(
            a.channel(0)
                .iter()
                .zip(b.channel(0))
                .any(|(a, b)| (a - b).abs() > 1e-4)
        );
        assert!(ctl.undo()? && Arc::ptr_eq(&original, ctl.project()));
        Ok(())
    }

    #[test]
    fn live_mono_glide_wav_follows_time_and_overlap_trigger() -> Result<()> {
        use crate::controller::export::{WavDepth, WavRange};
        use rizz_vm::forge::{Draft, Target};

        // A3 -> A4 on a single sine. Count positive crossings 300–400 ms
        // after note two: even a slide clipped to the old 250 ms rack range
        // would already be at 440 Hz, not partway through a 1.42 s glide.
        for (trigger, overlap, slides) in [
            ("always", false, true),
            ("legato", true, true),
            ("legato", false, false),
        ] {
            let dir = folder("mono-glide")?;
            let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
            let mut ctl = DocumentController::open(path, true)?;
            let track = ctl.add_forge_track("Floor Pillow")?;
            ctl.record_midi(
                track,
                0,
                vec![
                    MidiNote {
                        start: 0,
                        duration: if overlap { 600 } else { 360 },
                        key: 57,
                        velocity: 110,
                    },
                    MidiNote {
                        start: 480,
                        duration: 960,
                        key: 69,
                        velocity: 110,
                    },
                ],
            )?;
            let onset = ctl.audio.map.ticks_to_samples(Ticks(480)).get() as usize;
            let tenth = ctl.render_rate() as usize / 10;
            let cycles = |samples: &[f32]| {
                samples[onset + 3 * tenth..onset + 4 * tenth]
                    .windows(2)
                    .filter(|p| p[0] <= 0. && p[1] > 0.)
                    .count()
            };
            let mut take = |seconds| -> Result<Vec<f32>> {
                let slot = ctl
                    .project()
                    .track(track)
                    .unwrap()
                    .native_instrument()
                    .unwrap();
                let target = Target {
                    track,
                    slot: slot.id,
                    revision: ctl.document_revision(),
                };
                let mut draft = Draft::new(target, serde_json::from_str(&slot.patch_json)?)
                    .map_err(anyhow::Error::msg)?;
                draft
                    .set("mode", json!("mono"))
                    .map_err(anyhow::Error::msg)?;
                draft
                    .set("filter1.mode", json!("off"))
                    .map_err(anyhow::Error::msg)?;
                draft
                    .set("glide.trigger", json!(trigger))
                    .map_err(anyhow::Error::msg)?;
                draft
                    .set_plain("glide.time", seconds)
                    .map_err(anyhow::Error::msg)?;
                ctl.start_forge_edit(track, ForgeEdit::ApplyDraft(draft.request().unwrap()))?;
                let path = ctl.export_wav_with(WavRange::Ticks(0, 1440), WavDepth::Float32)?;
                Ok(rizz_media::decode_file(&path)?.buffer.channel(0).to_vec())
            };
            let instant = take(0.)?;
            let slow = take(1.42)?;
            assert!(instant[..onset] == slow[..onset], "first note changed");
            assert!((43..=45).contains(&cycles(&instant)));
            if slides {
                let n = cycles(&slow);
                assert!(
                    (24..=28).contains(&n),
                    "{trigger}, overlap={overlap}: {n} cycles"
                );
            } else {
                assert!(instant == slow, "legato-only glide after a release");
            }
        }
        Ok(())
    }

    #[test]
    fn live_glide_edit_preserves_automated_m7_and_unrelated_manual_edits() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};
        let dir = folder("glide-lane")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let track = ctl.add_forge_track("Ballast")?;
        let glide = |value| ForgeEdit::SetPatchValue {
            key: "glide.time".into(),
            value,
        };
        ctl.start_forge_edit(track, glide(0.0625))?;
        assert_eq!(ctl.music_rack(track)?.unwrap().macros[6], 0.5);
        ctl.start_forge_edit(
            track,
            ForgeEdit::SetMacro {
                index: 6,
                value: 0.375,
            },
        )?;
        let manual = ctl.project().clone();
        ctl.start_forge_edit(
            track,
            ForgeEdit::SetPatchValue {
                key: "filter1.drive".into(),
                value: 0.5,
            },
        )?;
        assert_eq!(
            ctl.project().track(track).unwrap().passthrough(),
            manual.track(track).unwrap().passthrough()
        );
        ctl.edit_rack_macro_lane(
            track,
            7,
            None,
            Some(Point {
                tick: 0,
                value: 0.75,
                shape: Shape::Step,
            }),
        )?;
        let automated = ctl.project().clone();
        ctl.start_forge_edit(track, glide(0.71))?;
        assert_eq!(
            ctl.project().track(track).unwrap().passthrough(),
            automated.track(track).unwrap().passthrough()
        );
        assert!(ctl.undo()?);
        assert!(ctl.undo()?);
        let before = ctl.project().clone();
        ctl.start_forge_edit(track, glide(0.71))?;
        assert_eq!(ctl.music_rack(track)?.unwrap().macros[6], 0.375);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        // Return the independent knob to the patch base before following again.
        ctl.start_forge_edit(
            track,
            ForgeEdit::SetMacro {
                index: 6,
                value: 0.5,
            },
        )?;
        let before = ctl.project().clone();
        ctl.start_forge_edit(track, glide(0.71))?;
        assert_eq!(ctl.music_rack(track)?.unwrap().macros[6], 0.71);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()?);
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        reopened.start_forge_edit(track, glide(0.0625))?;
        assert_eq!(reopened.music_rack(track)?.unwrap().macros[6], 0.0625);
        reopened.assign_live_preset(track, "Lip Slide")?;
        assert_eq!(reopened.music_rack(track)?.unwrap().macros[6], 0.055);
        Ok(())
    }

    #[test]
    fn macro_lane_save_guard_distinguishes_print_and_direct_midi() -> Result<()> {
        use rizz_engine::automation::{Point, Shape};
        let dir = folder("macro-save")?;
        let (mut ctl, print, _) = draft_fixture(&dir.0)?;
        let before = ctl.project().clone();
        let point = Point {
            tick: 120,
            value: 0.625,
            shape: Shape::Linear,
        };
        let err = ctl
            .edit_rack_macro_lane(print.track, 1, None, Some(point))
            .unwrap_err();
        assert!(err.to_string().contains("new render"), "{err:#}");
        assert!(Arc::ptr_eq(&before, ctl.project()));
        let id = ctl.add_forge_track("Ballast")?;
        ctl.edit_rack_macro_lane(id, 1, None, Some(point))?;
        let saved = ctl.save_copy()?;
        let mut reopened = DocumentController::open(saved, true)?;
        assert_eq!(reopened.rack_macro_lane(id, 1)?.points, [point]);
        assert!(live_midi(reopened.project().track(id).unwrap()));
        assert!(
            reopened
                .project()
                .track(print.track)
                .unwrap()
                .native_instrument()
                .is_some()
        );
        reopened.clear_rack_macro_lane(id, 1)?;
        assert!(reopened.undo()?);
        assert_eq!(reopened.rack_macro_lane(id, 1)?.points, [point]);
        Ok(())
    }

    #[test]
    fn quartet_reopens_with_independent_patches_notes_and_curved_effect() -> Result<()> {
        use rizz_core::{BuiltinKind, edit::DeviceTarget};
        use rizz_engine::automation::{Point, Shape};
        let dir = folder("quartet")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let mut parts = Vec::new();
        for (preset, start, key, velocity) in [
            ("Gold Finch", 3937, 76, 92),
            ("Balsa Hammer", 3872, 62, 83),
            ("Ballast", 3840, 38, 110),
            ("Soft Focus", 3910, 69, 73),
        ] {
            let owner = ctl.add_forge_track(preset)?;
            let track = ctl.project().track(owner).unwrap();
            let slot = track.native_instrument().unwrap().id;
            let source = track.clips()[0].clone();
            ctl.add_note(&source, start, key, velocity)?;
            parts.push((owner, slot, source.id(), preset, start, key, velocity));
        }
        let target = DeviceTarget::Track(parts[1].0);
        let filter = ctl.insert_builtin(target, 0, BuiltinKind::Filter)?;
        for (tick, value) in [(0, 500.), (960, 1500.)] {
            ctl.edit_automation(
                target,
                filter,
                "freq_hz",
                None,
                Some(Point {
                    tick,
                    value,
                    shape: Shape::Curved,
                }),
            )?;
        }
        let previous = ctl.project().clone();
        ctl.assign_live_preset(parts[0].0, "Ballast")?;
        for &(owner, _, clip, ..) in &parts {
            assert!(Arc::ptr_eq(
                previous.track(owner).unwrap().clip(clip).unwrap(),
                ctl.project().track(owner).unwrap().clip(clip).unwrap()
            ));
        }
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&previous, ctl.project()));
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        assert_eq!(
            reopened.automation_lane(target, filter, "freq_hz")?.at(240),
            Some(656.25)
        );
        for (owner, slot, clip, preset, start, key, velocity) in parts {
            let track = reopened.project().track(owner).unwrap();
            let instrument = track.native_instrument().unwrap();
            assert!(live_midi(track));
            assert_eq!(instrument.id, slot);
            assert_eq!(
                patch_preset(&instrument.patch_json).as_deref(),
                Some(preset)
            );
            assert_eq!(reopened.audio.plan.device_available(slot), Some(true));
            let source = track.clip(clip).unwrap().clone();
            let note = DocumentController::midi_grid(&source)?.notes[0];
            assert_eq!(
                (note.start, note.key, note.velocity),
                (start, key, velocity)
            );
            reopened.transpose_midi(&source, 1)?;
        }
        Ok(())
    }

    #[test]
    fn rename_clip_retains_live_slot_and_editable_performance() -> Result<()> {
        let dir = folder("live-title")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let owner = ctl.project().tracks()[0].id();
        let id = ctl.import_midi(owner, &midi_file(&dir.0)?)?;
        ctl.assign_live_preset(owner, rizz_dsp::forge::presets::ALL[0].name)?;
        let before = ctl.project().clone();
        let track = before.track(owner).unwrap();
        let original = track.clip(id).unwrap();
        let notes = DocumentController::midi_grid(original)?.notes;
        assert!(!notes.is_empty());
        ctl.rename_clip(id, "Overture · live")?;
        assert_eq!(
            ctl.project()
                .track(owner)
                .unwrap()
                .clip(id)
                .unwrap()
                .passthrough()
                .as_json(),
            original.passthrough().as_json()
        );
        let copy = DocumentController::open(ctl.save_copy()?, true)?;
        let saved = copy.project().track(owner).unwrap();
        assert!(live_midi(saved));
        assert_eq!(
            saved.native_instrument().unwrap().id,
            track.native_instrument().unwrap().id
        );
        let clip = saved.clip(id).unwrap();
        assert_eq!(clip.name(), "Overture · live");
        assert_eq!(clip.media(), original.media());
        assert_eq!(DocumentController::midi_grid(clip)?.notes, notes);
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn forge_naming_follows_factory_and_draft_in_the_instrument_undo_step() -> Result<()> {
        use rizz_vm::forge::{Draft, Preset, Target};

        let dir = folder("naming")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let other = ctl.project().tracks()[0].id();
        ctl.rename_track(other, "ballast")?;
        let first = ctl.add_forge_track("Gold Finch")?;
        let id = ctl.add_forge_track("Gold Finch")?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Gold Finch 2");
        let before = ctl.project().clone();
        let original = before.track(id).unwrap();
        let depth = ctl.history.undo_len();
        ctl.assign_live_preset(id, "Ballast")?;
        let after = ctl.project().clone();
        let track = after.track(id).unwrap();
        assert_eq!(track.name(), "Ballast 2");
        assert_eq!(instrument_name(track).as_deref(), Some("Ballast"));
        assert_eq!(after.track(first).unwrap().name(), "Gold Finch");
        assert!(Arc::ptr_eq(&track.clips()[0], &original.clips()[0]));
        assert_eq!(ctl.history.undo_len(), depth + 1);
        assert!(ctl.undo()? && Arc::ptr_eq(&before, ctl.project()));
        assert!(ctl.redo()? && Arc::ptr_eq(&after, ctl.project()));

        let mut ctl = DocumentController::open(ctl.save_copy()?, true)?;
        let owner = ctl.project().track(id).unwrap();
        let slot = owner.native_instrument().unwrap();
        let target = Target {
            track: id,
            slot: slot.id,
            revision: ctl.document_revision(),
        };
        let mut draft = Draft::new(target, serde_json::from_str(&slot.patch_json)?)
            .map_err(anyhow::Error::msg)?;
        let next = Preset::from_factory(rizz_dsp::forge::presets::find("Lip Slide").unwrap())
            .map_err(anyhow::Error::msg)?;
        draft.select(&next).map_err(anyhow::Error::msg)?;
        assert_eq!(owner.name(), "Ballast 2");
        ctl.start_forge_edit(id, ForgeEdit::ApplyDraft(draft.request().unwrap()))?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Lip Slide");
        assert!(ctl.undo()?);
        assert_eq!(ctl.project().track(id).unwrap().name(), "Ballast 2");
        Ok(())
    }

    #[test]
    fn forge_naming_equal_rename_pins_across_reopen_and_undo_restores_following() -> Result<()> {
        let dir = folder("pin")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.add_forge_track("Gold Finch")?;
        let mut ctl = DocumentController::open(ctl.save_copy()?, true)?;
        let generated = ctl.project().clone();
        ctl.rename_track(id, " Gold Finch ")?;
        let pinned = ctl.project().clone();
        assert_eq!(ctl.history.undo_len(), 1);
        ctl.rename_track(id, "Gold Finch")?;
        assert!(Arc::ptr_eq(&pinned, ctl.project()));
        assert!(ctl.undo()? && Arc::ptr_eq(&generated, ctl.project()));
        assert!(ctl.redo()? && Arc::ptr_eq(&pinned, ctl.project()));
        let mut reopened = DocumentController::open(ctl.save_copy()?, true)?;
        reopened.assign_live_preset(id, "Ballast")?;
        let owner = reopened.project().track(id).unwrap();
        assert_eq!(owner.name(), "Gold Finch");
        assert_eq!(instrument_name(owner).as_deref(), Some("Ballast"));
        assert!(ctl.undo()?);
        ctl.assign_live_preset(id, "Ballast")?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Ballast");
        ctl.rename_track(id, "Lead")?;
        ctl.assign_live_preset(id, "Lip Slide")?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Lead");
        Ok(())
    }

    #[test]
    fn forge_naming_unmarked_midi_keeps_even_exact_or_numbered_factory_names() -> Result<()> {
        let dir = folder("unmarked")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].id();
        ctl.append_midi(id)?;
        ctl.rename_track(id, "Gold Finch")?;
        ctl.assign_live_preset(id, "Gold Finch")?;
        let mut ctl = DocumentController::open(ctl.save_copy()?, true)?;
        ctl.assign_live_preset(id, "Ballast")?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Gold Finch");
        ctl.rename_track(id, "Ballast 2")?;
        ctl.assign_live_preset(id, "Lip Slide")?;
        assert_eq!(ctl.project().track(id).unwrap().name(), "Ballast 2");
        Ok(())
    }

    #[test]
    fn live_track_creation_is_one_edit_with_a_four_bar_pattern() -> Result<()> {
        let dir = folder("live-new")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let before = ctl.project().clone();
        assert!(ctl.add_forge_track("not a real preset").is_err());
        assert!(Arc::ptr_eq(ctl.project(), &before));
        let id = ctl.add_forge_track(rizz_dsp::forge::presets::ALL[0].name)?;
        let track = ctl.project().track(id).unwrap();
        assert!(live_midi(track));
        assert!(track.native_instrument().is_some());
        assert_eq!(track.clips().len(), 1);
        assert_eq!(DocumentController::midi_grid(&track.clips()[0])?.bars, 4);
        assert!(!ctl.forge_edit_active());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &before));
        Ok(())
    }

    #[test]
    fn retained_assignment_and_note_edit_survive_undo_reopen_and_reprint() -> Result<()> {
        let dir = folder("retained")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].id();
        let pattern = ctl.import_midi(id, &midi_file(&dir.0)?)?;
        ctl.append_midi(id)?;
        let midi = ctl.project().clone();
        let originals = midi.track(id).unwrap().clips();
        let preset = rizz_dsp::forge::presets::ALL[0].name;
        ctl.start_forge_assignment(id, preset)?;
        assert!(Arc::ptr_eq(ctl.project(), &midi));
        ready(&mut ctl)?;
        let first = finish(&mut ctl)?;
        let assigned = ctl.project().clone();
        let track = assigned.track(id).unwrap();
        let slot = track.native_instrument().unwrap();
        assert_eq!(ctl.audio.plan.device_available(slot.id), Some(true));
        assert_eq!(track.clips().len(), 1);
        assert!(!live_midi(track));
        assert!(ctl.assign_live_preset(id, preset).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &assigned));
        assert!(DocumentController::midi_grid(&track.clips()[0]).is_err());
        assert_eq!(ctl.forge_midi_sources(id)?, originals);
        assert!(ctl.start_forge_assignment(id, preset).is_err());
        assert!(ctl.undo()?);
        assert!(Arc::ptr_eq(ctl.project(), &midi));
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &assigned));

        let revision = ctl.document_revision();
        let depth = ctl.history.undo_len();
        ctl.start_forge_midi_edit(id, revision, pattern, "Change pitch", |grid| {
            grid.notes[0].key = 76;
            grid.step = 120;
            Ok(true)
        })?;
        ready(&mut ctl)?;
        let second = finish(&mut ctl)?;
        assert_eq!(second.clip, first.clip);
        assert_eq!(ctl.history.undo_len(), depth + 1);
        assert_eq!(ctl.history.undo_label(), Some("Change pitch"));
        let edited = ctl.project().clone();
        let track = edited.track(id).unwrap();
        assert_eq!(track.native_instrument(), Some(slot));
        assert_eq!(track.clips().len(), 1);
        let sources = ctl.forge_midi_sources(id)?;
        assert_eq!(sources[0].id(), pattern);
        assert_eq!(sources[0].media(), originals[0].media());
        assert_eq!(sources[1], originals[1]);
        let grid = DocumentController::midi_grid(&sources[0])?;
        assert_eq!((grid.notes[0].key, grid.step), (76, 120));
        let a = ctl.native_audio(first.media).context("old print")?;
        let b = ctl.native_audio(second.media).context("edited print")?;
        assert!(
            a.channel(0)
                .iter()
                .zip(b.channel(0))
                .any(|(a, b)| (a - b).abs() > 1e-5)
        );
        assert!(ctl.undo()?);
        assert_eq!(ctl.forge_midi_sources(id)?, originals);
        assert!(
            ctl.start_forge_midi_edit(id, revision, pattern, "Stale", |_| Ok(true))
                .is_err()
        );
        assert!(ctl.redo()?);
        assert!(Arc::ptr_eq(ctl.project(), &edited));

        let saved = dir.0.join("Saved.rizz");
        ctl.save_as(&saved)?;
        let mut reopened = DocumentController::open(saved, true)?;
        assert_eq!(reopened.forge_midi_sources(id)?, sources);
        assert_eq!(reopened.audio.plan.device_available(slot.id), Some(true));
        reopened.start_forge_edit(
            id,
            ForgeEdit::ApplyPreset {
                preset: rizz_dsp::forge::presets::ALL[1].name.into(),
            },
        )?;
        ready(&mut reopened)?;
        let third = finish(&mut reopened)?;
        assert_eq!(third.clip, second.clip);
        assert_eq!(reopened.forge_midi_sources(id)?, sources);
        let c = reopened.native_audio(third.media).context("preset print")?;
        assert!(
            b.channel(0)
                .iter()
                .zip(c.channel(0))
                .any(|(b, c)| (b - c).abs() > 1e-5)
        );
        Ok(())
    }

    #[test]
    fn retained_assignment_requires_a_dedicated_editable_midi_track() -> Result<()> {
        let dir = folder("retained-assignment-guard")?;
        let path = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(path, true)?;
        let id = ctl.project().tracks()[0].id();
        let preset = rizz_dsp::forge::presets::ALL[0].name;
        assert!(ctl.start_forge_assignment(id, preset).is_err());
        ctl.append_midi(id)?;
        ctl.set_track_locked(id, true)?;
        let locked = ctl.project().clone();
        assert!(ctl.start_forge_assignment(id, preset).is_err());
        assert!(!ctl.forge_edit_active());
        assert!(Arc::ptr_eq(ctl.project(), &locked));
        assert!(ctl.undo()?);
        let owner = ctl.project().track(id).unwrap();
        let audio = rizz_core::Clip::new(
            ClipId::new(),
            owner.clips()[0].media(),
            Ticks(3840),
            Ticks(960),
        )?;
        let mixed = (**owner).clone().with_clip(Arc::new(audio));
        assert!(retained::check_assignment(&mixed).is_err());
        let mut data = fields(owner).map_err(anyhow::Error::msg)?;
        data.insert(FORGE_KEY.into(), json!({"version": 999}));
        let opaque = Arc::new(replace_track(ctl.project(), id, pack(owner, data))?);
        ctl.history.push("Opaque fixture", opaque.clone());
        assert!(ctl.start_forge_assignment(id, preset).is_err());
        assert!(ctl.forge_midi_sources(id).is_err());
        assert!(!ctl.forge_edit_active());
        assert!(Arc::ptr_eq(ctl.project(), &opaque));
        Ok(())
    }

    #[test]
    fn retained_edit_rejects_invalid_disabled_and_missing_sources() -> Result<()> {
        let dir = folder("retained-guard")?;
        let (mut ctl, print, _) = draft_fixture(&dir.0)?;
        let id = print.track;
        let original = ctl.project().clone();
        let revision = ctl.document_revision();
        let clip = ctl.forge_midi_sources(id)?[0].id();
        ctl.start_forge_midi_edit(id, revision, clip, "No change", |_| Ok(true))?;
        assert!(!ctl.forge_edit_active());
        assert!(
            ctl.start_forge_midi_edit(id, revision, print.clip, "Wrapper", |_| Ok(true))
                .is_err()
        );
        assert!(
            ctl.start_forge_midi_edit(id, revision, clip, "Bad note", |grid| {
                grid.notes[0].velocity = 0;
                Ok(true)
            })
            .is_err()
        );
        assert!(!ctl.forge_edit_active());
        ctl.set_forge_enabled(id, false)?;
        assert!(ctl.forge_midi_sources(id).is_err());
        assert!(ctl.undo()?);
        fs::remove_file(print.path)?;
        ctl.start_forge_midi_edit(id, ctl.document_revision(), clip, "Missing print", |grid| {
            grid.notes.clear();
            Ok(true)
        })?;
        assert!(finish(&mut ctl).is_err());
        assert!(Arc::ptr_eq(ctl.project(), &original));
        Ok(())
    }

    #[test]
    fn draft_rejects_wrong_binding_invalid_edits_and_missing_backing() -> Result<()> {
        let dir = folder("draft-refusal")?;
        let (mut ctl, print, mut request) = draft_fixture(&dir.0)?;
        let owner = print.track;
        let before = ctl.project().clone();
        let mut wrong_owner = request.clone();
        wrong_owner.target.track = TrackId::new();
        let mut wrong_slot = request.clone();
        wrong_slot.target.slot = DeviceId::new();
        let mut bad_patch = request.clone();
        bad_patch.body["set"]["filter1.drive"] = json!(1.5);
        let mut bad_grit = request.clone();
        bad_grit.grit = Some(f64::NAN);
        for bad in [wrong_owner, wrong_slot, bad_patch, bad_grit] {
            assert!(
                ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(bad))
                    .is_err()
            );
            assert!(!ctl.forge_edit_active());
            assert!(Arc::ptr_eq(&before, ctl.project()));
        }
        ctl.set_forge_enabled(owner, false)?;
        request.target.revision = ctl.document_revision();
        assert!(
            ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request.clone()))
                .is_err()
        );
        assert!(!ctl.forge_edit_active());
        assert!(ctl.undo()?);
        request.target.revision = ctl.document_revision();
        fs::remove_file(print.path)?;
        ctl.start_forge_edit(owner, ForgeEdit::ApplyDraft(request))?;
        let error = finish(&mut ctl).unwrap_err();
        assert!(error.to_string().contains("Verify Forge source"), "{error}");
        assert!(Arc::ptr_eq(&before, ctl.project()));
        Ok(())
    }

    #[test]
    fn stale_forge_completion_is_rejected_and_print_is_deleted() -> Result<()> {
        let dir = folder("stale")?;
        let source = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(source, true)?;
        let track_id = ctl.project().tracks()[0].id();
        let midi = midi_file(&dir.0)?;
        ctl.import_midi(track_id, &midi)?;

        ctl.start_forge_edit(
            track_id,
            ForgeEdit::ApplyPreset {
                preset: rizz_dsp::forge::presets::ALL[0].name.into(),
            },
        )?;
        ctl.set_pan(track_id, 0.25)?;
        let outcome = loop {
            match ctl.poll_forge_edit() {
                ForgeEditPoll::Finished(result) => break result,
                ForgeEditPoll::Running => std::thread::sleep(Duration::from_millis(2)),
                ForgeEditPoll::None => anyhow::bail!("Forge job disappeared"),
            }
        };
        let error = outcome.expect_err("a concurrent edit must reject the rendered print");
        assert!(
            error.contains("Project changed while Forge rendered"),
            "unexpected error: {error}"
        );
        assert!(
            ctl.project()
                .track(track_id)
                .unwrap()
                .native_instrument()
                .is_none()
        );
        assert!(
            !fs::read_dir(&dir.0)?
                .filter_map(std::result::Result::ok)
                .any(|entry| entry.file_name().to_string_lossy().starts_with("forge-")),
            "stale render output is removed"
        );
        Ok(())
    }

    #[test]
    fn preset_conversion_macro_patch_enabled_and_undo_are_one_entry_each() -> Result<()> {
        let dir = folder("edit")?;
        let source = DocumentController::create(&dir.0.join("Song.rizz"))?;
        let mut ctl = DocumentController::open(source, true)?;
        let track_id = ctl.project().tracks()[0].id();
        let midi = midi_file(&dir.0)?;
        ctl.import_midi(track_id, &midi)?;

        let preset = rizz_dsp::forge::presets::ALL[0].name;
        ctl.start_forge_edit(
            track_id,
            ForgeEdit::ApplyPreset {
                preset: preset.into(),
            },
        )?;
        let converted = finish(&mut ctl)?;
        assert_eq!(converted.track, track_id);
        assert!(converted.path.exists());
        let track = ctl.project().track(track_id).unwrap();
        assert!(track.native_instrument().is_some());
        assert_eq!(track.clips().len(), 1);
        assert_eq!(
            patch_preset(&track.native_instrument().unwrap().patch_json).as_deref(),
            Some(preset)
        );
        let initial_rack = forge_rack(track).map_err(anyhow::Error::msg)?.unwrap();
        assert!(initial_rack.macros[0] > 0.0);
        assert!(
            (initial_rack.macros[4] - 0.45).abs() < 0.001,
            "factory osc1.level 0.45 initializes its macro rather than jumping to zero: {:?}",
            initial_rack.macros
        );

        let second = rizz_dsp::forge::presets::ALL[1].name;
        ctl.start_forge_edit(
            track_id,
            ForgeEdit::ApplyPreset {
                preset: second.into(),
            },
        )?;
        finish(&mut ctl)?;
        let second_track = ctl.project().track(track_id).unwrap();
        assert_eq!(
            patch_preset(&second_track.native_instrument().unwrap().patch_json).as_deref(),
            Some(second)
        );
        let second_rack = forge_rack(second_track)
            .map_err(anyhow::Error::msg)?
            .unwrap();
        assert_ne!(
            second_rack.macros[0], initial_rack.macros[0],
            "applying another factory preset reinitializes macro-controlled patch values"
        );

        ctl.start_forge_edit(
            track_id,
            ForgeEdit::SetMacro {
                index: 0,
                value: 0.75,
            },
        )?;
        finish(&mut ctl)?;
        let rack = forge_rack(ctl.project().track(track_id).unwrap())
            .map_err(anyhow::Error::msg)?
            .unwrap();
        assert_eq!(rack.macros[0], 0.75);
        assert!(rack.mapped[0]);

        ctl.start_forge_edit(
            track_id,
            ForgeEdit::SetPatchValue {
                key: "filter1.cutoff".into(),
                value: 0.25,
            },
        )?;
        finish(&mut ctl)?;
        let slot = ctl
            .project()
            .track(track_id)
            .unwrap()
            .native_instrument()
            .unwrap()
            .clone();
        assert_eq!(
            patch_control(&slot.patch_json, "filter1.cutoff"),
            Some(0.25)
        );

        ctl.set_forge_enabled(track_id, false)?;
        assert!(
            !ctl.project()
                .track(track_id)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        assert!(ctl.undo()?);
        assert!(
            ctl.project()
                .track(track_id)
                .unwrap()
                .native_instrument()
                .unwrap()
                .enabled
        );
        assert!(ctl.undo()?);
        assert_ne!(
            patch_control(
                &ctl.project()
                    .track(track_id)
                    .unwrap()
                    .native_instrument()
                    .unwrap()
                    .patch_json,
                "filter1.cutoff"
            ),
            Some(0.25)
        );
        assert!(ctl.redo()?);
        assert_eq!(
            patch_control(
                &ctl.project()
                    .track(track_id)
                    .unwrap()
                    .native_instrument()
                    .unwrap()
                    .patch_json,
                "filter1.cutoff"
            ),
            Some(0.25)
        );

        let saved = ctl.save_as_verified(&dir.0.join("Saved.rizz"))?;
        assert!(saved.is_some());
        let reopened = DocumentController::open(dir.0.join("Saved.rizz"), true)?;
        assert!(
            reopened
                .project()
                .track(track_id)
                .unwrap()
                .native_instrument()
                .is_some()
        );
        Ok(())
    }
}
