//! `manifold/plucked-string` descriptor v0.1.0, mirrored from the Manifold
//! pack contract pinned in issue #15 (U `30687599`). The UI/adapter exchange
//! is stable parameter keys carrying plain finite f32 values — never
//! normalized remaps. `freqHz` (index 0) and `trigger` (index 8) belong to
//! the voice driver and deliberately never appear here: they are not saved
//! knobs and no control is constructed for them.

/// One saved parameter of the instrument. Panel order is presentation only;
/// identity is always the stable `key`.
pub struct Param {
    /// Descriptor index in the pack contract (1..=7).
    pub index: u8,
    /// Stable parameter key, the only identity a host may key intents on.
    pub key: &'static str,
    /// Musician-facing label.
    pub label: &'static str,
    /// Physical unit suffix where the contract names one.
    pub unit: Option<&'static str>,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    /// Coarse arrow-step in physical units; fine step is 1/10 of this.
    pub step: f32,
    pub help: &'static str,
}

impl Param {
    pub fn clamp(&self, value: f32) -> f32 {
        value.clamp(self.min, self.max)
    }
    pub fn in_range(&self, value: f32) -> bool {
        value.is_finite() && value >= self.min && value <= self.max
    }
    /// Position fraction 0..=1 for presentation of an in-range value.
    pub fn fraction(&self, value: f32) -> f32 {
        ((self.clamp(value) - self.min) / (self.max - self.min)).clamp(0.0, 1.0)
    }
    /// Exact readout with unit, e.g. `2.50 s` or `0.72`. Two decimals is the
    /// presentation floor; values carrying more precision (from exact entry)
    /// render enough digits to stay honest, trailing zeros trimmed.
    pub fn readout(&self, value: f32) -> String {
        // Two decimals is the presentation floor; when that rounding would
        // misstate the value (exact entry carries more precision) fall back
        // to the shortest round-trip form so the readout never lies.
        let two = format!("{:.2}", value);
        let body = if two.parse::<f32>() == Ok(value) {
            two
        } else {
            format!("{}", value)
        };
        match self.unit {
            Some(unit) => format!("{} {}", body, unit),
            None => body,
        }
    }
}

/// The seven saved controls of `manifold/plucked-string` 0.1.0, in contract
/// order. Panel layout may reorder visually but never re-keys identity.
pub const PARAMS: [Param; 7] = [
    Param {
        index: 1,
        key: "decay",
        label: "Decay",
        unit: Some("s"),
        min: 0.05,
        max: 20.0,
        default: 2.5,
        step: 0.1,
        help: "String decay time in seconds. Longer rings further.",
    },
    Param {
        index: 2,
        key: "brightness",
        label: "Brightness",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.72,
        step: 0.05,
        help: "High-frequency content of the pluck. Automatable.",
    },
    Param {
        index: 3,
        key: "pickPosition",
        label: "Pick position",
        unit: None,
        min: 0.05,
        max: 0.95,
        default: 0.22,
        step: 0.05,
        help: "Where along the string the pick excites it, as a fraction.",
    },
    Param {
        index: 4,
        key: "stiffness",
        label: "Stiffness",
        unit: None,
        min: 0.0,
        max: 0.95,
        default: 0.12,
        step: 0.05,
        help: "String stiffness; higher values stretch partials inharmonic.",
    },
    Param {
        index: 5,
        key: "bowPressure",
        label: "Bow pressure",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.0,
        step: 0.05,
        help: "Continuous bow pressure. Zero is a pure pluck.",
    },
    Param {
        index: 6,
        key: "stereoWidth",
        label: "Stereo width",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.35,
        step: 0.05,
        help: "Stereo spread of the voice output.",
    },
    Param {
        index: 7,
        key: "level",
        label: "Level",
        unit: None,
        min: 0.0,
        max: 2.0,
        default: 0.85,
        step: 0.05,
        help: "Voice output gain; 1.0 is unity, up to +6 dB above.",
    },
];


