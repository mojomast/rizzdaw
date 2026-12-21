//! Host-neutral portable Forge preset bank identity and labels.
//!
//! A portable Forge patch is self-contained: the `preset` string is provenance,
//! never a lookup required for playback. Hosts own files, `.vstpreset` or other
//! containers, importer/browser UI, persistence and activation. This module
//! decodes/validates patch JSON without inventing a container format, gives
//! banks and entries stable host-supplied identities plus content fingerprints,
//! disambiguates duplicate display names, and classifies embedded patches as
//! referenced, missing-reference or embedded-custom sounds. Import diagnostics
//! classify unsupported versions, invalid recipes, absent origin metadata and
//! malformed portable session envelopes without mutating the current sound.
//! Session recipe validation is host-neutral but caller-calibrated: consumers
//! supply identities from their exact canonical recipe catalog, so this module
//! does not duplicate or freeze synthesis revision data. Everything here is
//! control-thread presentation data; no DSP or synthesis behavior is duplicated.

use super::{Draft, Mapping, Target, validate};
use rizz_dsp::forge::params::DESCRIPTORS;
use serde::Serialize;
use serde::de::{self, MapAccess, SeqAccess, Visitor};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Maximum portable patch payload accepted by the shared decoder. This mirrors
/// the native-slot patch budget and keeps hostile metadata bounded on the
/// control thread. Hosts still own container sizes and session envelopes.
pub const PORTABLE_PATCH_JSON_LIMIT: usize = 128 * 1024;
/// Maximum portable bank/entry key length. Keys are opaque host-stable identity
/// components, not display text.
pub const PORTABLE_IDENTITY_MAX_CHARS: usize = 256;
/// Maximum display label length accepted for imported portable entries.
pub const PORTABLE_DISPLAY_MAX_CHARS: usize = 128;

struct StrictJson(Value);
struct StrictJsonVisitor;

impl<'de> serde::Deserialize<'de> for StrictJson {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        deserializer.deserialize_any(StrictJsonVisitor)
    }
}

impl<'de> Visitor<'de> for StrictJsonVisitor {
    type Value = StrictJson;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("JSON with unique object keys")
    }

    fn visit_bool<E>(self, value: bool) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Bool(value)))
    }

    fn visit_i64<E>(self, value: i64) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Number(value.into())))
    }

    fn visit_u64<E>(self, value: u64) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Number(value.into())))
    }

    fn visit_f64<E>(self, value: f64) -> Result<Self::Value, E>
    where
        E: de::Error,
    {
        let number = serde_json::Number::from_f64(value)
            .ok_or_else(|| de::Error::custom("non-finite JSON number"))?;
        Ok(StrictJson(Value::Number(number)))
    }

    fn visit_str<E>(self, value: &str) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::String(value.to_owned())))
    }

    fn visit_string<E>(self, value: String) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::String(value)))
    }

    fn visit_none<E>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Null))
    }

    fn visit_unit<E>(self) -> Result<Self::Value, E> {
        Ok(StrictJson(Value::Null))
    }

    fn visit_seq<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut values = Vec::new();
        while let Some(StrictJson(value)) = access.next_element::<StrictJson>()? {
            values.push(value);
        }
        Ok(StrictJson(Value::Array(values)))
    }

    fn visit_map<A>(self, mut access: A) -> Result<Self::Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        let mut object = serde_json::Map::new();
        while let Some(key) = access.next_key::<String>()? {
            if object.contains_key(&key) {
                return Err(de::Error::custom(format!(
                    "duplicate JSON object key {key:?}"
                )));
            }
            let StrictJson(value) = access.next_value::<StrictJson>()?;
            object.insert(key, value);
        }
        Ok(StrictJson(Value::Object(object)))
    }
}

fn write_canonical_json(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Value::Number(value) => {
            if let Some(value) = value.as_i64() {
                out.push_str(&value.to_string());
            } else if let Some(value) = value.as_u64() {
                out.push_str(&value.to_string());
            } else if let Some(value) = value.as_f64() {
                if value == 0. {
                    out.push('0');
                } else if value.is_finite()
                    && value.fract() == 0.
                    && value.abs() <= 9_007_199_254_740_992.
                {
                    out.push_str(&(value as i64).to_string());
                } else {
                    out.push_str(
                        &serde_json::to_string(&value)
                            .expect("serializing a finite JSON number cannot fail"),
                    );
                }
            }
        }
        Value::String(value) => out.push_str(
            &serde_json::to_string(value).expect("serializing a JSON string cannot fail"),
        ),
        Value::Array(values) => {
            out.push('[');
            for (index, value) in values.iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                write_canonical_json(value, out);
            }
            out.push(']');
        }
        Value::Object(values) => {
            out.push('{');
            let mut entries = values.iter().collect::<Vec<_>>();
            entries.sort_by_key(|(left, _)| *left);
            for (index, (key, value)) in entries.into_iter().enumerate() {
                if index != 0 {
                    out.push(',');
                }
                out.push_str(
                    &serde_json::to_string(key).expect("serializing a JSON key cannot fail"),
                );
                out.push(':');
                write_canonical_json(value, out);
            }
            out.push('}');
        }
    }
}

/// Canonical JSON bytes used for portable content digests. Object keys are
/// recursively sorted and insignificant whitespace/input number spelling is
/// removed, so equivalent patches fingerprint alike even if a host changes
/// serde_json map-order features or preserves source ordering.
fn canonical_bytes(patch: &Value) -> Result<Vec<u8>, String> {
    let mut out = String::new();
    write_canonical_json(patch, &mut out);
    Ok(out.into_bytes())
}

fn digest_bytes(bytes: &[u8]) -> String {
    let mut hasher = ContentHasher::new();
    hasher.update(bytes);
    hasher.finish_hex()
}

/// Deterministic non-cryptographic content fingerprint. It detects catalog or
/// payload drift across portable hosts without adding a cryptographic trust
/// boundary; host file verification remains outside this contract.
struct ContentHasher {
    first: u64,
    second: u64,
    len: u64,
}

impl ContentHasher {
    fn new() -> Self {
        Self {
            first: 0xcbf2_9ce4_8422_2325,
            second: 0x8422_2325_cbf2_9ce4,
            len: 0,
        }
    }

    fn update(&mut self, bytes: &[u8]) {
        const PRIME: u64 = 0x0000_0100_0000_01b3;
        for byte in bytes {
            self.first = (self.first ^ u64::from(*byte)).wrapping_mul(PRIME);
            self.second = (self.second ^ u64::from(*byte).rotate_left(1)).wrapping_mul(PRIME);
        }
        self.len = self.len.wrapping_add(bytes.len() as u64);
    }

    fn finish_hex(self) -> String {
        format!("{:016x}{:016x}{:016x}", self.first, self.second, self.len)
    }
}

