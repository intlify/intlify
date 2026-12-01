// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of target, group, and hydration resolution, Phases 11
//! to 13, which check each target's requested locales against the project's
//! set and its Target Profile's directions, prove the groups an exact
//! partition of the targets, and validate each group's hydration relations
//! (D15:2140-2142).
//!
//! Each check that refuses a target, a group, or a relation has a case of
//! each code and reason it reports. A target is `worker`, the second
//! group's, requesting a locale outside the project's set, overriding its
//! default with one outside its own, or requesting one its Target Profile
//! gives no direction (D15:1395, 1404, 1406, Decisions 015-028, 015-139).
//! The web group names a target no one declares or one twice, and the second
//! group leaves `worker` out of every group or adds the browser to it
//! (D15:2083). A relation names an undeclared endpoint, which is also no
//! member of its group, or `worker` in the second group; an endpoint's Target
//! Profile lacks its field's role; a relation's endpoints are one target; a
//! relation is written twice; the server requests other locales or another
//! default; the browser's Target Profile has another MF2 specification, the
//! one statically known incompatibility (D15:2099-2104, Decisions 015-034,
//! 015-055); and the server and the browser each take both roles, with a
//! relation each way. A Target Profile with both roles lists them in byte
//! order, as its closed body requires. Each refusal of a group or a
//! relation is one of the partition and the hydration validation that 015
//! defines for every consumer (Decision 015-044).
//!
//! Each counting bound of `targetGrouping` these phases apply is set in the
//! policy and the capability alike, one below and at what the storefront
//! counts, after a second group or a second relation, to the worker in the
//! web group, where it has only one (D15:1933-1937, 3413, Decision 015-162).
//!
//! Each case changes the configuration both entries spell, or the
//! collection or a bound, common inputs, so each is paired.

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::locales::count;
use super::{
    bound_at, paired, reference_value, tuple_of, Case, Storefront, JOBS, SELECTED, TARGETS,
};

/// The roles a Target Profile declares, in byte order: the browser
/// hydration client's and the SSR renderer's (D15:2099).
const CLIENT: &str = "browser-hydration-client";
const SERVER: &str = "ssr-renderer";

/// How a case changes the storefront.
type Change = fn(&mut Storefront);

/// The selected declaration of `storefront`.
fn app(storefront: &mut Storefront) -> &mut Value {
    &mut storefront.config["profiles"][SELECTED]
}

/// Give `target` the Target Profile `identity`, the sample one whose
/// hydration roles are `roles` and whose content `change` changes, in
/// place of the one the collection holds, or beside the others.
fn profile(
    storefront: &mut Storefront,
    target: &str,
    identity: &str,
    roles: &[&str],
    change: impl FnOnce(&mut Value),
) {
    let mut content = sample(ArtifactKind::TargetProfile);
    content["hydration"]["roles"] = json!(roles);
    change(&mut content);
    let member = envelope_of(ArtifactKind::TargetProfile, identity, "1", content);
    app(storefront)["targetProfiles"][target]["profile"] = reference_value(&tuple_of(&member));
    match storefront
        .members
        .iter()
        .position(|held| tuple_of(held).identity.as_str() == identity)
    {
        Some(at) => storefront.members[at] = member,
        None => storefront.members.push(member),
    }
}

/// Give the storefront's `target`, the browser or the server, a Target
/// Profile with `roles`, changed by `change`.
fn reprofile(
    storefront: &mut Storefront,
    target: &str,
    roles: &[&str],
    change: impl FnOnce(&mut Value),
) {
    let (_, identity, _) = TARGETS
        .iter()
        .find(|(id, ..)| *id == target)
        .expect("the storefront has the target");
    profile(storefront, target, identity, roles, change);
}

/// Add `worker` to the group `group`, requesting `ja` and `en`, `en` by
/// default, as the browser and the server do, under a Target Profile with
/// `roles`.
fn worker_in(storefront: &mut Storefront, group: &str, roles: &[&str]) {
    let (_, target, identity) = JOBS;
    app(storefront)["targetProfiles"][target] = json!({
        "requestedLocales": ["ja", "en"],
        "defaultRequestedLocale": "en",
    });
    profile(storefront, target, identity, roles, |_| {});
    let groups = &mut app(storefront)["deploymentGroups"];
    if groups.get(group).is_none() {
        groups[group] = json!({ "members": [], "hydrationRelations": [] });
    }
    groups[group]["members"]
        .as_array_mut()
        .expect("a group has members")
        .push(json!(target));
}