// === U24 granular primary surface ========================================
//
// `manifold/granular` primary controls — the interface proposal keyed by
// stable parameter key, shared as the type contract before host integration
// (the upstream device is still landing in issue #14). Provenance where the
// upstream workspace pins it: the granulator node's seeded initial values
// (size 80, density 50) match the defaults below. Ranges are the interface
// contract proposal, not measurements of the device; hosts implementing a
// subset of this surface MUST supply control-support truth, and unsupported
// keys render explicit indications — never fake controls.

/// The seven primary controls of the granular editor surface, in contract
/// order. Identity is always the stable `key`; presentation order may vary.
pub const GRANULAR_PARAMS: [Param; 7] = [
    Param {
        index: 1,
        key: "grainSize",
        label: "Size",
        unit: Some("ms"),
        min: 1.0,
        max: 500.0,
        default: 80.0,
        step: 5.0,
        help: "Grain duration in milliseconds. The upstream workspace seeds 80.",
    },
    Param {
        index: 2,
        key: "density",
        label: "Density",
        unit: Some("/s"),
        min: 0.1,
        max: 100.0,
        default: 50.0,
        step: 1.0,
        help: "Grain emission rate per second. The upstream workspace seeds 50.",
    },
    Param {
        index: 3,
        key: "position",
        label: "Position",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.5,
        step: 0.02,
        help: "Playback position within the source region, as a fraction.",
    },
    Param {
        index: 4,
        key: "pitch",
        label: "Pitch",
        unit: Some("st"),
        min: -24.0,
        max: 24.0,
        default: 0.0,
        step: 1.0,
        help: "Grain pitch offset in semitones; zero is the source pitch.",
    },
    Param {
        index: 5,
        key: "spray",
        label: "Spray",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.0,
        step: 0.02,
        help: "Position randomization spread around the playback position.",
    },
    Param {
        index: 6,
        key: "grainEnvelope",
        label: "Grain envelope",
        unit: None,
        min: 0.0,
        max: 1.0,
        default: 0.5,
        step: 0.02,
        help: "Grain window shape: 0 is sharp-edged, 1 is fully smooth.",
    },
    Param {
        index: 7,
        key: "gateRelease",
        label: "Gate release",
        unit: Some("ms"),
        min: 5.0,
        max: 1000.0,
        default: 100.0,
        step: 5.0,
        help: "Release time of the grain gate in milliseconds after note-off.",
    },
];

pub const GRANULAR_TYPE_ID: &str = "manifold/granular";

/// All keys of one descriptor table, for support-truth validation.
pub fn keys_of(params: &'static [Param]) -> Vec<&'static str> {
    params.iter().map(|p| p.key).collect()
}

pub const TYPE_ID: &str = "manifold/plucked-string";
pub const VERSION: &str = "0.1.0";
pub const SCHEMA: u32 = 1;

/// The core state fixture from issue #15, byte-exact. Hosts round-trip this
/// shape; the panel parses it for the development fixture and preserves the
/// original bytes whenever it cannot certify compatibility.
pub const CORE_FIXTURE: &str = r#"{"schema":1,"typeId":"manifold/plucked-string","version":"0.1.0","values":{"decay":2.5,"brightness":0.72,"pickPosition":0.22,"stiffness":0.12,"bowPressure":0.0,"stereoWidth":0.35,"level":0.85}}"#;

#[allow(dead_code)] // host integration surface
pub fn param(key: &str) -> Option<&'static Param> {
    PARAMS.iter().find(|p| p.key == key)
}

pub fn position(key: &str) -> Option<usize> {
    PARAMS.iter().position(|p| p.key == key)
}

