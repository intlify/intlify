// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a failure of the crates the workflow assembles says to a reader.
//!
//! Those failures are typed values for their callers to match on. A reader of
//! the command line or of the dev server sees these sentences instead, never
//! a value's debug form. A failure nested deep inside another is named by
//! what kind of failure it is, which is what the reader can act on.

use intlify_authoring::explanation::Explanation;
use intlify_authoring::{
    AdmissionFailure, AuthoringFailure, AuthoringLimitKind, ContextKind, SnapshotMismatch,
};
use intlify_authoring_identity::{
    CompileFailure, Conflict, ContinuityFailure, IdentityAdmissionFailure, IdentityLimitKind,
    ReconcileFailure, RetainedSourceFailure,
};
use intlify_authoring_js::{detail, explanation, JsLimitKind, ProducerFailure};
use intlify_local_host::host::{Blocked, DeriveFailure, HostFailure, RestoreFailure, StateFailure};
use intlify_local_host::{AuthorityLimitKind, AuthorizationFailure, EstablishmentFailure};
use intlify_shared_json::encoding::{self, EncodingFailure};
use intlify_store::StoreFailure;

use crate::identity::{BEFORE_IT_BROKE, IMPORTED_SINCE, NO_COPY};
use crate::limits::{analysis_limits, authoring_limits, identity_limits, Bytes};

/// Why a kept state cannot be read or written.
pub(crate) fn state(failure: &StateFailure) -> String {
    match failure {
        StateFailure::Io(path, kind) => format!("{}: {kind}", path.display()),
        StateFailure::Unreadable(path, why) => {
            format!("{} is not a complete state: {why}", path.display())
        }
        StateFailure::Outdated(path) => format!(
            "{} has the form an earlier version of Intlify wrote, which is read no more",
            path.display()
        ),
        StateFailure::TooLarge(path, most) => {
            format!(
                "{} is larger than {}, the most it may be",
                path.display(),
                Bytes(*most)
            )
        }
        StateFailure::Exists => "a state is already kept there".to_owned(),
        StateFailure::Overtaken => "another command updated it meanwhile".to_owned(),
    }
}

/// Why the host cannot resume from the kept generation.
pub(crate) const fn restore(failure: &RestoreFailure) -> &'static str {
    match failure {
        RestoreFailure::Destination(_) => "the project's owner or scope is not well formed",
        RestoreFailure::OtherBinding => "the kept registry belongs to another owner or scope",
        RestoreFailure::Step => {
            "the kept update did not produce the kept registry from the kept inventory"
        }
    }
}

/// Why no edit can be derived for a unit.
pub(crate) const fn derive(failure: DeriveFailure) -> &'static str {
    match failure {
        DeriveFailure::NotText => "its bytes are not UTF-8 text",
        DeriveFailure::TooManyChanges => "more lines changed than one edit may carry",
        DeriveFailure::NoSnapshot => "neither the kept nor the captured source is given",
    }
}

/// Why the registry host refused an operation.
pub(crate) fn host(failure: &HostFailure) -> String {
    match failure {
        HostFailure::Blocked(blocked) => blocked_binding(*blocked).to_owned(),
        HostFailure::Establishment(failure) => {
            format!("no authority was established: {}", establishment(*failure))
        }
        HostFailure::Denied(failure) => format!("not permitted: {}", authorization(failure)),
        HostFailure::Conflict(conflict) => host_conflict(*conflict).to_owned(),
        HostFailure::Reconcile(failure) => {
            format!("the update cannot be planned: {}", reconcile(failure))
        }
        HostFailure::Compile(failure) => {
            format!("the project cannot be compiled: {}", compile(failure))
        }
        HostFailure::Randomness(_) => "no fresh bytes could be drawn for a new ID".to_owned(),
        HostFailure::Unsealable => "the result could not be sealed; nothing changed".to_owned(),
        HostFailure::Unadmissible(failure) => format!(
            "the result is not a registry the host admits, so nothing changed: {}",
            identity_admission(failure)
        ),
        HostFailure::HistoryFull => {
            "the host keeps as many generations as it may, and keeps them rather than drop one"
                .to_owned()
        }
    }
}

