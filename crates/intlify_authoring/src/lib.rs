// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Language-neutral authoring semantics for design 016, Phase 1.
//!
//! This crate implements the shared meaning that every host Producer reuses:
//! the literal-versus-MF2 distinction, the MF2 parser handoff, external
//! parameter requirements, source-locale and context resolution, and 017's
//! semantic projection and Intent revision.
//!
//! It knows no host language. Callers supply already decoded message text,
//! occurrence evidence, parameter names, and metadata values; recognizing host
//! syntax, intrinsic bindings, UI surfaces, annotations, and exclusion markers
//! belongs to a Producer built on top of this crate.
//!
//! It also assigns no persistent identity. Allocating a `MessageIntentId`,
//! reading or publishing an identity registry, and reconciling declaration
//! history are Phase 3 operations that are deliberately absent here. A checked
//! result from this crate is therefore authoring evidence, not an
//! identity-resolved authoring result that a downstream consumer may treat as
//! complete input.
//!
//! No file, network, registry, or plugin is retrieved, no host code is
//! evaluated, and no mutable global state is held.
//!
//! The only authoring context this phase admits is explicitly test-owned, and
//! it is absent from an ordinary build. The example below is compiled only in
//! that build, because an ordinary build is the one whose reachability it
//! describes; with the feature enabled the import is supposed to resolve.
#![cfg_attr(
    not(feature = "test-context"),
    doc = "```compile_fail",
    doc = "use intlify_authoring::test_context::TestContext;",
    doc = "```"
)]
//! A caller that supplies its own context still cannot claim a production kind,
//! because production admission needs checked 015 inputs and the 017/018 work
//! that later phases own. That rejection is asserted in
//! `tests/declaration_resolution.rs`.

pub mod artifact;
#[cfg(feature = "benchmark")]
pub mod benchmark;
mod context;
mod declaration;
mod diagnostic;
pub mod explanation;
mod inventory;
mod limits;
mod message;
mod primitives;
mod projection;
pub mod schema;
mod specification;
mod workspace;

// Shared 017 primitives that appear in this crate's own signatures, so a
// caller does not need a direct dependency on the shared crate to use them.
pub use intlify_shared_json::token::{IntegrityDigest, Token, VersionedIdentity};

pub use artifact::{
    read_sealed, ArtifactKind, ArtifactRelation, AuthoringArtifact, AuthoringArtifactReference,
    ReadFailure, ARTIFACT_INTEGRITY_DOMAIN, ARTIFACT_SCHEMA_REVISION,
    AUTHORING_SPECIFICATION_IDENTITY, AUTHORING_SPECIFICATION_REVISION,
};
#[cfg(feature = "test-context")]
pub use context::test_context;
pub use context::{
    AuthoringBasis, AuthoringContext, CanonicalLocale, ContextKind, LocaleData, LocaleFailure,
    SurfaceVocabulary,
};
pub use declaration::{
    compare_elements, compare_parameters, resolve_declarations,
    resolve_declarations_with_cancellation, AuthoringFailure, AuthoringResult, DeclarationFacts,
    DeclarationInput, DeclarationMetadata, Outcome, ParameterBinding, SourceLocaleBasis,
};
pub use diagnostic::{
    detail, Detail, Diagnostic, DiagnosticOrigin, Location, MessageRange, ReasonFamily, Region,
    Severity, Stage,
};
pub use inventory::{
    admit_inventory, AdmissionFailure, AdmittedInventory, AuthoringInventory, Completeness,
    Exclusion, InventoryArtifact, InventoryBuilder, InventoryFailure, ReferenceFacts,
    ReferenceOutput, SourceBytes, UnitOutcome, UnitResult,
};
pub use limits::{AuthoringLimitKind, AuthoringLimits, AuthoringLimitsError, LimitScope};
pub use message::{
    analyze_message, compose_extraction_map, validate_input_map, ExtractionSegment, InputSegment,
    MappingError, MessageAnalysis, MessageFacts, MessageFailure, MessageInput,
};
pub use primitives::{
    ByteRange, ExactInputBinding, MessageIntentId, NonemptyText, Opaque128, OwnerIdentity,
    OwnerKind, PrimitiveError, SemanticDigest, SnapshotMismatch, SourceSnapshot, UnitName,
};
pub use primitives::{Occurrence, OccurrenceRole};
pub use projection::{
    intent_projection, intent_revision, markup_names, markup_nests, projection_specification,
    revision_preimage, Attribute, CatchAllKey, CatchAllTag, Declaration, Expression, ExpressionTag,
    Function, InputDeclaration, InputTag, IntentProjection, LiteralKey, LiteralTag, LiteralValue,
    LocalDeclaration, LocalTag, MarkupForm, MarkupPart, MarkupTag, MatchBody, MatchTag,
    MessageBody, MessageProjection, Opt, PatternBody, PatternPart, PatternTag, RevisionFailure,
    TextPart, TextTag, Usage, Value, VariableTag, VariableValue, Variant, VariantKey,
    PROJECTION_IDENTITY, PROJECTION_REVISION,
};
pub use specification::{mf2_specification, MF2_SEMANTICS_IDENTITY, MF2_SEMANTICS_REVISION};
pub use workspace::{AnalysisWorkspace, WorkspaceCapacities};