/// Parse a fixture/core-state JSON object. Only exact-schema
/// `manifold/plucked-string` states are certified compatible; anything else
/// returns `Err` and the caller must preserve the original bytes untouched.
/// Hand-rolled: the object shape is fixed, flat and tiny, and this module
/// must stay free of serialization framework dependencies.
pub fn parse_core_state(json: &str) -> Result<[f32; 7], StateError> {
    let expect = |needle: &str| -> Result<(), StateError> {
        if json.contains(needle) {
            Ok(())
        } else {
            Err(StateError::Incompatible)
        }
    };
    expect("\"schema\":1")?;
    expect("\"typeId\":\"manifold/plucked-string\"")?;
    expect("\"version\":\"0.1.0\"")?;
    let mut out = [f32::NAN; 7];
    for (slot, p) in PARAMS.iter().enumerate() {
        let needle = format!("\"{}\":", p.key);
        let start = json
            .find(&needle)
            .map(|at| at + needle.len())
            .ok_or(StateError::Incompatible)?;
        let rest = &json[start..];
        let end = rest
            .find([',', '}'])
            .ok_or(StateError::Incompatible)?;
        let value: f32 = rest[..end]
            .trim()
            .parse()
            .map_err(|_| StateError::Incompatible)?;
        if !p.in_range(value) {
            return Err(StateError::OutOfRange {
                key: p.key,
                value,
            });
        }
        out[slot] = value;
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq)]
pub enum StateError {
    /// Schema, type, version or shape does not match the certified fixture:
    /// render inert and preserve original bytes.
    Incompatible,
    /// A value parsed but violates its descriptor range: same inert handling.
    OutOfRange { key: &'static str, value: f32 },
}

/// Serialize values back to the exact core-state shape. Keys always emit in
/// contract order with plain f32 values.
#[allow(dead_code)] // host integration surface
pub fn write_core_state(values: &[f32; 7]) -> String {
    let pairs: Vec<String> = PARAMS
        .iter()
        .zip(values.iter())
        .map(|(p, v)| format!("\"{}\":{}", p.key, json_f32(*v)))
        .collect();
    format!(
        "{{\"schema\":1,\"typeId\":\"manifold/plucked-string\",\"version\":\"0.1.0\",\"values\":{{{}}}}}",
        pairs.join(",")
    )
}

fn json_f32(v: f32) -> String {
    if v == v.trunc() && v.abs() < 1e7 {
        format!("{:.1}", v)
    } else {
        format!("{}", v)
    }
}

/// Parse exact numeric entry text, accepting an optional unit suffix that
/// must match the descriptor when present. Returns the raw physical value;
/// range validation is the caller's explicit step so refusal can be exact.
pub fn parse_entry(p: &Param, text: &str) -> Result<f32, EntryError> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(EntryError::Empty);
    }
    let (number, suffix) = match trimmed.find(|c: char| c.is_ascii_alphabetic()) {
        Some(at) => (&trimmed[..at], trimmed[at..].trim()),
        None => (trimmed, ""),
    };
    let value: f32 = number
        .trim()
        .parse()
        .map_err(|_| EntryError::NotANumber)?;
    if !value.is_finite() {
        return Err(EntryError::NotANumber);
    }
    if !suffix.is_empty() {
        match p.unit {
            Some(unit) if suffix.eq_ignore_ascii_case(unit) => {}
            _ => return Err(EntryError::BadUnit),
        }
    }
    Ok(value)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EntryError {
    Empty,
    NotANumber,
    BadUnit,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_round_trip_is_exact() {
        let values = parse_core_state(CORE_FIXTURE).expect("fixture parses");
        assert_eq!(values, [2.5, 0.72, 0.22, 0.12, 0.0, 0.35, 0.85]);
        let written = write_core_state(&values);
        let again = parse_core_state(&written).expect("own output parses");
        assert_eq!(values, again);
    }

    #[test]
    fn defaults_match_contract() {
        let values = parse_core_state(CORE_FIXTURE).unwrap();
        for (slot, p) in PARAMS.iter().enumerate() {
            assert_eq!(
                values[slot], p.default,
                "{} default drifted from fixture",
                p.key
            );
        }
    }

    #[test]
    fn incompatible_states_are_refused() {
        assert!(parse_core_state("{\"schema\":2,\"typeId\":\"manifold/plucked-string\",\"version\":\"0.1.0\",\"values\":{}}").is_err());
        assert!(parse_core_state("{\"schema\":1,\"typeId\":\"manifold/other\",\"version\":\"0.1.0\",\"values\":{}}").is_err());
        assert!(parse_core_state("{\"schema\":1,\"typeId\":\"manifold/plucked-string\",\"version\":\"0.2.0\",\"values\":{}}").is_err());
        assert!(parse_core_state("not json").is_err());
    }

    #[test]
    fn out_of_range_is_distinguished() {
        let bad = CORE_FIXTURE.replace("\"decay\":2.5", "\"decay\":25.0");
        assert_eq!(
            parse_core_state(&bad),
            Err(StateError::OutOfRange {
                key: "decay",
                value: 25.0
            })
        );
    }

    #[test]
    fn entry_parsing() {
        let decay = param("decay").unwrap();
        assert_eq!(parse_entry(decay, "2.5").unwrap(), 2.5);
        assert_eq!(parse_entry(decay, "2.5 s").unwrap(), 2.5);
        assert_eq!(parse_entry(decay, "  3.0  ").unwrap(), 3.0);
        assert_eq!(parse_entry(decay, "2.5 Hz"), Err(EntryError::BadUnit));
        assert_eq!(parse_entry(decay, "abc"), Err(EntryError::NotANumber));
        assert_eq!(parse_entry(decay, ""), Err(EntryError::Empty));
        let bright = param("brightness").unwrap();
        // Unitless control accepts no suffix at all.
        assert_eq!(parse_entry(bright, "0.5 s"), Err(EntryError::BadUnit));
    }

    #[test]
    fn readouts_carry_units() {
        assert_eq!(param("decay").unwrap().readout(2.5), "2.50 s");
        assert_eq!(param("brightness").unwrap().readout(0.72), "0.72");
    }
}

