//! UI-thread editor for a host-validated Forge v1 patch. Only an explicit
//! Apply leaves the draft; the host rebinds the request before publication.
use rizz_core::{DeviceId, TrackId};
use rizz_dsp::forge::params::{DESCRIPTORS, Descriptor, RATE_PATTERNS, Taper, V1};
use serde::Serialize;
use serde_json::{Value, json};
pub mod analysis;
pub mod browser;
pub mod compare;
pub mod control;
mod direct;
pub mod editor;
pub mod embedding;
pub mod envelope;
pub mod filter;
pub mod keybed;
pub mod lfo;
pub mod macro_strip;
pub mod matrix;
pub mod modulation;
pub mod oscillator;
pub mod peak;
pub mod performance;
pub mod touch;
pub mod vectors;
pub mod voice;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Target {
    pub track: TrackId,
    pub slot: DeviceId,
    pub revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mapping {
    pub label: String,
    pub key: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preset {
    pub name: String,
    pub patch: Value,
    pub mappings: Vec<Mapping>,
}

fn query_tokens(query: &str) -> Vec<(String, bool)> {
    let mut tokens = Vec::new();
    let mut token = String::new();
    let mut quoted = false;
    let mut in_quotes = false;
    for c in query.chars() {
        match c {
            '"' => {
                quoted = true;
                in_quotes = !in_quotes;
            }
            c if c.is_whitespace() && !in_quotes => {
                if !token.is_empty() {
                    tokens.push((std::mem::take(&mut token), quoted));
                }
                quoted = false;
            }
            c => token.push(c),
        }
    }
    if !token.is_empty() {
        tokens.push((token, quoted));
    }
    tokens
}

impl Preset {
    /// Expand a factory preset into the shared consumer representation.
    /// The four Wobble/Bass performance mappings mirror the canonical
    /// `Preset::with_macros` expansion controls.
    pub fn from_factory(preset: &rizz_dsp::forge::presets::Preset) -> Result<Self, String> {
        let mappings = if preset.has_macros() {
            rizz_dsp::forge::presets::MACROS
                .into_iter()
                .zip(["lfo1.sync", "matrix.1.depth", "filter1.drive", "osc1.pos"])
                .map(|(label, key)| Mapping {
                    label: label.into(),
                    key: key.into(),
                })
                .collect()
        } else {
            Vec::new()
        };
        Ok(Self {
            name: preset.name.into(),
            patch: serde_json::from_str(&preset.patch_json()).map_err(|e| e.to_string())?,
            mappings,
        })
    }

    /// Case-insensitive token search across the preset name and canonical
    /// factory metadata when the name belongs to the factory library. Every
    /// whitespace-separated token must match at least one field. Factory
    /// presets also accept `bank:`, `genre:`, `character:` and `key:` scoped
    /// terms, using the shared browser's metadata-word and playable-note
    /// semantics. Quote a scoped value (for example `character:"wide sweep"`)
    /// to require the exact metadata value rather than individual words.
    pub fn matches_query(&self, query: &str) -> bool {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return true;
        }
        fn push_lower(out: &mut String, text: &str) {
            if !out.is_empty() {
                out.push('\n');
            }
            out.extend(text.chars().flat_map(char::to_lowercase));
        }
        let mut haystack = String::new();
        push_lower(&mut haystack, &self.name);
        let factory = rizz_dsp::forge::presets::find(&self.name);
        if let Some(factory) = factory {
            push_lower(&mut haystack, factory.bank);
            push_lower(&mut haystack, factory.genre);
            push_lower(&mut haystack, factory.character);
            for tag in factory.tags {
                push_lower(&mut haystack, tag);
            }
        }
        query_tokens(&query).iter().all(|(token, quoted)| {
            if let Some((field, term)) = token.split_once(':') {
                let scoped = |text: &str| {
                    if *quoted {
                        text.eq_ignore_ascii_case(term)
                    } else {
                        text.split_whitespace()
                            .any(|word| word.eq_ignore_ascii_case(term))
                    }
                };
                match field {
                    "bank" => {
                        return factory.is_some_and(|factory| {
                            scoped(factory.bank)
                                || (!quoted
                                    && factory
                                        .tags
                                        .first()
                                        .is_some_and(|tag| tag.eq_ignore_ascii_case(term)))
                        });
                    }
                    "genre" => return factory.is_some_and(|factory| scoped(factory.genre)),
                    "character" => {
                        return factory.is_some_and(|factory| scoped(factory.character));
                    }
                    "key" => {
                        return factory.is_some_and(|factory| {
                            crate::browser::catalog::forge_key_matches(factory.key_range, term)
                        });
                    }
                    _ => {}
                }
            }
            haystack.contains(token)
        })
    }
}

#[derive(Clone, Copy, Default)]
pub struct Inputs<'a> {
    pub presets: &'a [Preset],
    pub waveform: &'a [f32],
    pub mappings: &'a [Mapping],
}