/// Canonical classification of a portable patch's origin against the
/// immutable factory library. The classification is evidence-only: it never
/// derives, substitutes or repairs sound data. A missing origin is explicit —
/// the embedded self-contained sound still stands on its own, and nothing
/// silently becomes the factory sound it merely names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PatchOriginKind {
    /// Provenance names a factory preset and the sound content is identical
    /// to that factory preset.
    FactoryKnown,
    /// Provenance names a factory preset but the sound content differs — the
    /// sound was edited after leaving the factory.
    EditedFactory,
    /// Provenance does not match the factory preset whose sound content is
    /// embedded byte-identically: a renamed factory copy.
    RenamedEmbedded,
    /// Provenance names a factory preset that does not exist in the immutable
    /// library and the sound content matches no factory preset. The origin
    /// reference is unresolvable; the sound is still its own embedded data.
    MissingFactory,
    /// No provenance token at all, or no factory relationship in either
    /// direction: a self-contained embedded custom sound.
    EmbeddedCustom,
}

/// Read-only patch-origin presentation.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PatchOriginView {
    pub kind: PatchOriginKind,
    pub provenance: Option<String>,
    /// The factory preset whose content is embedded, when one is known by
    /// exact sound digest either as the named preset (`FactoryKnown` /
    /// `EditedFactory`) or as the content-identical source of a renamed copy
    /// (`RenamedEmbedded`). Never populated for a missing origin: a missing
    /// reference resolves nothing.
    pub factory_identity: Option<String>,
    pub text: String,
    pub accessibility_text: String,
}

fn factory_sound_digest(name: &str, patch_json: &str) -> Option<(String, String)> {
    let value: Value = serde_json::from_str(patch_json).ok()?;
    let portable = PortablePatch::from_patch(value).ok()?;
    Some((name.to_owned(), portable.sound_digest().to_owned()))
}

/// Classify a portable patch against the immutable factory library. The scan
/// compares canonical sound digests only — never parameter-by-parameter
/// similarity — so a single scalar edit is `EditedFactory`, never "close
/// enough" to factory.
pub fn patch_origin_view(patch: &PortablePatch) -> PatchOriginView {
    let provenance = patch.provenance().map(str::to_owned);
    let sound_digest = patch.sound_digest().to_owned();
    let named_factory = provenance
        .as_deref()
        .and_then(rizz_dsp::forge::presets::find);
    let named_digest = named_factory.and_then(|preset| {
        factory_sound_digest(preset.name, &preset.patch_json()).map(|(_, digest)| digest)
    });

    let kind;
    let mut factory_identity = None;
    if let (Some(preset), Some(named_digest)) = (named_factory, named_digest) {
        factory_identity = Some(preset.name.to_owned());
        kind = if named_digest == sound_digest {
            PatchOriginKind::FactoryKnown
        } else {
            PatchOriginKind::EditedFactory
        };
    } else {
        // The named factory is absent or there is no provenance: detect a
        // renamed copy by exact content identity across the whole library.
        let content_match = rizz_dsp::forge::presets::ALL.iter().find_map(|preset| {
            factory_sound_digest(preset.name, &preset.patch_json())
                .and_then(|(name, digest)| (digest == sound_digest).then_some(name))
        });
        match (content_match, provenance.is_some()) {
            (Some(name), _) => {
                factory_identity = Some(name);
                kind = PatchOriginKind::RenamedEmbedded;
            }
            (None, true) => kind = PatchOriginKind::MissingFactory,
            (None, false) => kind = PatchOriginKind::EmbeddedCustom,
        }
    }

    let text = match kind {
        PatchOriginKind::FactoryKnown => {
            format!("factory · {}", provenance.clone().unwrap_or_default())
        }
        PatchOriginKind::EditedFactory => format!(
            "edited factory · {}",
            provenance.clone().unwrap_or_default()
        ),
        PatchOriginKind::RenamedEmbedded => format!(
            "renamed embedded · factory content of {}",
            factory_identity.clone().unwrap_or_default()
        ),
        PatchOriginKind::MissingFactory => format!(
            "missing factory origin · {}",
            provenance.clone().unwrap_or_default()
        ),
        PatchOriginKind::EmbeddedCustom => "embedded custom · no origin metadata".into(),
    };
    let accessibility_text = match kind {
        PatchOriginKind::FactoryKnown => format!(
            "This patch is the known factory preset {} with identical sound content.",
            provenance.clone().unwrap_or_default()
        ),
        PatchOriginKind::EditedFactory => format!(
            "This patch names the factory preset {} but its sound content has been edited.",
            provenance.clone().unwrap_or_default()
        ),
        PatchOriginKind::RenamedEmbedded => format!(
            "This patch embeds the exact sound content of factory preset {} under a different name.",
            factory_identity.clone().unwrap_or_default()
        ),
        PatchOriginKind::MissingFactory => format!(
            "This patch names factory preset {}, which does not exist in the factory library. The embedded sound is self-contained and no fallback sound is derived or substituted.",
            provenance.clone().unwrap_or_default()
        ),
        PatchOriginKind::EmbeddedCustom => {
            "This patch is a self-contained embedded custom sound with no origin metadata.".into()
        }
    };
    PatchOriginView {
        kind,
        provenance,
        factory_identity,
        text,
        accessibility_text,
    }
}

fn valid_provenance_token(text: &str) -> bool {
    (1..=64).contains(&text.chars().count()) && !text.contains(['\r', '\n', '\u{2028}', '\u{2029}'])
}

fn comparison_target() -> Target {
    Target {
        track: rizz_core::TrackId::from_u128(0),
        slot: rizz_core::DeviceId::from_u128(0),
        revision: 0,
    }
}

fn json_sound_values_equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => {
            left == right || left.as_f64() == right.as_f64()
        }
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .zip(right)
                    .all(|(left, right)| json_sound_values_equal(left, right))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left.iter().all(|(key, left)| {
                    right
                        .get(key)
                        .is_some_and(|right| json_sound_values_equal(left, right))
                })
        }
        _ => left == right,
    }
}

fn json_sound_slices_equal(left: &[Value], right: &[Value]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| json_sound_values_equal(left, right))
}

fn drafts_sound_equal(left: &Draft, right: &Draft) -> bool {
    DESCRIPTORS.iter().all(|descriptor| {
        match (left.value(descriptor.key), right.value(descriptor.key)) {
            (Some(left), Some(right)) => json_sound_values_equal(&left, &right),
            (None, None) => true,
            _ => false,
        }
    }) && json_sound_slices_equal(left.routes(), right.routes())
}

