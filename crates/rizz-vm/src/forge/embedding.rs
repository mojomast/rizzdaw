//! Host-neutral Forge editor embedding geometry.
//!
//! The host/platform adapter owns native parenting, final integer view-rect
//! negotiation and clamping, physical-pixel details, lifetime and resize
//! choreography. These values are Interface preferences, not platform demands.
//! Layout, input, focus and accessibility coordinates are logical points; the
//! host translates to and from native physical pixels.

/// Logical-size extent independent of the host scale factor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LogicalSize {
    pub width: f32,
    pub height: f32,
}

impl LogicalSize {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}

/// Interface geometry preference for a resizable embedded editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmbeddingPreference {
    pub preferred_logical_size: LogicalSize,
    pub minimum_logical_size: LogicalSize,
    pub resizable: bool,
    pub fixed_aspect_ratio: Option<f32>,
}

/// Preferred embedded Forge editor geometry. Below the minimum the host may
/// clamp or scroll, but the Interface only contracts adaptive behavior down to
/// this extent. There is intentionally no fixed aspect ratio.
pub const EMBEDDING_PREFERENCE: EmbeddingPreference = EmbeddingPreference {
    preferred_logical_size: LogicalSize::new(1280., 720.),
    minimum_logical_size: LogicalSize::new(420., 280.),
    resizable: true,
    fixed_aspect_ratio: None,
};

/// Scale used when the host does not implement scale negotiation.
pub const FALLBACK_SCALE_FACTOR: f32 = 1.;

/// Resolve the host-advisory scale. Missing, non-finite and non-positive
/// values fall back to `1.0`; layout and input must remain correct without
/// host scale negotiation.
pub fn effective_scale_factor(host_scale: Option<f32>) -> f32 {
    host_scale
        .filter(|scale| scale.is_finite() && *scale > 0.)
        .unwrap_or(FALLBACK_SCALE_FACTOR)
}

/// Convert one physical-pixel distance to logical points using the canonical
/// host-advisory scale fallback. Input and layout stay correct when scale
/// negotiation is absent or malformed. Returns `None` for non-finite input.
pub fn physical_to_logical_points(physical: f32, host_scale: Option<f32>) -> Option<f32> {
    if !physical.is_finite() {
        return None;
    }
    let logical = physical / effective_scale_factor(host_scale);
    logical.is_finite().then_some(logical)
}