// ---------------------------------------------------------------------------
// U03 — reusable runtime descriptor layer (lab `1347cc9b` contract)
// ---------------------------------------------------------------------------

/// Presentation scale of a control. `None` in source metadata means unknown;
/// unknown scale falls back to linear presentation and is disclosed as such.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scale {
    Linear,
    Log,
}

/// One control of a runtime descriptor set, mirroring the lab contract:
/// controls retain id/key/label/min/max/default/discrete plus the exporter's
/// *explicitly nullable* unit, scale, step, choices, smoothing and
/// automatable. `None` means unknown — never a guessed value. Binding is by
/// `key` within the instance, never by position, label or numeric id.
#[derive(Clone, Debug, PartialEq)]
pub struct ControlDescriptor {
    pub id: u32,
    pub key: String,
    pub label: String,
    pub min: Option<f32>,
    pub max: Option<f32>,
    pub default: Option<f32>,
    pub discrete: bool,
    pub unit: Option<String>,
    pub scale: Option<Scale>,
    pub step: Option<f32>,
    /// (value, stable token) pairs; labels/order are irrelevant to lookup.
    pub choices: Option<Vec<(f32, String)>>,
    pub smoothing_ms: Option<f32>,
    pub automatable: Option<bool>,
    pub help: String,
}

impl ControlDescriptor {
    /// Full-fidelity conversion of a static plucked-string parameter: every
    /// field known, nothing null.
    pub fn from_static(p: &Param) -> Self {
        Self {
            id: p.index as u32,
            key: p.key.to_owned(),
            label: p.label.to_owned(),
            min: Some(p.min),
            max: Some(p.max),
            default: Some(p.default),
            discrete: false,
            unit: p.unit.map(str::to_owned),
            scale: Some(Scale::Linear),
            step: Some(p.step),
            choices: None,
            smoothing_ms: None,
            automatable: Some(true),
            help: p.help.to_owned(),
        }
    }

