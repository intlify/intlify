// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases at the edges of the diagnostic domains' bounds. Each
//! case sets its bounds from what its input counts with every bound at room
//! ([`count`], [`edge`]): the storefront, checked; its project default
//! outside its requested locales, whose two Shared Findings follow
//! materialization; no project default and the server requesting a locale
//! outside the project's, whose statuses wait on both Findings; an
//! unreferenced Glossary Set submitted three times, one Finding Key of
//! three candidates; the storefront's file with its project default three
//! times and a locale a lone surrogate, whose two Entry Findings leave no
//! value, so no policy is admitted and the capability alone governs every
//! slice; and its file unclosed. The selected policy and the capability set
//! each bound alike, but in the two cases that recount at the policy's
//! admission, where the capability keeps room.
//!
//! A first-over case sets a bound one below the count, below the smaller
//! count where the two entries differ, so both exceed it; an exact case sets
//! each bound its input counts at least once to the larger count, so both
//! hold it. A record case sets `maxRecords` to the records before the first
//! record of a kind, in the entry where every entry's slices before it fit
//! and the slice holding it is refused whole.

use std::collections::BTreeMap;

use serde_json::{json, Value};

use crate::artifacts::content::sample;
use crate::artifacts::envelope::{envelope_of, ArtifactKind};
use crate::construction::registry::check::RecordKind;
use crate::construction::resolver::ConstructedResolver;
use crate::resolver::limits::{Group, ResolutionLimits};
use crate::resolver::reporting::ReportingDomain;

use super::super::resolution::resolved;
use super::reporting_counts::{count, edge, prefix, records_before};
use super::{bounds_at, data_bodies, file, identity, limits, Case, Side, Storefront, SELECTED};

/// The two diagnostic domains' groups.
const ENTRY: Group = Group::DiagnosticsEntry;
const SHARED: Group = Group::DiagnosticsShared;

/// Every bound of the Entry domain, in its declaration order.
const ENTRY_BOUNDS: [(Group, &str); 11] = [
    (ENTRY, "maxFindingOccurrences"),
    (ENTRY, "maxFindings"),
    (ENTRY, "maxRelatedEvidencePerOccurrenceGroup"),
    (ENTRY, "maxRelatedEvidenceOccurrences"),
    (ENTRY, "maxSingleEvidenceBytes"),
    (ENTRY, "maxTotalEvidenceBytes"),
    (ENTRY, "maxEvaluationStatusEntries"),
    (ENTRY, "maxSuppressionCausesPerStatus"),
    (ENTRY, "maxSuppressionCauseOccurrences"),
    (ENTRY, "maxRecords"),
    (ENTRY, "maxTotalCanonicalBytes"),
];

/// The bounds the storefront's exact case sets: statuses, records, and
/// bytes of both domains, and the Evidence bytes, which it does not count.
const VOLUME_BOUNDS: [(Group, &str); 8] = [
    (ENTRY, "maxSingleEvidenceBytes"),
    (ENTRY, "maxTotalEvidenceBytes"),
    (ENTRY, "maxEvaluationStatusEntries"),
    (ENTRY, "maxRecords"),
    (ENTRY, "maxTotalCanonicalBytes"),
    (SHARED, "maxEvaluationStatusEntries"),
    (SHARED, "maxRecords"),
    (SHARED, "maxTotalCanonicalBytes"),
];

/// The bounds the blocked storefront's exact case sets: Findings,
/// occurrences, related Evidence, Evidence bytes, and suppression causes.
const FINDING_BOUNDS: [(Group, &str); 12] = [
    (ENTRY, "maxFindingOccurrences"),
    (ENTRY, "maxFindings"),
    (ENTRY, "maxRelatedEvidencePerOccurrenceGroup"),
    (ENTRY, "maxRelatedEvidenceOccurrences"),
    (ENTRY, "maxSingleEvidenceBytes"),
    (ENTRY, "maxTotalEvidenceBytes"),
    (ENTRY, "maxSuppressionCausesPerStatus"),
    (ENTRY, "maxSuppressionCauseOccurrences"),
    (SHARED, "maxFindingOccurrences"),
    (SHARED, "maxFindings"),
    (SHARED, "maxSuppressionCausesPerStatus"),
    (SHARED, "maxSuppressionCauseOccurrences"),
];

/// The identity of the Glossary Set no declaration references.
const UNREFERENCED: &str = "storefront-glossary-unreferenced";

/// The check whose unit admits the selected policy, from which the policy
/// governs every slice.
const ADMISSION: &str = "resource-policy.resource-limits.compatible";

/// The check of an exhausted domain's terminal Finding.
const COMPLETE: &str = "reporting.diagnostic-domain.complete";