/// Canonical edit state for the patch currently open in one editor session.
/// `SavedPatch` means the local draft exactly matches the host state that
/// opened the session; it does not imply that the sound exists in a custom
/// preset library. `LocalChanges` means previewed preset, scalar, structural
/// or performance edits remain local until the host publishes Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum ForgeEditState {
    SavedPatch,
    LocalChanges,
}

impl ForgeEditState {
    /// Canonical concise visual text. Hosts own capitalization and styling,
    /// but must preserve this distinction rather than calling an unapplied
    /// draft saved.
    pub fn visual_caption(self) -> &'static str {
        match self {
            Self::SavedPatch => "Saved patch",
            Self::LocalChanges => "Local changes",
        }
    }

    /// Canonical lowercase spoken state used in accessible session status.
    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::SavedPatch => "saved patch",
            Self::LocalChanges => "local changes",
        }
    }
}

/// Canonical relationship between the current sound and the immutable factory
/// library. This is independent from [`ForgeEditState`]: a newly selected
/// factory sound can be factory-unmodified while still having unapplied local
/// editor changes until the host publishes Apply.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub enum FactoryModification {
    /// The patch token does not identify a factory preset.
    Custom,
    /// Every canonical scalar, rate pattern and modulation route is equivalent
    /// to the selected factory preset.
    Unmodified,
    /// At least one canonical sound-affecting value or route differs from the
    /// selected factory preset. The `preset` token itself is metadata and does
    /// not create a modification.
    Modified,
}

impl FactoryModification {
    /// Canonical concise visual text. Hosts own capitalization and styling.
    pub fn visual_caption(self) -> &'static str {
        match self {
            Self::Custom => "Custom",
            Self::Unmodified => "Factory",
            Self::Modified => "Modified",
        }
    }

    /// Canonical lowercase spoken state used in accessible session status.
    pub fn accessibility_caption(self) -> &'static str {
        match self {
            Self::Custom => "custom patch",
            Self::Unmodified => "factory unmodified",
            Self::Modified => "modified from factory",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Request {
    pub target: Target,
    /// Pass to forge_edit::patch, using None for the previous patch when replacing.
    pub body: Value,
    pub replace: bool,
    pub last_touched: Option<&'static str>,
    /// External Shaper intent from an explicit performance Grit edit only.
    pub grit: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    Apply(Request),
    Cancel,
}

/// Maximum serialized canonical patch payload accepted for one preview copy.
/// Serialization is a bounded control/UI-thread operation; preview bytes must
/// never be read or allocated from the audio callback.
pub const DRAFT_PREVIEW_SERIALIZED_LIMIT: usize = 64 * 1024;

/// Borrowed canonical patch at one local draft mutation revision.
///
/// This is the host-neutral unit for optional live audition: scalar,
/// structural, preset and cancel edits all converge on the same validated
/// patch representation. It is not an audio parameter stream, a host document
/// revision or permission to publish. Hosts own document isolation, Undo,
/// threading, compilation and any real-time-safe plan or processor swap.
///
/// A host may poll this once per frame. When the revision differs from the
/// last mirrored revision, clone or serialize the patch off the audio thread
/// and compile the newest revision; stale worker results must be dropped. Use
/// exact target/revision equality rather than numeric ordering because the
/// local revision wraps. The counter resets for every editor session, so a
/// host that outlives one session must include its own session generation in
/// worker identity or drop all pending preview work when the session changes.
/// Cancel is an ordinary revision carrying the opening patch. External
/// document or automation changes invalidate the editor and must win over
/// both preview publication and cancellation.
#[derive(Clone, Copy, Debug)]
pub struct DraftPreview<'a> {
    target: Target,
    edit_revision: u64,
    patch: &'a Value,
}