const fn blocked_binding(blocked: Blocked) -> &'static str {
    match blocked {
        Blocked::NotEnrolled => "the project's registry is not enrolled in the host",
        Blocked::AlreadyEnrolled => "the project's registry is already enrolled in the host",
        Blocked::Uninitialized => "the project has no registry yet: initialize it first",
        Blocked::Unavailable => "the host cannot validate the registry's control state",
        Blocked::UnknownSnapshot => "the registry snapshot named is not one the host holds",
    }
}

const fn host_conflict(conflict: intlify_local_host::host::Conflict) -> &'static str {
    use intlify_local_host::host::Conflict as HostConflict;
    match conflict {
        HostConflict::StaleBase => "the registry changed since the update was prepared",
        HostConflict::AuthorityChanged => {
            "the grants or the development session changed since the update was prepared"
        }
        HostConflict::AlreadyInitialized => "another initialization created the registry first",
    }
}

fn establishment(failure: EstablishmentFailure) -> String {
    match failure {
        EstablishmentFailure::NotApplication => "the owner is not an application".to_owned(),
        EstablishmentFailure::ProductionContext => {
            "only a test-owned analysis context is admitted".to_owned()
        }
        EstablishmentFailure::DuplicatePrincipal => "two grants name one principal".to_owned(),
        EstablishmentFailure::RepeatedAction => "one grant repeats an action".to_owned(),
        EstablishmentFailure::ForeignSource => {
            "a source belongs to another owner than the project's".to_owned()
        }
        EstablishmentFailure::DuplicateSource => "two sources name one unit".to_owned(),
        EstablishmentFailure::AnchorKind => "an anchor is not a registry the host reads".to_owned(),
        EstablishmentFailure::Limit(kind) => authority_limit(kind),
    }
}

fn authorization(failure: &AuthorizationFailure) -> String {
    let reason = match failure {
        AuthorizationFailure::UnknownCaller => "the caller is not a principal of this authority",
        AuthorizationFailure::Denied(_) => "the caller holds no grant of this action",
        AuthorizationFailure::OwnerMismatch => "an input belongs to another owner",
        AuthorizationFailure::ScopeMismatch => "an input declares another owning scope",
        AuthorizationFailure::ContextMismatch => {
            "the inventory was read under another analysis context"
        }
        AuthorizationFailure::SourceNotAcquired => {
            "the inventory names a source the host did not capture for this invocation"
        }
        AuthorizationFailure::IncompleteScope => {
            "the inventory claims to be complete without every captured unit"
        }
        AuthorizationFailure::RegistryMismatch => "the registry is not the project's chain",
        AuthorizationFailure::Unanchored => "the registry is not anchored where the host accepts",
        AuthorizationFailure::PlanMismatch => {
            "the plan was not made for this registry and inventory"
        }
        AuthorizationFailure::UnboundDecision => {
            "an explicit choice was made for another registry or inventory"
        }
        AuthorizationFailure::ConfirmationMissing(id) => {
            return format!("the choice for {} is not confirmed", id.value().as_str());
        }
        AuthorizationFailure::ConfirmationStale => {
            "a confirmation was given before the grants or the session changed; confirm again"
        }
        AuthorizationFailure::ConfirmationMismatch => {
            "a confirmation is for another registry, inventory or action"
        }
        AuthorizationFailure::UnusedConfirmation => "a confirmation matches no choice of the plan",
        AuthorizationFailure::SessionInactive => "no development session is active",
        AuthorizationFailure::NotAutomatic => {
            "the update needs an explicit choice, which only `intlify registry confirm` takes"
        }
        AuthorizationFailure::AlreadyInitialized => "the project already has a registry",
        AuthorizationFailure::NotGenesis => "the registry offered is not an empty one",
        AuthorizationFailure::Limit(kind) => return authority_limit(*kind),
    };
    reason.to_owned()
}

fn authority_limit(kind: AuthorityLimitKind) -> String {
    let what = match kind {
        AuthorityLimitKind::Principals => "principals",
        AuthorityLimitKind::Sources => "sources",
        AuthorityLimitKind::Anchors => "anchors",
        AuthorityLimitKind::Confirmations => "confirmations",
    };
    format!("more {what} than the host's bound allows")
}

