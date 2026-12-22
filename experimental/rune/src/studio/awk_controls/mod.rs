//! Plugin parameter knob inspector for Studio (AWK01).
//!
//! Separated cleanly into a UI-agnostic interaction seam (`interaction`) and
//! a Rune view (`inspector`). Neither module depends on `rizz_core` or the
//! Studio controller; hosts supply a read-only [`EffectSnapshot`] and drain
//! typed [`Intent`] values queued by input handlers.

pub mod inspector;
pub mod interaction;

pub use interaction::{
    Address, EffectSnapshot, EffectStatus, InspectorState, Intent, ParamSnapshot,
};
