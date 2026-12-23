//! Project persistence for RizzDAW (T-12): the `.rizz` container and
//! `.rizz.json` debug format (SPEC §5.2, R-FILE-01), versioned DTOs and their
//! mapping to `rizz-core` documents, the migration pipeline (R-FILE-04),
//! atomic verified save (R-FILE-02), autosave policy and recovery discovery
//! (R-FILE-03), Collect and Save (R-FILE-05), plugin state passthrough
//! (R-PLUG-04), and `.rizzpreset` files (§5.3, R-FILE-06).
//!
//! # Typical use
//!
//! ```no_run
//! use std::sync::Arc;
//! use rizz_persist::{NoCodec, SaveJob, SaveOptions, ThreadWorker, open_project, save_in_background};
//!
//! let loaded = open_project("song.rizz".as_ref(), &NoCodec).unwrap();
//! if loaded.read_only {
//!     println!("{}", rizz_persist::READ_ONLY_BANNER);
//! }
//! let handle = save_in_background(&ThreadWorker, SaveJob {
//!     path: "song.rizz".into(),
//!     document: Arc::clone(&loaded.document),
//!     extensions: Arc::new(loaded.extensions.clone()),
//!     codec: Arc::new(NoCodec),
//!     options: SaveOptions::default(),
//! });
//! // UI shows "Saving…" until `handle.try_result()` returns `Some`.
//! let _ = handle.wait();
//! ```

pub mod autosave;
pub mod collect;
pub mod container;
pub mod dto;
pub mod error;
pub mod mapping;
pub mod migrate;
pub mod paths;
pub mod preset;
pub mod project;
#[cfg(all(target_os = "linux", target_env = "gnu"))]
pub mod publish;
pub mod save;

pub use autosave::{AutosavePolicy, RecoveryCandidate, discover_recovery, write_autosave};
pub use collect::{CollectReport, collect_and_save};
pub use container::ContainerError;
pub use error::{LoadWarning, PersistError};
pub use mapping::{DescriptorCodec, Extensions, NoCodec, ParamCodec, SCHEMA_VERSION};
pub use migrate::{MigrationError, migrate};
pub use preset::Preset;
pub use project::{
    FileFormat, LoadedProject, OpenError, READ_ONLY_BANNER, decode_any, decode_json, decode_rizz,
    encode, encode_rizz, open_project, to_json_bytes,
};
#[cfg(all(feature = "fault-injection", debug_assertions))]
pub use save::Fault;
pub use save::{
    SaveError, SaveErrorKind, SaveHandle, SaveJob, SaveOptions, SaveOutcome, SaveStep,
    ThreadWorker, Worker, save_atomic, save_in_background,
};
