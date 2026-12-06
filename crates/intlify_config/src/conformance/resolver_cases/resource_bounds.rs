// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of resource limits past bounds of two groups at once,
//! whose Findings come in the fixed order of their groups and bounds
//! whatever order the violating members are written in, and of a collection
//! counted before its duplicates are detected. The selected policy and the
//! capability set each bound alike.

use serde_json::{Map, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::Group;

use super::capability_bounds::Counts;
use super::locales::count;
use super::{bound_at, bounds_at, paired, Case, Storefront, SELECTED};

/// The bounds of two groups the violations exceed: the requested locales of
/// a set and the targets of the declaration.
const VIOLATED: [(Group, &str); 2] = [
    (Group::LocaleResolution, "maxRequestedLocales"),
    (Group::TargetGrouping, "maxTargetProfiles"),
];

/// The case past both bounds, and its twin, which writes the violating
/// members in the other order and expects the same Shared result.
pub(super) const REORDERED: (&str, &str) = (
    "015-resource-violations-across-groups-reordered",
    "015-resource-violations-across-groups",
);

/// The checks of the violations' Findings.
const VIOLATIONS: &[&str] = &[
    "locale.requested-set.within-bound",
    "locale.target-profiles.within-bound",
];

/// The storefront with each bound of [`VIOLATED`] one below what it counts,
/// which a probe at one reports.
fn violations(constructed: &ConstructedResolver) -> Storefront {
    let limits = VIOLATED.map(|(group, name)| {
        let probe = Storefront::at(bound_at(group, name, 1));
        (group, name, count(constructed, &probe, group, name) - 1)
    });
    Storefront::at(bounds_at(&limits))
}

/// `storefront` with the violating members in the other order: the project's
/// and each target's requested locales, the targets, and the group's members.
fn reordered(mut storefront: Storefront) -> Storefront {
    let app = &mut storefront.config["profiles"][SELECTED];
    for set in [
        "/requestedLocales",
        "/targetProfiles/browser/requestedLocales",
        "/targetProfiles/server/requestedLocales",
        "/deploymentGroups/web/members",
    ] {
        app.pointer_mut(set)
            .and_then(Value::as_array_mut)
            .expect("the storefront has the set")
            .reverse();
    }
    let targets = app["targetProfiles"]
        .as_object_mut()
        .expect("the declaration names its targets");
    *targets = std::mem::take(targets)
        .into_iter()
        .rev()
        .collect::<Map<_, _>>();
    storefront
}

/// The storefront whose collection holds the trust policy twice, under an
/// `maxArtifacts` one below the raw count.
fn duplicated() -> Storefront {
    let mut counted = Storefront::new();
    let member = counted.members[1].clone();
    counted.members.push(member.clone());
    let raw = Counts::of(&counted).artifacts;
    let mut storefront =
        Storefront::at(bound_at(Group::ArtifactAdmission, "maxArtifacts", raw - 1));
    storefront.members.push(member);
    storefront
}

/// The cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let violations = violations(constructed);
    vec![
        paired(
            constructed,
            "015-capability-artifacts-exceeded-with-duplicate",
            &duplicated(),
            &["resource-policy.artifacts.within-capability"],
        ),
        paired(constructed, REORDERED.1, &violations, VIOLATIONS),
        paired(constructed, REORDERED.0, &reordered(violations), VIOLATIONS),
    ]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// The outcome of side `side` of the case `id`.
    fn outcome(id: &str, side: &str) -> &'static Value {
        let (_, done) = run_of(id);
        &done
            .iter()
            .find(|(own, _)| *own == side)
            .unwrap_or_else(|| panic!("{id} pairs {side}"))
            .1
            .outcome
    }

    /// The violations of two groups come in the order of their groups and
    /// bounds, each one past its limit, and the twin that writes the
    /// violating members in the other order reaches the same outcome and
    /// Shared result.
    #[test]
    fn violations_of_two_groups_come_in_rank_order_in_any_member_order() {
        let (twin, original) = REORDERED;
        for side in ["file", "programmatic"] {
            let own = outcome(original, side);
            let named = findings(own)
                .into_iter()
                .map(|finding| {
                    let details = &finding["details"];
                    let limit: u64 = details["limit"].as_str().unwrap().parse().unwrap();
                    let actual: u64 = details["actual"].as_str().unwrap().parse().unwrap();
                    assert_eq!(actual, limit + 1, "{side}");
                    (
                        details["resourceGroup"].as_str().unwrap(),
                        details["bound"].as_str().unwrap(),
                    )
                })
                .collect::<Vec<_>>();
            assert_eq!(
                named,
                VIOLATED.map(|(group, name)| (group.path(), name)),
                "{side}"
            );
            let other = outcome(twin, side);
            assert_eq!(other["outcome"], own["outcome"], "{side}");
            for member in ["complete", "terminalStates", "shared"] {
                assert_eq!(
                    other["resolutionEvidence"][member], own["resolutionEvidence"][member],
                    "{side} {member}"
                );
            }
        }
    }

    /// The twin writes each violating set, the targets, and the group's
    /// members in the other order, and nothing else.
    #[test]
    fn the_twin_writes_each_violating_member_in_the_other_order() {
        let storefront = Storefront::new();
        let twin = reordered(Storefront::new());
        let (own, other) = (
            &twin.config["profiles"][SELECTED],
            &storefront.config["profiles"][SELECTED],
        );
        assert_eq!(own["requestedLocales"], serde_json::json!(["en", "ja"]));
        assert_eq!(
            own["deploymentGroups"]["web"]["members"],
            serde_json::json!(["server", "browser"])
        );
        let keys = |app: &Value| {
            app["targetProfiles"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect::<Vec<_>>()
        };
        let mut reversed = keys(other);
        reversed.reverse();
        assert_eq!(keys(own), reversed);
        assert_eq!(twin.members, storefront.members);
        assert_eq!(reordered(twin).config, storefront.config);
    }

    /// The collection counts a duplicate before it detects it: past
    /// `maxArtifacts`, one below the raw count, the count is the raw one.
    #[test]
    fn the_collection_counts_a_duplicate_before_detecting_it() {
        let storefront = duplicated();
        let raw = storefront.members.len();
        assert_eq!(storefront.members[raw - 1], storefront.members[1]);
        for side in ["file", "programmatic"] {
            let found = findings(outcome(
                "015-capability-artifacts-exceeded-with-duplicate",
                side,
            ));
            assert_eq!(found.len(), 1, "{side}");
            assert_eq!(found[0]["details"]["bound"], "maxArtifacts");
            assert_eq!(found[0]["details"]["actual"], raw.to_string());
            assert_eq!(found[0]["details"]["limit"], (raw - 1).to_string());
        }
    }

    /// The twin reverses each target's requested locales too, and its own
    /// case submits it, not its original's configuration.
    #[test]
    fn the_twin_reverses_each_target_s_locales_and_is_its_own_input() {
        let storefront = Storefront::new();
        let twin = reordered(Storefront::new());
        for target in ["browser", "server"] {
            let locales = |storefront: &Storefront| {
                storefront.config["profiles"][SELECTED]["targetProfiles"][target]
                    ["requestedLocales"]
                    .as_array()
                    .unwrap()
                    .clone()
            };
            let mut reversed = locales(&storefront);
            reversed.reverse();
            assert_ne!(locales(&twin), locales(&storefront), "{target}");
            assert_eq!(locales(&twin), reversed, "{target}");
        }
        let submitted = |id: &str| match &run_of(id).0.file {
            super::super::Side::Paired(input) => input.clone(),
            super::super::Side::Unpaired(_) => unreachable!("{id} pairs its file entry"),
        };
        let (twin, original) = REORDERED;
        assert_ne!(submitted(twin), submitted(original));
    }
}
