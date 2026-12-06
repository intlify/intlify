// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of what a declaration names beside the storefront's
//! own values: its selector, another Profile ID or a second declaration,
//! many structural defects at once, a structural unit over several values,
//! coverage rules that override or repeat the default, a hydration relation
//! from two servers, independent failures in several phases, and a fallback
//! sequence's self-reference at another position.
//!
//! A selector left out selects the one declaration, and another Profile ID
//! selects it as well, since a Profile ID is no semantic value. A selector of
//! each JSON type that is no string is refused and keeps only its type. A
//! second declaration that is not selected leaves the profile as it was, and
//! selecting it gives its own values alone.
//!
//! A structural unit keyed by a path through an array evaluates every value
//! its prerequisites admit: when the type check excludes every rule's mode,
//! the unit that checks the mode's value is not evaluated, and when it
//! excludes some, the unit evaluates the others.
//!
//! Independent failures are each reported, and only what depends on one is
//! left not evaluated; their permutation, the twin of the case, reaches its
//! Shared result in other array and collection orders.
//!
//! Each case changes the configuration both entries spell, or the
//! collection, a common input, or the selector both entries submit alike, so
//! each is paired.

use serde_json::{json, Map, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::locales::count;
use super::relations::{related, SAME_PROFILE};
use super::selection::{declare_second, selecting};
use super::{bound_at, paired, tuple_of, Case, Side, Storefront, SELECTED, STOREFRONT};

/// The second declaration the selection cases add.
const ADMIN: &str = "admin";

/// The Profile ID the storefront's declaration takes in its other-ID case.
const OTHER_ID: &str = "web-app";

/// A selector the binding reports as the string `value`.
fn string(value: &str) -> Value {
    json!({ "report": "string", "value": value })
}

/// The type tags of a selector that is no string, each with its case's ID.
static INVALID_TYPES: [(&str, &str); 5] = [
    ("null", "015-selection-selector-invalid-type-null"),
    ("boolean", "015-selection-selector-invalid-type-boolean"),
    ("number", "015-selection-selector-invalid-type-number"),
    ("array", "015-selection-selector-invalid-type-array"),
    ("object", "015-selection-selector-invalid-type-object"),
];

/// The storefront with a second declaration, `admin`, that requests `en`
/// alone in itself and both targets, under its own Project ID, without a
/// fallback sequence and without the coverage rules of `ja`.
fn with_admin() -> Storefront {
    let mut storefront = Storefront::new();
    declare_second(&mut storefront);
    let admin = &mut storefront.config["profiles"][ADMIN];
    admin["projectId"] = json!("storefront-admin");
    admin["requestedLocales"] = json!(["en"]);
    for target in ["browser", "server"] {
        admin["targetProfiles"][target]["requestedLocales"] = json!(["en"]);
    }
    admin["messageFallback"] = Value::Object(Map::new());
    admin["coverage"]["rules"]
        .as_array_mut()
        .expect("the coverage lists its rules")
        .retain(|rule| rule.get("requestedLocales").is_none());
    storefront
}

/// The storefront whose one declaration is keyed `web-app`.
fn other_profile_id() -> Storefront {
    let mut storefront = Storefront::new();
    let app = storefront.config["profiles"][SELECTED].take();
    storefront.config["profiles"] = json!({ OTHER_ID: app });
    storefront
}

/// A paired case of `storefront` whose entries both submit `selector`.
fn selected_by(
    constructed: &ConstructedResolver,
    id: &'static str,
    storefront: &Storefront,
    selector: &Value,
    checks: &'static [&'static str],
) -> Case {
    Case {
        id,
        common: storefront.common(constructed),
        file: Side::Paired(selecting(storefront.file(), selector)),
        programmatic: Side::Paired(selecting(storefront.programmatic(), selector)),
        checks,
        relations: Vec::new(),
    }
}

/// The selection cases: the selector left out, another Profile ID, a
/// selector of each type that is no string, and a second declaration not
/// selected and selected.
fn selection_cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    let admin = with_admin();
    let mut cases = vec![
        Case {
            relations: related(STOREFRONT, &[(None, SAME_PROFILE)]),
            ..selected_by(
                constructed,
                "015-selection-selector-omitted",
                &storefront,
                &json!({ "report": "absent" }),
                &[],
            )
        },
        Case {
            relations: related(STOREFRONT, &[(None, SAME_PROFILE)]),
            ..selected_by(
                constructed,
                "015-selection-other-profile-id",
                &other_profile_id(),
                &string(OTHER_ID),
                &[],
            )
        },
        Case {
            relations: related(STOREFRONT, &[(None, SAME_PROFILE)]),
            ..paired(
                constructed,
                "015-selection-unselected-declaration-added",
                &admin,
                &[],
            )
        },
        selected_by(
            constructed,
            "015-selection-other-declaration-selected",
            &admin,
            &string(ADMIN),
            &[],
        ),
    ];
    for (tag, id) in INVALID_TYPES {
        cases.push(selected_by(
            constructed,
            id,
            &storefront,
            &json!({ "report": "invalid-type", "type": tag }),
            &["selection.selector.valid"],
        ));
    }
    cases
}

