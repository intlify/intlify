// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of locale policy resolution, Phase 8, which resolves
//! the negotiation aliases, the message fallback, and the coverage table
//! under their admitted specifications (D15:2137).
//!
//! Each check that refuses a policy has a case of each reason it reports:
//! an alias key named twice, to the same or another destination, and a
//! destination outside the requested set (D15:2419); a fallback source
//! named twice or outside the requested set, and a sequence that names its
//! own source, a literal twice, or the Intent source twice (D15:1520,
//! 2423); and two coverage rules that decide one cell apart, one normalized
//! domain twice, and a rule that selects a locale outside the requested
//! set, a locale or a surface class twice, or a class outside the
//! vocabulary (D15:2427). A key named twice in another spelling of its
//! locale also reports Phase 7's non-canonical warning for that spelling,
//! since one locale's two spellings cannot both be canonical.
//!
//! A fallback candidate and a coverage locale selector, which Phase 7
//! leaves to this phase, are spelled as the locale resolution cases spell
//! theirs; past the identifier bound each reports the first-over witness,
//! since its subject can group distinct raw spellings (D15:2007, 2204). Each
//! counting bound this phase applies is set in the policy and the capability
//! alike, one below and at what the storefront counts, after one more alias
//! and fallback source where it has only one (D15:1899-1906, 3413,
//! Decision 015-162). A fallback sequence's key can also group distinct raw
//! spellings, so its bound reports the witness `limit + 1`; under the
//! probe's limit of one that is two, the storefront's two candidates, which
//! its checked exact-bound case confirms.
//!
//! Each case changes the selected declaration's policy, which both entries
//! spell, or a bound, a common input, so each is paired.

use serde_json::{json, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::locales::{count, Spelling};
use super::{bound_at, paired, Case, Storefront, SELECTED};

/// The Intent source-locale candidate of a fallback sequence.
fn intent() -> Value {
    json!({ "kind": "intent-source-locale" })
}

/// How a case changes the selected declaration `app`.
type Change = fn(&mut Value);

/// The storefront's coverage rule at `index` of the selected declaration
/// `app`: its `ja` rule, its `checkout` rule, and the rule of both.
fn rule(app: &mut Value, index: usize) -> &mut Value {
    &mut app["coverage"]["rules"][index]
}

/// The storefront's coverage rules in the selected declaration `app`.
fn rules(app: &mut Value) -> &mut Vec<Value> {
    app["coverage"]["rules"]
        .as_array_mut()
        .expect("the storefront's coverage has rules")
}

/// One case that changes the selected declaration: its ID, the checks its
/// outcomes report, the decisions it shows, and the change.
type Changed = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    Change,
);