/// Compare the self-contained sound portion of two validated patches using
/// the canonical descriptor defaults and route representation, while ignoring
/// top-level preset provenance. Numeric JSON spellings that denote the same
/// finite control value compare equal. This is control-thread library matching
/// only; it does not compile or evaluate audio.
pub fn portable_sound_semantically_equal(left: &PortablePatch, right: &PortablePatch) -> bool {
    let target = comparison_target();
    let Ok(left) = Draft::new(target, left.patch.clone()) else {
        return false;
    };
    let Ok(right) = Draft::new(target, right.patch.clone()) else {
        return false;
    };
    drafts_sound_equal(&left, &right)
}

/// Canonical decoded portable patch plus representation-independent digests.
/// `patch_digest` includes provenance metadata; `sound_digest` removes only
/// the top-level `preset` provenance token. Both use canonical JSON ordering,
/// not original file byte formatting. Implicit descriptor defaults are not
/// expanded for the digest; semantic factory comparison is handled separately.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortablePatch {
    patch: Value,
    provenance: Option<String>,
    patch_digest: String,
    sound_digest: String,
}

fn decode_strict_patch_json(bytes: &[u8]) -> Result<Value, String> {
    if bytes.len() > PORTABLE_PATCH_JSON_LIMIT {
        return Err("Portable Forge patch JSON exceeds 128 KiB".into());
    }
    Ok(serde_json::from_slice::<StrictJson>(bytes)
        .map_err(|e| format!("Invalid portable Forge patch JSON: {e}"))?
        .0)
}

impl PortablePatch {
    /// Validate an already decoded canonical patch value. Hosts that decode
    /// through a stricter shared runtime path may use this directly; no
    /// container or session envelope is interpreted here.
    pub fn from_patch(patch: Value) -> Result<Self, String> {
        validate(&patch)?;
        let provenance = patch
            .get("preset")
            .and_then(Value::as_str)
            .map(str::to_owned);
        if let Some(token) = &provenance
            && !valid_provenance_token(token)
        {
            return Err("Portable Forge patch preset provenance must be 1–64 characters without line breaks".into());
        }
        let bytes = canonical_bytes(&patch)?;
        let mut sound = patch.clone();
        if let Some(object) = sound.as_object_mut() {
            object.remove("preset");
        }
        let sound_bytes = canonical_bytes(&sound)?;
        Ok(Self {
            patch,
            provenance,
            patch_digest: digest_bytes(&bytes),
            sound_digest: digest_bytes(&sound_bytes),
        })
    }

    /// Decode portable patch JSON while rejecting duplicate object keys,
    /// including duplicate keys produced through equivalent JSON escapes.
    /// This is patch decoding only: host container/session formats remain
    /// owned by the host and shared runtime adapters.
    pub fn decode_json(bytes: &[u8]) -> Result<Self, String> {
        Self::from_patch(decode_strict_patch_json(bytes)?)
    }

    pub fn patch(&self) -> &Value {
        &self.patch
    }

    /// Provenance token stored in the embedded patch. It is metadata, not a
    /// lookup required for playback.
    pub fn provenance(&self) -> Option<&str> {
        self.provenance.as_deref()
    }

    pub fn patch_digest(&self) -> &str {
        &self.patch_digest
    }

    /// Digest of the self-contained sound data with only provenance removed.
    pub fn sound_digest(&self) -> &str {
        &self.sound_digest
    }
}

/// Machine-stable category for portable Forge session import diagnostics.
/// These categories classify validation only; they do not define a container
/// format or authorize mutation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PortableImportIssueKind {
    UnsupportedVersion,
    InvalidRecipe,
    AbsentOrigin,
    MalformedSession,
}

/// Whether the diagnostic blocks the import. An absent origin is deliberately
/// a warning because portable patches are self-contained embedded sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PortableImportSeverity {
    Error,
    Warning,
}

/// Canonical visual/accessibility diagnostic for one nonmutating import
/// validation failure or warning. Hosts own dialog chrome, file identity and
/// focus recovery, but must preserve the machine kind and blocked/available
/// distinction.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableImportIssue {
    pub kind: PortableImportIssueKind,
    pub severity: PortableImportSeverity,
    pub detail: String,
    pub visual_text: String,
    pub accessibility_text: String,
    pub import_blocked: bool,
    pub nonmutating: bool,
}

fn portable_import_issue(
    kind: PortableImportIssueKind,
    detail: impl Into<String>,
) -> PortableImportIssue {
    let detail = detail.into();
    let (severity, visual_text, spoken) = match kind {
        PortableImportIssueKind::UnsupportedVersion => (
            PortableImportSeverity::Error,
            "Unsupported Forge session version · import blocked",
            format!(
                "Unsupported portable Forge session version. {detail}. Import is blocked; the current sound remains unchanged."
            ),
        ),
        PortableImportIssueKind::InvalidRecipe => (
            PortableImportSeverity::Error,
            "Invalid Forge recipe · import blocked",
            format!(
                "Invalid portable Forge recipe. {detail}. Import is blocked; the current sound remains unchanged."
            ),
        ),
        PortableImportIssueKind::AbsentOrigin => (
            PortableImportSeverity::Warning,
            "No origin metadata · embedded custom sound",
            format!(
                "Portable Forge patch has no origin metadata. {detail}. It can import as a self-contained embedded custom sound."
            ),
        ),
        PortableImportIssueKind::MalformedSession => (
            PortableImportSeverity::Error,
            "Malformed Forge session · import blocked",
            format!(
                "Malformed portable Forge session. {detail}. Import is blocked; the current sound remains unchanged."
            ),
        ),
    };
    PortableImportIssue {
        kind,
        severity,
        detail,
        visual_text: visual_text.into(),
        accessibility_text: spoken,
        import_blocked: severity == PortableImportSeverity::Error,
        nonmutating: true,
    }
}

/// Maximum portable session envelope accepted by the shared diagnostic
/// decoder. This mirrors the external adapter session budget and keeps hostile
/// metadata bounded on the control thread.
pub const PORTABLE_SESSION_JSON_LIMIT: usize = 192 * 1024;
/// Number of normalized values in the host-neutral portable session parameter
/// bank. The first seven positions are the live continuous Forge destinations;
/// positions 7–13 are wheel, pressure, bend, sustain, all-notes-off, panic and
/// program respectively. Numeric host parameter IDs remain host-owned.
pub const PORTABLE_SESSION_PARAM_COUNT: usize = 14;
const SESSION_CONTINUOUS_COUNT: usize = 7;
const SESSION_BEND: usize = 9;
const SESSION_PROGRAM: usize = 13;

/// Caller-supplied canonical recipe identity. Hosts must provide this from the
/// canonical recipe catalog for the exact code revision performing the import;
/// the shared diagnostic contract deliberately does not duplicate or freeze
/// recipe revisions inside `rizz-vm`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PortableRecipeIdentity {
    pub revision: u32,
    pub catalog_version: u32,
}

/// Whether a portable session carried exact recipe identities or predates that
/// identity object. Legacy sessions may import for compatibility, but hosts
/// must not present them as proof of exact recipe-revision parity.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PortableSessionRecipeState {
    Exact,
    Legacy,
}

