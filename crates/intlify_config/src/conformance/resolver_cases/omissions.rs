// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the members a declaration may leave out, the
//! defaults that stand for them, and the members it may not leave out.
//!
//! Each optional member of the selected declaration is left out, and where
//! its value is an object, written empty or with its default spelled out:
//! the negotiation aliases, the coverage, and the delivery, beside the
//! message fallback the storefront without one leaves out. A member left out
//! and the same member written empty resolve to one profile, an equivalence;
//! leaving out a member that holds a value is a mutation of its group. The
//! source default and the web group's hydration relations are left out too,
//! and both optional policies are written as their explicit absence, which
//! binds no artifact though the collection still submits both.
//!
//! The blueprint storefront is the coherent example a single declaration
//! spells: the profile `web-app`, which both entries select without a
//! selector, three requested locales, an alias, one fallback sequence, one
//! coverage rule, no optional policy, and the targets `browser` and `ssr`,
//! each a sealed envelope of the collection's seven.
//!
//! Required members left out and members of another type are refused for
//! what they are, each reported, and none of them is filled in with a
//! default or inferred from another member.

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::construction::resolver::ConstructedResolver;

use super::relations::{related, Declared, OTHER_PROFILE, SAME_PROFILE};
use super::selection::selecting;
use super::{
    directions, paired, reference_value, tuple_of, Case, Side, Storefront, NO_FALLBACK, SELECTED,
    STOREFRONT, TARGETS,
};

/// The storefront without negotiation aliases.
pub(super) const NO_NEGOTIATION: &str = "015-negotiation-omitted";

/// The storefront without coverage.
pub(super) const NO_COVERAGE: &str = "015-coverage-omitted";

/// The blueprint storefront.
pub(super) const BLUEPRINT: &str = "015-storefront-blueprint";

/// The case whose declaration leaves out its required members.
pub(super) const REQUIRED_ABSENT: &str = "015-structural-required-members-absent";

/// A change to the selected declaration.
type Change = fn(&mut Value);

/// One case that changes only the selected declaration both entries spell,
/// over the storefront's common inputs: its ID, the change, the case it
/// starts from, and what it declares to that case.
type Omitted = (&'static str, Change, &'static str, Declared);

/// The cases that leave out an optional member or write it empty or as its
/// default, each relating to the case it starts from.
static OMITTED: [Omitted; 12] = [
    (
        NO_NEGOTIATION,
        |app| remove(app, "localeNegotiation"),
        STOREFRONT,
        &[(Some("localeNegotiation"), OTHER_PROFILE)],
    ),
    (
        "015-negotiation-empty",
        |app| app["localeNegotiation"] = json!({ "aliases": {} }),
        NO_NEGOTIATION,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-fallback-empty",
        |app| app["messageFallback"] = json!({}),
        NO_FALLBACK,
        &[(None, SAME_PROFILE)],
    ),
    (
        NO_COVERAGE,
        |app| remove(app, "coverage"),
        STOREFRONT,
        &[(Some("coverage"), OTHER_PROFILE)],
    ),
    (
        "015-coverage-empty",
        |app| app["coverage"] = json!({}),
        NO_COVERAGE,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-coverage-default-explicit",
        |app| app["coverage"] = json!({ "defaultMode": "direct-required" }),
        NO_COVERAGE,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-coverage-default-fallback",
        |app| app["coverage"] = json!({ "defaultMode": "fallback-allowed" }),
        NO_COVERAGE,
        &[(Some("coverage"), OTHER_PROFILE)],
    ),
    (
        "015-delivery-omitted",
        |app| remove(app, "delivery"),
        STOREFRONT,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-delivery-empty",
        |app| app["delivery"] = json!({}),
        STOREFRONT,
        &[(None, SAME_PROFILE)],
    ),
    (
        "015-locale-default-source-omitted",
        |app| remove(app, "defaultSourceLocale"),
        STOREFRONT,
        &[(Some("projectLocales"), OTHER_PROFILE)],
    ),
    (
        "015-hydration-relations-omitted",
        |app| remove(&mut app["deploymentGroups"]["web"], "hydrationRelations"),
        STOREFRONT,
        &[(Some("deploymentGroups"), OTHER_PROFILE)],
    ),
    (
        "015-optional-policies-null",
        |app| {
            app["policies"]["providerRouting"] = Value::Null;
            app["policies"]["glossarySet"] = Value::Null;
        },
        STOREFRONT,
        &[(Some("optionalPolicies"), OTHER_PROFILE)],
    ),
];

