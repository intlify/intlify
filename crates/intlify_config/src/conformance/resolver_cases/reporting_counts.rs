// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What an expected outcome's projection counts against the bounds of its
//! diagnostic domains, read from the outcome alone, which the cases at those
//! bounds' edges set each bound from.
//!
//! A domain plans its slices in canonical unit order, each unit's records
//! in the order of their record kinds. A slice's candidate stage counts each
//! Finding occurrence candidate, in the Entry domain each related Evidence
//! and `C` of each primary and related Evidence, and each causal Finding Key
//! of a not-evaluated status; its record stage counts each record and `C`
//! of its accounting view. Every unit the evaluation recorded has a status,
//! so the statuses, the Entry domain's before the Shared domain's, list the
//! units in canonical order. An outcome whose every bound has room holds
//! every slice, so what it lists is what each bound counts.

use std::iter::once;

use intlify_shared_json::encoding::encoded_length;
use serde_json::{json, Map, Value};

use crate::construction::registry::check::RecordKind;
use crate::resolver::evaluation::Phase;
use crate::resolver::limits::Group;
use crate::resolver::reporting::ReportingDomain;

use super::super::resolution::{ENTRY, SHARED};

/// The arrays of `domain`'s projection, each with the record kind it lists,
/// in the order of their kinds within a slice.
const fn arrays(domain: ReportingDomain) -> &'static [(&'static str, RecordKind)] {
    match domain {
        ReportingDomain::Entry => &ENTRY,
        ReportingDomain::Shared => &SHARED,
    }
}

/// The domain whose bounds `group` holds.
///
/// # Panics
///
/// Panics when `group` holds no diagnostic domain's bounds.
fn domain(group: Group) -> ReportingDomain {
    match group {
        Group::DiagnosticsEntry => ReportingDomain::Entry,
        Group::DiagnosticsShared => ReportingDomain::Shared,
        _ => panic!("{} holds no diagnostic domain's bounds", group.path()),
    }
}

/// `items` as a count.
fn tally(items: usize) -> u64 {
    u64::try_from(items).expect("an outcome's count fits u64")
}

/// The length of `C` of `view`.
fn bytes(view: &Value) -> u64 {
    encoded_length(view).expect("a record view encodes")
}

/// The ordinary rows of the array `name` of `domain`'s projection in
/// `outcome`: the reserved rows, which have no owner, left out.
fn array<'o>(
    outcome: &'o Value,
    domain: ReportingDomain,
    name: &str,
) -> impl Iterator<Item = &'o Value> {
    outcome["resolutionEvidence"][domain.id()][name]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|row| !row["owner"].is_null())
}

/// Each ordinary row of `domain`'s projection in `outcome`, with the record
/// kind of its array, array by array.
fn rows(outcome: &Value, domain: ReportingDomain) -> Vec<(RecordKind, &Value)> {
    arrays(domain)
        .iter()
        .flat_map(|&(name, kind)| array(outcome, domain, name).map(move |row| (kind, row)))
        .collect()
}

/// `C` of the accounting view of `row`, a record of `kind`: its owner and
/// its view under the kind's ID.
fn accounting(kind: RecordKind, row: &Value) -> u64 {
    let mut record = Map::new();
    record.insert(kind.id().to_owned(), row["record"].clone());
    bytes(&json!({ "owner": row["owner"], "record": record }))
}

/// Whether the unit that owns `row` reports its Findings and status into
/// `domain`.
fn reports_into(row: &Value, domain: ReportingDomain) -> bool {
    Phase::ALL
        .into_iter()
        .find(|phase| row["owner"]["phase"] == phase.id())
        .is_some_and(|phase| ReportingDomain::of(phase) == domain)
}

/// The Finding occurrence candidates `domain` counts: the Entry domain every
/// occurrence, the Shared domain those of the units that report into it.
fn occurrences(outcome: &Value, domain: ReportingDomain) -> impl Iterator<Item = &Value> {
    array(outcome, ReportingDomain::Entry, "occurrences")
        .filter(move |row| domain == ReportingDomain::Entry || reports_into(row, domain))
}

/// The related Evidence of each occurrence, as counts.
fn related(outcome: &Value) -> impl Iterator<Item = u64> + '_ {
    occurrences(outcome, ReportingDomain::Entry)
        .map(|row| tally(row["record"]["related"].as_array().map_or(0, Vec::len)))
}