struct LimitedPatchWriter<'a> {
    out: &'a mut Vec<u8>,
    remaining: usize,
}

impl std::io::Write for LimitedPatchWriter<'_> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.len() > self.remaining {
            return Err(std::io::Error::new(
                std::io::ErrorKind::WriteZero,
                format!(
                    "Forge preview patch exceeds {} bytes",
                    DRAFT_PREVIEW_SERIALIZED_LIMIT
                ),
            ));
        }
        self.out.extend_from_slice(buf);
        self.remaining -= buf.len();
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> DraftPreview<'a> {
    pub fn target(&self) -> Target {
        self.target
    }

    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }

    pub fn patch(&self) -> &'a Value {
        self.patch
    }

    /// Serialize the canonical patch with a hard 64 KiB output cap for a
    /// control-thread preview worker. The returned bytes are owned immutable
    /// snapshot data; they are not an audio-thread object or parameter stream.
    pub fn to_bounded_json(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let mut writer = LimitedPatchWriter {
            out: &mut out,
            remaining: DRAFT_PREVIEW_SERIALIZED_LIMIT,
        };
        serde_json::to_writer(&mut writer, self.patch)
            .map_err(|e| format!("Serialize Forge preview patch: {e}"))?;
        Ok(out)
    }
}

pub struct Draft {
    // One move-only rollback point, owned by this exact editor session.
    // Only the reversible browser path may carry it across a mutation.
    before_browse: Option<Box<Draft>>,
    target: Target,
    original: Value,
    current: Value,
    preset: Option<Preset>,
    last: Option<&'static str>,
    grit: Option<f64>,
    edit_revision: u64,
    route_revisions: [u64; 16],
}

pub const WOBBLE_RATES: &[&str] = &["1/4", "1/8", "1/8T", "1/16"];

impl Mapping {
    pub fn performance_max(&self) -> Option<f32> {
        match self.key.as_str() {
            "matrix.1.depth" => Some(0.5),
            "filter1.drive" => Some(18.),
            "osc1.pos" => Some(1.),
            _ => None,
        }
    }
}

fn valid(d: &Descriptor, value: &Value) -> bool {
    match d.taper {
        Taper::Linear | Taper::Log => value.as_f64().and_then(|v| d.denormalize(v)).is_some(),
        Taper::Integer => value
            .as_u64()
            .is_some_and(|i| (d.min as u64..=d.max as u64).contains(&i)),
        Taper::Choice(_) if d.is_boolean() => value.is_boolean(),
        Taper::Choice(options) => value.as_str().is_some_and(|s| options.contains(&s)),
    }
}

fn initial(d: &Descriptor) -> Value {
    match d.taper {
        Taper::Choice(_) if d.is_boolean() => json!(d.default != 0.),
        Taper::Choice(options) => json!(options[d.default as usize]),
        Taper::Integer => json!(d.default as u64),
        _ => json!(d.normalize(f64::from(d.default))),
    }
}

fn validate(p: &Value) -> Result<(), String> {
    if p["version"].as_u64() != Some(1)
        || p.as_object().is_none_or(|m| {
            m.keys()
                .any(|k| !matches!(k.as_str(), "version" | "set" | "route" | "preset"))
        })
        || p.get("preset").is_some_and(|v| !v.is_string())
    {
        return Err("Expected Forge v1".into());
    }
    for (k, v) in p["set"].as_object().ok_or("Expected a Forge control map")? {
        if RATE_PATTERNS.contains(&k.as_str()) && v.is_object() {
            continue;
        }
        if !V1::get(k).is_some_and(|d| valid(d, v)) {
            return Err(format!("Unsupported Forge value: {k}"));
        }
    }
    modulation::check(p)
}

