// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the Profile Resolution Specification Input's slots:
//! Phase 0's `project-profile` slot and Phase 5's seven. Every slot is an
//! optional member of the input's raw form, absent when omitted, so each has
//! a case without its member, refused as `missing-required-slot` (Decisions
//! 015-097, 015-165). A slot that asserts a versioned specification also
//! has a case asserting another identity, which the resolver does not
//! support, and one asserting another revision of its identity, which is
//! incompatible; the vocabulary slot asserts an artifact, whose own checks
//! are the vocabulary cases'. Each case changes the common inputs both
//! entries share, so each is paired.

use serde_json::{json, Value};

use crate::construction::resolver::ConstructedResolver;

use super::{Case, Side, Storefront};

/// The code that names a slot without its member.
const INCOMPLETE: &str = "project-profile-specification-input-incomplete";

/// The codes that refuse another specification in a slot.
const PROJECT: &str = "project-profile-specification-not-admitted";
const LOCALE: &str = "project-profile-locale-specification-not-admitted";
const NEGOTIATION: &str = "project-profile-negotiation-specification-not-admitted";
const FALLBACK: &str = "project-profile-message-fallback-specification-not-admitted";
const COVERAGE: &str = "project-profile-coverage-specification-not-admitted";
const DELIVERY: &str = "project-profile-delivery-specification-not-admitted";

/// An identity no slot's specification has.
const UNSUPPORTED: &str = "intlify-unsupported-specification";

/// A revision no slot's specification has.
const INCOMPATIBLE: &str = "1";

/// How a case changes its slot's member.
#[derive(Clone, Copy)]
enum Change {
    /// The member is omitted: the slot is absent.
    Missing,
    /// The member asserts an identity the resolver does not support.
    Unsupported,
    /// The member asserts another revision of its specification.
    Incompatible,
}

impl Change {
    /// The decisions a case of the change shows.
    const fn decisions(self) -> &'static [&'static str] {
        match self {
            Self::Missing => &["015-057", "015-087", "015-097", "015-165"],
            Self::Unsupported | Self::Incompatible => &["015-057", "015-087", "015-135"],
        }
    }

    /// The input's raw form with its slot `member` changed.
    fn apply(self, specification: &mut Value, member: &str) {
        match self {
            Self::Missing => {
                specification
                    .as_object_mut()
                    .and_then(|slots| slots.remove(member))
                    .expect("the input has the slot");
            }
            Self::Unsupported => specification[member]["identity"] = json!(UNSUPPORTED),
            Self::Incompatible => specification[member]["revision"] = json!(INCOMPATIBLE),
        }
    }
}

/// One case: its ID, its slot's member in the input's raw form, the check it
/// is refused for, the code it shows, and the change.
type Refused = (
    &'static str,
    &'static str,
    &'static [&'static str],
    &'static str,
    Change,
);