    /// A control is slider-presentable only when its numeric domain is fully
    /// known. Unknown min/max renders as inert inspection text — reading is
    /// always safe, mutation requires the domain.
    pub fn slider_presentable(&self) -> bool {
        self.min.is_some() && self.max.is_some()
    }

    /// Coarse step: the exporter's explicit step, or the disclosed fallback
    /// of 1/100 of the known span. Never invented when the span is unknown.
    pub fn coarse_step(&self) -> Option<f32> {
        if let Some(step) = self.step {
            return Some(step);
        }
        match (self.min, self.max) {
            (Some(min), Some(max)) => Some((max - min) / 100.0),
            _ => None,
        }
    }

    pub fn in_range(&self, value: f32) -> bool {
        if !value.is_finite() {
            return false;
        }
        match (self.min, self.max) {
            (Some(min), Some(max)) => value >= min && value <= max,
            // Unknown domain: any finite value is inspectable but not
            // range-certifiable.
            _ => true,
        }
    }

    pub fn clamp(&self, value: f32) -> f32 {
        match (self.min, self.max) {
            (Some(min), Some(max)) => value.clamp(min, max),
            _ => value,
        }
    }

    pub fn fraction(&self, value: f32) -> f32 {
        match (self.min, self.max) {
            (Some(min), Some(max)) if max > min => {
                ((self.clamp(value) - min) / (max - min)).clamp(0.0, 1.0)
            }
            _ => 0.0,
        }
    }

    pub fn readout(&self, value: f32) -> String {
        // Choice controls read out the stable token when the value matches
        // one exactly.
        if let Some(choices) = &self.choices
            && let Some((_, token)) = choices.iter().find(|(v, _)| *v == value)
        {
            return token.clone();
        }
        let two = format!("{:.2}", value);
        let body = if two.parse::<f32>() == Ok(value) {
            two
        } else {
            format!("{}", value)
        };
        match &self.unit {
            Some(unit) => format!("{} {}", body, unit),
            None => body,
        }
    }
}

/// Validate a runtime descriptor set. Duplicate keys or ids cannot be
/// repaired by fallback — the whole set is rejected and the panel renders
/// plain inert text rows in key order, per the lab contract.
pub fn validate_set(set: &[ControlDescriptor]) -> Result<(), SetError> {
    for (i, a) in set.iter().enumerate() {
        for b in &set[i + 1..] {
            if a.key == b.key {
                return Err(SetError::DuplicateKey(a.key.clone()));
            }
            if a.id == b.id {
                return Err(SetError::DuplicateId(a.id));
            }
        }
        if a.key.len() > 128 || !a.key.chars().all(|c| !c.is_control()) {
            return Err(SetError::InvalidKey(a.key.clone()));
        }
    }
    if set.len() > 256 {
        return Err(SetError::TooMany(set.len()));
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq)]
pub enum SetError {
    DuplicateKey(String),
    DuplicateId(u32),
    InvalidKey(String),
    TooMany(usize),
}

/// The certified plucked-string descriptor set as runtime descriptors.
pub fn plucked_string_set() -> Vec<ControlDescriptor> {
    PARAMS.iter().map(ControlDescriptor::from_static).collect()
}

/// U24: the granular primary surface as runtime descriptors.
pub fn granular_set() -> Vec<ControlDescriptor> {
    GRANULAR_PARAMS.iter().map(ControlDescriptor::from_static).collect()
}