/// Validated portable session payload. The embedded patch remains
/// self-contained; provenance and digests are presentation metadata only.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableSessionState {
    pub patch_json: String,
    pub params: [f64; PORTABLE_SESSION_PARAM_COUNT],
    pub recipe_state: PortableSessionRecipeState,
    pub provenance: Option<String>,
    pub patch_digest: String,
    pub sound_digest: String,
}

/// Nonmutating diagnostic result for one portable session payload. The decoded
/// session is available to consumers but omitted from serialized vector reports
/// so diagnostics do not duplicate the complete sound payload.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableSessionImportReport {
    #[serde(skip)]
    session: Option<PortableSessionState>,
    pub issues: Vec<PortableImportIssue>,
    pub can_import: bool,
}

impl PortableSessionImportReport {
    pub fn session(&self) -> Option<&PortableSessionState> {
        self.session.as_ref()
    }

    pub fn into_session(self) -> Option<PortableSessionState> {
        self.session
    }
}

fn normalized_program_position(index: usize) -> f64 {
    let count = rizz_dsp::forge::presets::ALL.len();
    if count <= 1 {
        0.
    } else {
        index as f64 / (count - 1) as f64
    }
}

fn portable_session_params(patch: &Value) -> [f64; PORTABLE_SESSION_PARAM_COUNT] {
    let mut values = [0.; PORTABLE_SESSION_PARAM_COUNT];
    for (index, value) in values.iter_mut().enumerate().take(SESSION_CONTINUOUS_COUNT) {
        let descriptor = &DESCRIPTORS[index];
        *value = descriptor
            .normalize(f64::from(descriptor.default))
            .unwrap_or(0.);
    }
    values[SESSION_BEND] = 0.5;
    if let Some(program) = patch
        .get("preset")
        .and_then(Value::as_str)
        .and_then(|name| {
            rizz_dsp::forge::presets::ALL
                .iter()
                .position(|preset| preset.name == name)
        })
    {
        values[SESSION_PROGRAM] = normalized_program_position(program);
    } else if let Some(factory) = rizz_dsp::forge::presets::ALL
        .iter()
        .position(|preset| preset.name == "Wobble 1/8T")
    {
        values[SESSION_PROGRAM] = normalized_program_position(factory);
    }
    if let Some(set) = patch.get("set").and_then(Value::as_object) {
        for (index, value) in values.iter_mut().enumerate().take(SESSION_CONTINUOUS_COUNT) {
            if let Some(saved) = set
                .get(DESCRIPTORS[index].key)
                .and_then(Value::as_f64)
                .filter(|value| (0.0..=1.0).contains(value))
            {
                *value = saved;
            }
        }
    }
    values
}

fn portable_table_reference<'a>(patch: &'a Value, key: &str) -> &'a str {
    patch
        .get("set")
        .and_then(Value::as_object)
        .and_then(|set| set.get(key))
        .and_then(Value::as_str)
        .unwrap_or("Basic")
}

fn validate_session_recipe_identities(
    state: &serde_json::Map<String, Value>,
    patch: &Value,
    recipe_identity: &impl Fn(&str) -> Option<PortableRecipeIdentity>,
) -> Result<PortableSessionRecipeState, String> {
    let Some(recipes) = state.get("recipes") else {
        return Ok(PortableSessionRecipeState::Legacy);
    };
    let entries = recipes.as_object().ok_or_else(|| {
        "The recipes field must be an object with osc1 and osc2 identities".to_owned()
    })?;
    if entries.len() != 2 {
        return Err("The recipes field must contain exactly osc1 and osc2 identities".into());
    }
    for (slot, key) in [("osc1", "osc1.table"), ("osc2", "osc2.table")] {
        let entry = entries
            .get(slot)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("The recipes field is missing a complete {slot} identity"))?;
        if entry.len() != 3 {
            return Err(format!(
                "The {slot} recipe identity must contain exactly name, revision and catalog_version"
            ));
        }
        let name = entry
            .get("name")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("The {slot} recipe identity is missing a string name"))?;
        let revision = entry
            .get("revision")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| format!("The {slot} recipe identity has an invalid revision"))?;
        let catalog_version = entry
            .get("catalog_version")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok())
            .ok_or_else(|| format!("The {slot} recipe identity has an invalid catalog version"))?;
        let actual = portable_table_reference(patch, key);
        let identity = recipe_identity(name)
            .ok_or_else(|| format!("Unknown Forge oscillator recipe {name:?}"))?;
        if name != actual {
            return Err(format!(
                "The {slot} recipe identity {name:?} does not match the embedded patch table {actual:?}"
            ));
        }
        if revision != identity.revision || catalog_version != identity.catalog_version {
            return Err(format!(
                "The {slot} recipe identity has unsupported revision {revision} or catalog version {catalog_version}"
            ));
        }
    }
    Ok(PortableSessionRecipeState::Exact)
}