impl Draft {
    pub fn new(target: Target, patch: Value) -> Result<Self, String> {
        validate(&patch)?;
        Ok(Self {
            before_browse: None,
            target,
            original: patch.clone(),
            current: patch,
            preset: None,
            last: None,
            grit: None,
            edit_revision: 0,
            route_revisions: [0; 16],
        })
    }
    pub fn target(&self) -> Target {
        self.target
    }
    /// Local draft mutation counter. Consumers can poll this once per frame
    /// and rebind scalar-scoped snapshots only when it changes; it is not a
    /// host document revision and does not replace SlotEditor validation.
    pub fn edit_revision(&self) -> u64 {
        self.edit_revision
    }
    /// Borrow the current canonical patch and local revision for host-owned
    /// audition mirroring. See [`DraftPreview`] for the publication boundary.
    pub fn preview(&self) -> DraftPreview<'_> {
        DraftPreview {
            target: self.target,
            edit_revision: self.edit_revision,
            patch: &self.current,
        }
    }
    fn bumped(&mut self) {
        self.before_browse = None;
        self.edit_revision = self.edit_revision.wrapping_add(1);
    }
    /// Return to the draft that preceded the first arrow preview, including
    /// its macro bindings, last touch and pending shaper. A later ordinary
    /// edit (including an explicit row choice) already retired this point.
    pub fn cancel_browse(&mut self) -> bool {
        let Some(mut previous) = self.before_browse.take() else {
            return false;
        };
        previous.edit_revision = self.edit_revision;
        previous.bumped();
        *self = *previous;
        true
    }
    pub fn original(&self) -> &Value {
        &self.original
    }
    pub fn dirty(&self) -> bool {
        self.grit.is_some() || self.preset.is_some() || self.current != self.original
    }
    /// Canonical host-neutral edit state for compact visual and accessible
    /// session status. Hosts still own persistence, undo and Apply publication.
    pub fn edit_state(&self) -> ForgeEditState {
        if self.dirty() {
            ForgeEditState::LocalChanges
        } else {
            ForgeEditState::SavedPatch
        }
    }
    /// Canonical spoken session status combining the displayed sound name and
    /// edit state, for example `Wobble 1/8T · local changes`.
    pub fn accessibility_status(&self) -> String {
        format!(
            "{} · {}",
            self.name(),
            self.edit_state().accessibility_caption()
        )
    }

    fn semantically_equals_factory(&self, factory_patch: &Value) -> bool {
        let Ok(factory_draft) = Draft::new(self.target, factory_patch.clone()) else {
            return false;
        };
        let scalar_equal = DESCRIPTORS
            .iter()
            .all(|descriptor| self.value(descriptor.key) == factory_draft.value(descriptor.key));
        scalar_equal
            && self.routes() == factory_draft.routes()
            && RATE_PATTERNS.iter().all(|key| {
                compare::rate_patterns_semantically_equal(
                    self.patch()["set"].get(*key),
                    factory_patch["set"].get(*key),
                )
            })
    }
    /// Canonical Option A factory-modified state. This is a whole-patch
    /// semantic comparison, not a host-parameter-only comparison: matrix
    /// routes, rate patterns and implicit descriptor defaults participate,
    /// while representation-only presence or absence of an unchanged scalar
    /// does not. Selection of an exact factory preset is `Unmodified` as soon
    /// as the editor draft/host session is rebound to that patch; hosts must
    /// not wait for audio-tail completion to clear the visual state.
    pub fn factory_modification(&self) -> FactoryModification {
        let name = self.name();
        let Some(factory) = rizz_dsp::forge::presets::find(name) else {
            return FactoryModification::Custom;
        };
        // A portable preset can retain a factory name after being edited.
        // Its own payload must never become the factory comparison oracle.
        let Ok(factory_patch) = serde_json::from_str::<Value>(&factory.patch_json()) else {
            return FactoryModification::Modified;
        };
        if self.semantically_equals_factory(&factory_patch) {
            FactoryModification::Unmodified
        } else {
            FactoryModification::Modified
        }
    }
    /// Canonical spoken factory status combining the displayed sound name and
    /// modification relation, for example `Deep Diction · modified from factory`.
    pub fn factory_accessibility_status(&self) -> String {
        format!(
            "{} · {}",
            self.name(),
            self.factory_modification().accessibility_caption()
        )
    }
    pub fn shaper_requested(&self) -> bool {
        self.grit.is_some()
    }
    /// Keep the edited filter drive, even when the host cannot choose a Shaper.
    pub fn unlink_shaper(&mut self) {
        if self.grit.take().is_some() {
            self.bumped();
        }
    }
    pub fn last_touched(&self) -> Option<&'static str> {
        self.last
    }
    pub fn patch(&self) -> &Value {
        &self.current
    }
    pub fn name(&self) -> &str {
        self.preset
            .as_ref()
            .map(|p| p.name.as_str())
            .or_else(|| self.current["preset"].as_str())
            .unwrap_or("Custom patch")
    }
    pub fn mappings<'a>(&'a self, host: &'a [Mapping]) -> &'a [Mapping] {
        self.preset.as_ref().map_or(host, |p| &p.mappings)
    }
    pub fn select(&mut self, preset: &Preset) -> Result<(), String> {
        validate(&preset.patch)?;
        self.current = preset.patch.clone();
        self.preset = Some(preset.clone());
        self.grit = None;
        self.last = None;
        self.bumped();
        Ok(())
    }
    pub fn cancel(&mut self) {
        self.current = self.original.clone();
        self.preset = None;
        self.grit = None;
        self.last = None;
        self.bumped();
    }
    pub fn value(&self, key: &str) -> Option<Value> {
        let d = V1::get(key)?;
        if let Some(slot) = modulation::depth_slot(key) {
            let route = self.routes().iter().find(|r| r["slot"] == slot)?;
            if self.current["set"].get(key).is_none() {
                return Some(json!((route["depth"].as_f64()? + 1.) / 2.));
            }
        }
        Some(
            self.current["set"]
                .get(key)
                .cloned()
                .unwrap_or_else(|| initial(d)),
        )
    }
    pub fn plain(&self, key: &str) -> Option<f64> {
        V1::get(key)?.denormalize(self.value(key)?.as_f64()?)
    }
    pub fn set_plain(&mut self, key: &str, value: f64) -> Result<(), String> {
        let x = V1::get(key)
            .and_then(|d| d.normalize(value))
            .ok_or_else(|| format!("Outside control range: {key}"))?;
        self.set(key, json!(x))
    }
    /// Performance spans are narrower than the underlying patch descriptors.
    pub fn performance(&mut self, mapping: &Mapping, plain: f64) -> Result<(), String> {
        let max = mapping
            .performance_max()
            .map(f64::from)
            .ok_or("Unknown performance control")?;
        if !(0.0..=max).contains(&plain) {
            return Err(format!("{}: expected 0–{max}", mapping.label));
        }
        self.set_plain(&mapping.key, plain)?;
        if mapping.key == "filter1.drive" && mapping.label == "Grit" {
            let grit = plain / max;
            if self.grit != Some(grit) {
                self.grit = Some(grit);
                self.bumped();
            }
        }
        Ok(())
    }

    pub fn wobble_rate(&mut self, rate: &str) -> Result<(), String> {
        if !WOBBLE_RATES.contains(&rate) {
            return Err("Choose a Wobble Rate division".into());
        }
        let mut next = self.current.clone();
        if let Some(set) = next["set"].as_object_mut() {
            set.remove("lfo1.pattern");
        }
        next["set"]["lfo1.sync"] = json!(rate);
        modulation::check(&next)?;
        self.current = next;
        self.bumped();
        Ok(())
    }
    /// Scalars use the v1 wire domain. Never coerce unknown controls to a default.
    pub fn set(&mut self, key: &str, value: Value) -> Result<(), String> {
        let d = V1::get(key)
            .filter(|d| valid(d, &value))
            .ok_or_else(|| format!("Invalid value: {key}"))?;
        let mut next = self.current.clone();
        next["set"][key] = value;
        modulation::check(&next)?;
        self.current = next;
        // Only a successful Grit gesture in performance() re-arms the insert.
        if key == "filter1.drive" {
            self.unlink_shaper();
        }
        if V1::destination(key).is_some() {
            self.last = Some(d.key);
        }
        self.bumped();
        Ok(())
    }
    pub fn request(&self) -> Option<Request> {
        if !self.dirty() {
            return None;
        }
        let replace = self.preset.is_some();
        let mut body = json!({"version":1,"set":self.current["set"],"route":self.current.get("route").cloned().unwrap_or_else(||json!([]))});
        // Factory selection re-expands before overrides even with no previous patch.
        // Compare against that expansion, not the previously opened sound.
        let baseline = if let Some(preset) = &self.preset {
            body["preset"] = json!(preset.patch["preset"].as_str().unwrap_or(&preset.name));
            &preset.patch
        } else {
            &self.original
        };
        for key in RATE_PATTERNS {
            if baseline["set"].get(key).is_some() && self.current["set"].get(key).is_none() {
                body["set"][key] = Value::Null;
            }
        }
        Some(Request {
            target: self.target,
            body,
            replace,
            last_touched: self.last,
            grit: self.grit,
        })
    }
}

#[cfg(test)]
mod tests;