/// The slot cases, in the slots' canonical order, each slot's missing first.
/// The vocabulary slot asserts an artifact, which the vocabulary cases
/// change, so it has only its missing case.
static REFUSED: [Refused; 22] = [
    (
        "015-specification-project-profile-missing",
        "project-profile",
        &["specification.project-profile.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-project-profile-unsupported",
        "project-profile",
        &["specification.project-profile.supported"],
        PROJECT,
        Change::Unsupported,
    ),
    (
        "015-specification-project-profile-incompatible",
        "project-profile",
        &["specification.project-profile.supported"],
        PROJECT,
        Change::Incompatible,
    ),
    (
        "015-specification-locale-canonicalization-missing",
        "locale-canonicalization",
        &["specification.locale-canonicalization.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-locale-canonicalization-unsupported",
        "locale-canonicalization",
        &["specification.locale-canonicalization.supported"],
        LOCALE,
        Change::Unsupported,
    ),
    (
        "015-specification-locale-canonicalization-incompatible",
        "locale-canonicalization",
        &["specification.locale-canonicalization.supported"],
        LOCALE,
        Change::Incompatible,
    ),
    (
        "015-specification-locale-negotiation-missing",
        "locale-negotiation",
        &["specification.locale-negotiation.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-locale-negotiation-unsupported",
        "locale-negotiation",
        &["specification.locale-negotiation.supported"],
        NEGOTIATION,
        Change::Unsupported,
    ),
    (
        "015-specification-locale-negotiation-incompatible",
        "locale-negotiation",
        &["specification.locale-negotiation.supported"],
        NEGOTIATION,
        Change::Incompatible,
    ),
    (
        "015-specification-message-locale-fallback-missing",
        "message-locale-fallback",
        &["specification.message-locale-fallback.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-message-locale-fallback-unsupported",
        "message-locale-fallback",
        &["specification.message-locale-fallback.supported"],
        FALLBACK,
        Change::Unsupported,
    ),
    (
        "015-specification-message-locale-fallback-incompatible",
        "message-locale-fallback",
        &["specification.message-locale-fallback.supported"],
        FALLBACK,
        Change::Incompatible,
    ),
    (
        "015-specification-coverage-missing",
        "coverage",
        &["specification.coverage.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-coverage-unsupported",
        "coverage",
        &["specification.coverage.supported"],
        COVERAGE,
        Change::Unsupported,
    ),
    (
        "015-specification-coverage-incompatible",
        "coverage",
        &["specification.coverage.supported"],
        COVERAGE,
        Change::Incompatible,
    ),
    (
        "015-specification-intent-surface-class-vocabulary-missing",
        "intent-surface-class-vocabulary",
        &["specification.intent-surface-class-vocabulary.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-delivery-graph-missing",
        "delivery-graph",
        &["specification.delivery-graph.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-delivery-graph-unsupported",
        "delivery-graph",
        &["specification.delivery-graph.supported"],
        DELIVERY,
        Change::Unsupported,
    ),
    (
        "015-specification-delivery-graph-incompatible",
        "delivery-graph",
        &["specification.delivery-graph.supported"],
        DELIVERY,
        Change::Incompatible,
    ),
    (
        "015-specification-delivery-placement-missing",
        "delivery-placement",
        &["specification.delivery-placement.supported"],
        INCOMPLETE,
        Change::Missing,
    ),
    (
        "015-specification-delivery-placement-unsupported",
        "delivery-placement",
        &["specification.delivery-placement.supported"],
        DELIVERY,
        Change::Unsupported,
    ),
    (
        "015-specification-delivery-placement-incompatible",
        "delivery-placement",
        &["specification.delivery-placement.supported"],
        DELIVERY,
        Change::Incompatible,
    ),
];

/// The decisions a case of `change` in the slot `member` shows: the
/// change's, and for another canonicalization specification, the decision
/// that the toolchain alone supplies it (Decision 015-013).
fn slot_decisions(member: &str, change: Change) -> &'static [&'static str] {
    match (member, change) {
        ("locale-canonicalization", Change::Unsupported | Change::Incompatible) => {
            &["015-013", "015-057", "015-087", "015-135"]
        }
        _ => change.decisions(),
    }
}

/// The slot cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    REFUSED
        .iter()
        .map(|(id, member, checks, _, change)| Case {
            id,
            common: storefront.common_with(constructed, |specification, _| {
                change.apply(specification, member);
            }),
            file: Side::Paired(storefront.file()),
            programmatic: Side::Paired(storefront.programmatic()),
            decisions: slot_decisions(member, *change),
            checks,
            relations: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The reason `change` is refused with.
    const fn reason(change: Change) -> &'static str {
        match change {
            Change::Missing => "missing-required-slot",
            Change::Unsupported => "unsupported",
            Change::Incompatible => "incompatible",
        }
    }

    /// Each slot case is refused for its slot's check, on both sides, with
    /// the code and reason of its change: a missing member is an incomplete
    /// input, another identity is unsupported, and another revision is
    /// incompatible (Decisions 015-097, 015-135).
    #[test]
    fn each_slot_case_is_refused_for_its_change() {
        for (id, _, checks, code, change) in &REFUSED {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                let named: Vec<&Value> = reported
                    .iter()
                    .map(|finding| &finding["key"]["check"])
                    .collect();
                assert_eq!(named, *checks, "{id}/{side}");
                assert_eq!(reported[0]["key"]["code"], *code, "{id}/{side}");
                assert_eq!(reported[0]["key"]["reason"], reason(*change), "{id}/{side}");
            }
        }
    }
}