/// Classify portable Forge session JSON without mutating editor or host state.
/// The caller supplies canonical recipe identity lookup for its exact catalog
/// revision. Whole absence of `recipes` is legacy compatibility input, while a
/// present but partial, unknown, mismatched or stale identity blocks import.
/// Patch decoding rejects duplicate object keys before canonical validation.
pub fn diagnose_portable_session_import(
    bytes: &[u8],
    recipe_identity: impl Fn(&str) -> Option<PortableRecipeIdentity>,
) -> PortableSessionImportReport {
    let finish = |session: Option<PortableSessionState>, issues: Vec<PortableImportIssue>| {
        let can_import = session.is_some()
            && issues
                .iter()
                .all(|issue| issue.severity != PortableImportSeverity::Error);
        PortableSessionImportReport {
            session,
            issues,
            can_import,
        }
    };
    let malformed = |detail: String| {
        finish(
            None,
            vec![portable_import_issue(
                PortableImportIssueKind::MalformedSession,
                detail,
            )],
        )
    };
    if bytes.len() > PORTABLE_SESSION_JSON_LIMIT {
        return malformed(format!(
            "Portable Forge session JSON exceeds {PORTABLE_SESSION_JSON_LIMIT} bytes"
        ));
    }
    let state = match serde_json::from_slice::<StrictJson>(bytes) {
        Ok(state) => state.0,
        Err(error) => {
            return malformed(format!("Invalid portable Forge session JSON: {error}"));
        }
    };
    let Some(object) = state.as_object() else {
        return malformed("Portable Forge session must be a JSON object".into());
    };
    match object.get("version") {
        Some(version) if version.as_u64() == Some(1) => {}
        Some(version) if version.as_u64().is_some() => {
            return finish(
                None,
                vec![portable_import_issue(
                    PortableImportIssueKind::UnsupportedVersion,
                    format!("Expected portable Forge session version 1; found {version}"),
                )],
            );
        }
        Some(_) => {
            return malformed("Portable Forge session version must be an unsigned integer".into());
        }
        None => return malformed("Portable Forge session is missing its version field".into()),
    }
    let Some(patch_json) = object.get("patch").and_then(Value::as_str) else {
        return malformed("Portable Forge session is missing a string patch field".into());
    };
    if patch_json.len() > PORTABLE_PATCH_JSON_LIMIT {
        return malformed(format!(
            "Embedded Forge patch JSON exceeds {PORTABLE_PATCH_JSON_LIMIT} bytes"
        ));
    }
    let Some(saved_params) = object.get("params").and_then(Value::as_array) else {
        return malformed("Portable Forge session is missing a params array".into());
    };
    if saved_params.len() > PORTABLE_SESSION_PARAM_COUNT {
        return malformed(format!(
            "Portable Forge session has {} params; at most {PORTABLE_SESSION_PARAM_COUNT} are supported",
            saved_params.len()
        ));
    }
    let patch = match decode_strict_patch_json(patch_json.as_bytes()) {
        Ok(patch) => patch,
        Err(error) => return malformed(format!("Embedded Forge patch is malformed: {error}")),
    };
    if let Some(version) = patch.get("version")
        && version.as_u64().is_some_and(|value| value != 1)
    {
        return finish(
            None,
            vec![portable_import_issue(
                PortableImportIssueKind::UnsupportedVersion,
                format!("Expected embedded Forge patch version 1; found {version}"),
            )],
        );
    }
    let patch = match PortablePatch::from_patch(patch) {
        Ok(patch) => patch,
        Err(error) => {
            let kind = if matches!(
                error.as_str(),
                "Unsupported Forge value: osc1.table" | "Unsupported Forge value: osc2.table"
            ) {
                PortableImportIssueKind::InvalidRecipe
            } else {
                PortableImportIssueKind::MalformedSession
            };
            return finish(None, vec![portable_import_issue(kind, error)]);
        }
    };
    let mut params = portable_session_params(patch.patch());
    for (index, value) in saved_params.iter().enumerate() {
        let Some(value) = value.as_f64().filter(|value| (0.0..=1.0).contains(value)) else {
            return malformed(format!(
                "Portable Forge session param {index} must be a finite normalized value in 0.0..=1.0"
            ));
        };
        params[index] = value;
    }
    let recipe_state =
        match validate_session_recipe_identities(object, patch.patch(), &recipe_identity) {
            Ok(state) => state,
            Err(error) => {
                return finish(
                    None,
                    vec![portable_import_issue(
                        PortableImportIssueKind::InvalidRecipe,
                        error,
                    )],
                );
            }
        };
    let session = PortableSessionState {
        patch_json: patch_json.to_owned(),
        params,
        recipe_state,
        provenance: patch.provenance().map(str::to_owned),
        patch_digest: patch.patch_digest().to_owned(),
        sound_digest: patch.sound_digest().to_owned(),
    };
    let mut issues = Vec::new();
    if patch.provenance().is_none() {
        issues.push(portable_import_issue(
            PortableImportIssueKind::AbsentOrigin,
            "The embedded patch has no preset provenance token",
        ));
    }
    finish(Some(session), issues)
}

fn valid_identity_component(text: &str, what: &str) -> Result<String, String> {
    if text.is_empty()
        || text.chars().count() > PORTABLE_IDENTITY_MAX_CHARS
        || text.trim() != text
        || text.chars().any(char::is_control)
    {
        return Err(format!(
            "Portable Forge {what} must be 1–{PORTABLE_IDENTITY_MAX_CHARS} non-control characters without outer whitespace"
        ));
    }
    Ok(text.to_owned())
}

fn valid_display_label(text: &str, what: &str) -> Result<String, String> {
    let text = text.trim();
    if text.is_empty()
        || text.chars().count() > PORTABLE_DISPLAY_MAX_CHARS
        || text.chars().any(char::is_control)
    {
        return Err(format!(
            "Portable Forge {what} must be 1–{PORTABLE_DISPLAY_MAX_CHARS} non-control characters"
        ));
    }
    Ok(text.to_owned())
}

/// Host-supplied portable entry input. `key` is durable identity within the
/// bank and is never inferred from the display name; `name` is display text
/// and may duplicate other rows. The embedded patch remains the sound data.
#[derive(Clone, Debug, PartialEq)]
pub struct PortableBankEntryInput {
    pub key: String,
    pub name: String,
    pub patch: PortablePatch,
    pub mappings: Vec<Mapping>,
}

/// How the embedded patch relates to the immutable factory catalog through
/// its provenance token. An exact factory patch is a factory row only when the
/// token names that factory sound; an untagged bit-identical copy remains an
/// embedded custom row because its provenance is different.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind")]
pub enum PortableEntryKind {
    Factory { index: usize },
    ModifiedFactory { index: usize },
    Custom,
}