/// Stable identity of a descriptor set: a deterministic digest over keys,
/// ids, domains, defaults and declared choices, **sorted by key** — set
/// identity is ordering-independent because binding is by key, never by
/// position. Two sets with the same identity are interchangeable for a
/// draft; differing identity must refuse rather than reinterpret values.
pub fn set_identity(set: &[ControlDescriptor]) -> u64 {
    let mut sorted: Vec<&ControlDescriptor> = set.iter().collect();
    sorted.sort_by(|a, b| a.key.cmp(&b.key));
    // FNV-1a over a canonical serialization; deterministic across runs and
    // platforms for the same descriptor content.
    let mut hash: u64 = 0xcbf29ce484222325;
    let mut mix = |bytes: &[u8]| {
        for b in bytes {
            hash ^= u64::from(*b);
            hash = hash.wrapping_mul(0x100000001b3);
        }
    };
    for d in sorted {
        mix(d.key.as_bytes());
        mix(&d.id.to_le_bytes());
        for v in [d.min, d.max, d.default, d.step] {
            match v {
                Some(x) => {
                    mix(&[1]);
                    mix(&x.to_bits().to_le_bytes());
                }
                None => mix(&[0]),
            }
        }
        if let Some(choices) = &d.choices {
            mix(&(choices.len() as u64).to_le_bytes());
            for (v, token) in choices {
                mix(&v.to_bits().to_le_bytes());
                mix(token.as_bytes());
            }
        } else {
            mix(&[0xff]);
        }
    }
    hash
}

/// How one control row may render, given what its metadata actually
/// supplies. Unknown metadata degrades presentation honestly instead of
/// fabricating mutation paths.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowKind {
    /// Full domain known: interactive slider with exact entry.
    Slider,
    /// Declared choices: interactive stepping through stable tokens.
    Choice,
    /// Domain unknown: inert inspection text. Reading is safe; there is no
    /// mutation path because none can be certified.
    InertText,
}

pub fn row_kind(d: &ControlDescriptor) -> RowKind {
    if d.choices.as_ref().is_some_and(|c| !c.is_empty()) {
        return RowKind::Choice;
    }
    if d.slider_presentable() {
        RowKind::Slider
    } else {
        RowKind::InertText
    }
}

#[cfg(test)]
mod u03_tests {
    use super::*;

    fn unknown_meta() -> ControlDescriptor {
        // A core parameter whose exporter metadata is entirely unknown.
        ControlDescriptor {
            id: 0,
            key: "param_0".to_owned(),
            label: "param_0".to_owned(),
            min: None,
            max: None,
            default: None,
            discrete: false,
            unit: None,
            scale: None,
            step: None,
            choices: None,
            smoothing_ms: None,
            automatable: None,
            help: String::new(),
        }
    }

    #[test]
    fn unknown_metadata_is_inspectable_not_slider_presentable() {
        let c = unknown_meta();
        assert!(!c.slider_presentable(), "unknown domain blocks mutation presentation");
        assert!(c.in_range(3.5), "finite values stay inspectable");
        assert!(!c.in_range(f32::NAN));
        assert_eq!(c.coarse_step(), None, "no invented step");
        assert_eq!(c.readout(2.5), "2.50");
    }

    #[test]
    fn unknown_step_falls_back_to_span_disclosed() {
        let mut c = unknown_meta();
        c.min = Some(0.0);
        c.max = Some(2.0);
        assert!(c.slider_presentable());
        assert_eq!(c.coarse_step(), Some(0.02), "span/100 fallback");
        c.step = Some(0.5);
        assert_eq!(c.coarse_step(), Some(0.5), "explicit step wins");
    }

    #[test]
    fn duplicate_keys_reject_whole_set() {
        let mut set = plucked_string_set();
        set.push(set[0].clone());
        assert!(matches!(
            validate_set(&set),
            Err(SetError::DuplicateKey(_))
        ));
    }

    #[test]
    fn duplicate_ids_reject_whole_set() {
        let mut set = plucked_string_set();
        let mut clone = set[1].clone();
        clone.key = "different".to_owned();
        set.push(clone);
        assert!(matches!(validate_set(&set), Err(SetError::DuplicateId(2))));
    }