/// Each primary and related Evidence of each occurrence.
pub(super) fn evidence(outcome: &Value) -> impl Iterator<Item = &Value> {
    occurrences(outcome, ReportingDomain::Entry).flat_map(|row| {
        once(&row["record"]["primary"])
            .chain(row["record"]["related"].as_array().into_iter().flatten())
    })
}

/// The causal Finding Keys of each status of `domain`, as counts.
fn causes(outcome: &Value, domain: ReportingDomain) -> impl Iterator<Item = u64> + '_ {
    array(outcome, domain, "evaluationStatus")
        .map(|row| tally(row["record"]["causes"].as_array().map_or(0, Vec::len)))
}

/// What `outcome`'s projection counts against the bound `name` of `group`,
/// one of the two diagnostic domains, when every bound has room.
///
/// # Panics
///
/// Panics when `name` is no bound of `group`.
pub(super) fn count(outcome: &Value, group: Group, name: &str) -> u64 {
    use ReportingDomain::Entry;
    let domain = domain(group);
    match (domain, name) {
        (_, "maxFindingOccurrences") => tally(occurrences(outcome, domain).count()),
        (_, "maxFindings") => tally(array(outcome, domain, "findings").count()),
        (Entry, "maxRelatedEvidencePerOccurrenceGroup") => related(outcome).max().unwrap_or(0),
        (Entry, "maxRelatedEvidenceOccurrences") => related(outcome).sum(),
        (Entry, "maxSingleEvidenceBytes") => evidence(outcome).map(bytes).max().unwrap_or(0),
        (Entry, "maxTotalEvidenceBytes") => evidence(outcome).map(bytes).sum(),
        (_, "maxEvaluationStatusEntries") => {
            tally(array(outcome, domain, "evaluationStatus").count())
        }
        (_, "maxSuppressionCausesPerStatus") => causes(outcome, domain).max().unwrap_or(0),
        (_, "maxSuppressionCauseOccurrences") => causes(outcome, domain).sum(),
        (_, "maxRecords") => tally(rows(outcome, domain).len()),
        (_, "maxTotalCanonicalBytes") => rows(outcome, domain)
            .into_iter()
            .map(|(kind, row)| accounting(kind, row))
            .sum(),
        _ => panic!("{name} is no bound of {}", group.path()),
    }
}

/// Where a domain's records sit around its first record of one kind: how
/// many come before the slice of the unit that owns it, how many before the
/// record itself, and how many through that slice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Edge {
    pub(super) slice: u64,
    pub(super) record: u64,
    pub(super) through: u64,
}

impl Edge {
    /// Whether `limit` records hold every slice before the record's and
    /// refuse that slice.
    pub(super) const fn refuses_at(self, limit: u64) -> bool {
        self.slice <= limit && limit < self.through
    }
}

/// The owner of each status of `outcome`, the Entry domain's before the
/// Shared domain's: every unit the evaluation recorded, in canonical order.
fn units(outcome: &Value) -> Vec<&Value> {
    [ReportingDomain::Entry, ReportingDomain::Shared]
        .into_iter()
        .flat_map(|domain| array(outcome, domain, "evaluationStatus").map(|row| &row["owner"]))
        .collect()
}

/// Where the owner of `row` sits among `units`.
///
/// # Panics
///
/// Panics when the owner has no status.
fn position(units: &[&Value], row: &Value) -> usize {
    units
        .iter()
        .position(|unit| **unit == row["owner"])
        .expect("every owner has a status")
}

/// How many of `domain`'s records in `outcome` the units before the first
/// unit of the check `check` own.
///
/// # Panics
///
/// Panics when no unit of `check` has a status.
pub(super) fn prefix(outcome: &Value, domain: ReportingDomain, check: &str) -> u64 {
    let units = units(outcome);
    let at = units
        .iter()
        .position(|unit| unit["check"] == check)
        .unwrap_or_else(|| panic!("no unit of {check} has a status"));
    tally(
        rows(outcome, domain)
            .iter()
            .filter(|(_, row)| position(&units, row) < at)
            .count(),
    )
}

/// The first record of `kind` in `domain`'s projection in `outcome`.
///
/// # Panics
///
/// Panics when `domain` holds no record of `kind`.
fn first(outcome: &Value, domain: ReportingDomain, kind: RecordKind) -> &Value {
    rows(outcome, domain)
        .into_iter()
        .find_map(|(own, row)| (own == kind).then_some(row))
        .unwrap_or_else(|| panic!("{} holds no {}", domain.id(), kind.id()))
}