impl PortableEntryKind {
    fn accessibility_text(self) -> &'static str {
        match self {
            Self::Factory { .. } => "factory preset",
            Self::ModifiedFactory { .. } => "modified factory preset",
            Self::Custom => "custom preset",
        }
    }

    fn search_text(self) -> &'static str {
        match self {
            Self::Factory { .. } => "factory exact",
            Self::ModifiedFactory { .. } => "modified factory",
            Self::Custom => "custom embedded",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct PortableBankEntry {
    key: String,
    name: String,
    patch: PortablePatch,
    mappings: Vec<Mapping>,
    kind: PortableEntryKind,
}

fn semantically_equals_factory(patch: &Value, index: usize) -> bool {
    let Some(factory) = rizz_dsp::forge::presets::ALL.get(index) else {
        return false;
    };
    let Ok(factory_patch) = serde_json::from_str::<Value>(&factory.patch_json()) else {
        return false;
    };
    let target = comparison_target();
    let Ok(draft) = Draft::new(target, patch.clone()) else {
        return false;
    };
    let Ok(factory_draft) = Draft::new(target, factory_patch) else {
        return false;
    };
    drafts_sound_equal(&draft, &factory_draft)
}

fn entry_kind(patch: &PortablePatch) -> PortableEntryKind {
    let Some(token) = patch.provenance() else {
        return PortableEntryKind::Custom;
    };
    let Some(index) = rizz_dsp::forge::presets::ALL
        .iter()
        .position(|preset| preset.name == token)
    else {
        return PortableEntryKind::Custom;
    };
    if semantically_equals_factory(patch.patch(), index) {
        PortableEntryKind::Factory { index }
    } else {
        PortableEntryKind::ModifiedFactory { index }
    }
}

fn hash_text(hasher: &mut ContentHasher, text: &str) {
    hasher.update(&(text.len() as u64).to_le_bytes());
    hasher.update(text.as_bytes());
}

fn hash_bytes(hasher: &mut ContentHasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
}

/// One portable bank. `key` is the host-stable source identity (for example a
/// durable library URI), while `fingerprint` is a content revision digest of
/// ordered display names, embedded patches and mappings. The fingerprint does
/// not include host-local paths or keys, so identical portable content has the
/// same identity across hosts.
#[derive(Clone, Debug, PartialEq)]
pub struct PortableBank {
    pub key: String,
    pub label: String,
    pub fingerprint: String,
    entries: Vec<PortableBankEntry>,
}

impl PortableBank {
    pub fn new(
        key: impl AsRef<str>,
        label: impl AsRef<str>,
        entries: Vec<PortableBankEntryInput>,
    ) -> Result<Self, String> {
        let key = valid_identity_component(key.as_ref(), "bank key")?;
        let label = valid_display_label(label.as_ref(), "bank label")?;
        if entries.len() > 4096 {
            return Err("Portable Forge bank cannot contain more than 4096 entries".into());
        }
        let mut keys = BTreeSet::new();
        let mut out = Vec::with_capacity(entries.len());
        for (index, entry) in entries.into_iter().enumerate() {
            let entry_key = valid_identity_component(&entry.key, "entry key")?;
            if !keys.insert(entry_key.clone()) {
                return Err(format!(
                    "Portable Forge bank entry key {entry_key:?} is duplicated"
                ));
            }
            let name = valid_display_label(&entry.name, "entry display name")?;
            if name.is_empty() {
                return Err(format!(
                    "Portable Forge bank entry {index} has no display name"
                ));
            }
            let kind = entry_kind(&entry.patch);
            out.push(PortableBankEntry {
                key: entry_key,
                name,
                patch: entry.patch,
                mappings: entry.mappings,
                kind,
            });
        }

        let mut hasher = ContentHasher::new();
        hash_text(&mut hasher, "rizz-forge-portable-bank/v1");
        for entry in &out {
            hash_text(&mut hasher, &entry.name);
            hash_bytes(
                &mut hasher,
                &canonical_bytes(entry.patch.patch())
                    .map_err(|e| format!("{}: {e}", entry.name))?,
            );
            for mapping in &entry.mappings {
                hash_text(&mut hasher, &mapping.label);
                hash_text(&mut hasher, &mapping.key);
            }
        }
        let fingerprint = hasher.finish_hex();
        Ok(Self {
            key,
            label,
            fingerprint,
            entries: out,
        })
    }

    pub fn entry_count(&self) -> usize {
        self.entries.len()
    }

    /// Canonical immutable factory library as a portable bank. Entry keys are
    /// exact factory names because V12 names are unique inside this fingerprinted
    /// catalog revision. Consumers must use the fingerprint, not the display
    /// label, when checking catalog revision compatibility.
    pub fn factory() -> Result<Self, String> {
        let entries = rizz_dsp::forge::presets::ALL
            .iter()
            .map(|factory| {
                let preset = super::Preset::from_factory(factory)?;
                Ok(PortableBankEntryInput {
                    key: factory.name.into(),
                    name: factory.name.into(),
                    patch: PortablePatch::from_patch(preset.patch)?,
                    mappings: preset.mappings,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Self::new("rizz://forge/factory", "Factory", entries)
    }
}

fn escape_component(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(*byte));
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// Stable host-neutral activation/favourite identity for one bank entry. The
/// key is a text encoding of the host-supplied bank and entry keys; it is not
/// derived from the duplicate-prone display name or the content fingerprint.
pub fn portable_entry_identity_key(bank_key: &str, entry_key: &str) -> String {
    format!(
        "rizz://forge-preset/{}/{}",
        escape_component(bank_key),
        escape_component(entry_key)
    )
}

/// Presentation and search labels for one flattened portable entry. `display_label`
/// is unique within the supplied bank set whenever duplicate display names exist;
/// `identity_key` remains stable even when the display label changes because a
/// new duplicate was inserted.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableEntryView {
    pub bank_key: String,
    pub bank_label: String,
    pub bank_fingerprint: String,
    pub entry_key: String,
    pub identity_key: String,
    pub name: String,
    pub display_label: String,
    pub favorite_label: String,
    pub accessibility_label: String,
    pub search_text: String,
    pub favorite: bool,
    pub duplicate_name_ordinal: Option<usize>,
    pub duplicate_name_count: usize,
    pub kind: PortableEntryKind,
    pub provenance_token: Option<String>,
    pub patch_digest: String,
    pub sound_digest: String,
    pub metadata_summary: Option<String>,
}

/// Reference target resolved from a provenance token. Factory references use
/// the immutable catalog index; portable references use stable bank/entry keys.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "target")]
pub enum PortableReferenceTarget {
    Factory {
        index: usize,
        label: String,
    },
    BankEntry {
        bank_key: String,
        entry_key: String,
        label: String,
    },
}

/// Classification of one self-contained patch against the supplied portable
/// banks. `MissingReference` and `AmbiguousReference` never mean the sound is
/// absent: the patch bytes are still embedded and loadable. They describe only
/// provenance.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "provenance")]
pub enum PortablePatchProvenance {
    EmbeddedCustom,
    Referenced {
        target: PortableReferenceTarget,
        exact: bool,
    },
    AmbiguousReference {
        name: String,
        candidates: usize,
    },
    MissingReference {
        name: String,
    },
}

impl PortablePatchProvenance {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::EmbeddedCustom => "embedded_custom",
            Self::Referenced { .. } => "referenced",
            Self::AmbiguousReference { .. } => "ambiguous_reference",
            Self::MissingReference { .. } => "missing_reference",
        }
    }

    pub fn visual_caption(&self) -> String {
        match self {
            Self::EmbeddedCustom => "Embedded custom".into(),
            Self::Referenced { exact: true, .. } => "Preset reference".into(),
            Self::Referenced { exact: false, .. } => "Modified preset reference".into(),
            Self::AmbiguousReference { .. } => "Ambiguous reference · embedded sound".into(),
            Self::MissingReference { .. } => "Missing reference · embedded sound".into(),
        }
    }

    pub fn accessibility_caption(&self) -> String {
        match self {
            Self::EmbeddedCustom => "Embedded custom sound".into(),
            Self::Referenced { target, exact } => {
                let label = match target {
                    PortableReferenceTarget::Factory { label, .. }
                    | PortableReferenceTarget::BankEntry { label, .. } => label,
                };
                if *exact {
                    format!("Preset reference {label}; embedded sound matches")
                } else {
                    format!("Modified preset reference {label}; embedded sound differs")
                }
            }
            Self::AmbiguousReference { name, candidates } => format!(
                "Ambiguous preset reference {name} with {candidates} candidates; embedded sound remains available"
            ),
            Self::MissingReference { name } => {
                format!("Missing preset reference {name}; embedded sound remains available")
            }
        }
    }
}

/// Borrowed activation payload for one portable entry. Hosts use the patch to
/// bind the actual self-contained sound and the mappings for preset-authored
/// performance shortcuts; neither is duplicated into presentation row models.
pub struct PortableEntryActivation<'a> {
    pub view: &'a PortableEntryView,
    pub patch: &'a PortablePatch,
    pub mappings: &'a [Mapping],
}

/// Flattened portable bank set with deterministic labels and favourite state.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortableBankSet {
    pub banks: Vec<String>,
    pub entries: Vec<PortableEntryView>,
    pub missing_favorite_keys: Vec<String>,
    #[serde(skip)]
    entry_patches: Vec<(PortablePatch, Vec<Mapping>)>,
}

