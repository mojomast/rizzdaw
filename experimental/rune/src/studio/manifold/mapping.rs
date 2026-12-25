//! U36: preview-only mapping table between the interface's seven granular
//! primary keys and the upstream granular adapter's `CONTROL_SPECS` (the
//! contract the 4k6 grain panel was built against). U39: the comparison is
//! pinned exactly — descriptor source `experimental/manifold-granular/src/
//! lib.rs` CONTROL_SPECS (lines 35 onward, twelve ControlSpec entries) at
//! `task/man-forge-native` commit `b5ad40363b6d3a31e8e4eef461ef52c236b9508f`;
//! the pinned tree is byte-identical to the lane tip at comparison time.
//! CONTROL_SPECS is not itself in the 4k6 tree — the grain panel references
//! it as "F19 CONTROL_SPECS". This table is evidence for the host
//! integration decision, not production dispatch: nothing here routes or
//! rewrites any value. No guessed mappings — where the two contracts
//! disagree the entry is honestly unresolved.

/// How one interface key maps to the upstream control contract.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mapping {
    /// Key, range and default align exactly; storage is the same plain f32
    /// domain on both sides, so values round-trip losslessly.
    Exact { control_id: u32 },
    /// Key and range align but the defaults differ — values round-trip, yet
    /// the initial preset truth needs an owner decision before integration.
    RangeExactDefaultDiffers { control_id: u32, upstream_default: f32 },
    /// Range or semantic mismatch — no honest mapping exists. Reported, not
    /// guessed.
    Unresolved { reason: &'static str },
}

/// One row of the mapping table, keyed by the interface contract key.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MappingRow {
    pub key: &'static str,
    pub mapping: Mapping,
    /// What the stored f32 means on the interface side (display unit) versus
    /// the upstream side, which carries no unit metadata at all — storage is
    /// a plain f32 in the spec range; units are presentation-level truth.
    pub storage_note: &'static str,
}

/// The seven primary keys in contract order, mapped against CONTROL_SPECS
/// ids 0..=11 exactly as pinned on the upstream lane.
pub const GRANULAR_MAPPING: [MappingRow; 7] = [
    MappingRow {
        key: "grainSize",
        mapping: Mapping::Exact { control_id: 0 },
        storage_note: "both sides store plain f32 in 1..=500; the interface presents milliseconds, upstream carries no unit metadata — same domain, no conversion",
    },
    MappingRow {
        key: "density",
        mapping: Mapping::RangeExactDefaultDiffers { control_id: 1, upstream_default: 20.0 },
        storage_note: "interface range 0.1..=100 vs upstream 1..=100 — the upstream minimum is HIGHER; values below 1.0/s storable interface-side have no upstream representation. Default differs: interface 50, upstream 20",
    },
    MappingRow {
        key: "position",
        mapping: Mapping::Exact { control_id: 2 },
        storage_note: "both sides store plain f32 0..=1 as a fraction of the source — same domain, no conversion",
    },
    MappingRow {
        key: "pitch",
        mapping: Mapping::Exact { control_id: 3 },
        storage_note: "both sides store plain f32 semitone offset -24..=24 — same domain, no conversion",
    },
    MappingRow {
        key: "spray",
        mapping: Mapping::RangeExactDefaultDiffers { control_id: 4, upstream_default: 0.2 },
        storage_note: "range exact 0..=1 both sides; default differs: interface 0.0, upstream 0.2. The 4k6 grain panel presents spray as a percentage — display-only scaling of the same stored f32, never a storage conversion",
    },
    MappingRow {
        key: "grainEnvelope",
        mapping: Mapping::Unresolved {
            reason: "upstream 'envelope' (id 7) is a DISCRETE 0..=4 shape selector; the interface contract is a continuous 0..=1 amount. Same thematic control, different semantics — a continuous-to-discrete mapping would fabricate a curve the device never specified",
        },
        storage_note: "key name differs too (grainEnvelope vs envelope) — unresolved wholesale",
    },
    MappingRow {
        key: "gateRelease",
        mapping: Mapping::Unresolved {
            reason: "no upstream control exists: the adapter hard-codes ATTACK_SECONDS 0.005 / RELEASE_SECONDS 0.080 as constants rather than exposing them as controls. Nothing to map to",
        },
        storage_note: "interface stores milliseconds 5..=1000; upstream has no storage for it at all",
    },
];

/// Upstream CONTROL_SPECS keys with no counterpart among the seven interface
/// primaries — reported for completeness, never silently absorbed.
pub const UNREPRESENTED_UPSTREAM_KEYS: [&str; 6] = [
    "wetMix", "freeze", "enabled", "regionStart", "regionEnd", "rootKey",
];

/// Round-trip a value through the mapping where one exists exactly:
/// storage is the same plain f32 domain on both sides, so a value inside
/// the intersection of both ranges round-trips losslessly. Returns None
/// where the mapping is unresolved or the value is outside the upstream
/// range — never a clamped guess.
pub fn round_trip(key: &str, value: f32) -> Option<f32> {
    let row = GRANULAR_MAPPING.iter().find(|r| r.key == key)?;
    let control_id = match row.mapping {
        Mapping::Exact { control_id } => control_id,
        Mapping::RangeExactDefaultDiffers { control_id, .. } => control_id,
        Mapping::Unresolved { .. } => return None,
    };
    // Upstream ranges exactly as CONTROL_SPECS pins them.
    let (min, max) = match control_id {
        0 => (1.0, 500.0),
        1 => (1.0, 100.0),
        2 => (0.0, 1.0),
        3 => (-24.0, 24.0),
        4 => (0.0, 1.0),
        _ => return None,
    };
    if value < min || value > max || !value.is_finite() {
        return None;
    }
    // Same storage domain both sides: identity round trip.
    Some(value)
}
