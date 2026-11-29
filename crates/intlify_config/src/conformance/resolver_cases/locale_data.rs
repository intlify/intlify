// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the canonicalization data's `bootstrapOnly`
//! `localeData` bounds, under which Phase 5 reads the data (D15:1821-1829):
//! for each, the capability alone sets the bound one below what the
//! storefront's data counts and at it (D15:3406, Decision 015-145). The
//! reader counts the manifest's payload entries, the marker payloads'
//! compact bytes, and the conformance payload's validity groups, codes,
//! extension keys, types, corrections, and the work over them, each exactly;
//! a payload's declared length is checked on its own, so past the bound it
//! reports the first-over witness (Decision 015-157). The generator reads
//! each exact count from the Finding a limit of one reports, and a payload's
//! declared length from its file. Each case changes only the capability, a
//! common input, so each is paired.

use crate::construction::resolver::ConstructedResolver;

use super::super::resolution::resolved;
use super::{data_bodies, identity, Case, Side, Storefront, PAYLOADS};

/// How a bound's count is found.
#[derive(Clone, Copy)]
enum Count {
    /// Exactly, from the Finding its check reports past a limit of one.
    Probed,
    /// As the longest payload's declared length, its file's.
    LongestPayload,
}

/// One bound's cases: the bound, its first-over and exact-bound cases' IDs,
/// the check the first-over case is refused for, and how its count is found.
type Bounded = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
    Count,
);

/// The `localeData` bounds, in the order of their checks.
static BOUNDED: [Bounded; 9] = [
    (
        "maxPayloads",
        "015-locale-data-payloads-exceeded",
        "015-locale-data-payloads-at-bound",
        &["specification.locale-data.within-payloads"],
        Count::Probed,
    ),
    (
        "maxPayloadBytes",
        "015-locale-data-payload-bytes-exceeded",
        "015-locale-data-payload-bytes-at-bound",
        &["specification.locale-data.within-payload-bytes"],
        Count::LongestPayload,
    ),
    (
        "maxMarkerBytes",
        "015-locale-data-marker-bytes-exceeded",
        "015-locale-data-marker-bytes-at-bound",
        &["specification.locale-data.within-marker-bytes"],
        Count::Probed,
    ),
    (
        "maxValidityGroups",
        "015-locale-data-validity-groups-exceeded",
        "015-locale-data-validity-groups-at-bound",
        &["specification.locale-data.within-validity-groups"],
        Count::Probed,
    ),
    (
        "maxCodes",
        "015-locale-data-codes-exceeded",
        "015-locale-data-codes-at-bound",
        &["specification.locale-data.within-codes"],
        Count::Probed,
    ),
    (
        "maxExtensionKeys",
        "015-locale-data-extension-keys-exceeded",
        "015-locale-data-extension-keys-at-bound",
        &["specification.locale-data.within-extension-keys"],
        Count::Probed,
    ),
    (
        "maxTypes",
        "015-locale-data-types-exceeded",
        "015-locale-data-types-at-bound",
        &["specification.locale-data.within-types"],
        Count::Probed,
    ),
    (
        "maxCorrections",
        "015-locale-data-corrections-exceeded",
        "015-locale-data-corrections-at-bound",
        &["specification.locale-data.within-corrections"],
        Count::Probed,
    ),
    (
        "maxValidationWorkUnits",
        "015-locale-data-validation-work-exceeded",
        "015-locale-data-validation-work-at-bound",
        &["specification.locale-data.within-validation-work"],
        Count::Probed,
    ),
];

/// The storefront whose capability sets the `localeData` bound `name` to
/// `value`.
fn bounded(name: &str, value: u64) -> Storefront {
    Storefront::new().with_bootstrap("localeData", name, value)
}

/// What the storefront's data counts under the bound `name`, checked by
/// `check`.
fn count(constructed: &ConstructedResolver, name: &str, check: &str, how: Count) -> u64 {
    match how {
        Count::LongestPayload => PAYLOADS
            .iter()
            .map(|(_, bytes)| u64::try_from(bytes.len()).expect("a payload's length fits u64"))
            .max()
            .expect("the data has payloads"),
        Count::Probed => {
            let probe = bounded(name, 1);
            let outcome = resolved(
                &probe.common(constructed),
                &probe.file(),
                &data_bodies(),
                constructed,
                &identity(constructed),
            )
            .expect("the probe runs")
            .outcome;
            outcome["resolutionEvidence"]["shared"]["findings"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|row| &row["record"])
                .find(|record| record["key"]["check"] == check)
                .and_then(|record| record["details"]["actual"].as_str())
                .and_then(|actual| actual.parse().ok())
                .expect("the probe reports the bound's count")
        }
    }
}

/// A paired case of `storefront`.
fn paired(
    constructed: &ConstructedResolver,
    id: &'static str,
    storefront: &Storefront,
    decisions: &'static [&'static str],
    checks: &'static [&'static str],
) -> Case {
    Case {
        id,
        common: storefront.common(constructed),
        file: Side::Paired(storefront.file()),
        programmatic: Side::Paired(storefront.programmatic()),
        decisions,
        checks,
        relations: Vec::new(),
    }
}

/// The `localeData` cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for &(name, exceeded, at_bound, checks, how) in &BOUNDED {
        let count = count(constructed, name, checks[0], how);
        let decisions: &[&str] = match how {
            Count::LongestPayload => &["015-145", "015-157"],
            Count::Probed => &["015-145"],
        };
        let over = bounded(name, count - 1);
        cases.push(paired(constructed, exceeded, &over, decisions, checks));
        let at = bounded(name, count);
        cases.push(paired(constructed, at_bound, &at, decisions, &[]));
    }
    cases
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// Each `localeData` first-over case is refused for its bound one past
    /// the limit, counted exactly but for a payload's declared length, which
    /// reports the first-over witness; each exact-bound case is checked
    /// (D15:1821-1829, 3406, Decision 015-157).
    #[test]
    fn each_locale_data_case_reports_its_bound_one_past_the_limit() {
        for &(name, exceeded, at_bound, checks, how) in &BOUNDED {
            let count = count(committed(), name, checks[0], how);
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 2, "{exceeded}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let reported = findings(&done.outcome);
                let named: Vec<&Value> = reported
                    .iter()
                    .map(|finding| &finding["key"]["check"])
                    .collect();
                assert_eq!(named, checks, "{exceeded}/{side}");
                let finding = reported[0];
                assert_eq!(
                    finding["key"]["code"], "project-profile-bootstrap-limit-exceeded",
                    "{exceeded}"
                );
                let details = &finding["details"];
                let path = format!("bootstrapOnly.localeData.{name}");
                assert_eq!(details["bound"], path.as_str(), "{exceeded}");
                assert_eq!(details["limit"], (count - 1).to_string(), "{exceeded}");
                assert_eq!(details["actual"], count.to_string(), "{exceeded}");
                let relation = match how {
                    Count::LongestPayload => "at-least",
                    Count::Probed => "exact",
                };
                assert_eq!(details["actualRelation"], relation, "{exceeded}");
            }
            let (_, done) = run_of(at_bound);
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
            }
        }
    }
}