fn normalized_name(text: &str) -> String {
    text.chars().flat_map(char::to_lowercase).collect()
}

impl PortableBankSet {
    /// Build deterministic cross-bank labels for the caller-supplied bank and
    /// entry order. Hosts that need stable duplicate ordinals must supply a
    /// stable order; activation/favourite identity keys are stable regardless.
    /// `favorite_keys` uses canonical `identity_key` strings. Unknown favourites
    /// are preserved explicitly in `missing_favorite_keys` rather than being
    /// rebound to a same-named row.
    pub fn new(banks: Vec<PortableBank>, favorite_keys: &[String]) -> Result<Self, String> {
        let mut bank_keys = BTreeSet::new();
        for bank in &banks {
            if !bank_keys.insert(bank.key.clone()) {
                return Err(format!(
                    "Portable Forge bank key {:?} is duplicated",
                    bank.key
                ));
            }
        }

        let mut groups: BTreeMap<String, usize> = BTreeMap::new();
        for bank in &banks {
            for entry in &bank.entries {
                *groups.entry(normalized_name(&entry.name)).or_insert(0) += 1;
            }
        }
        let mut seen: BTreeMap<String, usize> = BTreeMap::new();
        let favorites: BTreeSet<&str> = favorite_keys.iter().map(String::as_str).collect();
        let mut used = BTreeSet::new();
        let mut entries = Vec::new();
        let mut entry_patches = Vec::new();
        let mut bank_ids = Vec::with_capacity(banks.len());

        for bank in &banks {
            bank_ids.push(format!(
                "{} · {} · {} entries",
                bank.label,
                bank.fingerprint,
                bank.entries.len()
            ));
            for entry in &bank.entries {
                let normalized = normalized_name(&entry.name);
                let count = groups.get(&normalized).copied().unwrap_or(1);
                let occurrence = seen.entry(normalized).or_insert(0);
                *occurrence += 1;
                let ordinal = (*occurrence > 1 || count > 1).then_some(*occurrence);
                let display_label = if count > 1 {
                    format!("{} · preset {} of {}", entry.name, occurrence, count)
                } else {
                    entry.name.clone()
                };
                let identity_key = portable_entry_identity_key(&bank.key, &entry.key);
                let favorite = favorites.contains(identity_key.as_str());
                if favorite {
                    used.insert(identity_key.clone());
                }
                let favorite_label = if favorite {
                    format!("Favourite · {display_label} · {}", bank.label)
                } else {
                    format!("{display_label} · {}", bank.label)
                };
                let mut accessibility_label = format!(
                    "{}, {}, {}",
                    entry.name,
                    entry.kind.accessibility_text(),
                    bank.label
                );
                if count > 1 {
                    accessibility_label.push_str(&format!(
                        ", preset {} of {} with this display name",
                        occurrence, count
                    ));
                }
                if favorite {
                    accessibility_label.push_str(", favourite");
                }

                let mut metadata_summary = None;
                if let PortableEntryKind::Factory { index }
                | PortableEntryKind::ModifiedFactory { index } = entry.kind
                    && let Some(factory) = rizz_dsp::forge::presets::ALL.get(index)
                {
                    metadata_summary = Some(format!(
                        "{} · {} · {}",
                        factory.bank, factory.genre, factory.character
                    ));
                }

                let mut search_parts = vec![
                    entry.name.clone(),
                    display_label.clone(),
                    favorite_label.clone(),
                    bank.label.clone(),
                    bank.key.clone(),
                    entry.key.clone(),
                    entry.kind.search_text().to_owned(),
                ];
                if let Some(token) = entry.patch.provenance() {
                    search_parts.push(token.to_owned());
                }
                if let Some(metadata) = &metadata_summary {
                    search_parts.push(metadata.clone());
                }
                if let PortableEntryKind::Factory { index }
                | PortableEntryKind::ModifiedFactory { index } = entry.kind
                    && let Some(factory) = rizz_dsp::forge::presets::ALL.get(index)
                {
                    search_parts.extend(factory.tags.iter().map(|tag| (*tag).to_owned()));
                }
                if favorite {
                    search_parts.push("favourite".into());
                    search_parts.push("favorite".into());
                }
                let search_text = search_parts
                    .join("\n")
                    .chars()
                    .flat_map(char::to_lowercase)
                    .collect();

                entry_patches.push((entry.patch.clone(), entry.mappings.clone()));
                entries.push(PortableEntryView {
                    bank_key: bank.key.clone(),
                    bank_label: bank.label.clone(),
                    bank_fingerprint: bank.fingerprint.clone(),
                    entry_key: entry.key.clone(),
                    identity_key,
                    name: entry.name.clone(),
                    display_label,
                    favorite_label,
                    accessibility_label,
                    search_text,
                    favorite,
                    duplicate_name_ordinal: ordinal,
                    duplicate_name_count: count,
                    kind: entry.kind,
                    provenance_token: entry.patch.provenance().map(str::to_owned),
                    patch_digest: entry.patch.patch_digest().to_owned(),
                    sound_digest: entry.patch.sound_digest().to_owned(),
                    metadata_summary,
                });
            }
        }

        let missing_favorite_keys = favorites
            .into_iter()
            .filter(|key| !used.contains(*key))
            .map(str::to_owned)
            .collect();
        Ok(Self {
            banks: bank_ids,
            entries,
            missing_favorite_keys,
            entry_patches,
        })
    }