/// The cases of each Phase 8 check that refuses a policy, one of each
/// reason, in the order of their checks.
static CHANGED: [Changed; 14] = [
    (
        "015-negotiation-alias-same-destination",
        &["locale.alias-key.canonical", "negotiation.alias-key.unique"],
        &["015-023", "015-029"],
        |app| app["localeNegotiation"]["aliases"]["DE"] = json!("en"),
    ),
    (
        "015-negotiation-alias-conflicting-destination",
        &["locale.alias-key.canonical", "negotiation.alias-key.unique"],
        &["015-023", "015-029"],
        |app| app["localeNegotiation"]["aliases"]["DE"] = json!("ja"),
    ),
    (
        "015-negotiation-destination-not-requested",
        &["negotiation.destination.member"],
        &["015-029"],
        |app| app["localeNegotiation"]["aliases"]["de"] = json!("fr"),
    ),
    (
        "015-fallback-source-duplicate",
        &["fallback.source.unique", "locale.fallback-key.canonical"],
        &["015-023", "015-030"],
        |app| app["messageFallback"]["JA"] = json!(["en"]),
    ),
    (
        "015-fallback-source-not-requested",
        &["fallback.source.member"],
        &["015-030"],
        |app| app["messageFallback"]["fr"] = json!(["en"]),
    ),
    (
        "015-fallback-literal-self-reference",
        &["fallback.candidate.distinct-from-source"],
        &["015-030", "015-158"],
        |app| app["messageFallback"]["ja"] = json!(["ja", intent()]),
    ),
    (
        "015-fallback-literal-duplicate",
        &["fallback.literal.unique"],
        &["015-030", "015-158"],
        |app| app["messageFallback"]["ja"] = json!(["en", "en", intent()]),
    ),
    (
        "015-fallback-intent-source-duplicate",
        &["fallback.intent-source.unique"],
        &["015-030", "015-158"],
        |app| app["messageFallback"]["ja"] = json!(["en", intent(), intent()]),
    ),
    (
        "015-coverage-rule-conflict",
        &["coverage.cell.effective-mode"],
        &["015-031"],
        |app| {
            rules(app).pop();
        },
    ),
    (
        "015-coverage-domain-duplicate",
        &["coverage.domain.unique"],
        &["015-031", "015-073"],
        |app| {
            let copy = rule(app, 0).clone();
            rules(app).push(copy);
        },
    ),
    (
        "015-coverage-locale-not-requested",
        &["coverage.locale.member"],
        &["015-031"],
        |app| rule(app, 0)["requestedLocales"] = json!(["fr"]),
    ),
    (
        "015-coverage-locale-duplicate",
        &["coverage.locale.unique"],
        &["015-074"],
        |app| rule(app, 0)["requestedLocales"] = json!(["ja", "ja"]),
    ),
    (
        "015-coverage-surface-class-unknown",
        &["coverage.surface-class.vocabulary-member"],
        &["015-099"],
        |app| rule(app, 1)["intentSurfaceClasses"] = json!(["search"]),
    ),
    (
        "015-coverage-surface-class-duplicate",
        &["coverage.surface-class.unique"],
        &["015-074"],
        |app| rule(app, 1)["intentSurfaceClasses"] = json!(["checkout", "checkout"]),
    ),
];

/// How a case spells `spelling` at its place of the selected declaration
/// `app`.
type Put = fn(&mut Value, &str);

/// The two places Phase 8 canonicalizes a spelling: the storefront's
/// fallback candidate `en` and its first coverage rule's `ja`, each with its
/// check, its cases' IDs in the order of [`Spelling::ALL`], and how a case
/// spells there.
static PLACES: [(&str, &str, [&str; 3], Put); 2] = [
    (
        "en",
        "fallback.candidate.canonical",
        [
            "015-fallback-candidate-invalid",
            "015-fallback-candidate-non-canonical",
            "015-fallback-candidate-identifier-exceeded",
        ],
        |app, spelling| app["messageFallback"]["ja"] = json!([spelling, intent()]),
    ),
    (
        "ja",
        "coverage.locale.canonical",
        [
            "015-coverage-locale-invalid",
            "015-coverage-locale-non-canonical",
            "015-coverage-locale-identifier-exceeded",
        ],
        |app, spelling| rule(app, 0)["requestedLocales"] = json!([spelling]),
    ),
];

/// One counting bound of `localeResolution`: its name, its first-over and
/// exact-bound cases' IDs, the checks the first-over case is refused for,
/// and the change that gives the storefront more than one of what it counts.
type Counted = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Change,
);

/// Phase 8's counting bounds, in the order of their checks.
static COUNTED: [Counted; 8] = [
    (
        "maxNegotiationAliases",
        "015-negotiation-aliases-exceeded",
        "015-negotiation-aliases-at-bound",
        &["negotiation.aliases.within-bound"],
        |app| app["localeNegotiation"]["aliases"]["it"] = json!("en"),
    ),
    (
        "maxFallbackSources",
        "015-fallback-sources-exceeded",
        "015-fallback-sources-at-bound",
        &["fallback.sources.within-bound"],
        |app| app["messageFallback"]["en"] = json!(["ja"]),
    ),
    (
        "maxFallbackCandidatesPerSource",
        "015-fallback-sequence-exceeded",
        "015-fallback-sequence-at-bound",
        &["fallback.sequence.within-bound"],
        |_| {},
    ),
    (
        "maxCoverageRules",
        "015-coverage-rules-exceeded",
        "015-coverage-rules-at-bound",
        &["coverage.rules.within-bound"],
        |_| {},
    ),
    (
        "maxCoverageLocaleSelectorOccurrences",
        "015-coverage-locale-selectors-exceeded",
        "015-coverage-locale-selectors-at-bound",
        &["coverage.locale-selectors.within-bound"],
        |_| {},
    ),
    (
        "maxCoverageSurfaceSelectorOccurrences",
        "015-coverage-surface-selectors-exceeded",
        "015-coverage-surface-selectors-at-bound",
        &["coverage.surface-selectors.within-bound"],
        |_| {},
    ),
    (
        "maxCoverageDecisionCells",
        "015-coverage-cells-exceeded",
        "015-coverage-cells-at-bound",
        &["coverage.cells.within-bound"],
        |_| {},
    ),
    (
        "maxCoverageRuleCellComparisons",
        "015-coverage-comparisons-exceeded",
        "015-coverage-comparisons-at-bound",
        &["coverage.comparisons.within-bound"],
        |_| {},
    ),
];