/// The selected declaration of `storefront`.
fn app(storefront: &mut Storefront) -> &mut Value {
    &mut storefront.config["profiles"][SELECTED]
}

/// The coverage rules of the selected declaration `app`.
fn rules(app: &mut Value) -> &mut Vec<Value> {
    app["coverage"]["rules"]
        .as_array_mut()
        .expect("the storefront's coverage has rules")
}

/// The storefront whose declaration holds many structural defects at once:
/// values outside their patterns, enums, and minimum sizes, a value of the
/// wrong type, members no schema declares, coverage rules without a
/// selector or with an empty one, delivery graph members, and a target's
/// placement; one rule's locales include a number beside a valid locale.
fn defects() -> Storefront {
    let mut storefront = Storefront::new();
    let app = app(&mut storefront);
    app["projectId"] = json!("Storefront");
    app["selectionScope"] = json!("storefront production");
    app["requestedLocales"] = json!("all");
    app["deploymentGroups"] = json!({});
    app["policies"]["trust"]["revision"] = json!(">=1");
    app["policies"]["sourceAdmission"]["apiKey"] = json!("not-a-member");
    app["localeNegotiation"]["acceptLanguage"] = json!("en-US,en;q=0.9");
    app["messageFallback"]["ja"] = json!([]);
    app["coverage"]["defaultMode"] = json!("source-equal");
    rules(app).extend([
        json!({ "requestedLocales": ["ja", 1], "mode": "ignore" }),
        json!({ "mode": "direct-required" }),
        json!({ "requestedLocales": [], "mode": "direct-required" }),
        json!({ "intentSurfaceClasses": ["checkout"], "mode": "source-equal" }),
        json!({
            "requestedLocales": ["en"],
            "mode": "direct-required",
            "targetProfiles": ["browser"],
            "provider": "storefront-provider",
            "store": "storefront-store",
            "sourcePath": "src/messages",
            "fallbackOrder": ["en"],
            "approval": "required",
            "execution": "runtime",
        }),
    ]);
    app["delivery"] = json!({
        "placement": "hoist",
        "nodes": [],
        "edges": [],
        "bindings": [],
        "outputDirectory": "dist",
        "targetPlacement": {},
    });
    app["targetProfiles"]["browser"]["placement"] = json!("duplicate");
    storefront
}

/// The storefront whose coverage rules give their modes as numbers: each
/// rule's when `every`, and only the first rule's otherwise.
fn numbered_modes(every: bool) -> Storefront {
    let mut storefront = Storefront::new();
    for (at, rule) in rules(app(&mut storefront)).iter_mut().enumerate() {
        if every || at == 0 {
            rule["mode"] = json!(at);
        }
    }
    storefront
}

/// The cases whose rules' modes are excluded: every value, and some.
const MODES_EXCLUDED: [(&str, bool); 2] = [
    ("015-structural-rule-modes-all-excluded", true),
    ("015-structural-rule-modes-some-excluded", false),
];

/// The storefront with a rule that overrides the default with the default
/// itself: `en` is `direct-required`.
fn override_equals_default() -> Storefront {
    let mut storefront = Storefront::new();
    rules(app(&mut storefront))
        .push(json!({ "requestedLocales": ["en"], "mode": "direct-required" }));
    storefront
}

/// The storefront with a rule whose domain, spelled with an upper-case
/// locale and every surface class, is the first rule's.
fn duplicate_domain_forms() -> Storefront {
    let mut storefront = Storefront::new();
    rules(app(&mut storefront)).push(json!({
        "requestedLocales": ["JA"],
        "intentSurfaceClasses": ["checkout", "internal-tool", "nav"],
        "mode": "fallback-allowed",
    }));
    storefront
}

/// The first rule's locales as `ja` and its upper-case spelling.
fn alias_duplicate(app: &mut Value) {
    rules(app)[0]["requestedLocales"] = json!(["ja", "JA"]);
}