/// The unit that owns the first record of `kind` in `domain`'s projection in
/// `outcome`.
///
/// # Panics
///
/// Panics when `domain` holds no record of `kind`.
#[cfg(test)]
pub(super) fn owner(outcome: &Value, domain: ReportingDomain, kind: RecordKind) -> &Value {
    &first(outcome, domain, kind)["owner"]
}

/// Where `domain`'s records in `outcome` sit around its first record of
/// `kind`.
///
/// # Panics
///
/// Panics when `domain` holds no record of `kind`, or a record whose owner
/// has no status.
pub(super) fn edge(outcome: &Value, domain: ReportingDomain, kind: RecordKind) -> Edge {
    let units = units(outcome);
    let position = |row: &Value| position(&units, row);
    let rank = |own: RecordKind| arrays(domain).iter().position(|&(_, other)| other == own);
    let rows = rows(outcome, domain);
    let owner = position(first(outcome, domain, kind));
    let counted = |keep: &dyn Fn(RecordKind, usize) -> bool| {
        tally(
            rows.iter()
                .filter(|&&(own, row)| keep(own, position(row)))
                .count(),
        )
    };
    Edge {
        slice: counted(&|_, at| at < owner),
        record: counted(&|own, at| at < owner || (at == owner && rank(own) < rank(kind))),
        through: counted(&|_, at| at <= owner),
    }
}