/// `object` without its member `name`.
fn remove(object: &mut Value, name: &str) {
    object
        .as_object_mut()
        .and_then(|members| members.remove(name))
        .expect("the declaration has the member");
}

/// The members of the selected declaration the required-members case
/// leaves out.
const REQUIRED: [&str; 5] = [
    "selectionScope",
    "requestedLocales",
    "defaultRequestedLocale",
    "targetProfiles",
    "deploymentGroups",
];

/// The selected declaration without the members it requires: [`REQUIRED`]
/// left out, the policies reduced to a trust policy of the wrong type, and
/// each coverage rule's requested locales numbers.
fn without_required(app: &mut Value) {
    for name in REQUIRED {
        remove(app, name);
    }
    app["policies"] = json!({ "trust": null });
    for rule in app["coverage"]["rules"]
        .as_array_mut()
        .expect("the coverage lists its rules")
    {
        if let Some(locales) = rule
            .get_mut("requestedLocales")
            .and_then(Value::as_array_mut)
        {
            for (at, locale) in locales.iter_mut().enumerate() {
                *locale = json!(at);
            }
        }
    }
}

/// The blueprint's Profile ID, requested locales, and two targets, each by
/// its Target ID, its Target Profile's identity, and its hydration role.
const WEB_APP: &str = "web-app";
const BLUEPRINT_LOCALES: [&str; 3] = ["en", "fr-FR", "ja-JP"];
const BLUEPRINT_TARGETS: [(&str, &str, &str); 2] = [
    ("browser", "storefront-browser", "browser-hydration-client"),
    ("ssr", "storefront-ssr", "ssr-renderer"),
];

/// The blueprint storefront: its selected policy under the identity
/// `storefront-resource-limits` and its source admission policy under
/// `storefront-source-admission`, the storefront's other required policies,
/// no optional policy, and two Target Profiles that give each requested
/// locale a direction, the seven envelopes of its collection; the
/// declaration `web-app` alone.
fn blueprint() -> Storefront {
    let mut storefront = Storefront::new();
    let limits = &storefront.members[0];
    let section = limits["body"]["content"].clone();
    storefront.members[0] = envelope_of(
        ArtifactKind::ResourceLimitPolicy,
        "storefront-resource-limits",
        "1",
        section,
    );
    storefront.pin_policy();
    let source = envelope_of(
        ArtifactKind::SourceAdmissionPolicy,
        "storefront-source-admission",
        "1",
        sample(ArtifactKind::SourceAdmissionPolicy),
    );
    storefront.replace("/policies/sourceAdmission", source);
    storefront.members.retain(|member| {
        let kind = tuple_of(member).kind;
        kind != ArtifactKind::ProviderRoutingPolicy && kind != ArtifactKind::GlossarySet
    });
    let (_, server_identity, _) = TARGETS[1];
    storefront
        .members
        .retain(|member| tuple_of(member).identity.as_str() != server_identity);
    let mut app = storefront.config["profiles"][SELECTED].take();
    app["requestedLocales"] = json!(BLUEPRINT_LOCALES);
    app["localeNegotiation"] = json!({ "aliases": { "fr": "fr-FR" } });
    app["messageFallback"] = json!({ "ja-JP": ["ja", { "kind": "intent-source-locale" }] });
    app["coverage"] = json!({
        "defaultMode": "direct-required",
        "rules": [{
            "requestedLocales": ["ja-JP"],
            "intentSurfaceClasses": ["checkout"],
            "mode": "fallback-allowed",
        }],
    });
    app["policies"]["providerRouting"] = Value::Null;
    app["policies"]["glossarySet"] = Value::Null;
    let mut targets = serde_json::Map::new();
    for (target, identity, role) in BLUEPRINT_TARGETS {
        let mut content = sample(ArtifactKind::TargetProfile);
        content["hydration"]["roles"] = json!([role]);
        content["locale"]["directions"] = directions(&BLUEPRINT_LOCALES);
        let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
        let mut declared = json!({
            "profile": reference_value(&tuple_of(&member)),
            "requestedLocales": BLUEPRINT_LOCALES,
        });
        if target == "browser" {
            declared["defaultRequestedLocale"] = json!("en");
            let at = storefront
                .members
                .iter()
                .position(|held| tuple_of(held).identity.as_str() == identity)
                .expect("the storefront holds the browser's Target Profile");
            storefront.members[at] = member;
        } else {
            storefront.members.push(member);
        }
        targets.insert(target.to_owned(), declared);
    }
    app["targetProfiles"] = Value::Object(targets);
    app["deploymentGroups"] = json!({
        "web": {
            "members": ["browser", "ssr"],
            "hydrationRelations": [{ "server": "ssr", "client": "browser" }],
        },
    });
    storefront.config["$schema"] = json!("./intlify.schema.json");
    storefront.config["profiles"] = json!({ WEB_APP: app });
    storefront
}