/// The storefront whose web group also holds `edge`, a second server that
/// shares the server's Target Profile and requests its locales, and whose
/// relations name the server before `edge`, out of their canonical order.
fn fan_in() -> Storefront {
    let mut storefront = Storefront::new();
    let app = app(&mut storefront);
    let server = app["targetProfiles"]["server"].clone();
    app["targetProfiles"]["edge"] = server;
    app["deploymentGroups"]["web"] = json!({
        "members": ["browser", "server", "edge"],
        "hydrationRelations": [
            { "server": "server", "client": "browser" },
            { "server": "edge", "client": "browser" },
        ],
    });
    storefront
}

/// The storefront with failures in several phases, none waiting on
/// another: the trust policy's reference with another digest, the approval
/// policy's naming no member, two coverage rules naming classes outside the
/// vocabulary, and two members the web group names but no one declares.
fn independent_failures() -> Storefront {
    let mut storefront = Storefront::new();
    let other = tuple_of(&storefront.members[0]).semantic_digest;
    let app = app(&mut storefront);
    app["policies"]["trust"]["semanticDigest"] = json!(other.as_str());
    app["policies"]["approval"]["identity"] = json!("storefront-approval-missing");
    let rules = rules(app);
    rules[1]["intentSurfaceClasses"] = json!(["checkout", "search"]);
    rules[2]["intentSurfaceClasses"] = json!(["checkout", "wishlist"]);
    app["deploymentGroups"]["web"]["members"] = json!(["browser", "server", "mobile", "tablet"]);
    storefront
}

/// The twin of the independent failures and its original.
pub(super) const PERMUTED: (&str, &str) = (
    "015-independent-failures-permuted",
    "015-independent-failures",
);

/// The independent failures with the coverage rules, the web group's
/// members, and the collection in reverse order.
fn permuted() -> Storefront {
    let mut storefront = independent_failures();
    storefront.members.reverse();
    let app = app(&mut storefront);
    rules(app).reverse();
    app["deploymentGroups"]["web"]["members"]
        .as_array_mut()
        .expect("the group lists its members")
        .reverse();
    storefront
}

/// The checks the independent failures report.
const INDEPENDENT: &[&str] = &[
    "artifact.policy-reference.resolved",
    "coverage.surface-class.vocabulary-member",
    "group.member.known",
];

/// The storefront whose `ja` sequence names `ja` after the Intent source
/// locale rather than first.
fn self_reference_moved() -> Storefront {
    let mut storefront = Storefront::new();
    app(&mut storefront)["messageFallback"]["ja"] =
        json!([{ "kind": "intent-source-locale" }, "ja"]);
    storefront
}