/// The storefront that sets the bound `name` to `limit` and changes its
/// selected declaration by `widen`.
fn widened(name: &str, widen: Change, limit: u64) -> Storefront {
    let mut storefront = Storefront::at(bound_at(Group::LocaleResolution, name, limit));
    widen(&mut storefront.config["profiles"][SELECTED]);
    storefront
}

/// The locale policy cases on the resolver `constructed`: each check's
/// refusals, each place's three spellings, and each counting bound's
/// first-over and exact-bound cases.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for (id, checks, decisions, change) in &CHANGED {
        let mut storefront = Storefront::new();
        change(&mut storefront.config["profiles"][SELECTED]);
        cases.push(paired(constructed, id, &storefront, decisions, checks));
    }
    for (kept, check, ids, put) in &PLACES {
        for (spelling, &id) in Spelling::ALL.into_iter().zip(ids) {
            let mut storefront = spelling.storefront();
            put(
                &mut storefront.config["profiles"][SELECTED],
                &spelling.at(kept),
            );
            cases.push(paired(
                constructed,
                id,
                &storefront,
                spelling.decisions(),
                std::slice::from_ref(check),
            ));
        }
    }
    for &(name, exceeded, at_bound, checks, widen) in &COUNTED {
        let at = |limit| widened(name, widen, limit);
        let count = count(constructed, &at(1), Group::LocaleResolution, name);
        let over = at(count - 1);
        let decisions = counted_decisions(name);
        cases.push(paired(constructed, exceeded, &over, decisions, checks));
        cases.push(paired(constructed, at_bound, &at(count), decisions, &[]));
    }
    cases
}