/// Why compiling against the registry could not run.
pub(crate) fn compile(failure: &CompileFailure) -> String {
    match failure {
        CompileFailure::Pairing(_) => {
            "the inventory does not pair with the registry: another owner, scope or unit".to_owned()
        }
        CompileFailure::Limit(kind) | CompileFailure::Evidence(ContinuityFailure::Limit(kind)) => {
            identity_limit(*kind)
        }
        CompileFailure::Evidence(_) => "the edits since the kept sources do not fit".to_owned(),
        CompileFailure::Unsealable => "an artifact could not be sealed".to_owned(),
        CompileFailure::Cancelled => "compilation was asked to stop".to_owned(),
    }
}

fn reconcile(failure: &ReconcileFailure) -> String {
    match failure {
        ReconcileFailure::Pairing(_) => {
            "the inventory does not pair with the registry: another owner, scope or unit".to_owned()
        }
        ReconcileFailure::Evidence(_) => "the edits since the kept sources do not fit".to_owned(),
        ReconcileFailure::Candidates(_) => "the new IDs drawn cannot serve the plan".to_owned(),
        ReconcileFailure::Update(_) => "the planned update is not well formed".to_owned(),
        ReconcileFailure::Transition(_) => {
            "the planned update does not apply to the registry".to_owned()
        }
        ReconcileFailure::Unsealable => "the planned update could not be sealed".to_owned(),
        ReconcileFailure::Limit(kind) => identity_limit(*kind),
        ReconcileFailure::Cancelled => "reconciliation was asked to stop".to_owned(),
    }
}

/// What a conflict between the inputs of an update is.
pub(crate) const fn conflict(conflict: Conflict) -> &'static str {
    match conflict {
        Conflict::CompetingClaim => "more than one ID claims the declaration",
        Conflict::Collision => "a new ID is one the registry already holds",
        Conflict::RetiredReuse => "a kept ID is retired; only a restore brings it back",
        Conflict::ForeignOwner => "a choice names another owner's ID",
        Conflict::BaseMismatch => "a choice was made for another registry or inventory",
    }
}

pub(crate) fn identity_limit(kind: IdentityLimitKind) -> String {
    let what = match kind {
        IdentityLimitKind::Entries => {
            return format!(
            "more IDs than the {} the registry may keep, those of messages that are gone included",
            identity_limits().entries
        )
        }
        IdentityLimitKind::Decisions => "decisions in one update",
        IdentityLimitKind::LineageLinks => "lineage links in one update",
        IdentityLimitKind::LineageMembers => "IDs across one update's lineage links",
        IdentityLimitKind::SourceEdits => "source edits in one update",
        IdentityLimitKind::Replacements => "replacements in one update",
        IdentityLimitKind::ReplacementBytes => "replacement bytes in one update",
        IdentityLimitKind::HistorySteps => "updates to replay",
        IdentityLimitKind::Candidates => "new ID candidates",
        IdentityLimitKind::Diagnostics => "diagnostics",
        IdentityLimitKind::Targets => "targets of one reference",
    };
    format!("more {what} than the bound allows")
}

/// Why a kept registry or update is not admitted.
pub(crate) fn identity_admission<F>(failure: &IdentityAdmissionFailure<F>) -> String {
    match failure {
        IdentityAdmissionFailure::Read(_) => {
            "its bytes are not one sealed artifact of its kind".to_owned()
        }
        IdentityAdmissionFailure::Limit(kind) => identity_limit(*kind),
        IdentityAdmissionFailure::Structure(_) => "it breaks a structural rule".to_owned(),
    }
}

/// Why the Store is not taken, and what to do about a file of it that is not
/// as Intlify wrote it.
pub(crate) fn store(failure: &StoreFailure) -> String {
    match failure {
        StoreFailure::Unreadable(..) => format!(
            "{failure}; put that file {BEFORE_IT_BROKE}, which loses {IMPORTED_SINCE}, or, only when {NO_COPY}, remove it and translate into its locale anew"
        ),
        StoreFailure::Io(..) | StoreFailure::TooLarge(_) => failure.to_string(),
    }
}

