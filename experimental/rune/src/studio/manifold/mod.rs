//! Manifold instrument interface — Rune Studio native module (MAN-UI-01).
//!
//! Scope and ownership: this module is self-contained. It depends only on
//! the `rune` framework crate and `rizzdaw_rune::design` tokens, never on
//! `super::` studio internals, so it compiles standalone and integrates into
//! the Studio composition through a single registration line that Astra owns.
//! Nothing here touches audio, DSP, the engine, project documents or host
//! registration: the panel emits typed intents ([`Intent`]) keyed by
//! instance + stable parameter key, and the host adapter decides what they
//! mean. The development fixture is visibly labelled and makes no sound or
//! integration claims.
//!
//! Entry points:
//! - [`State`] — module root state (instances, editor session, add flow,
//!   development preset list).
//! - [`Action`] / [`reduce`] — every UI and host input through one funnel.
//! - [`Intent`] — typed outward effects keyed by instance + stable key.
//! - [`panel::view`] — the instrument editor panel.
//! - [`addflow::view`] — the add-instrument flow (Forge/Manifold catalog).
//! - [`Host`] — the two-method lens a composition root implements.

#[path = "descriptor.rs"]
pub mod descriptor;
#[path = "state.rs"]
pub mod state;
#[path = "panel.rs"]
pub mod panel;
#[path = "addflow.rs"]
pub mod addflow;
pub mod replace;
pub mod grid;

#[allow(unused_imports)] // integration surface: used by the host composition, not the harness
pub use state::{
    Action, AddFlow, CATEGORIES, Category, Editor, Entry, Feedback, Health, Instance, InstanceId,
    Intent, Preset, Refusal, State, reduce,
};

/// The composition root's lens into module state. Handlers are generic over
/// the host state type `S`; two methods are the whole contract. `emit` has a
/// default no-op so harnesses can ignore intents, while production adapters
/// route them into the instrument bridge.
pub trait Host {
    fn manifold(&self) -> &State;
    fn manifold_mut(&mut self) -> &mut State;
    /// Route one typed intent outward. Default: drop (preview harnesses log
    /// instead; production must implement).
    fn emit(&mut self, intent: Intent) {
        let _ = intent;
    }
    /// Route one committed batch — every intent produced by a single
    /// musician gesture (one history step). The default forwards each intent
    /// to [`Host::emit`], preserving the original single-intent contract;
    /// connected hosts override this to apply one atomic batch instead.
    fn emit_batch(&mut self, intents: Vec<Intent>) {
        for intent in intents {
            self.emit(intent);
        }
    }
    /// Synchronous hosts can acknowledge a parameter batch by advancing this
    /// revision. Preview hosts keep the reducer's local commits as before.
    fn commit_revision(&self) -> Option<u64> {
        None
    }
    /// Whether the panel renders the hardcoded DEVELOPMENT FIXTURE labeling.
    /// Default true: everything is visibly fixture content until a connected
    /// host opts out. A connected production host overrides this to false
    /// once real instruments back the panel.
    fn development_fixture(&self) -> bool {
        true
    }
    /// The embedding surface can present the same action in its own toolbar.
    fn has_print_control(&self) -> bool {
        false
    }
}

/// Reduce one action through the module state machine and route any emitted
/// intents through the host. Every interactive handler in the views funnels
/// here, so refusals, notices and outward effects can never diverge between
/// input paths.
pub fn dispatch<S: Host>(s: &mut S, action: Action) {
    // Apply and local history optimistically change the applied values and
    // both stacks. Preserve the exact session if the host refuses the batch.
    let rollback = match action {
        Action::Apply | Action::Undo | Action::Redo => {
            s.commit_revision().map(|rev| (rev, s.manifold().clone()))
        }
        _ => None,
    };
    let Ok(intents) = reduce(s.manifold_mut(), action) else {
        return; // Keep the reducer's refusal notice.
    };
    if !intents.is_empty() {
        // One gesture, one batch: everything a single action committed
        // travels together so hosts can apply it as one history step.
        s.emit_batch(intents);
    }
    if let Some((rev, panel)) = rollback
        && s.commit_revision() == Some(rev)
    {
        *s.manifold_mut() = panel;
    }
}
