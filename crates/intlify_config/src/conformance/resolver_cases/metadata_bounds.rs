// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases at the edges of the `evidenceMetadata` bounds the
//! resolver applies itself, which only the capability sets. Past either path
//! bound, a value locator leaves its Evidence invalid and the Entry domain
//! exhausted, while a Logical input path is left out as an absent one is.
//! Past a count of the Shared scope, the candidates and subjects of the units
//! that report into the Shared domain, every domain is exhausted; past one
//! only the complete invocation exceeds, only the Entry domain is, and the
//! Shared domain reports as it would within every bound.
//!
//! Each case sets a bound from what the storefront counts with every bound at
//! room: the segments and bytes of the longest value locator its Coverage
//! Decision Evidence needs; each unit's status, one token input each, and
//! each distinct subject, one token record each; one work unit for each
//! source identity, locator, and value locator its Evidence and its entry
//! dependencies carry and one for the selector, none of them redacted; and
//! the subject occurrences, each unit's raw candidates, which only the
//! resolver counts, so the smallest bound at which the Shared scope holds
//! gives them, and one more for each unit of the entry phases, which record
//! one candidate each. A first-over case of the complete invocation sets a
//! bound one below the smaller count of the two entries, and the exact case
//! each bound at the larger.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::Value;

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::evidence_path::ValueLocation;
use crate::resolver::reporting::ReportingDomain;
use crate::snapshot::MarkerReason;

use super::super::resolution::resolved;
use super::reporting_counts::evidence;
use super::{data_bodies, file, identity, Case, Side, Storefront};

/// The capability's namespace of these bounds.
const METADATA: &str = "evidenceMetadata";

/// The check of an exhausted domain's terminal Finding.
const COMPLETE: &str = "reporting.diagnostic-domain.complete";

/// A count in the Shared scope and, entry by entry, in the complete
/// invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Scoped {
    shared: u64,
    invocation: [u64; 2],
}

impl Scoped {
    /// The smaller count of the two entries' invocations.
    fn smallest(self) -> u64 {
        self.invocation[0].min(self.invocation[1])
    }

    /// The larger count of the two entries' invocations.
    fn largest(self) -> u64 {
        self.invocation[0].max(self.invocation[1])
    }
}

/// What the storefront counts against these bounds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Counts {
    segments: u64,
    bytes: u64,
    occurrences: Scoped,
    tokens: Scoped,
    work: Scoped,
}

/// `items` as a count.
fn tally(items: usize) -> u64 {
    u64::try_from(items).expect("an outcome's count fits u64")
}

/// The owner of each status of `domain` in `outcome`.
fn units(outcome: &Value, domain: ReportingDomain) -> impl Iterator<Item = &Value> {
    outcome["resolutionEvidence"][domain.id()]["evaluationStatus"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| &row["owner"])
}

/// The Evidence of `outcome`'s Finding occurrences and Coverage Decision
/// Evidence.
fn needed(outcome: &Value) -> impl Iterator<Item = &Value> {
    evidence(outcome).chain(
        outcome["resolutionEvidence"]["entry"]["coverageDecisionEvidence"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|row| &row["record"]["evidence"]),
    )
}

/// The segments and bytes of the longest value locator `outcome`'s Evidence
/// needs, as the resolver measures an exact pointer.
///
/// # Panics
///
/// Panics when a value locator is no exact pointer.
fn required(outcome: &Value) -> (u64, u64) {
    needed(outcome)
        .filter_map(|evidence| evidence.get("value"))
        .map(|value| {
            let pointer = value["exact-json-pointer"]
                .as_str()
                .expect("the storefront's Evidence locates each value by an exact pointer");
            let size = ValueLocation::ExactJsonPointer(Arc::from(pointer)).size();
            (size.segments, size.bytes)
        })
        .fold((0, 0), |(segments, bytes), (own, other)| {
            (segments.max(own), bytes.max(other))
        })
}

/// The metadata work units of one Evidence: one for its source identity,
/// one for a locator, and one for its value locator or Logical input path;
/// one for a selector or a component path, which no source identity has.
fn work(evidence: &Value) -> u64 {
    if evidence.get("source").is_none() {
        return 1;
    }
    let carried = |member: &str| u64::from(evidence.get(member).is_some());
    1 + carried("locator") + u64::from(carried("value") + carried("path") > 0)
}

