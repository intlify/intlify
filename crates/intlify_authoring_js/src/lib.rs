// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! JavaScript and TypeScript host Producer for design 016, Phase 2.
//!
//! A Producer reads host source and hands `intlify_authoring` what it found,
//! already decoded. What a message means, what its use site must supply, its
//! locale, class and revision are all decided there, so the same text never
//! means different things depending on which host found it. What this crate
//! owns is the part specific to JavaScript: which bytes a unit is, which
//! grammar reads them, and what a literal decodes to and from where.
//!
//! An invocation runs in three steps. [`admit_units`] checks everything the
//! caller supplied before anything is parsed: the context and profile pins,
//! each unit's owner and grammar, its bytes against its snapshot, and the
//! declared scope. [`analyze_unit`] then reads one admitted unit, parsing it
//! exactly once under the grammar its snapshot names, recognizing the
//! explicit authoring forms the profile registers and the UI text assigned to
//! proven DOM receivers, attaching `@intlify` metadata to what they declared,
//! and handing what it found to `intlify_authoring`. Units are independent, so
//! the caller may read them in any order and on any workers it owns.
//! [`assemble_inventory`] finally merges the analyses into one sealed
//! `authoring-inventory`, the same bytes however they were scheduled.
//!
//! The grammar is always the caller's choice. There is no API that picks one
//! from a file name or suffix, and a unit that fails to parse is not retried
//! under another goal.
//!
//! No file, package, or network is retrieved, and no host code is evaluated.
//! As in `intlify_authoring`, the only context kind this phase admits is the
//! test context: one claiming a production kind is refused before anything is
//! read, because production admission needs checked 015 inputs that later
//! phases supply.

mod analysis;
#[cfg(feature = "benchmark")]
pub mod benchmark;
mod binding;
mod cooked;
pub mod detail;
mod dom;
pub mod explanation;
mod explicit;
mod follow;
mod formatted;
mod grammar;
mod limits;
mod linked;
pub mod literal;
mod mapping;
pub mod markup;
mod metadata;
mod outline;
mod parameters;
mod parse;
mod producer;
mod profile;
mod scope;
mod span;
mod syntax;
#[cfg(test)]
mod test_support;
mod undecided;
mod workspace;

pub use analysis::{analyze_unit, analyze_unit_with_cancellation, UnitAnalysis, UnitWork};
pub use binding::{BindingError, Intrinsic, IntrinsicBinding};
pub use grammar::{Grammar, GRAMMAR_REVISION};
pub use limits::{JsAuthoringLimits, JsLimitKind, JsLimitsError};
pub use linked::Resolve;
pub use outline::{List, Outline};
pub use producer::assembly::{AssembledInventory, CheckedInventory};
pub use producer::failure::ProducerFailure;
pub use producer::record::{
    CoveredStrings, KeptMarkup, KeptStrings, KeptText, UnaskedStrings, UnitFacts,
};
pub use producer::unit::{admit_units, AdmittedUnit, SourceUnit, UnitMember};
pub use profile::{
    DomGlobal, JsAuthoringProfile, ATTRIBUTE_USAGES, AUTHORING_PROFILE_IDENTITY,
    AUTHORING_PROFILE_REVISION, TEXT_CONTENT_USAGE, USAGE_PROFILE_IDENTITY, USAGE_PROFILE_REVISION,
};
pub use scope::{
    analyze_linked_scope, analyze_scope, assemble_inventory, PutOff, Reported, ScopeUnits,
};
pub use workspace::JsAnalysisWorkspace;