/// The web group's members.
fn members(storefront: &mut Storefront) -> &mut Value {
    &mut app(storefront)["deploymentGroups"]["web"]["members"]
}

/// The web group's hydration relations.
fn relations(storefront: &mut Storefront) -> &mut Value {
    &mut app(storefront)["deploymentGroups"]["web"]["hydrationRelations"]
}

/// One case: its ID, the checks its outcomes report, the decisions it
/// shows, and the change.
type Changed = (
    &'static str,
    &'static [&'static str],
    &'static [&'static str],
    Change,
);

/// The cases of each check of Phases 11 to 13 that refuses a target, a
/// group, or a relation, in the order of their checks.
static CHANGED: [Changed; 17] = [
    (
        "015-target-locales-not-subset",
        &["target.requested-locales.project-subset"],
        &["015-005", "015-028"],
        |storefront| storefront.add_worker(&["ja", "de"]),
    ),
    (
        "015-target-default-locale-not-supported",
        &["target.effective-default.supported"],
        &["015-028"],
        |storefront| {
            storefront.add_worker(&["ja"]);
            app(storefront)["targetProfiles"][JOBS.1]["defaultRequestedLocale"] = json!("en");
        },
    ),
    (
        "015-target-locale-direction-missing",
        &["target.requested-locales.directed"],
        &["015-139"],
        |storefront| {
            app(storefront)["requestedLocales"] = json!(["ja", "en", "zh"]);
            storefront.add_worker(&["ja", "zh"]);
        },
    ),
    (
        "015-group-member-unknown",
        &["group.member.known"],
        &["015-034", "015-044"],
        |storefront| *members(storefront) = json!(["browser", "server", "mobile"]),
    ),
    (
        "015-group-member-duplicate",
        &["group.member.unique"],
        &["015-034", "015-044"],
        |storefront| *members(storefront) = json!(["browser", "server", "browser"]),
    ),
    (
        "015-group-target-unassigned",
        &["group.target.single-group"],
        &["015-034", "015-044"],
        |storefront| {
            storefront.add_worker(&["ja"]);
            app(storefront)["deploymentGroups"]
                .as_object_mut()
                .expect("the storefront has groups")
                .remove(JOBS.0);
        },
    ),
    (
        "015-group-target-assigned-to-multiple-groups",
        &["group.target.single-group"],
        &["015-034", "015-044"],
        |storefront| {
            storefront.add_worker(&["ja"]);
            app(storefront)["deploymentGroups"][JOBS.0]["members"] = json!(["worker", "browser"]);
        },
    ),
    (
        "015-hydration-endpoint-unknown",
        &["hydration.endpoint.known", "hydration.endpoint.same-group"],
        &["015-034", "015-044"],
        |storefront| *relations(storefront) = json!([{ "server": "edge", "client": "browser" }]),
    ),
    (
        "015-hydration-endpoint-cross-group",
        &["hydration.endpoint.same-group"],
        &["015-034", "015-044"],
        |storefront| {
            worker_in(storefront, JOBS.0, &[CLIENT]);
            *relations(storefront) = json!([
                { "server": "server", "client": "browser" },
                { "server": "server", "client": "worker" },
            ]);
        },
    ),
    (
        "015-hydration-server-capability-missing",
        &["hydration.endpoint.role"],
        &["015-034", "015-044"],
        |storefront| reprofile(storefront, "server", &[], |_| {}),
    ),
    (
        "015-hydration-client-capability-missing",
        &["hydration.endpoint.role"],
        &["015-034", "015-044"],
        |storefront| reprofile(storefront, "browser", &[], |_| {}),
    ),
    (
        "015-hydration-endpoint-equal",
        &["hydration.relation.distinct-endpoints"],
        &["015-034", "015-044"],
        |storefront| {
            reprofile(storefront, "browser", &[CLIENT, SERVER], |_| {});
            *relations(storefront) = json!([{ "server": "browser", "client": "browser" }]);
        },
    ),
    (
        "015-hydration-relation-duplicate",
        &["hydration.relation.unique"],
        &["015-034", "015-044"],
        |storefront| {
            *relations(storefront) = json!([
                { "server": "server", "client": "browser" },
                { "server": "server", "client": "browser" },
            ]);
        },
    ),
    (
        "015-hydration-requested-locales-different",
        &["hydration.relation.same-requested-locales"],
        &["015-034", "015-044", "015-055"],
        |storefront| {
            app(storefront)["targetProfiles"]["server"]["requestedLocales"] = json!(["en"]);
        },
    ),
    (
        "015-hydration-effective-default-different",
        &["hydration.relation.same-effective-default"],
        &["015-034", "015-044", "015-055"],
        |storefront| {
            app(storefront)["targetProfiles"]["server"]["defaultRequestedLocale"] = json!("ja");
        },
    ),
    (
        "015-hydration-capability-incompatible",
        &["hydration.relation.static-compatibility"],
        &["015-034", "015-044"],
        |storefront| {
            reprofile(storefront, "browser", &[CLIENT], |content| {
                content["mf2Specification"]["revision"] = json!("47");
            });
        },
    ),
    (
        "015-hydration-dual-role",
        &["hydration.target.single-role"],
        &["015-034", "015-044"],
        |storefront| {
            reprofile(storefront, "browser", &[CLIENT, SERVER], |_| {});
            reprofile(storefront, "server", &[CLIENT, SERVER], |_| {});
            *relations(storefront) = json!([
                { "server": "server", "client": "browser" },
                { "server": "browser", "client": "server" },
            ]);
        },
    ),
];