/// The metadata work units of `outcome`'s entry dependencies: one for each
/// source identity and each locator they carry, and one for the selector.
fn dependency_work(outcome: &Value) -> u64 {
    outcome["resolutionEvidence"]["entry"]["entryDependencies"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|row| &row["record"])
        .filter(|record| record.get("source").is_some())
        .map(|record| 1 + u64::from(record.get("locator").is_some()))
        .sum::<u64>()
        + 1
}

/// The smallest limit, at least `floor`, at which `holds`, when it holds
/// from some limit no smaller than `floor` on and not below it.
fn smallest(floor: u64, mut holds: impl FnMut(u64) -> bool) -> u64 {
    let (mut low, mut high) = (floor - 1, floor);
    while !holds(high) {
        low = high;
        high = high.checked_mul(2).expect("a limit fits u64");
    }
    while high - low > 1 {
        let middle = low + (high - low) / 2;
        if holds(middle) {
            high = middle;
        } else {
            low = middle;
        }
    }
    high
}

/// What the resolver `constructed` gives for `entry` over `storefront`'s
/// common inputs.
fn run(constructed: &ConstructedResolver, storefront: &Storefront, entry: &Value) -> Value {
    resolved(
        &storefront.common(constructed),
        entry,
        &data_bodies(),
        constructed,
        &identity(constructed),
    )
    .expect("the storefront runs")
    .outcome
}

/// Whether `outcome` holds a terminal state of `domain`.
fn exhausted(outcome: &Value, domain: ReportingDomain) -> bool {
    outcome["resolutionEvidence"]["terminalStates"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|state| state["domain"] == domain.id())
}

/// What the storefront counts on the resolver `constructed`.
fn counts(constructed: &ConstructedResolver) -> Counts {
    let storefront = Storefront::new();
    let outcomes = [storefront.file(), storefront.programmatic()]
        .map(|entry| run(constructed, &storefront, &entry));
    let shared = tally(units(&outcomes[0], ReportingDomain::Shared).count());
    let entry = outcomes
        .each_ref()
        .map(|outcome| tally(units(outcome, ReportingDomain::Entry).count()));
    let subjects = |outcome: &Value, domains: &[ReportingDomain]| {
        let subjects = domains
            .iter()
            .flat_map(|&domain| units(outcome, domain).map(|unit| unit["subject"].to_string()))
            .collect::<BTreeSet<_>>();
        tally(subjects.len())
    };
    let shared_subjects = subjects(&outcomes[0], &[ReportingDomain::Shared]);
    let candidates = smallest(shared, |limit| {
        let limited = Storefront::new().with_bootstrap(METADATA, "maxSubjectOccurrences", limit);
        !exhausted(
            &run(constructed, &limited, &limited.file()),
            ReportingDomain::Shared,
        )
    });
    let (segments, bytes) = outcomes
        .iter()
        .map(required)
        .fold((0, 0), |(a, b), (c, d)| (a.max(c), b.max(d)));
    Counts {
        segments,
        bytes,
        occurrences: Scoped {
            shared: candidates,
            invocation: entry.map(|units| candidates + units),
        },
        tokens: Scoped {
            shared,
            invocation: entry.map(|units| shared + units),
        },
        work: Scoped {
            shared: shared_subjects,
            invocation: outcomes.each_ref().map(|outcome| {
                subjects(outcome, &[ReportingDomain::Entry, ReportingDomain::Shared])
                    + needed(outcome).map(work).sum::<u64>()
                    + dependency_work(outcome)
            }),
        },
    }
}

/// One first-over case: its ID, the bound it sets, and the limit from what
/// the storefront counts.
type Over = (&'static str, &'static str, fn(&Counts) -> u64);

/// The first-over cases of the path bounds and of each count in each scope.
static OVER: [Over; 8] = [
    (
        "015-evidence-invocation-metadata-work-exceeded",
        "maxMetadataWorkUnits",
        |counts| counts.work.smallest() - 1,
    ),
    (
        "015-evidence-invocation-subject-occurrences-exceeded",
        "maxSubjectOccurrences",
        |counts| counts.occurrences.smallest() - 1,
    ),
    (
        "015-evidence-invocation-token-inputs-exceeded",
        "maxTokenInputs",
        |counts| counts.tokens.smallest() - 1,
    ),
    (
        "015-evidence-path-bytes-exceeded",
        "maxLogicalPathCanonicalBytes",
        |counts| counts.bytes - 1,
    ),
    (
        "015-evidence-path-segments-exceeded",
        "maxLogicalPathSegments",
        |counts| counts.segments - 1,
    ),
    (
        "015-evidence-shared-metadata-work-exceeded",
        "maxMetadataWorkUnits",
        |counts| counts.work.shared - 1,
    ),
    (
        "015-evidence-shared-subject-occurrences-exceeded",
        "maxSubjectOccurrences",
        |counts| counts.occurrences.shared - 1,
    ),
    (
        "015-evidence-shared-token-inputs-exceeded",
        "maxTokenInputs",
        |counts| counts.tokens.shared - 1,
    ),
];