/// The cases on the resolver `constructed` of the members a declaration may
/// leave out and of those it may not: each of [`OMITTED`], the blueprint,
/// whose entries both leave the selector out, and the declaration without
/// its required members.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = OMITTED
        .iter()
        .map(|&(id, change, base, declared)| {
            let mut storefront = Storefront::new();
            change(&mut storefront.config["profiles"][SELECTED]);
            Case {
                relations: related(base, declared),
                ..paired(constructed, id, &storefront, &[])
            }
        })
        .collect::<Vec<_>>();
    let blueprint = blueprint();
    let absent = json!({ "report": "absent" });
    cases.push(Case {
        id: BLUEPRINT,
        common: blueprint.common(constructed),
        file: Side::Paired(selecting(blueprint.file(), &absent)),
        programmatic: Side::Paired(selecting(blueprint.programmatic(), &absent)),
        checks: &[],
        relations: Vec::new(),
    });
    let mut required = Storefront::new();
    without_required(&mut required.config["profiles"][SELECTED]);
    cases.push(paired(
        constructed,
        REQUIRED_ABSENT,
        &required,
        &[
            "structural.profile.field-type",
            "structural.profile.required-field",
        ],
    ));
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::conformance::case::RelationKind;

    /// The outcome the `side` entry of the case `id` expects.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
        &done.outcome
    }

    /// The profile both entries of the case `id` resolve to, each checked
    /// without a Finding.
    fn profile(id: &str) -> Value {
        let (_, done) = run_of(id);
        assert_eq!(done.len(), 2, "{id}");
        let first = &done[0].1.outcome["profile"];
        for (side, done) in done {
            assert_eq!(done.outcome["outcome"], "checked", "{id}/{side}");
            assert!(findings(&done.outcome).is_empty(), "{id}/{side}");
            assert_eq!(done.outcome["profile"], *first, "{id}");
        }
        first.clone()
    }

    /// The relations as manifests list them.
    fn views(relations: &[super::super::Related]) -> Vec<Value> {
        relations.iter().map(super::super::Related::view).collect()
    }

    /// Each case of a member left out, written empty, or written as its
    /// default declares to the case it starts from what its row gives, and
    /// changes only that member of the storefront's declaration.
    #[test]
    fn each_omitted_case_declares_its_row() {
        let mut declared = 0;
        for (id, change, base, row) in &OMITTED {
            let (case, _) = run_of(id);
            assert_eq!(views(&case.relations), views(&related(base, row)), "{id}");
            declared += case.relations.len();
            let mut storefront = Storefront::new();
            change(&mut storefront.config["profiles"][SELECTED]);
            assert_ne!(storefront.config, Storefront::new().config, "{id}");
        }
        assert_eq!(declared, 36);
        // Each relation names a case of its own row or the storefront's.
        for (id, _, base, _) in &OMITTED {
            assert!(
                [STOREFRONT, NO_FALLBACK, NO_NEGOTIATION, NO_COVERAGE].contains(base),
                "{id}"
            );
        }
    }

    /// Whether `part` is `whole` with members left out and nothing else
    /// changed: each member it keeps is as it was, an array whole.
    fn only_left_out(part: &Value, whole: &Value) -> bool {
        match (part, whole) {
            (Value::Object(part), Value::Object(whole)) => part.iter().all(|(name, member)| {
                whole
                    .get(name)
                    .is_some_and(|other| only_left_out(member, other))
            }),
            _ => part == whole,
        }
    }

    /// Each case whose ID says it leaves a member out changes the
    /// declaration it starts from by leaving members out alone, writing
    /// nothing in their place.
    #[test]
    fn each_omitted_case_only_leaves_members_out() {
        let storefront = Storefront::new().config["profiles"][SELECTED].clone();
        let mut omitted = 0;
        for (id, change, base, _) in &OMITTED {
            if !id.ends_with("-omitted") {
                continue;
            }
            omitted += 1;
            assert_eq!(*base, STOREFRONT, "{id}");
            let mut app = storefront.clone();
            change(&mut app);
            assert!(only_left_out(&app, &storefront), "{id}");
        }
        assert_eq!(omitted, 5);
        let mut emptied = storefront.clone();
        emptied["deploymentGroups"]["web"]["hydrationRelations"] = json!([]);
        assert!(!only_left_out(&emptied, &storefront));
    }

    /// Each case that writes a member another case leaves out, where leaving
    /// it out changes the profile, relates to that case, so that its
    /// relation shows what writing the member does beside leaving it out.
    #[test]
    fn each_written_member_relates_to_the_case_that_leaves_it_out() {
        let storefront = Storefront::new().config["profiles"][SELECTED].clone();
        let declared = |change: Change| {
            let mut app = storefront.clone();
            change(&mut app);
            app
        };
        let mut left_out = vec![("messageFallback", NO_FALLBACK)];
        for (id, change, _, row) in &OMITTED {
            let app = declared(*change);
            let gone = storefront
                .as_object()
                .unwrap()
                .keys()
                .find(|name| app.get(name.as_str()).is_none());
            if let (Some(name), true) = (gone, row.iter().any(|(class, _)| class.is_some())) {
                left_out.push((name.as_str(), *id));
            }
        }
        assert_eq!(left_out.len(), 4);
        for (id, change, base, _) in &OMITTED {
            let app = declared(*change);
            for (name, case) in &left_out {
                if case != id
                    && app
                        .get(*name)
                        .is_some_and(|member| *member != storefront[*name])
                {
                    assert_eq!(base, case, "{id}");
                }
            }
        }
    }

    /// A member left out and the same member written empty resolve to the
    /// default that stands for it: no negotiation alias, no fallback
    /// sequence, no source default, no hydration relation, and the
    /// storefront's delivery, `duplicate`.
    #[test]
    fn each_omitted_member_resolves_to_its_default() {
        let storefront = profile(STOREFRONT);
        for id in [NO_NEGOTIATION, "015-negotiation-empty"] {
            assert_eq!(
                profile(id)["localeNegotiation"]["aliases"],
                json!({}),
                "{id}"
            );
        }
        assert_eq!(
            profile("015-fallback-empty")["messageFallback"]["mappings"],
            json!({})
        );
        for id in ["015-delivery-omitted", "015-delivery-empty"] {
            assert_eq!(profile(id), storefront, "{id}");
            assert_eq!(profile(id)["delivery"]["mode"], "duplicate", "{id}");
        }
        let locales = profile("015-locale-default-source-omitted")["projectLocales"].clone();
        assert!(locales["defaultSourceLocale"].is_null());
        assert_eq!(
            locales["requestedLocales"],
            storefront["projectLocales"]["requestedLocales"]
        );
        let groups = profile("015-hydration-relations-omitted")["deploymentGroups"].clone();
        assert_eq!(groups["web"]["hydrationRelations"], json!([]));
        assert_eq!(groups["web"]["members"], json!(["browser", "server"]));
    }

    /// The modes of every cell of the decision table, and each cell's
    /// Basis, in cell order.
    fn decided(outcome: &Value) -> (Vec<Value>, Vec<Value>) {
        let modes = outcome["profile"]["coverage"]["decisions"]
            .as_object()
            .unwrap()
            .values()
            .flat_map(|row| row.as_object().unwrap().values().cloned())
            .collect();
        let bases = outcome["resolutionEvidence"]["shared"]["coverageDecisionBases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| json!([row["record"]["decision"], row["record"]["mode"]]))
            .collect();
        (modes, bases)
    }

    /// The evidence each Coverage Decision Evidence record maps its cell to.
    fn decision_evidence(outcome: &Value) -> Vec<Value> {
        outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"]
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["record"]["evidence"].clone())
            .collect()
    }

    /// Without coverage, with an empty coverage, and with its default
    /// spelled out, every cell is `direct-required` by default; the default
    /// `fallback-allowed` makes every cell so. A spelled-out default is the
    /// evidence of each cell, and without one the coverage specification
    /// input is.
    #[test]
    fn each_coverage_default_decides_every_cell() {
        let specification = json!({
            "kind": "specification-input",
            "origin": "profile-resolution-specification-input",
            "component": [{ "fixed-role": "coverage" }],
        });
        for (id, mode, spelled) in [
            (NO_COVERAGE, "direct-required", false),
            ("015-coverage-empty", "direct-required", false),
            ("015-coverage-default-explicit", "direct-required", true),
            ("015-coverage-default-fallback", "fallback-allowed", true),
        ] {
            for side in ["file", "programmatic"] {
                let outcome = outcome(id, side);
                let (modes, bases) = decided(outcome);
                assert_eq!(modes.len(), 6, "{id}/{side}");
                assert!(modes.iter().all(|each| *each == mode), "{id}/{side}");
                assert_eq!(bases, vec![json!(["default", mode]); 6], "{id}/{side}");
                let evidence = decision_evidence(outcome);
                assert_eq!(evidence.len(), 6, "{id}/{side}");
                for each in evidence {
                    if spelled {
                        assert_eq!(
                            each["value"]["exact-json-pointer"],
                            "/profiles/app/coverage/defaultMode",
                            "{id}/{side}"
                        );
                    } else {
                        assert_eq!(each, specification, "{id}/{side}");
                    }
                }
            }
        }
    }

    /// Both optional policies written as their explicit absence bind no
    /// artifact, though the collection still submits both, whose envelopes
    /// the Materialized Resolution Input Set keeps; the group still depends
    /// on the collection and the configuration.
    #[test]
    fn explicitly_absent_optional_policies_bind_nothing() {
        let id = "015-optional-policies-null";
        assert_eq!(
            profile(id)["optionalPolicies"],
            json!({ "providerRouting": null, "glossarySet": null })
        );
        let (_, done) = run_of(id);
        for (side, done) in done {
            let bound = done.outcome["resolvedProfileArtifactBindings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["key"]["kind"].as_str().unwrap())
                .collect::<Vec<_>>();
            assert_eq!(bound.len(), 7, "{side}");
            assert!(
                !bound.contains(&"provider-routing-policy") && !bound.contains(&"glossary-set"),
                "{side}"
            );
            let set = done.materialized.as_ref().unwrap();
            assert_eq!(set.common().collection.members().len(), 9, "{side}");
            let dependency = done.outcome["resolutionEvidence"]["shared"]["semanticDependencies"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["record"]["group"] == "optionalPolicies")
                .unwrap()["record"]["inputs"]
                .clone();
            assert_eq!(
                dependency,
                json!(["artifact-collection", "configuration-value"]),
                "{side}"
            );
        }
    }

    /// The blueprint resolves to its invariants on both sides, its one
    /// declaration selected without a selector: its three locales, its
    /// alias, its fallback sequence, `fallback-allowed` only for `ja-JP` and
    /// `checkout`, two targets with the effective default `en` and one
    /// subset, the web group's one relation, `duplicate` delivery, no
    /// optional policy, and exactly the seven bindings its collection holds.
    #[test]
    fn the_blueprint_resolves_to_its_invariants() {
        let profile = profile(BLUEPRINT);
        assert_eq!(
            profile["projectLocales"],
            json!({
                "requestedLocales": BLUEPRINT_LOCALES,
                "defaultRequestedLocale": "en",
                "defaultSourceLocale": "en",
            })
        );
        assert_eq!(
            profile["localeNegotiation"]["aliases"],
            json!({ "fr": "fr-FR" })
        );
        assert_eq!(
            profile["messageFallback"]["mappings"],
            json!({ "ja-JP": ["ja", { "kind": "intent-source-locale" }] })
        );
        for (locale, row) in profile["coverage"]["decisions"].as_object().unwrap() {
            for (class, mode) in row.as_object().unwrap() {
                let allowed = locale == "ja-JP" && class == "checkout";
                let expected = if allowed {
                    "fallback-allowed"
                } else {
                    "direct-required"
                };
                assert_eq!(mode, expected, "{locale} {class}");
            }
        }
        for (target, _, _) in BLUEPRINT_TARGETS {
            let declared = &profile["targets"][target];
            assert_eq!(
                declared["requestedLocales"],
                json!(BLUEPRINT_LOCALES),
                "{target}"
            );
            assert_eq!(
                declared["effectiveDefaultRequestedLocale"], "en",
                "{target}"
            );
        }
        assert_eq!(
            profile["deploymentGroups"],
            json!({ "web": {
                "members": ["browser", "ssr"],
                "hydrationRelations": [{ "server": "ssr", "client": "browser" }],
            } })
        );
        assert_eq!(profile["delivery"]["mode"], "duplicate");
        assert_eq!(
            profile["optionalPolicies"],
            json!({ "providerRouting": null, "glossarySet": null })
        );
        let blueprint = blueprint();
        let mut held = blueprint
            .members
            .iter()
            .map(|member| reference_value(&tuple_of(member)))
            .collect::<Vec<_>>();
        held.sort_by_key(ToString::to_string);
        for side in ["file", "programmatic"] {
            let outcome = outcome(BLUEPRINT, side);
            let mut bound = outcome["resolvedProfileArtifactBindings"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["key"].clone())
                .collect::<Vec<_>>();
            bound.sort_by_key(ToString::to_string);
            assert_eq!(bound, held, "{side}");
            let selector = outcome["resolutionEvidence"]["entry"]["entryDependencies"]
                .as_array()
                .unwrap()
                .iter()
                .find(|row| row["record"]["slot"] == "profile-selector")
                .unwrap()["record"]["selector"]
                .clone();
            assert_eq!(selector, json!({ "absent": null }), "{side}");
            assert!(decision_evidence(outcome)
                .iter()
                .all(|evidence| evidence["value"]["exact-json-pointer"]
                    .as_str()
                    .unwrap()
                    .starts_with("/profiles/web-app/coverage/")));
        }
    }

    /// The blueprint's collection holds its five required policies and its
    /// two Target Profiles under their identities, the browser's and the
    /// SSR renderer's giving each requested locale a direction; its one
    /// declaration references each and names no optional policy.
    #[test]
    fn the_blueprint_holds_its_seven_envelopes() {
        let blueprint = blueprint();
        let identities = blueprint
            .members
            .iter()
            .map(|member| tuple_of(member).identity.as_str().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            identities,
            [
                "storefront-resource-limits",
                "storefront-trust",
                "storefront-source-admission",
                "storefront-approval",
                "storefront-selection",
                "storefront-browser",
                "storefront-ssr",
            ]
        );
        let profiles = blueprint.config["profiles"].as_object().unwrap();
        assert_eq!(profiles.keys().collect::<Vec<_>>(), [WEB_APP]);
        let app = &profiles[WEB_APP];
        for (target, identity, role) in BLUEPRINT_TARGETS {
            let member = blueprint
                .members
                .iter()
                .find(|member| tuple_of(member).identity.as_str() == identity)
                .unwrap();
            assert_eq!(
                app["targetProfiles"][target]["profile"],
                reference_value(&tuple_of(member))
            );
            let content = &member["body"]["content"];
            assert_eq!(content["hydration"]["roles"], json!([role]), "{target}");
            assert_eq!(
                content["locale"]["directions"],
                directions(&BLUEPRINT_LOCALES)
            );
        }
        assert_eq!(
            app["targetProfiles"]["browser"]["defaultRequestedLocale"],
            "en"
        );
        assert!(app["targetProfiles"]["ssr"]
            .get("defaultRequestedLocale")
            .is_none());
        assert_eq!(
            app["policies"]["resourceLimits"],
            reference_value(&tuple_of(&blueprint.members[0]))
        );
        assert!(app["policies"]["providerRouting"].is_null());
        assert!(app["policies"]["glossarySet"].is_null());
        assert_eq!(blueprint.config["$schema"], "./intlify.schema.json");
    }

    /// The declaration without its required members is refused for each
    /// member left out and each value of the wrong type, every value of the
    /// coverage selectors as occurrences of one Finding, and fills none in:
    /// with no Resource Limit Policy reference, every later check is left
    /// not evaluated with that member's Finding as its cause.
    #[test]
    fn each_required_member_left_out_is_reported() {
        let mut missing = REQUIRED.map(|name| json!([name])).to_vec();
        for name in [
            "resourceLimits",
            "sourceAdmission",
            "approval",
            "selection",
            "providerRouting",
            "glossarySet",
        ] {
            missing.push(json!(["policies", name]));
        }
        missing.sort_by_key(ToString::to_string);
        for side in ["file", "programmatic"] {
            let outcome = outcome(REQUIRED_ABSENT, side);
            assert_eq!(outcome["outcome"], "blocked", "{side}");
            assert!(
                outcome["profile"].is_null()
                    && outcome["resolvedProfileArtifactBindings"].is_null()
            );
            let fields = |code: &str| {
                let mut fields = findings(outcome)
                    .into_iter()
                    .filter(|finding| finding["key"]["code"] == code)
                    .map(|finding| finding["details"]["field"].clone())
                    .collect::<Vec<_>>();
                fields.sort_by_key(ToString::to_string);
                fields
            };
            assert_eq!(
                fields("project-profile-required-field-missing"),
                missing,
                "{side}"
            );
            assert_eq!(
                fields("project-profile-field-type-invalid"),
                [
                    json!(["coverage", "rules", "*", "requestedLocales", "*"]),
                    json!(["policies", "trust"]),
                ],
                "{side}"
            );
            let occurrences = outcome["resolutionEvidence"]["entry"]["occurrences"]
                .as_array()
                .unwrap()
                .len();
            assert_eq!(occurrences, missing.len() + 3, "{side}");
            let limits = findings(outcome)
                .into_iter()
                .find(|finding| {
                    finding["details"]["field"] == json!(["policies", "resourceLimits"])
                })
                .unwrap()["key"]
                .clone();
            let later = outcome["resolutionEvidence"]["shared"]["evaluationStatus"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| row["owner"]["phase"] == "locale-resolution")
                .collect::<Vec<_>>();
            assert!(!later.is_empty(), "{side}");
            for row in later {
                assert_eq!(row["record"]["state"], "not-evaluated", "{side}");
                assert_eq!(row["record"]["causes"], json!([limits]), "{side}");
            }
        }
    }

    /// The members the required-members case leaves out are each member the
    /// profile schema requires of a declaration but its project ID, which
    /// the case keeps, and its policies, which it reduces to a trust policy
    /// of the wrong type.
    #[test]
    fn the_case_leaves_out_each_member_the_schema_requires_but_two() {
        let schema: Value = serde_json::from_str(include_str!(
            "../../../schema/project-profile-config-v0.schema.json"
        ))
        .unwrap();
        let mut required = schema["definitions"]["ProfileDeclaration"]["required"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap())
            .filter(|name| !["projectId", "policies"].contains(name))
            .collect::<Vec<_>>();
        required.sort_unstable();
        let mut left_out = REQUIRED.to_vec();
        left_out.sort_unstable();
        assert_eq!(left_out, required);
    }

    /// Leaving out the required members removes each of them, keeps only the
    /// trust policy as `null`, and gives every coverage rule that selects
    /// locales numbers in their place, leaving a rule without one as it is.
    #[test]
    fn leaving_out_the_required_members_spoils_what_it_names() {
        let mut app = Storefront::new().config["profiles"][SELECTED].clone();
        let before = app.clone();
        without_required(&mut app);
        for name in REQUIRED {
            assert!(app.get(name).is_none(), "{name}");
        }
        assert_eq!(app["policies"], json!({ "trust": null }));
        let rules = app["coverage"]["rules"].as_array().unwrap();
        let earlier = before["coverage"]["rules"].as_array().unwrap();
        assert_eq!(rules.len(), earlier.len());
        for (rule, earlier) in rules.iter().zip(earlier) {
            match earlier.get("requestedLocales") {
                Some(locales) => {
                    let count = locales.as_array().unwrap().len();
                    let numbers = (0..count).map(|at| json!(at)).collect::<Vec<_>>();
                    assert_eq!(rule["requestedLocales"], json!(numbers));
                }
                None => assert_eq!(rule, earlier),
            }
        }
        assert_eq!(app["projectId"], before["projectId"]);
    }

    #[test]
    #[should_panic(expected = "the declaration has the member")]
    fn removing_a_member_the_declaration_lacks_is_refused() {
        remove(&mut json!({}), "coverage");
    }

    /// Each kind a relation of these cases names is one of the three a
    /// change of one member shows.
    #[test]
    fn each_row_declares_three_kinds() {
        for (id, _, _, row) in &OMITTED {
            let kinds = row
                .iter()
                .flat_map(|(_, kinds)| kinds.iter().copied())
                .collect::<Vec<_>>();
            assert_eq!(kinds.len(), 3, "{id}");
            assert!(kinds.contains(&RelationKind::InvocationStale), "{id}");
            assert!(
                kinds.contains(&RelationKind::MaterializedInputChanged),
                "{id}"
            );
        }
    }
}