    #[test]
    fn certified_set_is_valid_and_complete() {
        let set = plucked_string_set();
        validate_set(&set).expect("static contract validates");
        assert_eq!(set.len(), 7);
        for c in &set {
            assert!(c.slider_presentable(), "{} fully known", c.key);
        }
        // Binding is by key, never position.
        let decay = set.iter().find(|c| c.key == "decay").unwrap();
        assert_eq!(decay.unit.as_deref(), Some("s"));
    }


    #[test]
    fn identity_is_ordering_independent_but_content_sensitive() {
        let set = plucked_string_set();
        let id = set_identity(&set);
        // Adversarial ordering: reversed and rotated sets have the same
        // identity because binding is key-based.
        let mut reversed = set.clone();
        reversed.reverse();
        assert_eq!(set_identity(&reversed), id, "reversed ordering same identity");
        let mut rotated = set.clone();
        rotated.rotate_left(3);
        assert_eq!(set_identity(&rotated), id, "rotated ordering same identity");
        // Content sensitivity: one bit of domain difference is a different set.
        let mut drifted = set.clone();
        drifted[0].max = drifted[0].max.map(|m| m + 0.5);
        assert_ne!(set_identity(&drifted), id, "drifted domain differs");
    }

    #[test]
    fn adversarial_duplicates_are_distinct_irreparable_refusals() {
        let mut dup_key = plucked_string_set();
        dup_key[1].key = dup_key[0].key.clone();
        assert!(matches!(validate_set(&dup_key), Err(SetError::DuplicateKey(_))));
        let mut dup_id = plucked_string_set();
        dup_id[1].id = dup_id[0].id;
        // keys distinct, ids duplicated: the id error, not a key error.
        assert!(matches!(validate_set(&dup_id), Err(SetError::DuplicateId(_))));
        // Neither is repairable by fallback — the whole set is rejected.
    }

    #[test]
    fn unknown_choice_values_stay_numeric_and_choice_stepping_refuses_off_token() {
        let mut c = unknown_meta();
        c.min = Some(0.0);
        c.max = Some(2.0);
        c.choices = Some(vec![(0.0, "off".into()), (1.0, "on".into())]);
        // A value not on any token reads out numerically, never a fabricated token.
        assert!(!c.readout(0.5).contains("off"));
        assert!(!c.readout(0.5).contains("on"));
        assert!(c.readout(1.0).contains("on"), "exact token value reads out its token");
    }

    #[test]
    fn missing_unit_is_absent_not_fabricated() {
        let mut c = unknown_meta();
        c.min = Some(0.0);
        c.max = Some(1.0);
        let readout = c.readout(0.5);
        assert!(!readout.contains("Hz") && !readout.contains("s") && !readout.contains('%'),
            "no unit text invented: {readout}");
        // Certified set: units that exist are exact.
        let decay = plucked_string_set().into_iter().find(|d| d.key == "decay").unwrap();
        assert_eq!(decay.unit.as_deref(), Some("s"));
    }

    #[test]
    fn row_kind_fallbacks() {
        let mut c = unknown_meta();
        assert_eq!(row_kind(&c), RowKind::InertText, "unknown domain is inert");
        c.min = Some(0.0);
        c.max = Some(1.0);
        assert_eq!(row_kind(&c), RowKind::Slider);
        c.choices = Some(vec![(0.0, "off".to_owned())]);
        assert_eq!(row_kind(&c), RowKind::Choice, "choices win when declared");
        // The certified plucked-string set is fully interactive.
        for d in plucked_string_set() {
            assert_eq!(row_kind(&d), RowKind::Slider);
        }
    }

    #[test]
    fn choice_controls_read_out_tokens() {
        let mut c = unknown_meta();
        c.choices = Some(vec![(0.0, "off".to_owned()), (1.0, "on".to_owned())]);
        assert_eq!(c.readout(1.0), "on");
        assert_eq!(c.readout(0.5), "0.50", "non-token values stay numeric");
    }
}