/// Why the retained sources do not admit.
pub(crate) const fn retained(failure: RetainedSourceFailure) -> &'static str {
    match failure {
        RetainedSourceFailure::Mismatch(mismatch) => snapshot_mismatch(mismatch),
        RetainedSourceFailure::Duplicate => "one snapshot was supplied twice",
    }
}

const fn snapshot_mismatch(mismatch: SnapshotMismatch) -> &'static str {
    match mismatch {
        SnapshotMismatch::ByteLength => "the bytes are not the length their snapshot declares",
        SnapshotMismatch::Utf8Digest => {
            "the bytes do not hash to the digest their snapshot declares"
        }
        SnapshotMismatch::Encoding => "the bytes are not valid UTF-8",
    }
}

const fn context_kind(kind: ContextKind) -> &'static str {
    match kind {
        ContextKind::ApplicationProfile => "an application profile",
        ContextKind::LibraryContext => "a library context",
        ContextKind::TestContext => "a test context",
    }
}

/// Why the JS Producer stopped.
pub(crate) fn producer(failure: &ProducerFailure) -> String {
    match failure {
        ProducerFailure::ProductionContextUnsupported(kind) => format!(
            "{} is not admitted; only a test context is",
            context_kind(*kind)
        ),
        ProducerFailure::ProfileMismatch => "the context pins another authoring profile".to_owned(),
        ProducerFailure::UsageProfileMismatch => {
            "the context's usage profile is not the Producer's".to_owned()
        }
        ProducerFailure::Limit(kind) => js_limit(*kind),
        ProducerFailure::UnitLimit { unit, failure } => {
            format!("{}: {}", unit.as_str(), producer(failure))
        }
        ProducerFailure::ScopeLimit { kind, found } => scope_limit(*kind, *found),
        ProducerFailure::DuplicateMember { unit } => {
            format!("the scope names the unit {} twice", unit.as_str())
        }
        ProducerFailure::DuplicateUnit { unit } => {
            format!("the unit {} was supplied twice", unit.as_str())
        }
        ProducerFailure::ForeignOwner { unit } => {
            format!("the unit {} belongs to another owner", unit.as_str())
        }
        ProducerFailure::UnregisteredGrammar { unit } => {
            format!(
                "the unit {} names a grammar the Producer does not read",
                unit.as_str()
            )
        }
        ProducerFailure::NotAMember { unit } => {
            format!(
                "the unit {} is not in the scope at its revision",
                unit.as_str()
            )
        }
        ProducerFailure::MissingMember { unit } => {
            format!(
                "the scope is complete, but the unit {} was not supplied",
                unit.as_str()
            )
        }
        ProducerFailure::Snapshot { unit, mismatch } => {
            format!(
                "the unit {}: {}",
                unit.as_str(),
                snapshot_mismatch(*mismatch)
            )
        }
        ProducerFailure::ParserInvariant { unit } => {
            format!("the parser failed on the unit {}", unit.as_str())
        }
        ProducerFailure::DecoderDisagreement { unit } => format!(
            "the parser and the literal decoder read a literal of the unit {} differently",
            unit.as_str()
        ),
        ProducerFailure::DeclarationOverlap { unit } => format!(
            "two declarations of the unit {} claim the same source",
            unit.as_str()
        ),
        ProducerFailure::ForeignAnalysis { unit } => format!(
            "the unit {} was read under another context or profile",
            unit.as_str()
        ),
        ProducerFailure::InvalidScope => "the scope's name is not a valid token".to_owned(),
        ProducerFailure::Inventory(_) => {
            "the assembled inventory breaks a structural rule".to_owned()
        }
        ProducerFailure::Sealing(EncodingFailure::Capacity) => format!(
            "the registry would keep more than {} of the messages; {FEWER_MESSAGES}",
            Bytes(encoding::MAX_BYTES)
        ),
        ProducerFailure::Sealing(_) => "the inventory could not be sealed".to_owned(),
        ProducerFailure::Authoring(failure) => authoring(failure),
        ProducerFailure::Cancelled => "the analysis was asked to stop".to_owned(),
    }
}

