// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of profile selection: a second declaration and no
//! selector, a selector that is no Profile ID, and one that names no
//! declaration, each refused for its check; and for `maxProfiles` and
//! `maxProfileIdBytes`, which the capability's `policyComparable` sets before
//! any Policy, a case one past what the storefront counts and one at it
//! (D15:1886-1887, 2296-2298, 3413). Both entries submit the same selector,
//! the CLI's and the programmatic one, so each case is paired.
//!
//! `maxProfileIdBytes` bounds every declared Profile ID and a string
//! selector, so its one exact-bound case holds both at the bound, and each
//! of its two checks has a first-over case of its own: the declared `app`
//! past a limit of two with no selector, and a selector the binding reports
//! as `over-limit-string`, since a complete string longer than the bound is
//! malformed at the selector boundary (Decision 015-167).

use serde_json::{json, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::{Group, ResolutionLimits};
use crate::resolver::origin::SafeOriginKind;

use super::{bound_at, Case, Side, Storefront, SELECTED};

/// The second declaration a case adds, a copy of the selected one.
const SECOND: &str = "admin";

/// A selector the binding reports as the string `value`.
fn string(value: &str) -> Value {
    json!({ "report": "string", "value": value })
}

/// `entry` with its selector, the CLI's or the programmatic one, reported
/// as `report` instead.
pub(super) fn selecting(mut entry: Value, report: &Value) -> Value {
    for kind in [
        SafeOriginKind::ProfileSelectorCli,
        SafeOriginKind::ProfileSelectorProgrammatic,
    ] {
        if let Some(slot) = entry.get_mut(kind.id()) {
            slot["input"] = report.clone();
        }
    }
    entry
}

/// Add the second declaration, a copy of the selected one.
pub(super) fn declare_second(storefront: &mut Storefront) {
    let declaration = storefront.config["profiles"][SELECTED].clone();
    storefront.config["profiles"][SECOND] = declaration;
}

/// The storefront under `limits`, with a second declaration when `second`.
fn storefront(limits: ResolutionLimits, second: bool) -> Storefront {
    let mut storefront = Storefront::at(limits);
    if second {
        declare_second(&mut storefront);
    }
    storefront
}

/// One profile-selection case: its ID, the bound it sets and to what, a
/// second declaration or not, the selector both entries report, the checks
/// its outcomes report, and the decisions it shows.
struct Selection {
    id: &'static str,
    bound: Option<(&'static str, u64)>,
    second: bool,
    report: Value,
    checks: &'static [&'static str],
    decisions: &'static [&'static str],
}

/// The profile-selection cases.
fn selections() -> Vec<Selection> {
    let absent = json!({ "report": "absent" });
    vec![
        Selection {
            id: "015-selection-selector-required",
            bound: None,
            second: true,
            report: absent.clone(),
            checks: &["selection.selector.required"],
            decisions: &["015-006", "015-038", "015-196"],
        },
        Selection {
            id: "015-selection-selector-invalid",
            bound: None,
            second: false,
            report: string("Bad Key"),
            checks: &["selection.selector.valid"],
            decisions: &["015-085", "015-090", "015-196"],
        },
        Selection {
            id: "015-selection-selector-unknown",
            bound: None,
            second: false,
            report: string("web"),
            checks: &["selection.selector.declared"],
            decisions: &["015-006", "015-085", "015-090", "015-196"],
        },
        Selection {
            id: "015-selection-profiles-exceeded",
            bound: Some(("maxProfiles", 1)),
            second: true,
            report: string(SELECTED),
            checks: &["selection.profiles.within-capability"],
            decisions: &["015-054", "015-119"],
        },
        Selection {
            id: "015-selection-profiles-at-bound",
            bound: Some(("maxProfiles", 2)),
            second: true,
            report: string(SELECTED),
            checks: &[],
            decisions: &["015-006", "015-054", "015-119"],
        },
        Selection {
            id: "015-selection-profile-id-exceeded",
            bound: Some(("maxProfileIdBytes", 2)),
            second: false,
            report: absent,
            checks: &["selection.profile-id.within-capability"],
            decisions: &["015-054", "015-119"],
        },
        Selection {
            id: "015-selection-profile-id-at-bound",
            bound: Some(("maxProfileIdBytes", 3)),
            second: false,
            report: string(SELECTED),
            checks: &[],
            decisions: &["015-054", "015-119"],
        },
        Selection {
            id: "015-selection-selector-exceeded",
            bound: Some(("maxProfileIdBytes", 3)),
            second: false,
            report: json!({ "report": "over-limit-string" }),
            checks: &["selection.selector.within-capability"],
            decisions: &["015-089", "015-091", "015-160", "015-167"],
        },
    ]
}

/// The profile-selection cases on the resolver `constructed`, each bound
/// set in the selected policy and the capability's `policyComparable`
/// mirror alike, where the pre-policy checks read it.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    selections()
        .into_iter()
        .map(|selection| {
            let limits = match selection.bound {
                Some((name, limit)) => bound_at(Group::ConfigurationInput, name, limit),
                None => super::limits(),
            };
            let storefront = storefront(limits, selection.second);
            Case {
                id: selection.id,
                common: storefront.common(constructed),
                file: Side::Paired(selecting(storefront.file(), &selection.report)),
                programmatic: Side::Paired(selecting(storefront.programmatic(), &selection.report)),
                decisions: selection.decisions,
                checks: selection.checks,
                relations: Vec::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;

    /// Each profile-selection case is refused for the checks its ID names on
    /// both sides, or checked at a bound; a first-over case reports its bound
    /// one past the limit, exactly for a count and at least for the selector
    /// the binding could only report as over the bound (D15:1886-1887).
    #[test]
    fn each_selection_case_is_refused_for_its_check() {
        for selection in selections() {
            let id = selection.id;
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                let checks: Vec<&Value> = findings(&done.outcome)
                    .into_iter()
                    .map(|finding| &finding["key"]["check"])
                    .collect();
                assert_eq!(checks, selection.checks, "{id}/{side}");
                let outcome = if selection.checks.is_empty() {
                    "checked"
                } else {
                    "blocked"
                };
                assert_eq!(done.outcome["outcome"], outcome, "{id}/{side}");
                let (Some((name, limit)), Some(finding)) =
                    (selection.bound, findings(&done.outcome).first().copied())
                else {
                    continue;
                };
                let details = &finding["details"];
                assert_eq!(details["resourceGroup"], "configurationInput", "{id}");
                assert_eq!(details["bound"], name, "{id}");
                assert_eq!(details["limit"], limit.to_string(), "{id}");
                assert_eq!(details["actual"], (limit + 1).to_string(), "{id}");
                let relation = if selection.report["report"] == "over-limit-string" {
                    "at-least"
                } else {
                    "exact"
                };
                assert_eq!(details["actualRelation"], relation, "{id}");
            }
        }
    }
}