/// The cases of this module on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = selection_cases(constructed);
    cases.push(paired(
        constructed,
        "015-structural-declaration-defects",
        &defects(),
        &[
            "structural.profile.field-type",
            "structural.profile.field-value",
            "structural.profile.known-field",
            "structural.target.known-field",
        ],
    ));
    for (id, every) in MODES_EXCLUDED {
        cases.push(paired(
            constructed,
            id,
            &numbered_modes(every),
            &["structural.profile.field-type"],
        ));
    }
    cases.push(Case {
        relations: related(STOREFRONT, &[(None, SAME_PROFILE)]),
        ..paired(
            constructed,
            "015-coverage-override-equals-default",
            &override_equals_default(),
            &[],
        )
    });
    cases.push(paired(
        constructed,
        "015-coverage-domain-duplicate-forms",
        &duplicate_domain_forms(),
        &["coverage.domain.unique", "coverage.locale.canonical"],
    ));
    let mut probe = Storefront::at(bound_at(
        Group::LocaleResolution,
        "maxCoverageLocaleSelectorOccurrences",
        1,
    ));
    alias_duplicate(app(&mut probe));
    let raw = count(
        constructed,
        &probe,
        Group::LocaleResolution,
        "maxCoverageLocaleSelectorOccurrences",
    );
    let mut aliased = Storefront::at(bound_at(
        Group::LocaleResolution,
        "maxCoverageLocaleSelectorOccurrences",
        raw,
    ));
    alias_duplicate(app(&mut aliased));
    cases.push(paired(
        constructed,
        "015-coverage-locale-alias-duplicate",
        &aliased,
        &["coverage.locale.canonical", "coverage.locale.unique"],
    ));
    cases.push(paired(constructed, "015-hydration-fan-in", &fan_in(), &[]));
    cases.push(paired(
        constructed,
        PERMUTED.1,
        &independent_failures(),
        INDEPENDENT,
    ));
    cases.push(paired(constructed, PERMUTED.0, &permuted(), INDEPENDENT));
    cases.push(paired(
        constructed,
        "015-fallback-literal-self-reference-moved",
        &self_reference_moved(),
        &["fallback.candidate.distinct-from-source"],
    ));
    cases
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::super::tests::{findings, run_of};
    use super::*;

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The selector an outcome's Entry dependencies record.
    fn selector(outcome: &Value) -> Value {
        outcome["resolutionEvidence"]["entry"]["entryDependencies"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["record"]["slot"] == "profile-selector")
            .unwrap()["record"]["selector"]
            .clone()
    }

    /// The evaluation status rows of an outcome's Shared projection.
    fn statuses(outcome: &Value) -> &Vec<Value> {
        outcome["resolutionEvidence"]["shared"]["evaluationStatus"]
            .as_array()
            .unwrap()
    }

    /// Each Finding's check, code, and field, in their order.
    fn reported(outcome: &Value) -> Vec<(String, String, Value)> {
        findings(outcome)
            .into_iter()
            .map(|finding| {
                (
                    finding["key"]["check"].as_str().unwrap().to_owned(),
                    finding["key"]["code"].as_str().unwrap().to_owned(),
                    finding["details"]["field"].clone(),
                )
            })
            .collect()
    }

    /// A selector left out and another Profile ID each select the one
    /// declaration and resolve to the storefront's profile: the left-out
    /// selector is recorded as absent, the other ID as its safe Profile ID.
    #[test]
    fn the_one_declaration_is_selected_without_its_own_id() {
        for (id, recorded) in [
            ("015-selection-selector-omitted", json!({ "absent": null })),
            (
                "015-selection-other-profile-id",
                json!({ "safe-profile-id": OTHER_ID }),
            ),
        ] {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                assert_eq!(outcome["outcome"], "checked", "{id}/{side}");
                assert_eq!(
                    outcome["profile"],
                    self::outcome(STOREFRONT, side)["profile"],
                    "{id}/{side}"
                );
                assert_eq!(selector(outcome), recorded, "{id}/{side}");
            }
        }
    }

    /// A selector of each type that is no string is refused as invalid and
    /// keeps its type alone, with no length and no content; its bound is not
    /// checked, and whether it names a declaration is left not evaluated.
    #[test]
    fn a_selector_that_is_no_string_keeps_only_its_type() {
        for (tag, id) in INVALID_TYPES {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                assert_eq!(outcome["outcome"], "blocked", "{id}/{side}");
                assert_eq!(
                    findings(outcome)
                        .iter()
                        .map(|finding| finding["key"]["code"].clone())
                        .collect::<Vec<_>>(),
                    [json!("project-profile-selector-invalid")],
                    "{id}/{side}"
                );
                let redacted = &selector(outcome)["redacted-value"];
                let names = redacted.as_object().unwrap().keys().collect::<Vec<_>>();
                assert_eq!(names, ["type", "token"], "{id}/{side}");
                assert_eq!(redacted["type"], tag, "{id}/{side}");
                let units = statuses(outcome)
                    .iter()
                    .filter(|row| row["owner"]["phase"] == "profile-selection")
                    .map(|row| {
                        (
                            row["owner"]["check"].clone(),
                            row["record"]["state"].clone(),
                        )
                    })
                    .collect::<Vec<_>>();
                assert!(!units
                    .iter()
                    .any(|(check, _)| check == "selection.selector.within-capability"));
                assert!(
                    units.contains(&(json!("selection.selector.declared"), json!("not-evaluated")))
                );
            }
        }
    }

    /// A second declaration leaves the profile the storefront's while it is
    /// not selected, and selecting it gives its own values alone.
    #[test]
    fn a_second_declaration_counts_only_when_selected() {
        for side in ["file", "programmatic"] {
            assert_eq!(
                outcome("015-selection-unselected-declaration-added", side)["profile"],
                outcome(STOREFRONT, side)["profile"]
            );
            let admin = &outcome("015-selection-other-declaration-selected", side)["profile"];
            assert_eq!(admin["projectIdentity"]["projectId"], "storefront-admin");
            assert_eq!(admin["projectLocales"]["requestedLocales"], json!(["en"]));
            assert_eq!(admin["messageFallback"]["mappings"], json!({}));
        }
        let admin = with_admin();
        let declared = &admin.config["profiles"][ADMIN];
        assert!(declared["coverage"]["rules"]
            .as_array()
            .unwrap()
            .iter()
            .all(|rule| rule.get("requestedLocales").is_none()));
        assert_eq!(
            declared["targetProfiles"]["server"]["requestedLocales"],
            json!(["en"])
        );
        let renamed = other_profile_id();
        let profiles = renamed.config["profiles"].as_object().unwrap();
        assert_eq!(profiles.keys().collect::<Vec<_>>(), [OTHER_ID]);
    }

    /// Every defect is reported at its field, and nothing is resolved: no
    /// coverage Basis, no decision Evidence, no profile, and no binding.
    #[test]
    fn each_declaration_defect_is_reported() {
        let value = "project-profile-field-value-invalid";
        let unknown = "project-profile-unknown-field";
        let profile = "structural.profile";
        let expected: BTreeSet<(String, String, String)> = [
            (
                format!("{profile}.field-value"),
                value,
                json!(["coverage", "defaultMode"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["coverage", "rules", "*"]),
            ),
            (
                format!("{profile}.known-field"),
                unknown,
                json!(["coverage", "rules", "*"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["coverage", "rules", "*", "mode"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["coverage", "rules", "*", "requestedLocales"]),
            ),
            (
                format!("{profile}.field-type"),
                "project-profile-field-type-invalid",
                json!(["coverage", "rules", "*", "requestedLocales", "*"]),
            ),
            (
                format!("{profile}.known-field"),
                unknown,
                json!(["delivery"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["delivery", "placement"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["deploymentGroups"]),
            ),
            (
                format!("{profile}.known-field"),
                unknown,
                json!(["localeNegotiation"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["messageFallback", "*"]),
            ),
            (
                format!("{profile}.known-field"),
                unknown,
                json!(["policies", "sourceAdmission"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["policies", "trust", "revision"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["projectId"]),
            ),
            (
                format!("{profile}.field-type"),
                "project-profile-field-type-invalid",
                json!(["requestedLocales"]),
            ),
            (
                format!("{profile}.field-value"),
                value,
                json!(["selectionScope"]),
            ),
            (
                "structural.target.known-field".to_owned(),
                unknown,
                json!([]),
            ),
        ]
        .into_iter()
        .map(|(check, code, field)| (check, code.to_owned(), field.to_string()))
        .collect();
        for side in ["file", "programmatic"] {
            let outcome = outcome("015-structural-declaration-defects", side);
            assert_eq!(
                reported(outcome)
                    .into_iter()
                    .map(|(check, code, field)| (check, code, field.to_string()))
                    .collect::<BTreeSet<_>>(),
                expected,
                "{side}"
            );
            assert!(
                outcome["profile"].is_null()
                    && outcome["resolvedProfileArtifactBindings"].is_null()
            );
            let evidence = &outcome["resolutionEvidence"];
            assert_eq!(evidence["shared"]["coverageDecisionBases"], json!([]));
            assert_eq!(evidence["entry"]["coverageDecisionEvidence"], json!([]));
        }
    }

    /// The unit that checks every rule's mode against its values is not
    /// evaluated, with the type check's Finding as its cause, when that check
    /// excludes every rule's mode, and evaluated over the others when it
    /// excludes one.
    #[test]
    fn a_unit_over_several_values_waits_only_on_every_value() {
        for (id, every) in MODES_EXCLUDED {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                let finding = findings(outcome)[0];
                assert_eq!(
                    finding["details"]["field"],
                    json!(["coverage", "rules", "*", "mode"]),
                    "{id}/{side}"
                );
                let occurrences = outcome["resolutionEvidence"]["entry"]["occurrences"]
                    .as_array()
                    .unwrap()
                    .len();
                assert_eq!(occurrences, if every { 3 } else { 1 }, "{id}/{side}");
                let unit = statuses(outcome)
                    .iter()
                    .find(|row| {
                        row["owner"]["check"] == "structural.profile.field-value"
                            && row["owner"]["subject"] == finding["key"]["subject"]
                    })
                    .unwrap();
                if every {
                    assert_eq!(unit["record"]["state"], "not-evaluated", "{id}/{side}");
                    assert_eq!(
                        unit["record"]["causes"],
                        json!([finding["key"]]),
                        "{id}/{side}"
                    );
                } else {
                    assert_eq!(unit["record"]["state"], "evaluated", "{id}/{side}");
                }
            }
        }
        let modes = |storefront: Storefront| -> Vec<bool> {
            storefront.config["profiles"][SELECTED]["coverage"]["rules"]
                .as_array()
                .unwrap()
                .iter()
                .map(|rule| rule["mode"].is_number())
                .collect()
        };
        assert_eq!(modes(numbered_modes(true)), [true, true, true]);
        assert_eq!(modes(numbered_modes(false)), [true, false, false]);
    }

    /// A rule that overrides the default with the default decides as the
    /// default does, but by that rule: each `en` cell's Basis is the rule,
    /// the checkout cell's names both maximal domains in canonical order,
    /// and its Evidence maps each domain once.
    #[test]
    fn a_rule_equal_to_the_default_decides_by_the_rule() {
        let id = "015-coverage-override-equals-default";
        for side in ["file", "programmatic"] {
            let outcome = outcome(id, side);
            assert_eq!(
                outcome["profile"]["coverage"],
                self::outcome(STOREFRONT, side)["profile"]["coverage"]
            );
            let bases = outcome["resolutionEvidence"]["shared"]["coverageDecisionBases"]
                .as_array()
                .unwrap();
            let english = bases
                .iter()
                .map(|row| &row["record"])
                .filter(|record| record["cell"]["locale"] == "en")
                .collect::<Vec<_>>();
            assert!(
                english.iter().all(|record| record["decision"] == "rule"),
                "{side}"
            );
            let checkout = english
                .iter()
                .find(|record| record["cell"]["surfaceClass"] == "checkout")
                .unwrap();
            assert_eq!(
                checkout["domains"],
                json!([
                    { "locales": ["en"], "surfaceClasses": ["checkout", "internal-tool", "nav"] },
                    { "locales": ["en", "ja"], "surfaceClasses": ["checkout"] },
                ]),
                "{side}"
            );
            let mapped = outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["record"]["cell"] == checkout["cell"])
                .count();
            assert_eq!(mapped, 2, "{side}");
        }
    }

    /// A rule whose domain repeats another's in other spellings and a locale
    /// named twice in one rule are refused beside the non-canonical warning,
    /// with no Basis, and the selector bound counts every raw locale.
    #[test]
    fn a_domain_or_a_locale_repeated_in_another_spelling_is_refused() {
        for (id, checks) in [
            (
                "015-coverage-domain-duplicate-forms",
                ["coverage.locale.canonical", "coverage.domain.unique"],
            ),
            (
                "015-coverage-locale-alias-duplicate",
                ["coverage.locale.canonical", "coverage.locale.unique"],
            ),
        ] {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                let reported = reported(outcome)
                    .into_iter()
                    .map(|(check, _, _)| check)
                    .collect::<Vec<_>>();
                assert_eq!(reported, checks, "{id}/{side}");
                assert_eq!(
                    outcome["resolutionEvidence"]["shared"]["coverageDecisionBases"],
                    json!([]),
                    "{id}/{side}"
                );
            }
        }
    }

    /// Two servers relate to one client in the canonical order of their
    /// relations, and the Target Profile they share binds once.
    #[test]
    fn two_servers_relate_to_one_client_in_canonical_order() {
        for side in ["file", "programmatic"] {
            let outcome = outcome("015-hydration-fan-in", side);
            assert_eq!(
                outcome["profile"]["deploymentGroups"]["web"]["hydrationRelations"],
                json!([
                    { "server": "edge", "client": "browser" },
                    { "server": "server", "client": "browser" },
                ]),
                "{side}"
            );
            let server = &outcome["profile"]["targets"]["server"]["profile"];
            assert_eq!(outcome["profile"]["targets"]["edge"]["profile"], *server);
            let bound = outcome["resolvedProfileArtifactBindings"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["key"] == *server)
                .count();
            assert_eq!(bound, 1, "{side}");
        }
    }

    /// Independent failures are each reported, and every check left not
    /// evaluated names among its causes only Findings the case reports; the
    /// permutation reaches the same outcome and Shared result.
    #[test]
    fn independent_failures_are_each_reported() {
        let (twin, original) = PERMUTED;
        for side in ["file", "programmatic"] {
            let outcome = outcome(original, side);
            let checks = reported(outcome)
                .into_iter()
                .map(|(check, _, _)| check)
                .collect::<BTreeSet<_>>();
            assert_eq!(
                checks,
                INDEPENDENT.iter().map(|&check| check.to_owned()).collect()
            );
            let occurrences = outcome["resolutionEvidence"]["entry"]["occurrences"]
                .as_array()
                .unwrap()
                .len();
            assert_eq!(occurrences, 6, "{side}");
            let keys = findings(outcome)
                .into_iter()
                .map(|finding| finding["key"].clone())
                .collect::<Vec<_>>();
            let waiting = statuses(outcome)
                .iter()
                .filter(|row| row["record"]["state"] == "not-evaluated")
                .collect::<Vec<_>>();
            assert!(!waiting.is_empty());
            for row in waiting {
                for cause in row["record"]["causes"].as_array().unwrap() {
                    assert!(keys.contains(cause), "{side} {}", row["owner"]["check"]);
                }
            }
            let permutation = self::outcome(twin, side);
            assert_eq!(permutation["outcome"], outcome["outcome"]);
            for member in ["complete", "terminalStates", "shared"] {
                assert_eq!(
                    permutation["resolutionEvidence"][member],
                    outcome["resolutionEvidence"][member],
                    "{side} {member}"
                );
            }
        }
        let (own, other) = (permuted(), independent_failures());
        let mut members = own.members.clone();
        members.reverse();
        assert_eq!(members, other.members);
    }

    /// The self-reference at another position of the sequence is the same
    /// check and code under another subject.
    #[test]
    fn a_self_reference_elsewhere_is_another_subject() {
        for side in ["file", "programmatic"] {
            let key = |id: &str| findings(outcome(id, side))[0]["key"].clone();
            let (own, other) = (
                key("015-fallback-literal-self-reference-moved"),
                key("015-fallback-literal-self-reference"),
            );
            assert_eq!(own["check"], other["check"]);
            assert_eq!(own["reason"], other["reason"]);
            assert_ne!(own["subject"], other["subject"], "{side}");
        }
        let mut storefront = self_reference_moved();
        assert_eq!(app(&mut storefront)["messageFallback"]["ja"][1], "ja");
    }

    /// The selector cases are the five JSON types a selector can have
    /// besides a string, once each, and each case's ID names its type.
    #[test]
    fn each_type_that_is_no_string_has_its_own_case() {
        let tags = INVALID_TYPES
            .iter()
            .map(|&(tag, id)| {
                assert_eq!(
                    id.strip_prefix("015-selection-selector-invalid-type-"),
                    Some(tag)
                );
                tag
            })
            .collect::<Vec<_>>();
        let mut kinds = tags.clone();
        kinds.sort_unstable();
        kinds.dedup();
        assert_eq!(kinds, ["array", "boolean", "null", "number", "object"]);
        assert_eq!(tags.len(), kinds.len());
    }

    /// Where an occurrence's primary Evidence locates its value: its exact
    /// pointer, or the members and indexes of its redacted path up to the
    /// member it redacts.
    fn located(occurrence: &Value) -> String {
        let value = &occurrence["record"]["primary"]["value"];
        if let Some(pointer) = value["exact-json-pointer"].as_str() {
            return pointer.to_owned();
        }
        value["redacted-logical-path"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|segment| {
                segment["safe-member"]
                    .as_str()
                    .or_else(|| segment["array-index"].as_str())
            })
            .fold(String::new(), |mut place, segment| {
                place.push('/');
                place.push_str(segment);
                place
            })
    }

    /// Each defect is an occurrence of its own at its place: the two invalid
    /// modes are two occurrences of one Finding, and each member no schema
    /// declares one of the Finding at its object.
    #[test]
    fn each_defect_is_an_occurrence_at_its_place() {
        let app = "/profiles/app";
        let rules = format!("{app}/coverage/rules");
        let value = "structural.profile.field-value";
        let unknown = "structural.profile.known-field";
        let expected = [
            (value, format!("{app}/coverage/defaultMode"), 1),
            (value, format!("{rules}/3/mode"), 1),
            (
                "structural.profile.field-type",
                format!("{rules}/3/requestedLocales/1"),
                1,
            ),
            (value, format!("{rules}/4"), 1),
            (value, format!("{rules}/5/requestedLocales"), 1),
            (value, format!("{rules}/6/mode"), 1),
            (unknown, format!("{rules}/7"), 7),
            (unknown, format!("{app}/delivery"), 5),
            (value, format!("{app}/delivery/placement"), 1),
            (value, format!("{app}/deploymentGroups"), 1),
            (unknown, format!("{app}/localeNegotiation"), 1),
            (value, format!("{app}/messageFallback"), 1),
            (unknown, format!("{app}/policies/sourceAdmission"), 1),
            (value, format!("{app}/policies/trust/revision"), 1),
            (value, format!("{app}/projectId"), 1),
            (
                "structural.profile.field-type",
                format!("{app}/requestedLocales"),
                1,
            ),
            (value, format!("{app}/selectionScope"), 1),
            (
                "structural.target.known-field",
                format!("{app}/targetProfiles/browser"),
                1,
            ),
        ]
        .into_iter()
        .map(|(check, place, count)| ((check.to_owned(), place), count))
        .collect::<std::collections::BTreeMap<_, _>>();
        for side in ["file", "programmatic"] {
            let mut found = std::collections::BTreeMap::new();
            for occurrence in outcome("015-structural-declaration-defects", side)
                ["resolutionEvidence"]["entry"]["occurrences"]
                .as_array()
                .unwrap()
            {
                let check = occurrence["owner"]["check"].as_str().unwrap().to_owned();
                *found.entry((check, located(occurrence))).or_insert(0) += 1;
            }
            assert_eq!(found, expected, "{side}");
        }
    }

    /// The case that numbers every rule's mode leaves the unit over the
    /// modes not evaluated, and the case that numbers one evaluates it, each
    /// named by what it excludes.
    #[test]
    fn each_modes_case_is_named_by_what_it_excludes() {
        for (id, state) in [
            ("015-structural-rule-modes-all-excluded", "not-evaluated"),
            ("015-structural-rule-modes-some-excluded", "evaluated"),
        ] {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                let finding = findings(outcome)[0];
                let unit = statuses(outcome)
                    .iter()
                    .find(|row| {
                        row["owner"]["check"] == "structural.profile.field-value"
                            && row["owner"]["subject"] == finding["key"]["subject"]
                    })
                    .unwrap();
                assert_eq!(unit["record"]["state"], state, "{id}/{side}");
            }
        }
    }

    /// The fan-in's relations name the server before the second server, out
    /// of their canonical order, which the profile restores.
    #[test]
    fn the_fan_in_lists_its_relations_out_of_canonical_order() {
        let storefront = fan_in();
        let servers = storefront.config["profiles"][SELECTED]["deploymentGroups"]["web"]
            ["hydrationRelations"]
            .as_array()
            .unwrap()
            .iter()
            .map(|relation| relation["server"].as_str().unwrap())
            .collect::<Vec<_>>();
        assert_eq!(servers, ["server", "edge"]);
    }

    /// The permutation reverses the coverage rules, the web group's members,
    /// and the collection of the independent failures, and its own case
    /// submits it, not its original's configuration.
    #[test]
    fn the_permutation_reverses_each_order_it_names() {
        let (own, other) = (permuted(), independent_failures());
        for pointer in ["/coverage/rules", "/deploymentGroups/web/members"] {
            let read = |storefront: &Storefront| {
                storefront.config["profiles"][SELECTED]
                    .pointer(pointer)
                    .and_then(Value::as_array)
                    .unwrap()
                    .clone()
            };
            let mut reversed = read(&other);
            reversed.reverse();
            assert_ne!(read(&own), read(&other), "{pointer}");
            assert_eq!(read(&own), reversed, "{pointer}");
        }
        let submitted = |id: &str| match &run_of(id).0.file {
            Side::Paired(input) => input.clone(),
            Side::Unpaired(_) => unreachable!("{id} pairs its file entry"),
        };
        let (twin, original) = PERMUTED;
        assert_ne!(submitted(twin), submitted(original));
    }

    /// Each selector case submits its selector through each entry's own
    /// slot: the file entry's on the command line, the programmatic entry's
    /// programmatically.
    #[test]
    fn each_selector_case_submits_through_each_entry_s_own_slot() {
        use crate::resolver::origin::SafeOriginKind;
        let ids = [
            "015-selection-selector-omitted",
            "015-selection-other-profile-id",
            "015-selection-other-declaration-selected",
        ]
        .into_iter()
        .chain(INVALID_TYPES.iter().map(|&(_, id)| id));
        for id in ids {
            let (case, _) = run_of(id);
            for (side, slot) in [
                (&case.file, SafeOriginKind::ProfileSelectorCli),
                (
                    &case.programmatic,
                    SafeOriginKind::ProfileSelectorProgrammatic,
                ),
            ] {
                let Side::Paired(input) = side else {
                    panic!("{id} pairs both entries")
                };
                assert!(input.get(slot.id()).is_some(), "{id} {}", slot.id());
            }
        }
    }

    /// The alias duplicate's selector bound is every locale its rules name,
    /// the alias and its canonical spelling counted apart.
    #[test]
    fn the_alias_duplicate_s_bound_counts_every_raw_locale() {
        use crate::resolver::origin::SafeOriginKind;
        let (case, _) = run_of("015-coverage-locale-alias-duplicate");
        let members = &case.common[SafeOriginKind::ProfileResolutionArtifactCollection.id()]
            ["input"]["members"];
        let policy: Value = serde_json::from_slice(&crate::conformance::fixture::decode(
            members[0]["bytes"].as_str().unwrap(),
        ))
        .unwrap();
        let mut storefront = Storefront::new();
        alias_duplicate(app(&mut storefront));
        let raw = rules(app(&mut storefront))
            .iter()
            .map(|rule| rule["requestedLocales"].as_array().map_or(0, Vec::len))
            .sum::<usize>();
        assert_eq!(
            policy["body"]["content"][crate::resolver::limits::SECTION]["localeResolution"]
                ["maxCoverageLocaleSelectorOccurrences"],
            raw.to_string()
        );
    }
}
