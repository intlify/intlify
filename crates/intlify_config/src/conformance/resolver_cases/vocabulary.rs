// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the Intent Surface-Class Vocabulary Artifact, which
//! 015 admits against the specification slot's assertion (D15:1570). Its
//! body admission refuses an artifact, in this precedence, whose integrity
//! does not hold, with a member that is no identity token, with a member
//! named twice, or with its members out of canonical order (Decision
//! 015-138); only an intact artifact is compared with the assertion, its
//! identity, then its revision, then its semantic digest (D15:2327). A case
//! of each reason spoils the artifact, resealed but for the integrity's
//! case so that only its own failure stands, or the assertion. Both are
//! common inputs the entries share, so each case is paired.

use serde_json::{json, Value};

use crate::artifacts::vocabulary::IntentSurfaceClassVocabularyArtifact;
use crate::construction::resolver::ConstructedResolver;

use super::{Case, Side, Storefront};

/// The fixture vocabulary's identity and revision, which the storefront
/// submits and asserts.
const IDENTITY: &str = "intlify-test-vocabulary";
const REVISION: &str = "0";

/// The checks of the artifact itself and of its match with the assertion.
const INTACT: &str = "specification.vocabulary.intact";
const ASSERTED: &str = "specification.vocabulary.asserted";

/// The artifact of `members`, sealed under the fixture's identity and
/// revision.
fn sealed(members: &[&str]) -> Value {
    let artifact = IntentSurfaceClassVocabularyArtifact::sealed(IDENTITY, REVISION, members)
        .expect("a vocabulary artifact seals");
    serde_json::to_value(artifact).expect("a vocabulary artifact encodes")
}

/// How a case changes the Specification Input's raw form or the artifact.
type Change = fn(&mut Value, &mut Value);

/// One case: its ID, the check it is refused for, the reason it shows, and
/// the change.
type Refused = (&'static str, &'static str, &'static str, Change);

/// The vocabulary cases, in the precedence of their reasons.
static REFUSED: [Refused; 7] = [
    (
        "015-vocabulary-body-integrity-invalid",
        INTACT,
        "body-integrity-invalid",
        |_, artifact| artifact["integrityDigest"] = json!(format!("sha256:{}", "e".repeat(64))),
    ),
    (
        "015-vocabulary-member-invalid",
        INTACT,
        "member-invalid",
        |_, artifact| *artifact = sealed(&["Bad Member", "checkout", "nav"]),
    ),
    (
        "015-vocabulary-member-duplicate",
        INTACT,
        "member-duplicate",
        |_, artifact| *artifact = sealed(&["checkout", "checkout", "nav"]),
    ),
    (
        "015-vocabulary-non-canonical-order",
        INTACT,
        "non-canonical-order",
        |_, artifact| *artifact = sealed(&["nav", "checkout", "internal-tool"]),
    ),
    (
        "015-vocabulary-identity-mismatch",
        ASSERTED,
        "identity-mismatch",
        |specification, _| {
            specification["intent-surface-class-vocabulary"]["identity"] =
                json!("intlify-other-vocabulary");
        },
    ),
    (
        "015-vocabulary-revision-mismatch",
        ASSERTED,
        "revision-mismatch",
        |specification, _| {
            specification["intent-surface-class-vocabulary"]["revision"] = json!("1");
        },
    ),
    (
        "015-vocabulary-digest-mismatch",
        ASSERTED,
        "digest-mismatch",
        |specification, _| {
            specification["intent-surface-class-vocabulary"]["semanticDigest"] =
                json!(format!("sha256:{}", "d".repeat(64)));
        },
    ),
];

/// The vocabulary cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    REFUSED
        .iter()
        .map(|(id, check, _, change)| Case {
            id,
            common: storefront.common_with(constructed, change),
            file: Side::Paired(storefront.file()),
            programmatic: Side::Paired(storefront.programmatic()),
            decisions: &["015-099", "015-138"],
            checks: std::slice::from_ref(check),
            relations: Vec::new(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// Each vocabulary case is refused for its one check, on both sides,
    /// with the reason of its change (D15:2327, Decision 015-138).
    #[test]
    fn each_vocabulary_case_is_refused_for_its_reason() {
        for (id, check, reason, _) in &REFUSED {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), 1, "{id}/{side}");
                let key = &reported[0]["key"];
                assert_eq!(key["check"], *check, "{id}/{side}");
                assert_eq!(
                    key["code"], "project-profile-intent-surface-class-vocabulary-not-admitted",
                    "{id}/{side}"
                );
                assert_eq!(key["reason"], *reason, "{id}/{side}");
            }
        }
    }
}