/// The decisions a counting bound's cases show: the bound's (Decision
/// 015-162), and for the coverage table's cells, the one that makes the
/// table the one owner of its Basis and Evidence, so an incomplete table
/// retains neither (Decision 015-161).
fn counted_decisions(name: &str) -> &'static [&'static str] {
    if name == "maxCoverageDecisionCells" {
        &["015-161", "015-162"]
    } else {
        &["015-162"]
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// Each changed case's refusal, in the order of [`CHANGED`]: its ID, the
    /// error's code and reason, and the storefront's key that a key named
    /// twice in another spelling is warned to be.
    static REFUSALS: [(&str, &str, Option<&str>, Option<&str>); 14] = [
        (
            "015-negotiation-alias-same-destination",
            "project-profile-negotiation-alias-duplicate",
            Some("same-destination"),
            Some("de"),
        ),
        (
            "015-negotiation-alias-conflicting-destination",
            "project-profile-negotiation-alias-duplicate",
            Some("conflicting-destination"),
            Some("de"),
        ),
        (
            "015-negotiation-destination-not-requested",
            "project-profile-negotiation-alias-destination-not-requested",
            None,
            None,
        ),
        (
            "015-fallback-source-duplicate",
            "project-profile-locale-duplicate",
            None,
            Some("ja"),
        ),
        (
            "015-fallback-source-not-requested",
            "project-profile-message-fallback-source-not-requested",
            None,
            None,
        ),
        (
            "015-fallback-literal-self-reference",
            "project-profile-message-fallback-sequence-invalid",
            Some("literal-self-reference"),
            None,
        ),
        (
            "015-fallback-literal-duplicate",
            "project-profile-message-fallback-sequence-invalid",
            Some("literal-duplicate"),
            None,
        ),
        (
            "015-fallback-intent-source-duplicate",
            "project-profile-message-fallback-sequence-invalid",
            Some("intent-source-duplicate"),
            None,
        ),
        (
            "015-coverage-rule-conflict",
            "project-profile-coverage-rule-conflict",
            None,
            None,
        ),
        (
            "015-coverage-domain-duplicate",
            "project-profile-coverage-rule-duplicate",
            None,
            None,
        ),
        (
            "015-coverage-locale-not-requested",
            "project-profile-coverage-rule-invalid",
            Some("locale-not-requested"),
            None,
        ),
        (
            "015-coverage-locale-duplicate",
            "project-profile-locale-duplicate",
            None,
            None,
        ),
        (
            "015-coverage-surface-class-unknown",
            "project-profile-coverage-rule-invalid",
            Some("surface-class-unknown"),
            None,
        ),
        (
            "015-coverage-surface-class-duplicate",
            "project-profile-coverage-rule-invalid",
            Some("surface-class-duplicate"),
            None,
        ),
    ];

    /// Each changed case is blocked on both sides by one error with its
    /// code and reason, and a key named twice in another spelling also
    /// warns that the spelling is non-canonical, suggesting the storefront's
    /// key (D15:1520, 2419, 2423, 2427).
    #[test]
    fn each_changed_case_is_refused_with_its_reason() {
        for ((id, checks, _, _), (refused, code, reason, warned)) in CHANGED.iter().zip(&REFUSALS) {
            assert_eq!(id, refused);
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                let mut named: Vec<&str> = reported
                    .iter()
                    .filter_map(|finding| finding["key"]["check"].as_str())
                    .collect();
                named.sort_unstable();
                assert_eq!(named, *checks, "{id}/{side}");
                let (warnings, errors): (Vec<&Value>, Vec<&Value>) = reported
                    .into_iter()
                    .partition(|finding| finding["severity"] == "warning");
                assert_eq!(errors.len(), 1, "{id}/{side}");
                assert_eq!(errors[0]["key"]["code"], *code, "{id}/{side}");
                assert_eq!(errors[0]["details"]["reason"], json!(reason), "{id}/{side}");
                let suggested: Vec<&Value> = warnings
                    .iter()
                    .map(|finding| &finding["suggestion"]["canonical-locale-replacement"])
                    .collect();
                let warned: Vec<Value> = warned.iter().map(|key| json!(key)).collect();
                assert_eq!(suggested, warned.iter().collect::<Vec<_>>(), "{id}/{side}");
            }
        }
    }

    /// Each canonical case reports its place's spelling at its check, past
    /// the bound with the first-over witness, since a candidate's and a
    /// selector's subjects can group distinct raw spellings (D15:2007, 2204).
    #[test]
    fn each_canonical_case_reports_its_place_s_spelling() {
        for (kept, check, ids, _) in &PLACES {
            for (spelling, id) in Spelling::ALL.into_iter().zip(ids) {
                spelling.assert_reported(id, check, kept, "at-least");
            }
        }
    }

    /// Each counting bound's first-over case is refused for its bound one
    /// past the limit, counted exactly but for a fallback sequence, whose
    /// key can group distinct raw spellings of its source and so reports the
    /// first-over witness, and its exact-bound case is checked
    /// (D15:1899-1906, 2007, 3413, Decision 015-162).
    #[test]
    fn each_counting_case_reports_its_bound_one_past_the_limit() {
        for &(name, exceeded, at_bound, checks, widen) in &COUNTED {
            let probe = widened(name, widen, 1);
            let count = count(committed(), &probe, Group::LocaleResolution, name);
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 2, "{exceeded}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), 1, "{exceeded}/{side}");
                let finding = reported[0];
                assert_eq!(finding["key"]["check"], checks[0], "{exceeded}/{side}");
                let details = &finding["details"];
                assert_eq!(details["resourceGroup"], "localeResolution", "{exceeded}");
                assert_eq!(details["bound"], name, "{exceeded}");
                assert_eq!(details["limit"], (count - 1).to_string(), "{exceeded}");
                assert_eq!(details["actual"], count.to_string(), "{exceeded}");
                let relation = if name == "maxFallbackCandidatesPerSource" {
                    "at-least"
                } else {
                    "exact"
                };
                assert_eq!(details["actualRelation"], relation, "{exceeded}");
            }
            let (_, done) = run_of(at_bound);
            assert_eq!(done.len(), 2, "{at_bound}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
            }
        }
    }
}