/// What a case starts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Input {
    /// The storefront, checked.
    Storefront,
    /// The project default, `fr`, outside the requested locales.
    Outside,
    /// No project default, and the server requesting `zz` besides `en`.
    Blocked,
    /// An unreferenced Glossary Set submitted three times.
    Envelopes,
    /// The file with its project default three times and a lone surrogate.
    Inadmissible,
    /// The file without its last byte.
    Unclosed,
}

impl Input {
    /// The storefront of this input whose selected policy sets `policy` and
    /// whose capability sets `capability`.
    fn storefront(self, policy: &ResolutionLimits, capability: ResolutionLimits) -> Storefront {
        let mut storefront = Storefront::split(policy, capability);
        let app = &mut storefront.config["profiles"][SELECTED];
        match self {
            Self::Outside => app["defaultRequestedLocale"] = json!("fr"),
            Self::Blocked => {
                app.as_object_mut()
                    .expect("the declaration is an object")
                    .remove("defaultRequestedLocale");
                app["targetProfiles"]["server"]["requestedLocales"] = json!(["en", "zz"]);
            }
            Self::Envelopes => {
                let kind = ArtifactKind::GlossarySet;
                let member = envelope_of(kind, UNREFERENCED, "1", sample(kind));
                storefront
                    .members
                    .extend([member.clone(), member.clone(), member]);
            }
            Self::Storefront | Self::Inadmissible | Self::Unclosed => {}
        }
        storefront
    }

    /// Each side of a case of this input over `storefront`: both entries,
    /// or the file entry alone for bytes no value spells.
    fn sides(self, storefront: &Storefront) -> (Side, Side) {
        match self {
            Self::Inadmissible => (
                Side::Paired(inadmissible(storefront)),
                Side::Unpaired("duplicate-object-member"),
            ),
            Self::Unclosed => (
                Side::Paired(file(&storefront.unclosed())),
                Side::Unpaired("raw-json-syntax"),
            ),
            Self::Storefront | Self::Outside | Self::Blocked | Self::Envelopes => (
                Side::Paired(storefront.file()),
                Side::Paired(storefront.programmatic()),
            ),
        }
    }

    /// What the resolver `constructed` gives for each paired side of this
    /// input with every bound at room, the file entry first.
    fn counted(self, constructed: &ConstructedResolver) -> Vec<Value> {
        let storefront = self.storefront(&limits(), limits());
        let common = storefront.common(constructed);
        let (file, programmatic) = self.sides(&storefront);
        [file, programmatic]
            .into_iter()
            .filter_map(|side| match side {
                Side::Paired(entry) => Some(entry),
                Side::Unpaired(_) => None,
            })
            .map(|entry| {
                resolved(
                    &common,
                    &entry,
                    &data_bodies(),
                    constructed,
                    &identity(constructed),
                )
                .expect("a counted input runs")
                .outcome
            })
            .collect()
    }
}

/// The storefront's file with its first `defaultRequestedLocale` member, the
/// project default, written three times and its first `"ja"`, the project's
/// first requested locale, a lone surrogate: two Entry Findings, of the
/// duplicate members and of the string no JSON-compatible value holds, the
/// statuses that wait on both naming both, and no value.
fn inadmissible(storefront: &Storefront) -> Value {
    let default = r#""defaultRequestedLocale":"en""#;
    let text = String::from_utf8(storefront.bytes()).expect("a configuration's bytes are UTF-8");
    file(
        &text
            .replacen(default, &[default; 3].join(","), 1)
            .replacen(r#""ja""#, r#""\ud800""#, 1)
            .into_bytes(),
    )
}

/// How a case sets its bounds from what its input counts.
#[derive(Debug, Clone, Copy)]
enum Rule {
    /// Each bound one below the smaller count of the entries.
    Over(&'static [(Group, &'static str)]),
    /// The bound at the file entry's count.
    AtFile(Group, &'static str),
    /// Each bound the entries count at least once, at the larger count.
    At(&'static [(Group, &'static str)]),
    /// Each domain's `maxRecords` at the records before its first record of
    /// the kind.
    Records(&'static [(ReportingDomain, RecordKind)]),
    /// The policy's `maxRecords` of the group one below what the entries
    /// count before the policy is admitted in the Entry domain, which
    /// recounts those slices, and in all in the Shared domain, while the
    /// capability keeps room.
    Recount(Group),
}

