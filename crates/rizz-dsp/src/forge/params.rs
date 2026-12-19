//! V9 binds expanded keys to dense plan-local IDs. Never persist an index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParamId(pub u16);

/// Structural controls are never matrix destinations or smoothed parameters.
pub const RATE_PATTERNS: [&str; 4] = [
    "lfo1.pattern",
    "lfo2.pattern",
    "lfo3.pattern",
    "lfo4.pattern",
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Taper {
    Linear,
    Log,
    Integer,
    Choice(&'static [&'static str]),
}
#[derive(Clone, Copy, Debug)]
pub struct Descriptor {
    pub key: &'static str,
    pub unit: &'static str,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub taper: Taper,
    pub smoothing_ms: f32,
    pub help: &'static str,
}
pub trait Registry {
    fn descriptors(&self) -> &[Descriptor];
    fn resolve(&self, key: &str) -> Option<ParamId>;
}

/// Forge v1 scalar vocabulary. Only the first seven entries have live V8
/// destinations; the other IDs are for editing and discovery only.
pub struct V1;
pub const DESTINATIONS: usize = 7;
#[cfg(test)]
mod tests;
pub static DESCRIPTORS: [Descriptor; 394] = catalog::build();
mod catalog;

impl Registry for V1 {
    fn descriptors(&self) -> &'static [Descriptor] {
        &DESCRIPTORS
    }

    fn resolve(&self, key: &str) -> Option<ParamId> {
        DESCRIPTORS
            .iter()
            .position(|d| d.key == key)
            .map(|i| ParamId(i as u16))
    }
}

impl V1 {
    pub fn get(key: &str) -> Option<&'static Descriptor> {
        DESCRIPTORS.iter().find(|d| d.key == key)
    }
    pub fn destination(key: &str) -> Option<ParamId> {
        V1.resolve(key)
            .filter(|id| usize::from(id.0) < DESTINATIONS)
    }
}

impl Descriptor {
    /// Boolean choices use JSON booleans rather than the display labels.
    pub fn is_boolean(&self) -> bool {
        matches!(self.taper, Taper::Choice(["false", "true"]))
    }

    /// Convert a continuous wire value to physical units. Integer and
    /// choice controls are already discrete and do not use this mapping.
    pub fn denormalize(&self, x: f64) -> Option<f64> {
        if !(0.0..=1.).contains(&x) {
            return None;
        }
        let (a, b) = (f64::from(self.min), f64::from(self.max));
        match self.taper {
            Taper::Linear => Some(a + (b - a) * x),
            Taper::Log => Some((a * (b / a).powf(x)).clamp(a, b)),
            _ => None,
        }
    }

    pub fn normalize(&self, plain: f64) -> Option<f64> {
        let (a, b) = (f64::from(self.min), f64::from(self.max));
        // Descriptor endpoints are f32. Accept decimal input within one f32
        // epsilon of an endpoint, then snap to that exact endpoint so ms/Hz
        // type-in round-trips instead of failing by a tiny representation error.
        let a_tolerance = f64::from(f32::EPSILON) * a.abs();
        let b_tolerance = f64::from(f32::EPSILON) * b.abs();
        if !plain.is_finite() || plain < a - a_tolerance || plain > b + b_tolerance {
            return None;
        }
        let plain = plain.clamp(a, b);
        match self.taper {
            Taper::Linear => Some((plain - a) / (b - a)),
            Taper::Log => Some((plain / a).ln() / (b / a).ln()),
            _ => None,
        }
    }
}
