// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Design 029's registry operations against an in-memory host.
//!
//! The host turns design 018's evaluator into operations. It holds one owner
//! binding and its registry chain, establishes each session's authority from
//! its own state, prepares updates by reconciling and drawing fresh Intent
//! IDs from operating-system randomness, and makes an authorized result
//! current only after checking, under one guard, that the base is still
//! current and the authority unchanged.
//!
//! The host is test-owned and in memory. It is compiled only under the
//! `test-authority` feature, like the authority it establishes, and a
//! publication here is not evidence of disk durability. Two parts let a
//! caller carry a binding across processes: [`read_state`] and
//! [`write_state`] keep the current generation and the sources behind it in
//! one directory, replaced as one whatever stops the write, and
//! [`MemoryHost::restore`] resumes a binding from it once the caller has
//! admitted the artifacts. A damaged one is refused, not repaired.
//! [`derive_edit`] gives the edit evidence between the sources a generation
//! kept and the ones captured now.

mod derive;
mod files;
#[cfg(test)]
mod fixtures;
mod memory;
mod outcome;
mod random;
mod session;

pub use self::derive::{derive_edit, DeriveFailure, Side};
pub use self::files::{
    create_state, read_state, settle_state, state_digest, write_state, Lock, StateFailure,
    StateLimits, StateRead, StoredSource, StoredState, StoredStep,
};
pub use self::memory::{
    Acquisition, BindingState, HostLimits, HostSetup, MemoryHost, RestoreFailure,
    RestoredGeneration,
};
pub use self::outcome::{
    Blocked, Conflict, Currency, Durability, HostFailure, Operation, Preparation, PreparedUpdate,
    Publication, PublicationRecord, RegistryRead,
};
pub use self::random::{OsRandomness, Randomness, RandomnessFailure};
pub use self::session::{PrepareInputs, Session};