impl Rule {
    /// The bounds the rule sets from `counted`, the outcomes of the input's
    /// entries with every bound at room.
    fn bounds(self, counted: &[Value]) -> Vec<(Group, &'static str, u64)> {
        let counts = |group, name| {
            counted
                .iter()
                .map(move |outcome| count(outcome, group, name))
        };
        let smallest = |group, name| counts(group, name).min().expect("an input has an entry");
        let largest = |group, name| counts(group, name).max().expect("an input has an entry");
        match self {
            Self::Over(bounds) => bounds
                .iter()
                .map(|&(group, name)| (group, name, smallest(group, name) - 1))
                .collect(),
            Self::AtFile(group, name) => vec![(group, name, count(&counted[0], group, name))],
            Self::At(bounds) => bounds
                .iter()
                .map(|&(group, name)| (group, name, largest(group, name)))
                .filter(|&(.., limit)| limit > 0)
                .collect(),
            Self::Records(kinds) => kinds
                .iter()
                .map(|&(domain, kind)| {
                    let edges = counted
                        .iter()
                        .map(|outcome| edge(outcome, domain, kind))
                        .collect::<Vec<_>>();
                    (group(domain), "maxRecords", records_before(&edges))
                })
                .collect(),
            Self::Recount(group) => {
                let before = |outcome: &Value| match group {
                    ENTRY => prefix(outcome, ReportingDomain::Entry, ADMISSION),
                    _ => count(outcome, group, "maxRecords"),
                };
                let limit = counted
                    .iter()
                    .map(before)
                    .min()
                    .expect("an input has an entry");
                vec![(group, "maxRecords", limit - 1)]
            }
        }
    }
}

/// The group of `domain`'s bounds.
const fn group(domain: ReportingDomain) -> Group {
    match domain {
        ReportingDomain::Entry => ENTRY,
        ReportingDomain::Shared => SHARED,
    }
}

/// The checks the cases' outcomes report: those of the storefront whose
/// project default is outside its requested locales, of the blocked
/// storefront, of the unreferenced Glossary Set, and of the inadmissible
/// file, each with the terminal Finding's where a domain is exhausted, and
/// without those of the Findings whose slices it refused.
const OUTSIDE: &[&str] = &[
    "locale.default-requested.member",
    "target.effective-default.supported",
];
const OUTSIDE_EXHAUSTED: &[&str] = &[
    "locale.default-requested.member",
    COMPLETE,
    "target.effective-default.supported",
];
const OUTSIDE_FIRST: &[&str] = &["locale.default-requested.member", COMPLETE];
const BLOCKED_EXHAUSTED: &[&str] = &[
    "locale.target-requested.canonical",
    COMPLETE,
    "structural.profile.required-field",
];
const DUPLICATE: &str = "artifact.member.single-occurrence";
const INADMISSIBLE: &[&str] = &["entry.input.json-compatible", "entry.input.unique-members"];
const INADMISSIBLE_EXHAUSTED: &[&str] = &[
    "entry.input.json-compatible",
    "entry.input.unique-members",
    COMPLETE,
];
const INADMISSIBLE_FIRST: &[&str] = &["entry.input.unique-members", COMPLETE];