/// What the bound `kind` of the analysis is on, and what to do at it.
fn js_limit(kind: JsLimitKind) -> String {
    let limits = analysis_limits();
    let most = match kind {
        JsLimitKind::AstNodes => Some(limits.ast_nodes),
        JsLimitKind::References => Some(limits.references),
        JsLimitKind::Exclusions => Some(limits.exclusions),
        _ => None,
    };
    let most = most.map_or_else(String::new, |most| format!(", {most}"));
    format!(
        "{}{most}; {}",
        inner(at_bound(kind).meaning),
        way_past(kind)
    )
}

/// What to do at the bound `kind` of the analysis, to go inside a sentence.
pub(crate) fn way_past(kind: JsLimitKind) -> String {
    inner(at_bound(kind).fix)
}

fn at_bound(kind: JsLimitKind) -> Explanation {
    explanation::of_detail(detail::limit(kind)).expect("each bound is explained")
}

/// The sentence `text` as it goes inside another: without the capital it
/// starts with and the period it ends with.
fn inner(text: &str) -> String {
    let text = text.strip_suffix('.').unwrap_or(text);
    let mut rest = text.chars();
    rest.next().map_or_else(String::new, |first| {
        first.to_lowercase().chain(rest).collect()
    })
}

/// What to do about more messages than a project may have, or longer ones.
const FEWER_MESSAGES: &str = "declare once, with `mf2`, a text that is shown in several places, and leave out with `sources.exclude` the files that never reach the page, such as tests";

/// What to do about more diagnostics of the files together than one run tells
/// of. An ID lasts while its text is read, so what is left out has none yet.
const IN_PARTS: &str = "leave out with `sources.exclude` most of the files whose text has no ID yet, and take them in again part by part; the IDs of a file that is left out are retired";

/// What to do about more diagnostics of one file than one run tells of.
const ONE_FILE: &str = "leave the file out with `sources.exclude` if it never reaches the page, or split it and take its parts in one by one";

fn authoring_limit(kind: AuthoringLimitKind) -> String {
    let limits = authoring_limits();
    match kind {
        AuthoringLimitKind::Declarations => format!(
            "there are more messages than the {} a project may have; {FEWER_MESSAGES}",
            limits.declarations
        ),
        AuthoringLimitKind::Diagnostics => format!(
            "there is more to mend and to decide about than the {} places one run tells of; {ONE_FILE}",
            limits.diagnostics
        ),
        _ => format!("the bound on {} was reached", kind.as_str()),
    }
}

/// How far the source files together are over the bound `kind`, holding
/// `found` of what it bounds, and what to do.
fn scope_limit(kind: AuthoringLimitKind, found: u64) -> String {
    let limits = authoring_limits();
    match kind {
        AuthoringLimitKind::Declarations => format!(
            "there are {found} messages, and a project may have {}; {FEWER_MESSAGES}",
            limits.declarations
        ),
        AuthoringLimitKind::Diagnostics => format!(
            "there are {found} places to mend or to decide about, and one run tells of {}; {IN_PARTS}",
            limits.diagnostics
        ),
        _ => authoring_limit(kind),
    }
}

fn authoring(failure: &AuthoringFailure) -> String {
    match failure {
        AuthoringFailure::Limit(kind) => authoring_limit(*kind),
        AuthoringFailure::Message(_) => "a message could not be analyzed".to_owned(),
        AuthoringFailure::LocaleProviderUnavailable => {
            "the locale canonicalization could not answer".to_owned()
        }
        AuthoringFailure::ContextInvalid(_) => "an analysis context input is not valid".to_owned(),
        AuthoringFailure::ProductionContextUnsupported(kind) => format!(
            "{} is not admitted; only a test context is",
            context_kind(*kind)
        ),
        AuthoringFailure::DuplicateOccurrence => {
            "two declarations claim the same occurrence".to_owned()
        }
        AuthoringFailure::InputMap(_) => {
            "a literal's source map does not describe its text".to_owned()
        }
        AuthoringFailure::Cancelled => "the analysis was asked to stop".to_owned(),
    }
}

