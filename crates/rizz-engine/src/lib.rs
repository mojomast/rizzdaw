//! RizzDAW engine (T-13): plan compiler, real-time renderer, transport,
//! delay compensation, metering and scope taps, offline render, and the
//! `NullAudioIo` driver (SPEC §2.1, §3.5, R-RT-01..04, R-ENG-01..07).
//!
//! # Wiring
//!
//! ```text
//! UI thread:    plan = compile(&doc, &media, &dsp, &plugins, cfg)?  // or recompile(.., &prev)
//!               handle.submit_plan(Arc::new(plan))                  // EngineCommandSink
//!               handle.transport(TransportCmd::Play)
//!               plan.track_mix_params(id).set(MIX_VOLUME_SLOT, -6.0) // fast path
//! Audio thread: engine.process_block(&mut out, frames)              // only RT entry
//! Collector:    Collector::spawn(retired)                            // drops plans
//! ```
//!
//! Adapter traits implemented by other crates in Wave 2 live in [`adapters`].

pub mod adapters;
pub mod adapters_impl;
pub mod alignment;
pub mod alloc_guard;
pub mod analysis;
pub mod automation;
mod clip_index;
mod clock;
pub mod compose;
mod config;
mod engine;
pub mod forge_live;
pub mod forge_node;
pub mod forge_patch;
pub mod forge_print;
pub mod forge_score;
pub mod freeze;
mod handle;
pub mod inspire;
mod instrument;
mod key_peak;
pub mod mix;
pub mod modulators;
pub mod music;
mod music_rack;
mod null_io;
mod offline;
mod plan;
pub mod plugin_node;
mod prepared;
pub mod rack;
mod render;
mod rt;
#[cfg(test)]
mod scheduler;
mod stream_source;
mod synth;

pub use adapters::{
    MediaBuffer, MediaProvider, NoPlugins, PluginCheckoutError, PluginDevice, PluginProvider,
    ProcessorFactory, VecMediaBuffer,
};
pub use adapters_impl::{DspProcessorFactory, MediaCacheProvider};
pub use clip_index::ClipLookup;
pub use clock::{Clock, MonotonicClock};
pub use config::EngineConfig;
pub use engine::{Engine, EngineError, EngineParts, TRANSPORT_FADE_MS};
pub use handle::{Collector, EngineHandle, RetireQueue};
pub use music_rack::{compile, recompile};
pub use null_io::NullAudioIo;
pub use offline::{OfflineRenderer, PagedRenderer};
pub use plan::{
    CompileIssue, CompileIssueKind, CompileReport, MASTER_MIX_PARAMS, MIX_PAN_SLOT,
    MIX_VOLUME_SLOT, NodeKind, PlanNode, RenderPlan, TRACK_MIX_PARAMS, VOLUME_FLOOR_DB,
};
pub use prepared::{PlaybackReceipt, PreparedPlayback, SeekError, SeekRequest};
pub use rt::pan_gains;
pub use stream_source::{StreamStats, StreamWorker};