/// The bounds the exact case sets, each with its limit.
fn at_counts(counts: &Counts) -> [(&'static str, u64); 5] {
    [
        ("maxLogicalPathSegments", counts.segments),
        ("maxLogicalPathCanonicalBytes", counts.bytes),
        ("maxSubjectOccurrences", counts.occurrences.largest()),
        ("maxTokenInputs", counts.tokens.largest()),
        ("maxMetadataWorkUnits", counts.work.largest()),
    ]
}

/// The paired entries of the storefront whose project default is a number
/// no portable value holds: the file spelling `1e999`, the Snapshot holding
/// the marker in its place.
fn number(storefront: &Storefront) -> (Side, Side) {
    (
        Side::Paired(file(
            &storefront.spelled(r#""defaultRequestedLocale":1e999"#),
        )),
        Side::Paired(storefront.marked(MarkerReason::NonPortableNumber)),
    )
}

/// The segments of the Logical input path of the occurrences' Entry Source
/// Evidence of the storefront whose project default is no portable number,
/// the smaller of the two entries'.
fn entry_path(constructed: &ConstructedResolver) -> u64 {
    let storefront = Storefront::new();
    let (Side::Paired(file), Side::Paired(programmatic)) = number(&storefront) else {
        unreachable!("both entries are paired")
    };
    [file, programmatic]
        .iter()
        .map(|entry| {
            let outcome = run(constructed, &storefront, entry);
            evidence(&outcome)
                .filter_map(|evidence| evidence["path"].as_array())
                .map(|path| tally(path.len()))
                .max()
                .expect("the occurrence's Evidence has its path")
        })
        .min()
        .expect("two entries")
}

/// The cases on the resolver `constructed`.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let counts = counts(constructed);
    let case = |id, storefront: &Storefront, sides: (Side, Side), checks| Case {
        id,
        common: storefront.common(constructed),
        file: sides.0,
        programmatic: sides.1,
        checks,
        relations: Vec::new(),
    };
    let paired = |storefront: &Storefront| {
        (
            Side::Paired(storefront.file()),
            Side::Paired(storefront.programmatic()),
        )
    };
    let mut cases = OVER
        .iter()
        .map(|&(id, name, limit)| {
            let storefront = Storefront::new().with_bootstrap(METADATA, name, limit(&counts));
            case(id, &storefront, paired(&storefront), &[COMPLETE][..])
        })
        .collect::<Vec<_>>();
    let exact = at_counts(&counts)
        .into_iter()
        .fold(Storefront::new(), |storefront, (name, limit)| {
            storefront.with_bootstrap(METADATA, name, limit)
        });
    cases.push(case(
        "015-evidence-metadata-at-counts",
        &exact,
        paired(&exact),
        &[],
    ));
    let dropped = Storefront::new().with_bootstrap(
        METADATA,
        "maxLogicalPathSegments",
        entry_path(constructed) - 1,
    );
    cases.push(case(
        "015-evidence-path-dropped",
        &dropped,
        number(&dropped),
        &["entry.input.json-compatible"],
    ));
    cases
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::super::tests::{findings, run_of};
    use super::super::STOREFRONT;
    use super::*;

    /// Each paired side of the case `id` with its outcome.
    fn sides(id: &str) -> impl Iterator<Item = (&'static str, &'static Value)> {
        let (_, done) = run_of(id);
        done.iter()
            .map(|(side, resolved)| (*side, &resolved.outcome))
    }

    /// The outcome of side `side` of the case `id`.
    fn outcome(id: &str, side: &str) -> &'static Value {
        sides(id)
            .find(|(own, _)| *own == side)
            .unwrap_or_else(|| panic!("{id} pairs {side}"))
            .1
    }

    /// The domain of each terminal state of `outcome` and the bound its
    /// terminal Finding names.
    fn exhausted(outcome: &Value) -> Vec<(String, String)> {
        outcome["resolutionEvidence"]["terminalStates"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|state| {
                let domain = state["domain"].as_str().unwrap().to_owned();
                let bound = findings(outcome)
                    .into_iter()
                    .find(|finding| {
                        finding["key"]["check"] == COMPLETE
                            && finding["details"]["reason"] == domain.as_str()
                    })
                    .map(|finding| finding["details"]["bound"].as_str().unwrap().to_owned())
                    .unwrap();
                (domain, bound)
            })
            .collect()
    }

    /// The search finds the smallest limit that holds, from a floor at or
    /// below it.
    #[test]
    fn the_search_finds_the_smallest_limit_that_holds() {
        for (floor, count) in [(1, 1), (1, 5), (465, 465), (465, 496), (2, 1000)] {
            let mut probes = 0;
            let found = smallest(floor, |limit| {
                probes += 1;
                limit >= count
            });
            assert_eq!(found, count, "{floor} {count}");
            assert!(probes <= 25, "{floor} {count}");
        }
    }

    /// An Evidence's work counts its source identity, its locator, and its
    /// value locator or Logical input path; one with no source identity
    /// counts one; the entry dependencies count each source identity and
    /// locator and the selector.
    #[test]
    fn work_counts_each_part_carried() {
        assert_eq!(work(&json!({ "kind": "selector" })), 1);
        assert_eq!(work(&json!({ "source": {} })), 1);
        assert_eq!(work(&json!({ "source": {}, "locator": {} })), 2);
        assert_eq!(work(&json!({ "source": {}, "value": {} })), 2);
        assert_eq!(work(&json!({ "source": {}, "path": [] })), 2);
        assert_eq!(
            work(&json!({ "source": {}, "locator": {}, "value": {} })),
            3
        );
        let dependencies = |records: Value| {
            let rows = records
                .as_array()
                .unwrap()
                .iter()
                .map(|record| json!({ "owner": {}, "record": record }))
                .collect::<Vec<_>>();
            dependency_work(
                &json!({ "resolutionEvidence": { "entry": { "entryDependencies": rows } } }),
            )
        };
        assert_eq!(
            dependencies(json!([
                { "slot": "entry-source", "source": {}, "locator": {} },
                { "slot": "profile-selector", "selector": {} },
                { "slot": "call-site", "source": {} },
            ])),
            4
        );
        assert_eq!(dependencies(json!([])), 1);
    }

    /// The longest required path takes the most segments and the most bytes
    /// of the value locators, which may be two.
    #[test]
    fn the_longest_required_path_takes_each_measure_s_largest() {
        let measured = |pointer: &str| ValueLocation::ExactJsonPointer(Arc::from(pointer)).size();
        let (deep, long) = ("/a/b/c/d", "/abcdefghijklmnopqrstuvwxyz");
        let outcome = json!({ "resolutionEvidence": { "entry": {
            "occurrences": [{ "owner": {}, "record": {
                "primary": { "value": { "exact-json-pointer": deep } },
                "related": [{ "path": [] }],
            } }],
            "coverageDecisionEvidence": [{ "owner": {}, "record": {
                "evidence": { "value": { "exact-json-pointer": long } },
            } }],
        } } });
        assert_eq!(
            required(&outcome),
            (measured(deep).segments, measured(long).bytes)
        );
        assert!(measured(deep).bytes < measured(long).bytes);
        assert_eq!(required(&json!({})), (0, 0));
    }

    /// The scopes' smaller and larger counts.
    #[test]
    fn a_scoped_count_gives_its_entries_smaller_and_larger() {
        let scoped = Scoped {
            shared: 3,
            invocation: [7, 5],
        };
        assert_eq!((scoped.smallest(), scoped.largest()), (5, 7));
    }

    /// The storefront's Evidence and entry dependencies carry nothing
    /// redacted, so its token inputs are its units and its work counts no
    /// redacted token.
    #[test]
    fn the_storefront_carries_nothing_redacted() {
        for (side, outcome) in sides(STOREFRONT) {
            let entry = &outcome["resolutionEvidence"]["entry"];
            for name in [
                "coverageDecisionEvidence",
                "evidenceIndex",
                "entryDependencies",
            ] {
                assert!(
                    !entry[name].to_string().contains("redacted"),
                    "{side} {name}"
                );
            }
        }
    }

    /// Past a count of the Shared scope every domain is exhausted; past a
    /// path bound or a count only the complete invocation exceeds, the Entry
    /// domain alone, beside the storefront's Shared projection; at every
    /// count the storefront is checked.
    #[test]
    fn each_case_sits_at_its_bounds_edge() {
        for &(id, name, _) in &OVER {
            let bound = format!("bootstrapOnly.{METADATA}.{name}");
            let both = id.starts_with("015-evidence-shared-");
            for (side, own) in sides(id) {
                let mut expected = vec![("entry".to_owned(), bound.clone())];
                if both {
                    expected.push(("shared".to_owned(), bound.clone()));
                } else {
                    assert_eq!(
                        own["resolutionEvidence"]["shared"],
                        outcome(STOREFRONT, side)["resolutionEvidence"]["shared"],
                        "{id} {side}"
                    );
                }
                assert_eq!(exhausted(own), expected, "{id} {side}");
            }
        }
        for (side, own) in sides("015-evidence-metadata-at-counts") {
            assert_eq!(own["outcome"], "checked", "{side}");
            assert!(exhausted(own).is_empty(), "{side}");
        }
    }

    /// A Logical input path past the segments bound is left out of its
    /// Entry Source Evidence, which otherwise holds what it held.
    #[test]
    fn a_path_past_the_bound_is_left_out() {
        for side in ["file", "programmatic"] {
            let own = outcome("015-evidence-path-dropped", side);
            let base = outcome("015-entry-number-not-portable", side);
            assert!(exhausted(own).is_empty(), "{side}");
            assert_eq!(findings(own), findings(base), "{side}");
            let primary = |outcome: &'static Value| {
                outcome["resolutionEvidence"]["entry"]["occurrences"][0]["record"]["primary"]
                    .clone()
            };
            let mut kept = primary(base);
            assert!(kept["path"].is_array(), "{side}");
            kept.as_object_mut().unwrap().remove("path");
            assert_eq!(primary(own), kept, "{side}");
        }
    }

    /// Each first-over case is the first past its bound: at one more, the
    /// domain it exhausts holds in the entry that counts the least; the
    /// exact case sets each bound a first-over case exceeds, each the first
    /// that holds: at one less, some entry exhausts the Entry domain; and
    /// the path-dropped case sets the segments one below the path's, which
    /// is kept at one more.
    #[test]
    fn each_case_is_one_past_or_at_what_holds() {
        use crate::construction::resolver::committed;
        let constructed = committed();
        let counts = counts(constructed);
        let runs = |storefront: &Storefront| {
            [storefront.file(), storefront.programmatic()]
                .map(|entry| run(constructed, storefront, &entry))
        };
        for &(id, name, limit) in &OVER {
            let domain = if id.starts_with("015-evidence-shared-") {
                ReportingDomain::Shared
            } else {
                ReportingDomain::Entry
            };
            let storefront = Storefront::new().with_bootstrap(METADATA, name, limit(&counts) + 1);
            assert!(
                runs(&storefront)
                    .iter()
                    .any(|outcome| !super::exhausted(outcome, domain)),
                "{id}"
            );
        }
        let exact = at_counts(&counts);
        assert_eq!(
            exact.iter().map(|&(name, _)| name).collect::<BTreeSet<_>>(),
            OVER.iter()
                .map(|&(_, name, _)| name)
                .collect::<BTreeSet<_>>()
        );
        for (name, limit) in exact {
            let storefront = Storefront::new().with_bootstrap(METADATA, name, limit - 1);
            assert!(
                runs(&storefront)
                    .iter()
                    .any(|outcome| super::exhausted(outcome, ReportingDomain::Entry)),
                "{name}"
            );
        }
        let segments = entry_path(constructed);
        let (dropped, _) = run_of("015-evidence-path-dropped");
        assert_eq!(
            dropped.common[crate::resolver::origin::SafeOriginKind::ImplementationCapability.id()]
                ["input"]["json"]["bootstrapOnly"][METADATA]["maxLogicalPathSegments"],
            (segments - 1).to_string()
        );
        let kept = Storefront::new().with_bootstrap(METADATA, "maxLogicalPathSegments", segments);
        let (Side::Paired(file), Side::Paired(programmatic)) = number(&kept) else {
            unreachable!("both entries are paired")
        };
        assert!([file, programmatic].iter().any(|entry| {
            let outcome = run(constructed, &kept, entry);
            let mut carried = evidence(&outcome);
            carried.any(|evidence| evidence["path"].is_array())
        }));
    }
}