/// The `maxRecords` limit that, in each entry whose records sit at
/// `edges`, holds every slice before the record and refuses its slice: the
/// largest count before the record in one entry that does so in every
/// entry, or, when none does, the largest count before the record, which
/// refuses that slice in its own entry.
pub(super) fn records_before(edges: &[Edge]) -> u64 {
    let counts = edges.iter().map(|edge| edge.record);
    counts
        .clone()
        .filter(|&limit| edges.iter().all(|edge| edge.refuses_at(limit)))
        .max()
        .or_else(|| counts.max())
        .expect("a case has an entry")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit's owner view.
    fn unit(phase: &str, check: &str) -> Value {
        json!({ "phase": phase, "subjectKind": "k", "subject": { "token": check }, "check": check })
    }

    /// A row of `owner` holding `record`.
    fn row(owner: &Value, record: &Value) -> Value {
        json!({ "owner": owner, "record": record })
    }

    /// An outcome of two Entry units, `slot` and `input`, and two Shared
    /// units, `table` and `group`: the input's Finding has an occurrence
    /// relating two Evidence and the group's one relating none, the input
    /// waits on one cause and the group on two, the table owns a decision
    /// Evidence and an index record, and the Shared domain's terminal
    /// Finding has no owner.
    fn outcome() -> Value {
        let slot = unit("resolver-bootstrap-admission", "slot");
        let input = unit("entry-admission", "input");
        let table = unit("locale-policy-resolution", "table");
        let group = unit("group-resolution", "group");
        let evidence = json!({ "kind": "configuration-value", "value": "x" });
        let status = |owner: &Value, causes: usize| {
            let mut record = json!({ "unit": owner, "state": "evaluated" });
            if causes > 0 {
                record["state"] = json!("not-evaluated");
                record["causes"] = Value::Array(vec![json!("cause"); causes]);
            }
            row(owner, &record)
        };
        json!({
            "resolutionEvidence": {
                "entry": {
                    "findings": [row(&input, &json!({ "key": "entry" }))],
                    "evaluationStatus": [status(&slot, 0), status(&input, 1)],
                    "occurrences": [
                        row(&input, &json!({ "primary": evidence, "related": [evidence, evidence] })),
                        row(&group, &json!({ "primary": evidence })),
                    ],
                    "coverageDecisionEvidence": [row(&table, &json!({ "evidence": evidence }))],
                    "evidenceIndex": [row(&table, &evidence)],
                    "entryDependencies": [row(&input, &json!({ "slot": "entry-source" }))],
                    "sharedUnavailabilityCauses": [],
                },
                "shared": {
                    "findings": [
                        row(&group, &json!({ "key": "shared" })),
                        row(&Value::Null, &json!({ "key": "terminal" })),
                    ],
                    "evaluationStatus": [status(&table, 0), status(&group, 2)],
                    "coverageDecisionBases": [row(&table, &json!({ "cell": "c" }))],
                    "semanticDependencies": [],
                    "materializedDependencies": [],
                },
            }
        })
    }

    /// Each bound of each domain counts what the outcome lists, the reserved
    /// rows left out: the Shared domain the occurrences of its own units.
    #[test]
    fn each_bound_counts_what_the_outcome_lists() {
        let outcome = outcome();
        let entry = |name| count(&outcome, Group::DiagnosticsEntry, name);
        let shared = |name| count(&outcome, Group::DiagnosticsShared, name);
        let evidence = bytes(&json!({ "kind": "configuration-value", "value": "x" }));
        assert_eq!(entry("maxFindingOccurrences"), 2);
        assert_eq!(shared("maxFindingOccurrences"), 1);
        assert_eq!(entry("maxFindings"), 1);
        assert_eq!(shared("maxFindings"), 1);
        assert_eq!(entry("maxRelatedEvidencePerOccurrenceGroup"), 2);
        assert_eq!(entry("maxRelatedEvidenceOccurrences"), 2);
        assert_eq!(entry("maxSingleEvidenceBytes"), evidence);
        assert_eq!(entry("maxTotalEvidenceBytes"), 4 * evidence);
        assert_eq!(entry("maxEvaluationStatusEntries"), 2);
        assert_eq!(shared("maxEvaluationStatusEntries"), 2);
        assert_eq!(entry("maxSuppressionCausesPerStatus"), 1);
        assert_eq!(shared("maxSuppressionCausesPerStatus"), 2);
        assert_eq!(entry("maxSuppressionCauseOccurrences"), 1);
        assert_eq!(shared("maxSuppressionCauseOccurrences"), 2);
        assert_eq!(entry("maxRecords"), 8);
        assert_eq!(shared("maxRecords"), 4);
        let rows = rows(&outcome, ReportingDomain::Shared);
        let total: u64 = rows.iter().map(|&(kind, row)| accounting(kind, row)).sum();
        assert_eq!(shared("maxTotalCanonicalBytes"), total);
        assert!(total > 0);
    }

    /// The accounting view holds the owner and the view under its kind's ID.
    #[test]
    fn an_accounting_view_names_its_kind() {
        let owner = unit("group-resolution", "group");
        let record = json!({ "key": "shared" });
        assert_eq!(
            accounting(RecordKind::SharedFinding, &row(&owner, &record)),
            bytes(&json!({ "owner": owner, "record": { "shared-finding": record } }))
        );
    }

    /// A bound of no diagnostic domain, or one the domain does not hold, is
    /// refused.
    #[test]
    #[should_panic(expected = "holds no diagnostic domain's bounds")]
    fn a_group_of_no_domain_is_refused() {
        count(&outcome(), Group::LocaleResolution, "maxRecords");
    }

    #[test]
    #[should_panic(expected = "maxSingleEvidenceBytes is no bound of diagnostics.shared")]
    fn an_entry_bound_of_the_shared_domain_is_refused() {
        count(
            &outcome(),
            Group::DiagnosticsShared,
            "maxSingleEvidenceBytes",
        );
    }

    /// The records before a kind's first record count every earlier slice
    /// and the earlier kinds of its own; a slice's records come in their
    /// kinds' order.
    #[test]
    fn an_edge_counts_the_slices_before_and_the_kinds_before() {
        let outcome = outcome();
        // Entry: slot 1, input 4 (Finding, status, occurrence, dependency),
        // table 2, group 1.
        assert_eq!(
            edge(
                &outcome,
                ReportingDomain::Entry,
                RecordKind::EntryDependency
            ),
            Edge {
                slice: 1,
                record: 4,
                through: 5
            }
        );
        assert_eq!(
            edge(&outcome, ReportingDomain::Entry, RecordKind::EvidenceIndex),
            Edge {
                slice: 5,
                record: 6,
                through: 7
            }
        );
        assert_eq!(
            owner(&outcome, ReportingDomain::Entry, RecordKind::EvidenceIndex)["check"],
            "table"
        );
        // Shared: table 2 (status, Basis), group 2 (Finding, status).
        assert_eq!(
            edge(
                &outcome,
                ReportingDomain::Shared,
                RecordKind::CoverageDecisionBasis
            ),
            Edge {
                slice: 0,
                record: 1,
                through: 2
            }
        );
    }

    /// The records before a unit count those of every earlier unit.
    #[test]
    fn a_prefix_counts_the_records_of_the_units_before() {
        let outcome = outcome();
        assert_eq!(prefix(&outcome, ReportingDomain::Entry, "input"), 1);
        assert_eq!(prefix(&outcome, ReportingDomain::Entry, "table"), 5);
        assert_eq!(prefix(&outcome, ReportingDomain::Shared, "group"), 2);
        assert_eq!(prefix(&outcome, ReportingDomain::Shared, "slot"), 0);
    }

    #[test]
    #[should_panic(expected = "no unit of other has a status")]
    fn a_prefix_needs_its_unit() {
        prefix(&outcome(), ReportingDomain::Entry, "other");
    }

    #[test]
    #[should_panic(expected = "shared holds no semantic-dependency")]
    fn an_edge_needs_a_record_of_its_kind() {
        edge(
            &outcome(),
            ReportingDomain::Shared,
            RecordKind::SemanticDependency,
        );
    }

    /// The limit is the largest count before the record that refuses the
    /// record's slice in every entry, and otherwise the largest count.
    #[test]
    fn the_records_limit_refuses_the_slice_in_every_entry_it_can() {
        let edge = |slice, record, through| Edge {
            slice,
            record,
            through,
        };
        assert_eq!(records_before(&[edge(15, 15, 25), edge(20, 20, 30)]), 20);
        assert_eq!(records_before(&[edge(15, 21, 25), edge(20, 26, 30)]), 21);
        assert_eq!(records_before(&[edge(15, 15, 18), edge(20, 20, 23)]), 20);
        assert_eq!(records_before(&[edge(4, 6, 9)]), 6);
        assert!(edge(4, 6, 9).refuses_at(4));
        assert!(edge(4, 6, 9).refuses_at(8));
        assert!(!edge(4, 6, 9).refuses_at(3));
        assert!(!edge(4, 6, 9).refuses_at(9));
    }

    /// Each bound takes what its name says: the largest group, Evidence, or
    /// status for a per-group, single, or per-status bound, and the sum for
    /// a bound of occurrences or totals; an outcome with none of them counts
    /// none.
    #[test]
    fn each_bound_takes_the_largest_or_the_sum_as_its_name_says() {
        let (input, other) = (
            unit("entry-admission", "input"),
            unit("entry-admission", "other"),
        );
        let short = json!({ "kind": "configuration-value", "value": "x" });
        let long = json!({ "kind": "configuration-value", "value": "xyz" });
        let waiting = |owner: &Value, causes: usize| {
            row(
                owner,
                &json!({ "unit": owner, "state": "not-evaluated", "causes": vec![json!("cause"); causes] }),
            )
        };
        let outcome = json!({ "resolutionEvidence": { "entry": {
            "evaluationStatus": [waiting(&input, 2), waiting(&other, 1)],
            "occurrences": [
                row(&input, &json!({ "primary": short, "related": [short, short] })),
                row(&other, &json!({ "primary": long, "related": [short] })),
            ],
        } } });
        let entry = |name| count(&outcome, Group::DiagnosticsEntry, name);
        assert_eq!(entry("maxRelatedEvidencePerOccurrenceGroup"), 2);
        assert_eq!(entry("maxRelatedEvidenceOccurrences"), 3);
        assert_eq!(entry("maxSingleEvidenceBytes"), bytes(&long));
        assert_eq!(
            entry("maxTotalEvidenceBytes"),
            4 * bytes(&short) + bytes(&long)
        );
        assert_eq!(entry("maxSuppressionCausesPerStatus"), 2);
        assert_eq!(entry("maxSuppressionCauseOccurrences"), 3);
        for name in [
            "maxRelatedEvidencePerOccurrenceGroup",
            "maxSingleEvidenceBytes",
            "maxSuppressionCausesPerStatus",
        ] {
            assert_eq!(
                count(&json!({}), Group::DiagnosticsEntry, name),
                0,
                "{name}"
            );
        }
    }

    /// Where two counts before the record refuse its slice in every entry,
    /// the limit is the larger.
    #[test]
    fn the_records_limit_is_the_largest_that_refuses_everywhere() {
        let edge = |slice, record, through| Edge {
            slice,
            record,
            through,
        };
        assert_eq!(records_before(&[edge(10, 12, 20), edge(10, 14, 20)]), 14);
    }
}