/// One counting bound of `targetGrouping`: its name, its first-over and
/// exact-bound cases' IDs, the checks the first-over case is refused for,
/// and the change that gives the storefront more than one of what it
/// counts.
type Counted = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Change,
);

/// The counting bounds of Phases 12 and 13, in the order of their checks.
static COUNTED: [Counted; 5] = [
    (
        "maxDeploymentGroups",
        "015-group-groups-exceeded",
        "015-group-groups-at-bound",
        &["group.groups.within-bound"],
        |storefront| storefront.add_worker(&["ja"]),
    ),
    (
        "maxGroupIdBytes",
        "015-group-id-exceeded",
        "015-group-id-at-bound",
        &["group.group-id.within-bound"],
        |_| {},
    ),
    (
        "maxMembersPerGroup",
        "015-group-members-exceeded",
        "015-group-members-at-bound",
        &["group.members.within-bound"],
        |_| {},
    ),
    (
        "maxMembershipOccurrences",
        "015-group-memberships-exceeded",
        "015-group-memberships-at-bound",
        &["group.memberships.within-bound"],
        |_| {},
    ),
    (
        "maxHydrationRelations",
        "015-hydration-relations-exceeded",
        "015-hydration-relations-at-bound",
        &["hydration.relations.within-bound"],
        |storefront| {
            worker_in(storefront, "web", &[CLIENT]);
            relations(storefront)
                .as_array_mut()
                .expect("the web group has relations")
                .push(json!({ "server": "server", "client": "worker" }));
        },
    ),
];

/// The storefront that sets the bound `name` to `limit` and changes by
/// `widen`.
fn widened(name: &str, widen: Change, limit: u64) -> Storefront {
    let mut storefront = Storefront::at(bound_at(Group::TargetGrouping, name, limit));
    widen(&mut storefront);
    storefront
}