    /// Borrow the activation payload for a canonical identity key. Unknown or
    /// stale keys return `None`; hosts must not fall back to display-name lookup.
    pub fn activation(&self, identity_key: &str) -> Option<PortableEntryActivation<'_>> {
        let index = self
            .entries
            .iter()
            .position(|entry| entry.identity_key == identity_key)?;
        let (patch, mappings) = &self.entry_patches[index];
        Some(PortableEntryActivation {
            view: &self.entries[index],
            patch,
            mappings,
        })
    }

    /// Classify an externally opened embedded patch against this library. The
    /// patch remains self-contained in every variant. Exact factory matching is
    /// semantic canonical control/route equality; exact portable-entry matching
    /// uses the provenance-independent sound digest.
    pub fn classify_embedded_patch(&self, patch: &PortablePatch) -> PortablePatchProvenance {
        let Some(name) = patch.provenance() else {
            return PortablePatchProvenance::EmbeddedCustom;
        };

        #[derive(Clone)]
        struct Candidate {
            target: PortableReferenceTarget,
            factory_index: Option<usize>,
            entry_index: Option<usize>,
        }

        let mut candidates = Vec::new();
        if let Some(index) = rizz_dsp::forge::presets::ALL
            .iter()
            .position(|preset| preset.name == name)
        {
            candidates.push(Candidate {
                target: PortableReferenceTarget::Factory {
                    index,
                    label: name.to_owned(),
                },
                factory_index: Some(index),
                entry_index: None,
            });
        }
        for (entry_index, entry) in self.entries.iter().enumerate() {
            let canonical_factory_row = match entry.kind {
                PortableEntryKind::Factory { index } => rizz_dsp::forge::presets::ALL
                    .get(index)
                    .is_some_and(|factory| factory.name == entry.name),
                _ => false,
            };
            if entry.name == name && !canonical_factory_row {
                candidates.push(Candidate {
                    target: PortableReferenceTarget::BankEntry {
                        bank_key: entry.bank_key.clone(),
                        entry_key: entry.entry_key.clone(),
                        label: entry.display_label.clone(),
                    },
                    factory_index: None,
                    entry_index: Some(entry_index),
                });
            }
        }

        let exact = candidates
            .iter()
            .filter(|candidate| {
                if let Some(index) = candidate.factory_index {
                    semantically_equals_factory(patch.patch(), index)
                } else {
                    candidate.entry_index.is_some_and(|index| {
                        self.entry_patches[index].0.sound_digest() == patch.sound_digest()
                            || portable_sound_semantically_equal(
                                &self.entry_patches[index].0,
                                patch,
                            )
                    })
                }
            })
            .collect::<Vec<_>>();
        if exact.len() == 1 {
            return PortablePatchProvenance::Referenced {
                target: exact[0].target.clone(),
                exact: true,
            };
        }
        if exact.len() > 1 || candidates.len() > 1 {
            return PortablePatchProvenance::AmbiguousReference {
                name: name.to_owned(),
                candidates: candidates.len(),
            };
        }
        if let Some(candidate) = candidates.first() {
            return PortablePatchProvenance::Referenced {
                target: candidate.target.clone(),
                exact: false,
            };
        }
        PortablePatchProvenance::MissingReference {
            name: name.to_owned(),
        }
    }
}

/// Convenience matcher for host search indexes that do not retain the VM's
/// lowercase normalized text. It performs simple Unicode lowercase substring
/// matching over the canonical search text; hosts may implement richer ranking
/// but must not use display name equality as identity.
pub fn portable_entry_matches_text(entry: &PortableEntryView, query: &str) -> bool {
    let query = query
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .collect::<String>();
    query.is_empty()
        || query
            .split_whitespace()
            .all(|token| entry.search_text.contains(token))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn patch_with_token(token: Option<&str>) -> PortablePatch {
        let factory = rizz_dsp::forge::presets::find("Rain Chain").unwrap();
        let mut patch: Value = serde_json::from_str(&factory.patch_json()).unwrap();
        match token {
            Some(token) => patch["preset"] = serde_json::json!(token),
            None => {
                patch.as_object_mut().unwrap().remove("preset");
            }
        }
        PortablePatch::from_patch(patch).unwrap()
    }

    #[test]
    fn strict_patch_decoding_rejects_duplicate_keys_and_bad_provenance() {
        let duplicate = br#"{"version":1,"set":{},"set":{}}"#;
        assert!(
            PortablePatch::decode_json(duplicate)
                .unwrap_err()
                .contains("duplicate")
        );
        let mut patch: Value = serde_json::from_str(
            &rizz_dsp::forge::presets::find("Rain Chain")
                .unwrap()
                .patch_json(),
        )
        .unwrap();
        patch["preset"] = serde_json::json!("bad\nname");
        assert!(PortablePatch::from_patch(patch).is_err());
    }

    #[test]
    fn duplicate_labels_and_missing_favourites_do_not_rebind_names() {
        let a = PortableBankEntryInput {
            key: "a".into(),
            name: "Same".into(),
            patch: patch_with_token(None),
            mappings: vec![],
        };
        let b = PortableBankEntryInput {
            key: "b".into(),
            name: "Same".into(),
            patch: patch_with_token(Some("Missing")),
            mappings: vec![],
        };
        let bank = PortableBank::new("bank", "Bank", vec![a, b]).unwrap();
        let key_b = portable_entry_identity_key("bank", "b");
        let set = PortableBankSet::new(
            vec![bank],
            &[
                key_b.clone(),
                portable_entry_identity_key("bank", "missing"),
            ],
        )
        .unwrap();
        assert_eq!(set.entries[0].display_label, "Same · preset 1 of 2");
        assert_eq!(set.entries[1].display_label, "Same · preset 2 of 2");
        assert!(set.entries[1].favorite);
        assert_eq!(
            set.missing_favorite_keys,
            [portable_entry_identity_key("bank", "missing")]
        );
        assert_ne!(set.entries[0].identity_key, set.entries[1].identity_key);
    }
    #[test]
    fn mappings_and_entry_order_affect_bank_fingerprint() {
        let patch = patch_with_token(None);
        let entry = |key: &str, mappings| PortableBankEntryInput {
            key: key.into(),
            name: "Same".into(),
            patch: patch.clone(),
            mappings,
        };
        let plain = PortableBank::new("bank", "Bank", vec![entry("a", vec![])]).unwrap();
        let mapped = PortableBank::new(
            "bank",
            "Bank",
            vec![entry(
                "a",
                vec![Mapping {
                    label: "Macro".into(),
                    key: "macro1".into(),
                }],
            )],
        )
        .unwrap();
        assert_ne!(plain.fingerprint, mapped.fingerprint);

        let mut alpha = entry("a", vec![]);
        alpha.name = "Alpha".into();
        let mut beta = entry("b", vec![]);
        beta.name = "Beta".into();
        let forward = PortableBank::new("bank", "Bank", vec![alpha.clone(), beta.clone()]).unwrap();
        let reverse = PortableBank::new("bank", "Bank", vec![beta, alpha]).unwrap();
        assert_ne!(forward.fingerprint, reverse.fingerprint);

        let renamed_keys =
            PortableBank::new("bank", "Bank", vec![entry("a", vec![]), entry("b", vec![])])
                .unwrap();
        let reversed_identical_keys =
            PortableBank::new("bank", "Bank", vec![entry("b", vec![]), entry("a", vec![])])
                .unwrap();
        assert_eq!(
            renamed_keys.fingerprint, reversed_identical_keys.fingerprint,
            "durable host keys are identity inputs, not portable sound content"
        );
    }
}