/// One case: its ID, its input, the checks its outcomes report, and how it
/// sets its bounds.
type Bounded = (&'static str, Input, &'static [&'static str], Rule);

/// The cases, in the order of their IDs.
static CASES: [Bounded; 27] = {
    use RecordKind as Kind;
    use ReportingDomain::{Entry, Shared};
    [
        (
            "015-reporting-blocked-bounds-at-counts",
            Input::Outside,
            OUTSIDE,
            Rule::At(&FINDING_BOUNDS),
        ),
        (
            "015-reporting-bounds-at-counts",
            Input::Storefront,
            &[],
            Rule::At(&VOLUME_BOUNDS),
        ),
        (
            "015-reporting-bytes-exceeded",
            Input::Storefront,
            &[COMPLETE],
            Rule::Over(&[
                (ENTRY, "maxTotalCanonicalBytes"),
                (SHARED, "maxTotalCanonicalBytes"),
            ]),
        ),
        (
            "015-reporting-entry-cause-occurrences-exceeded",
            Input::Inadmissible,
            INADMISSIBLE_EXHAUSTED,
            Rule::Over(&[(ENTRY, "maxSuppressionCauseOccurrences")]),
        ),
        (
            "015-reporting-entry-causes-per-status-exceeded",
            Input::Inadmissible,
            INADMISSIBLE_EXHAUSTED,
            Rule::Over(&[(ENTRY, "maxSuppressionCausesPerStatus")]),
        ),
        (
            "015-reporting-entry-evidence-bytes-exceeded",
            Input::Outside,
            OUTSIDE_EXHAUSTED,
            Rule::Over(&[(ENTRY, "maxSingleEvidenceBytes")]),
        ),
        (
            "015-reporting-entry-findings-exceeded",
            Input::Inadmissible,
            INADMISSIBLE_FIRST,
            Rule::Over(&[(ENTRY, "maxFindings")]),
        ),
        (
            "015-reporting-entry-occurrences-exceeded",
            Input::Outside,
            OUTSIDE_EXHAUSTED,
            Rule::Over(&[(ENTRY, "maxFindingOccurrences")]),
        ),
        (
            "015-reporting-entry-records-after-materialization",
            Input::Storefront,
            &[COMPLETE],
            Rule::Records(&[(Entry, Kind::CoverageDecisionEvidence)]),
        ),
        (
            "015-reporting-entry-records-at-cause",
            Input::Unclosed,
            &[COMPLETE],
            Rule::Records(&[(Entry, Kind::SharedUnavailabilityCause)]),
        ),
        (
            "015-reporting-entry-records-at-occurrence",
            Input::Outside,
            OUTSIDE_EXHAUSTED,
            Rule::Records(&[(Entry, Kind::FindingOccurrence)]),
        ),
        (
            "015-reporting-entry-recount-exceeded",
            Input::Storefront,
            &[COMPLETE],
            Rule::Recount(ENTRY),
        ),
        (
            "015-reporting-entry-related-occurrences-exceeded",
            Input::Inadmissible,
            &[COMPLETE],
            Rule::Over(&[(ENTRY, "maxRelatedEvidenceOccurrences")]),
        ),
        (
            "015-reporting-entry-related-per-group-exceeded",
            Input::Inadmissible,
            &[COMPLETE],
            Rule::Over(&[(ENTRY, "maxRelatedEvidencePerOccurrenceGroup")]),
        ),
        (
            "015-reporting-entry-status-paired-boundary",
            Input::Storefront,
            &[COMPLETE],
            Rule::AtFile(ENTRY, "maxEvaluationStatusEntries"),
        ),
        (
            "015-reporting-entry-total-evidence-bytes-exceeded",
            Input::Outside,
            OUTSIDE_EXHAUSTED,
            Rule::Over(&[(ENTRY, "maxTotalEvidenceBytes")]),
        ),
        (
            "015-reporting-inadmissible-bounds-at-counts",
            Input::Inadmissible,
            INADMISSIBLE,
            Rule::At(&ENTRY_BOUNDS),
        ),
        (
            "015-reporting-records-at-decision-evidence",
            Input::Storefront,
            &[COMPLETE],
            Rule::Records(&[
                (Entry, Kind::CoverageDecisionEvidence),
                (Shared, Kind::CoverageDecisionBasis),
            ]),
        ),
        (
            "015-reporting-records-at-dependencies",
            Input::Storefront,
            &[COMPLETE],
            Rule::Records(&[
                (Entry, Kind::EntryDependency),
                (Shared, Kind::SemanticDependency),
            ]),
        ),
        (
            "015-reporting-records-at-index-and-materialized",
            Input::Storefront,
            &[COMPLETE],
            Rule::Records(&[
                (Entry, Kind::EvidenceIndex),
                (Shared, Kind::MaterializedDependency),
            ]),
        ),
        (
            "015-reporting-shared-cause-occurrences-exceeded",
            Input::Blocked,
            BLOCKED_EXHAUSTED,
            Rule::Over(&[(SHARED, "maxSuppressionCauseOccurrences")]),
        ),
        (
            "015-reporting-shared-causes-per-status-exceeded",
            Input::Blocked,
            BLOCKED_EXHAUSTED,
            Rule::Over(&[(SHARED, "maxSuppressionCausesPerStatus")]),
        ),
        (
            "015-reporting-shared-findings-exceeded",
            Input::Outside,
            OUTSIDE_FIRST,
            Rule::Over(&[(SHARED, "maxFindings")]),
        ),
        (
            "015-reporting-shared-occurrences-at-bound",
            Input::Envelopes,
            &[DUPLICATE],
            Rule::At(&[(SHARED, "maxFindingOccurrences")]),
        ),
        (
            "015-reporting-shared-occurrences-exceeded",
            Input::Envelopes,
            &[COMPLETE],
            Rule::Over(&[(SHARED, "maxFindingOccurrences")]),
        ),
        (
            "015-reporting-shared-recount-exceeded",
            Input::Storefront,
            &[COMPLETE],
            Rule::Recount(SHARED),
        ),
        (
            "015-reporting-shared-status-exceeded",
            Input::Storefront,
            &[COMPLETE],
            Rule::Over(&[(SHARED, "maxEvaluationStatusEntries")]),
        ),
    ]
};

/// The cases on the resolver `constructed`, each input counted once.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut counted = BTreeMap::new();
    CASES
        .iter()
        .map(|&(id, input, checks, rule)| {
            let outcomes = counted
                .entry(input)
                .or_insert_with(|| input.counted(constructed));
            let limits_set = bounds_at(&rule.bounds(outcomes));
            let capability = if matches!(rule, Rule::Recount(_)) {
                limits()
            } else {
                limits_set.clone()
            };
            let storefront = input.storefront(&limits_set, capability);
            let (file, programmatic) = input.sides(&storefront);
            Case {
                id,
                common: storefront.common(constructed),
                file,
                programmatic,
                checks,
                relations: Vec::new(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::reporting_counts::owner;
    use super::super::tests::{findings, run_of};
    use super::super::STOREFRONT;
    use super::*;
    use crate::construction::resolver::committed;

    /// The base case whose input the cases of `input` change, if the suite
    /// holds it.
    fn base(input: Input) -> Option<&'static str> {
        match input {
            Input::Storefront => Some(STOREFRONT),
            Input::Outside => Some("015-locale-default-not-in-project"),
            _ => None,
        }
    }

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

    /// Each terminal state of `outcome`, in its order: the domain, the bound
    /// its terminal Finding names, and its cursor.
    fn terminals(outcome: &Value) -> Vec<(String, String, &Value)> {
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
                (domain, bound, &state["nextUnitCursor"])
            })
            .collect()
    }

    /// The domain and bound of each terminal state of `outcome`.
    fn exhausted(outcome: &Value) -> Vec<(String, String)> {
        terminals(outcome)
            .into_iter()
            .map(|(domain, bound, _)| (domain, bound))
            .collect()
    }

    /// The domain and bound of each of `bounds`, as a terminal state names
    /// them.
    fn named(bounds: &[(Group, &str)]) -> Vec<(String, String)> {
        bounds
            .iter()
            .map(|&(group, name)| {
                let domain = if group == ENTRY { "entry" } else { "shared" };
                (domain.to_owned(), name.to_owned())
            })
            .collect()
    }

    /// The configuration's text a file entry submits.
    fn text(entry: &Value) -> String {
        let bytes = &entry["configuration-file"]["input"]["bytes"]["bytes"];
        String::from_utf8(crate::conformance::fixture::decode(bytes.as_str().unwrap())).unwrap()
    }

    /// The inadmissible file writes the project default three times and the
    /// project's first requested locale as a lone surrogate, and nothing
    /// else.
    #[test]
    fn the_inadmissible_file_repeats_the_default_and_breaks_one_locale() {
        let storefront = Storefront::new();
        let text = text(&inadmissible(&storefront));
        let default = r#""defaultRequestedLocale":"en""#;
        assert!(text.contains(&format!(
            r#""requestedLocales":["\ud800","en"],{default},{default},{default},"#
        )));
        assert_eq!(text.matches(default).count(), 4);
        assert_eq!(text.matches(r"\ud800").count(), 1);
        let restored = text
            .replacen(&format!("{default},{default},"), "", 1)
            .replacen(r#""\ud800""#, r#""ja""#, 1);
        assert_eq!(restored.into_bytes(), storefront.bytes());
    }

    /// Each input changes only what it names; the one outside its requested
    /// locales is the suite's case of that change.
    #[test]
    fn each_input_changes_only_what_it_names() {
        let storefront = Storefront::new();
        let changed = |input: Input| input.storefront(&limits(), limits());
        for input in [Input::Storefront, Input::Inadmissible, Input::Unclosed] {
            let own = changed(input);
            assert_eq!(own.config, storefront.config, "{input:?}");
            assert_eq!(own.members, storefront.members, "{input:?}");
        }
        assert_eq!(
            changed(Input::Outside).config,
            Storefront::outside_default().config
        );
        let blocked = changed(Input::Blocked);
        let app = &blocked.config["profiles"][SELECTED];
        assert!(app.get("defaultRequestedLocale").is_none());
        assert_eq!(
            app["targetProfiles"]["server"]["requestedLocales"],
            json!(["en", "zz"])
        );
        let envelopes = changed(Input::Envelopes);
        assert_eq!(envelopes.config, storefront.config);
        let added = &envelopes.members[storefront.members.len()..];
        assert_eq!(added.len(), 3);
        assert!(added.iter().all(|member| *member == added[0]));
        assert_eq!(added[0]["body"]["identity"], UNREFERENCED);
    }

    /// An outcome whose two entries count differently: the file entry two
    /// Entry statuses and the programmatic three, each status of the
    /// admitting unit and of one later Shared unit, with a record each.
    fn counted() -> Vec<Value> {
        let unit = |phase: &str, check: &str| json!({ "phase": phase, "subjectKind": "k", "subject": { "token": check }, "check": check });
        let row = |owner: &Value| json!({ "owner": owner, "record": { "unit": owner } });
        [2, 3]
            .into_iter()
            .map(|entries| {
                let statuses = (0..entries)
                    .map(|at| row(&unit("entry-admission", &format!("input-{at}"))))
                    .collect::<Vec<_>>();
                let admission = unit("resource-policy-admission", ADMISSION);
                let later = unit("target-resolution", "target");
                json!({ "resolutionEvidence": {
                    "entry": {
                        "evaluationStatus": statuses,
                        "coverageDecisionEvidence": [row(&later)],
                    },
                    "shared": {
                        "evaluationStatus": [row(&admission), row(&later)],
                        "semanticDependencies": [row(&later)],
                    },
                } })
            })
            .collect()
    }

    /// Each rule sets its bounds from the counts: one below the smaller
    /// count, the file entry's, the larger of those counted at least once,
    /// the records before a kind, and one below what a recount refuses.
    #[test]
    fn each_rule_sets_its_bounds_from_the_counts() {
        const STATUSES: (Group, &str) = (ENTRY, "maxEvaluationStatusEntries");
        let counted = counted();
        assert_eq!(
            Rule::Over(&[STATUSES, (SHARED, "maxRecords")]).bounds(&counted),
            vec![
                (ENTRY, "maxEvaluationStatusEntries", 1),
                (SHARED, "maxRecords", 2),
            ]
        );
        assert_eq!(
            Rule::AtFile(ENTRY, "maxEvaluationStatusEntries").bounds(&counted),
            vec![(ENTRY, "maxEvaluationStatusEntries", 2)]
        );
        assert_eq!(
            Rule::At(&[STATUSES, (ENTRY, "maxFindings")]).bounds(&counted),
            vec![(ENTRY, "maxEvaluationStatusEntries", 3)]
        );
        assert_eq!(
            Rule::Records(&[
                (ReportingDomain::Entry, RecordKind::CoverageDecisionEvidence),
                (ReportingDomain::Shared, RecordKind::SemanticDependency),
            ])
            .bounds(&counted),
            vec![(ENTRY, "maxRecords", 3), (SHARED, "maxRecords", 2)]
        );
        assert_eq!(
            Rule::Recount(ENTRY).bounds(&counted),
            vec![(ENTRY, "maxRecords", 1)]
        );
        assert_eq!(
            Rule::Recount(SHARED).bounds(&counted),
            vec![(SHARED, "maxRecords", 2)]
        );
        assert_eq!(group(ReportingDomain::Entry), ENTRY);
        assert_eq!(group(ReportingDomain::Shared), SHARED);
    }

    /// A first-over case exhausts the domain of each bound it sets, naming
    /// the bound, the Entry domain first; an exact case holds every bound in
    /// both entries; the file entry's own count holds there and is past the
    /// programmatic entry's.
    #[test]
    fn each_case_sits_at_its_bounds_edge() {
        for &(id, input, _, rule) in &CASES {
            for (side, outcome) in sides(id) {
                let terminal = exhausted(outcome);
                match rule {
                    Rule::Over(bounds) => assert_eq!(terminal, named(bounds), "{id} {side}"),
                    Rule::At(_) => assert!(terminal.is_empty(), "{id} {side}"),
                    Rule::AtFile(group, name) => assert_eq!(
                        terminal,
                        if side == "file" {
                            Vec::new()
                        } else {
                            named(&[(group, name)])
                        },
                        "{id} {side}"
                    ),
                    Rule::Records(kinds) => assert_eq!(
                        terminal,
                        kinds
                            .iter()
                            .map(|&(domain, _)| (domain.id().to_owned(), "maxRecords".to_owned()))
                            .collect::<Vec<_>>(),
                        "{id} {side}"
                    ),
                    Rule::Recount(group) => {
                        assert_eq!(terminal, named(&[(group, "maxRecords")]), "{id} {side}");
                    }
                }
                let checked = outcome["outcome"] == "checked";
                assert_eq!(
                    checked,
                    input == Input::Storefront && terminal.is_empty(),
                    "{id}"
                );
            }
        }
    }

    /// A record case's slice is the one that holds the first record of its
    /// kind, whose unit is the domain's cursor, in each entry where every
    /// earlier slice fits the limit; the programmatic entry counts more Entry
    /// statuses than the file entry, so before the first occurrence no limit
    /// does so in both, and the file entry's cursor is a later slice's.
    #[test]
    fn each_record_case_refuses_the_slice_of_its_record() {
        let constructed = committed();
        let mut elsewhere = Vec::new();
        let mut inputs = BTreeMap::new();
        for &(id, input, _, rule) in &CASES {
            let Rule::Records(kinds) = rule else {
                continue;
            };
            let counted = inputs
                .entry(input)
                .or_insert_with(|| input.counted(constructed));
            for &(domain, kind) in kinds {
                let edges = counted
                    .iter()
                    .map(|outcome| edge(outcome, domain, kind))
                    .collect::<Vec<_>>();
                let limit = records_before(&edges);
                for ((side, own), (base, edge)) in sides(id).zip(counted.iter().zip(&edges)) {
                    let (_, _, cursor) = terminals(own)
                        .into_iter()
                        .find(|(other, ..)| other == domain.id())
                        .unwrap();
                    if edge.refuses_at(limit) {
                        assert_eq!(cursor, owner(base, domain, kind), "{id} {side}");
                    } else {
                        elsewhere.push((id, side));
                    }
                }
            }
        }
        assert_eq!(
            elsewhere,
            [("015-reporting-entry-records-at-occurrence", "file")]
        );
    }

    /// A recount refuses, under the policy alone, a slice the capability
    /// admitted: the Entry domain's before the policy's admission, the
    /// Shared domain's last.
    #[test]
    fn a_recount_refuses_what_the_capability_admitted() {
        for (side, own) in sides("015-reporting-entry-recount-exceeded") {
            let (_, _, cursor) = &terminals(own)[0];
            assert_eq!(cursor["phase"], "entry-admission", "{side}");
        }
        for (side, own) in sides("015-reporting-shared-recount-exceeded") {
            let (_, _, cursor) = &terminals(own)[0];
            let last = outcome(STOREFRONT, side)["resolutionEvidence"]["shared"]
                ["evaluationStatus"]
                .as_array()
                .unwrap()
                .last()
                .unwrap();
            assert_eq!(*cursor, &last["owner"], "{side}");
        }
    }

    /// A case that exhausts only the Entry domain leaves the Shared
    /// projection its base input reports.
    #[test]
    fn an_entry_bound_leaves_the_shared_projection_as_it_was() {
        for &(id, input, ..) in &CASES {
            let Some(base) = base(input) else {
                continue;
            };
            for (side, own) in sides(id) {
                if exhausted(own).iter().any(|(domain, _)| domain == "shared") {
                    continue;
                }
                assert_eq!(
                    own["resolutionEvidence"]["shared"],
                    outcome(base, side)["resolutionEvidence"]["shared"],
                    "{id} {side}"
                );
            }
        }
    }

    /// A candidate stage past its bound leaves the refused occurrence no
    /// ordinal and no record; the Shared domain counts a Finding's
    /// candidates before deduplication, while the Entry domain keeps each
    /// occurrence.
    #[test]
    fn occurrences_are_counted_as_candidates() {
        let occurrences = |id, side| {
            outcome(id, side)["resolutionEvidence"]["entry"]["occurrences"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| row["record"]["ordinal"].as_str().unwrap().to_owned())
                .collect::<Vec<_>>()
        };
        for side in ["file", "programmatic"] {
            assert_eq!(
                occurrences("015-reporting-entry-occurrences-exceeded", side),
                ["0"]
            );
            assert_eq!(
                occurrences("015-reporting-shared-occurrences-exceeded", side),
                ["0", "1", "2"]
            );
            let duplicate = findings(outcome("015-reporting-shared-occurrences-at-bound", side));
            assert_eq!(duplicate.len(), 1);
            assert_eq!(duplicate[0]["details"]["reason"], "duplicate-envelope");
        }
    }

    /// The inadmissible file has no value, so no policy is admitted: its
    /// cases have no Shared projection, and the capability alone sets the
    /// bounds it reaches.
    #[test]
    fn the_inadmissible_file_reports_into_the_entry_domain_alone() {
        for &(id, input, ..) in &CASES {
            if input != Input::Inadmissible {
                continue;
            }
            let outcome = outcome(id, "file");
            assert!(outcome["resolutionEvidence"]["shared"].is_null(), "{id}");
            assert_eq!(outcome["outcome"], "blocked", "{id}");
        }
    }

    /// Each bound of `group`, by its name, in the order the limits list it.
    fn every(group: Group) -> Vec<(&'static str, &'static str)> {
        limits()
            .bounds()
            .into_iter()
            .filter(|(id, _)| id.group == group)
            .map(|(id, _)| (group.path(), id.name))
            .collect()
    }

    /// The inadmissible exact case sets every bound of the Entry domain, in
    /// its order, and the storefront's and the blocked storefront's exact
    /// cases together every bound of both domains.
    #[test]
    fn the_exact_cases_set_every_diagnostic_bound() {
        let named = |bounds: &[(Group, &'static str)]| {
            bounds
                .iter()
                .map(|&(group, name)| (group.path(), name))
                .collect::<Vec<_>>()
        };
        assert_eq!(named(&ENTRY_BOUNDS), every(ENTRY));
        let mut together = named(&VOLUME_BOUNDS);
        together.extend(named(&FINDING_BOUNDS));
        together.sort_unstable();
        together.dedup();
        let mut both = every(ENTRY);
        both.extend(every(SHARED));
        both.sort_unstable();
        assert_eq!(together, both);
    }

    /// Each first-over case's ID names the bounds its rule sets: the bound
    /// after its domain, or after none for both domains.
    #[test]
    fn each_first_over_case_s_id_names_its_bounds() {
        const NAMES: [(&str, &str); 10] = [
            ("occurrences", "maxFindingOccurrences"),
            ("findings", "maxFindings"),
            ("related-per-group", "maxRelatedEvidencePerOccurrenceGroup"),
            ("related-occurrences", "maxRelatedEvidenceOccurrences"),
            ("evidence-bytes", "maxSingleEvidenceBytes"),
            ("total-evidence-bytes", "maxTotalEvidenceBytes"),
            ("status", "maxEvaluationStatusEntries"),
            ("causes-per-status", "maxSuppressionCausesPerStatus"),
            ("cause-occurrences", "maxSuppressionCauseOccurrences"),
            ("bytes", "maxTotalCanonicalBytes"),
        ];
        let bound = |token: &str| {
            NAMES
                .iter()
                .find(|&&(own, _)| own == token)
                .map_or_else(|| panic!("no bound is {token}"), |&(_, name)| name)
        };
        let mut over = 0;
        for &(id, _, _, rule) in &CASES {
            let Rule::Over(bounds) = rule else {
                continue;
            };
            over += 1;
            let token = id
                .strip_prefix("015-reporting-")
                .and_then(|name| name.strip_suffix("-exceeded"))
                .unwrap();
            let expected = match token.split_once('-') {
                Some(("entry", rest)) => vec![(ENTRY, bound(rest))],
                Some(("shared", rest)) => vec![(SHARED, bound(rest))],
                _ => vec![(ENTRY, bound(token)), (SHARED, bound(token))],
            };
            assert_eq!(bounds, &expected[..], "{id}");
        }
        assert_eq!(over, 14);
    }

    /// The records cases stop at every kind each domain records after its
    /// statuses: a slice that holds only statuses before one of those kinds
    /// is refused at that kind's first record.
    #[test]
    fn the_records_cases_stop_at_every_kind_after_the_statuses() {
        use crate::conformance::resolution::{ENTRY as ENTRY_ARRAYS, SHARED as SHARED_ARRAYS};
        let stops = CASES
            .iter()
            .filter_map(|&(_, _, _, rule)| match rule {
                Rule::Records(kinds) => Some(kinds),
                _ => None,
            })
            .flatten()
            .map(|&(domain, kind)| (domain.id(), kind.id()))
            .collect::<std::collections::BTreeSet<_>>();
        let after = |domain: ReportingDomain, arrays: &[(&str, RecordKind)]| {
            arrays[2..]
                .iter()
                .map(move |&(_, kind)| (domain.id(), kind.id()))
                .collect::<Vec<_>>()
        };
        let mut every = after(ReportingDomain::Entry, &ENTRY_ARRAYS);
        every.extend(after(ReportingDomain::Shared, &SHARED_ARRAYS));
        assert_eq!(stops, every.into_iter().collect());
    }

    /// An exact bound counted once is set to one: only a bound no entry
    /// counts is left at room.
    #[test]
    fn an_exact_bound_counted_once_is_set() {
        let owner = json!({ "phase": "group-resolution", "subjectKind": "k", "subject": { "token": "t" }, "check": "c" });
        let once = [json!({ "resolutionEvidence": { "shared": {
            "findings": [{ "owner": owner, "record": { "key": "k" } }],
        } } })];
        assert_eq!(
            Rule::At(&[(SHARED, "maxFindings"), (SHARED, "maxFindingOccurrences")]).bounds(&once),
            vec![(SHARED, "maxFindings", 1)]
        );
    }

    /// Each recount sets its records bound under the selected policy alone:
    /// the capability keeps the scenario's room, which the policy's bound is
    /// below.
    #[test]
    fn each_recount_s_capability_keeps_room() {
        use crate::resolver::origin::SafeOriginKind as Kind;
        for (id, domain) in [
            ("015-reporting-entry-recount-exceeded", "entry"),
            ("015-reporting-shared-recount-exceeded", "shared"),
        ] {
            let (case, _) = run_of(id);
            let capability = &case.common[Kind::ImplementationCapability.id()]["input"]["json"]
                ["policyComparable"]["diagnostics"][domain]["maxRecords"];
            let member = &case.common[Kind::ProfileResolutionArtifactCollection.id()]["input"]
                ["members"][0]["bytes"];
            let policy: Value = serde_json::from_slice(&crate::conformance::fixture::decode(
                member.as_str().unwrap(),
            ))
            .unwrap();
            let policy = &policy["body"]["content"][crate::resolver::limits::SECTION]
                ["diagnostics"][domain]["maxRecords"];
            let section = limits().section();
            let room = &section["diagnostics"][domain]["maxRecords"];
            assert_eq!(capability, room, "{id}");
            let number = |bound: &Value| bound.as_str().unwrap().parse::<u64>().unwrap();
            assert!(number(policy) < number(room), "{id}");
        }
    }
}