/// Why an inventory is not admitted.
pub(crate) fn admission(failure: &AdmissionFailure) -> String {
    match failure {
        AdmissionFailure::Unreadable(_) => "its bytes are not one bounded JSON value".to_owned(),
        AdmissionFailure::Unsupported => {
            "its kind, schema or specification is not one this reader implements".to_owned()
        }
        AdmissionFailure::Shape => "it is not the shape of an inventory".to_owned(),
        AdmissionFailure::Integrity => {
            "its stored digest is not the digest of its content".to_owned()
        }
        AdmissionFailure::Inventory(_) => "its body breaks a structural rule".to_owned(),
        AdmissionFailure::ContextNotAdmitted(kind) => {
            format!(
                "it was read under {}, which is not admitted here",
                context_kind(*kind)
            )
        }
        AdmissionFailure::BasisMismatch => "it was read under another analysis context".to_owned(),
        AdmissionFailure::OwnerMismatch => "it belongs to another owner".to_owned(),
        AdmissionFailure::InconsistentProjection => {
            "a kept message does not give the meaning stored with it".to_owned()
        }
        AdmissionFailure::InconsistentContext => {
            "a locale, class or usage is not one the context admits".to_owned()
        }
        AdmissionFailure::ParameterMismatch => {
            "a use does not supply what its message requires".to_owned()
        }
        AdmissionFailure::Source(mismatch) => snapshot_mismatch(*mismatch).to_owned(),
        AdmissionFailure::UnknownSourceUnit => {
            "bytes were supplied for a unit it does not name, or twice".to_owned()
        }
        AdmissionFailure::SourceBoundary => {
            "a recorded range splits a character of its source".to_owned()
        }
        AdmissionFailure::LocaleProviderUnavailable => {
            "the locale canonicalization could not answer".to_owned()
        }
        AdmissionFailure::Limit(kind) => authoring_limit(*kind),
        AdmissionFailure::Message(_) => "a kept message could not be analyzed again".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use intlify_authoring::{AuthoringFailure, AuthoringLimitKind, UnitName};

    use super::*;

    #[test]
    fn a_state_failure_names_its_file() {
        let path = PathBuf::from(".intlify/registry/current.json");
        assert_eq!(
            state(&StateFailure::Io(path.clone(), io::ErrorKind::NotFound)),
            format!("{}: entity not found", path.display())
        );
        assert_eq!(
            state(&StateFailure::TooLarge(path.clone(), 4 * 1024 * 1024)),
            format!(
                "{} is larger than 4 MiB, the most it may be",
                path.display()
            )
        );
        assert_eq!(
            state(&StateFailure::Outdated(path.clone())),
            format!(
                "{} has the form an earlier version of Intlify wrote, which is read no more",
                path.display()
            )
        );
    }

    #[test]
    fn a_refusal_says_what_was_not_permitted() {
        assert_eq!(
            host(&HostFailure::Denied(AuthorizationFailure::NotAutomatic)),
            "not permitted: the update needs an explicit choice, which only `intlify registry confirm` takes"
        );
    }

    #[test]
    fn an_unready_binding_says_what_to_do() {
        assert_eq!(
            host(&HostFailure::Blocked(Blocked::Uninitialized)),
            "the project has no registry yet: initialize it first"
        );
    }

    #[test]
    fn a_producer_failure_names_its_unit() {
        let unit = UnitName::new("src/app.ts").unwrap();
        assert_eq!(
            producer(&ProducerFailure::Snapshot {
                unit,
                mismatch: SnapshotMismatch::Utf8Digest
            }),
            "the unit src/app.ts: the bytes do not hash to the digest their snapshot declares"
        );
    }

    #[test]
    fn a_bound_is_named_by_what_it_bounds() {
        assert_eq!(
            producer(&ProducerFailure::Authoring(AuthoringFailure::Limit(
                AuthoringLimitKind::VocabularyMembers
            ))),
            "the bound on vocabulary-members was reached"
        );
        assert_eq!(
            compile(&CompileFailure::Limit(IdentityLimitKind::Targets)),
            "more targets of one reference than the bound allows"
        );
        assert_eq!(
            compile(&CompileFailure::Evidence(ContinuityFailure::Limit(
                IdentityLimitKind::Replacements
            ))),
            "more replacements in one update than the bound allows"
        );
        assert_eq!(
            identity_admission::<()>(&IdentityAdmissionFailure::Limit(IdentityLimitKind::Entries)),
            "more IDs than the 65536 the registry may keep, those of messages that are gone included"
        );
    }

    #[test]
    fn a_file_that_reaches_a_bound_is_named_with_what_to_do() {
        let at = |failure| {
            producer(&ProducerFailure::UnitLimit {
                unit: UnitName::new("src/data.ts").unwrap(),
                failure: Box::new(failure),
            })
        };
        for (kind, said) in [
            (
                JsLimitKind::AstNodes,
                "a source file has more syntax than the analysis reads, 4194304; split a file so large, or keep the data in it that no reader sees in a JSON file, which the analysis does not read",
            ),
            (
                JsLimitKind::References,
                "a source file uses more messages than the analysis reads, 16384; split the file into smaller ones",
            ),
            (
                JsLimitKind::Exclusions,
                "a source file has more `noIntent()` calls than the analysis reads, 16384; split the file into smaller ones",
            ),
        ] {
            assert_eq!(
                at(ProducerFailure::Limit(kind)),
                format!("src/data.ts: {said}")
            );
        }
        let limit = |kind| ProducerFailure::Authoring(AuthoringFailure::Limit(kind));
        assert_eq!(
            at(limit(AuthoringLimitKind::Declarations)),
            "src/data.ts: there are more messages than the 16384 a project may have; declare once, with `mf2`, a text that is shown in several places, and leave out with `sources.exclude` the files that never reach the page, such as tests"
        );
        assert_eq!(
            at(limit(AuthoringLimitKind::Diagnostics)),
            "src/data.ts: there is more to mend and to decide about than the 262144 places one run tells of; leave the file out with `sources.exclude` if it never reaches the page, or split it and take its parts in one by one"
        );
    }

    #[test]
    fn what_the_files_hold_together_is_told_with_how_far_over_the_bound_it_is() {
        let holding = |kind, found| producer(&ProducerFailure::ScopeLimit { kind, found });
        assert_eq!(
            holding(AuthoringLimitKind::Declarations, 17_012),
            "there are 17012 messages, and a project may have 16384; declare once, with `mf2`, a text that is shown in several places, and leave out with `sources.exclude` the files that never reach the page, such as tests"
        );
        assert_eq!(
            holding(AuthoringLimitKind::Diagnostics, 300_000),
            "there are 300000 places to mend or to decide about, and one run tells of 262144; leave out with `sources.exclude` most of the files whose text has no ID yet, and take them in again part by part; the IDs of a file that is left out are retired"
        );
        // Messages may be few enough, and too long together.
        assert_eq!(
            producer(&ProducerFailure::Sealing(EncodingFailure::Capacity)),
            "the registry would keep more than 128 MiB of the messages; declare once, with `mf2`, a text that is shown in several places, and leave out with `sources.exclude` the files that never reach the page, such as tests"
        );
    }

    #[test]
    fn a_file_of_the_store_that_is_not_as_intlify_wrote_it_is_put_back() {
        let path = std::path::PathBuf::from("ja.json");
        assert_eq!(
            store(&StoreFailure::Unreadable(path.clone(), "not JSON".to_owned())),
            "ja.json: not JSON; put that file back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the translations imported since, and those of the other side of a merge, or, only when no copy from before is left, remove it and translate into its locale anew"
        );
        let refused = StoreFailure::Io(path, std::io::ErrorKind::PermissionDenied);
        assert_eq!(store(&refused), refused.to_string());
    }

    #[test]
    fn a_conflict_says_which_inputs_disagree() {
        assert_eq!(
            conflict(Conflict::RetiredReuse),
            "a kept ID is retired; only a restore brings it back"
        );
    }

    #[test]
    fn no_description_shows_a_debug_form() {
        // A debug form spells a variant and its payload, as `Limit(Targets)`.
        let texts = [
            host(&HostFailure::Unsealable),
            producer(&ProducerFailure::Limit(JsLimitKind::Units)),
            admission(&AdmissionFailure::Limit(AuthoringLimitKind::Diagnostics)),
            identity_admission::<()>(&IdentityAdmissionFailure::Limit(IdentityLimitKind::Entries)),
            retained(RetainedSourceFailure::Duplicate).to_owned(),
        ];
        for text in texts {
            assert!(!text.contains('(') && !text.contains('{'), "{text}");
        }
    }
}