/// The target, group, and hydration cases on the resolver `constructed`:
/// each check's refusals and each counting bound's first-over and
/// exact-bound cases.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for (id, checks, decisions, change) in &CHANGED {
        let mut storefront = Storefront::new();
        change(&mut storefront);
        cases.push(paired(constructed, id, &storefront, decisions, checks));
    }
    for &(name, exceeded, at_bound, checks, widen) in &COUNTED {
        let at = |limit| widened(name, widen, limit);
        let count = count(constructed, &at(1), Group::TargetGrouping, name);
        let over = at(count - 1);
        cases.push(paired(constructed, exceeded, &over, &["015-162"], checks));
        cases.push(paired(constructed, at_bound, &at(count), &["015-162"], &[]));
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// One Finding's code, without its `project-profile-` prefix, and its
    /// reason.
    type Shown = (&'static str, Option<&'static str>);

    /// Each changed case's refusal, in the order of [`CHANGED`]: its ID and
    /// what each Finding shows, in the order of their checks.
    static REFUSALS: [(&str, &[Shown]); 17] = [
        (
            "015-target-locales-not-subset",
            &[("target-locales-not-subset", None)],
        ),
        (
            "015-target-default-locale-not-supported",
            &[(
                "target-default-locale-not-supported",
                Some("explicit-override"),
            )],
        ),
        (
            "015-target-locale-direction-missing",
            &[("target-locale-direction-missing", None)],
        ),
        (
            "015-group-member-unknown",
            &[("group-member-unknown", None)],
        ),
        (
            "015-group-member-duplicate",
            &[("group-member-duplicate", None)],
        ),
        (
            "015-group-target-unassigned",
            &[("target-unassigned", None)],
        ),
        (
            "015-group-target-assigned-to-multiple-groups",
            &[("target-assigned-to-multiple-groups", None)],
        ),
        (
            "015-hydration-endpoint-unknown",
            &[
                ("hydration-relation-invalid", Some("unknown-endpoint")),
                ("hydration-relation-invalid", Some("cross-group")),
            ],
        ),
        (
            "015-hydration-endpoint-cross-group",
            &[("hydration-relation-invalid", Some("cross-group"))],
        ),
        (
            "015-hydration-server-capability-missing",
            &[(
                "hydration-relation-invalid",
                Some("server-capability-missing"),
            )],
        ),
        (
            "015-hydration-client-capability-missing",
            &[(
                "hydration-relation-invalid",
                Some("client-capability-missing"),
            )],
        ),
        (
            "015-hydration-endpoint-equal",
            &[("hydration-relation-invalid", Some("equal-endpoint"))],
        ),
        (
            "015-hydration-relation-duplicate",
            &[("hydration-relation-invalid", Some("duplicate-relation"))],
        ),
        (
            "015-hydration-requested-locales-different",
            &[(
                "hydration-locale-policy-incompatible",
                Some("requested-locales"),
            )],
        ),
        (
            "015-hydration-effective-default-different",
            &[(
                "hydration-locale-policy-incompatible",
                Some("effective-default"),
            )],
        ),
        (
            "015-hydration-capability-incompatible",
            &[("hydration-capability-incompatible", None)],
        ),
        (
            "015-hydration-dual-role",
            &[
                ("hydration-relation-invalid", Some("dual-role")),
                ("hydration-relation-invalid", Some("dual-role")),
            ],
        ),
    ];

    /// Each changed case is blocked on both sides by its Findings alone,
    /// each with its code and reason: an undeclared endpoint also outside
    /// its group, and both targets that take both roles (D15:1395, 1404,
    /// 1406, 2083, 2099-2104).
    #[test]
    fn each_changed_case_is_refused_with_its_reasons() {
        for ((id, checks, _, _), (refused, expected)) in CHANGED.iter().zip(&REFUSALS) {
            assert_eq!(id, refused);
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let mut reported: Vec<(&str, &str, Option<&str>)> = findings(&done.outcome)
                    .iter()
                    .map(|finding| {
                        (
                            finding["key"]["check"].as_str().unwrap_or_default(),
                            finding["key"]["code"]
                                .as_str()
                                .and_then(|code| code.strip_prefix("project-profile-"))
                                .unwrap_or_default(),
                            finding["details"]["reason"].as_str(),
                        )
                    })
                    .collect();
                reported.sort_unstable_by_key(|(check, ..)| *check);
                let mut named: Vec<&str> = reported.iter().map(|(check, ..)| *check).collect();
                named.dedup();
                assert_eq!(named, *checks, "{id}/{side}");
                let shown: Vec<(&str, Option<&str>)> = reported
                    .iter()
                    .map(|(_, code, reason)| (*code, *reason))
                    .collect();
                assert_eq!(shown, *expected, "{id}/{side}");
            }
        }
    }

    /// Each counting bound's first-over case is refused for its bound one
    /// past the limit, counted exactly, and its exact-bound case is checked
    /// (D15:1933-1937, 3413, Decision 015-162).
    #[test]
    fn each_counting_case_reports_its_bound_one_past_the_limit() {
        for &(name, exceeded, at_bound, checks, widen) in &COUNTED {
            let probe = widened(name, widen, 1);
            let count = count(committed(), &probe, Group::TargetGrouping, name);
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 2, "{exceeded}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), 1, "{exceeded}/{side}");
                let finding = reported[0];
                assert_eq!(finding["key"]["check"], checks[0], "{exceeded}/{side}");
                let details = &finding["details"];
                assert_eq!(details["resourceGroup"], "targetGrouping", "{exceeded}");
                assert_eq!(details["bound"], name, "{exceeded}");
                assert_eq!(details["limit"], (count - 1).to_string(), "{exceeded}");
                assert_eq!(details["actual"], count.to_string(), "{exceeded}");
                assert_eq!(details["actualRelation"], "exact", "{exceeded}");
            }
            let (_, done) = run_of(at_bound);
            assert_eq!(done.len(), 2, "{at_bound}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
            }
        }
    }
}
