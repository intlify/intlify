// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of entry admission: for each bound of the file
//! entry's raw input, of the root value both entries materialize, and of a
//! Snapshot, a case one below what the storefront counts, which the entry
//! refuses, and one at it, which the entry admits (D15:3406); a file that
//! repeats a member; and values JSON cannot hold, which the file spells and
//! a Snapshot holds as the marker of their reason (D15:2290). A raw-input
//! bound stops only the file and a Snapshot bound only the programmatic
//! entry; a case whose programmatic entry submits what no file spells is
//! programmatic-only (D15:3235). No marker frame reaches the Snapshot's
//! single-marker bound, so it has only a first-over case, whose terminal
//! marker names it (Decision 015-219).

use serde_json::{json, Value};

use crate::boundary::snapshot::{read_report, SnapshotReport};
use crate::construction::resolver::ConstructedResolver;
use crate::input_limits::Bound;
use crate::resolver::capability::{BootstrapLimits, SnapshotLimits};
use crate::resolver::limits::Group;
use crate::snapshot::overrun::{overrun, place, submit, Slot};
use crate::snapshot::{Marker, MarkerReason, Node, SnapshotBound, SnapshotCounts};

use super::{
    bound_at, counts, file, node, snapshot_entry, Case, Side, Storefront, ROOMY, SELECTED,
};

impl Storefront {
    /// The storefront whose implementation capability sets the bootstrap
    /// bound `name` of `group` to `value`.
    fn with_bootstrap(mut self, group: &str, name: &str, value: u64) -> Self {
        let bound = &mut self.capability["bootstrapOnly"][group][name];
        assert!(bound.is_string(), "{group}.{name} is a bootstrap bound");
        *bound = json!(value.to_string());
        self
    }

    /// The configuration's bytes with the selected profile's
    /// `defaultRequestedLocale` member spelled as `member` instead.
    fn spelled(&self, member: &str) -> Vec<u8> {
        const HELD: &str = "intlify-spelled-member";
        let mut config = self.config.clone();
        config["profiles"][SELECTED]["defaultRequestedLocale"] = json!(HELD);
        let text = serde_json::to_string(&config).expect("a JSON value encodes");
        let held = format!(r#""defaultRequestedLocale":"{HELD}""#);
        assert_eq!(text.matches(&held).count(), 1, "one spelled member");
        text.replacen(&held, member, 1).into_bytes()
    }

    /// The programmatic entry whose Snapshot holds the ordinary marker of
    /// `reason` in place of the `defaultRequestedLocale` member's value.
    fn marked(&self, reason: MarkerReason) -> Value {
        snapshot_entry(&mark(node(&self.config), &DEFAULT, reason))
    }
}

/// One step of a path into a configuration's tree.
enum Step {
    Key(&'static str),
    Index(usize),
}

/// Where the selected profile's `defaultRequestedLocale` is.
const DEFAULT: [Step; 3] = [
    Step::Key("profiles"),
    Step::Key(SELECTED),
    Step::Key("defaultRequestedLocale"),
];

/// Where the selected profile's first requested locale is.
const FIRST_REQUESTED: [Step; 4] = [
    Step::Key("profiles"),
    Step::Key(SELECTED),
    Step::Key("requestedLocales"),
    Step::Index(0),
];

/// The tree at `root` with the ordinary marker of `reason` in place of the
/// node at `path`, as a binding that could not represent that value submits
/// it (D15:862).
fn mark(mut root: Node, path: &[Step], reason: MarkerReason) -> Node {
    let mut at = &mut root;
    for step in path {
        at = match (at, step) {
            (Node::Object(members), Step::Key(key)) => members.get_mut(*key),
            (Node::Array(items), Step::Index(index)) => items.get_mut(*index),
            _ => None,
        }
        .expect("the path leads through the configuration");
    }
    *at = Node::Marker(Marker::Rejected(reason));
    root
}

/// The bounds a file entry's raw input has (D15:1795-1796), each with the ID
/// of its first-over case, the ID of its exact-bound case, and the check
/// that refuses the first-over one.
static RAW_BOUNDS: [(&str, &str, &str, &str); 2] = [
    (
        "maxFileBytes",
        "015-entry-file-bytes-exceeded",
        "015-entry-file-bytes-at-bound",
        "entry.input.within-file-bytes",
    ),
    (
        "maxParserTokens",
        "015-entry-parser-tokens-exceeded",
        "015-entry-parser-tokens-at-bound",
        "entry.input.within-parser-tokens",
    ),
];

/// The pre-policy root-value bounds of `configurationInput` (Decision
/// 015-160), likewise.
static ROOT_BOUNDS: [(&str, &str, &str, &str); 5] = [
    (
        "maxNodes",
        "015-entry-nodes-exceeded",
        "015-entry-nodes-at-bound",
        "entry.input.within-nodes",
    ),
    (
        "maxDepth",
        "015-entry-depth-exceeded",
        "015-entry-depth-at-bound",
        "entry.input.within-depth",
    ),
    (
        "maxCollectionEntries",
        "015-entry-collection-entries-exceeded",
        "015-entry-collection-entries-at-bound",
        "entry.input.within-collection-entries",
    ),
    (
        "maxTotalStringBytes",
        "015-entry-string-bytes-exceeded",
        "015-entry-string-bytes-at-bound",
        "entry.input.within-total-string-bytes",
    ),
    (
        "maxSingleStringBytes",
        "015-entry-single-string-exceeded",
        "015-entry-single-string-at-bound",
        "entry.input.within-single-string-bytes",
    ),
];

/// The `bootstrapOnly.snapshot` bounds a Snapshot of the storefront's value
/// reaches, likewise. `maxRejectedMarkers` needs a Snapshot with markers, and
/// `maxSingleMarkerCanonicalBytes` no marker frame reaches (Decision 015-219).
static SNAPSHOT_BOUNDS: [(SnapshotBound, &str, &str, &str); 7] = [
    (
        SnapshotBound::Nodes,
        "015-entry-snapshot-nodes-exceeded",
        "015-entry-snapshot-nodes-at-bound",
        "entry.input.within-snapshot-nodes",
    ),
    (
        SnapshotBound::Depth,
        "015-entry-snapshot-depth-exceeded",
        "015-entry-snapshot-depth-at-bound",
        "entry.input.within-snapshot-depth",
    ),
    (
        SnapshotBound::CollectionEntries,
        "015-entry-snapshot-collection-entries-exceeded",
        "015-entry-snapshot-collection-entries-at-bound",
        "entry.input.within-snapshot-collection-entries",
    ),
    (
        SnapshotBound::TotalStringBytes,
        "015-entry-snapshot-string-bytes-exceeded",
        "015-entry-snapshot-string-bytes-at-bound",
        "entry.input.within-snapshot-total-string-bytes",
    ),
    (
        SnapshotBound::SingleStringBytes,
        "015-entry-snapshot-single-string-exceeded",
        "015-entry-snapshot-single-string-at-bound",
        "entry.input.within-snapshot-single-string-bytes",
    ),
    (
        SnapshotBound::EnvelopeCanonicalBytes,
        "015-entry-snapshot-envelope-exceeded",
        "015-entry-snapshot-envelope-at-bound",
        "entry.input.within-snapshot-envelope-canonical-bytes",
    ),
    (
        SnapshotBound::TraversalUnits,
        "015-entry-snapshot-traversal-units-exceeded",
        "015-entry-snapshot-traversal-units-at-bound",
        "entry.input.within-snapshot-traversal-units",
    ),
];

/// The host-only reasons of an ordinary marker, which no file spells, each
/// with the ID of its case.
static HOST_MARKERS: [(MarkerReason, &str); 7] = [
    (
        MarkerReason::UnsupportedType,
        "015-entry-snapshot-unsupported-type",
    ),
    (
        MarkerReason::NonFiniteNumber,
        "015-entry-snapshot-non-finite-number",
    ),
    (
        MarkerReason::NonStringKey,
        "015-entry-snapshot-non-string-key",
    ),
    (
        MarkerReason::DynamicContainer,
        "015-entry-snapshot-dynamic-container",
    ),
    (
        MarkerReason::DynamicProperty,
        "015-entry-snapshot-dynamic-property",
    ),
    (MarkerReason::SparseArray, "015-entry-snapshot-sparse-array"),
    (MarkerReason::Cycle, "015-entry-snapshot-cycle"),
];

/// The entry's bounded and incompatible inputs on the resolver `constructed`.
/// For each raw-input bound and each pre-policy root-value bound, a case
/// whose bound is one below what the storefront's file counts, which the
/// entry refuses, and one at it, which the entry admits (D15:3406): a
/// raw-input bound holds only for the file, whose programmatic pair stays
/// checked, and a root-value bound for both, set in the selected policy and
/// the capability's `policyComparable` mirror alike. Then a file that repeats
/// a member, a file-only case (D15:3235), and a file and a Snapshot whose
/// default locale is a number past binary64 or a lone surrogate, which the
/// Snapshot holds as the ordinary marker of that reason (D15:2290).
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let storefront = Storefront::new();
    let counted = counts(&storefront.bytes());
    let value = counted.value;
    let mut cases = Vec::new();
    for ((name, exceeded, at_bound, check), count) in RAW_BOUNDS
        .iter()
        .zip([counted.file_bytes, counted.parser_tokens])
    {
        for (id, limit, checks) in [
            (*exceeded, count - 1, std::slice::from_ref(check)),
            (*at_bound, count, &[][..]),
        ] {
            let bounded = Storefront::new().with_bootstrap("rawInput", name, limit);
            cases.push(Case {
                id,
                common: bounded.common(constructed),
                file: Side::Paired(bounded.file()),
                programmatic: Side::Paired(bounded.programmatic()),
                decisions: &["015-110", "015-202"],
                checks,
                relations: Vec::new(),
            });
        }
    }
    for ((name, exceeded, at_bound, check), count) in ROOT_BOUNDS.iter().zip([
        value.nodes,
        value.depth,
        value.collection_entries,
        value.total_string_bytes,
        value.single_string_bytes,
    ]) {
        for (id, limit, checks) in [
            (*exceeded, count - 1, std::slice::from_ref(check)),
            (*at_bound, count, &[][..]),
        ] {
            let bounded = Storefront::at(bound_at(Group::ConfigurationInput, name, limit));
            cases.push(Case {
                id,
                common: bounded.common(constructed),
                file: Side::Paired(bounded.file()),
                programmatic: Side::Paired(bounded.programmatic()),
                decisions: &["015-119", "015-160"],
                checks,
                relations: Vec::new(),
            });
        }
    }
    let common = storefront.common(constructed);
    let default = r#""defaultRequestedLocale":"en""#;
    cases.push(Case {
        id: "015-entry-member-duplicate",
        common: common.clone(),
        file: Side::Paired(file(&storefront.spelled(&format!("{default},{default}")))),
        programmatic: Side::Unpaired("duplicate-object-member"),
        decisions: &["015-150", "015-194", "015-202"],
        checks: &["entry.input.unique-members"],
        relations: Vec::new(),
    });
    for (id, spelling, reason) in [
        (
            "015-entry-number-not-portable",
            r#""defaultRequestedLocale":1e999"#,
            MarkerReason::NonPortableNumber,
        ),
        (
            "015-entry-string-not-unicode",
            r#""defaultRequestedLocale":"\ud800""#,
            MarkerReason::InvalidUnicode,
        ),
    ] {
        cases.push(Case {
            id,
            common: common.clone(),
            file: Side::Paired(file(&storefront.spelled(spelling))),
            programmatic: Side::Paired(storefront.marked(reason)),
            decisions: &["015-098", "015-202"],
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        });
    }
    cases.extend(snapshot_cases(constructed, &storefront));
    cases
}

/// The largest limit of `bound` below `count`, what the tree at `tree`
/// counts, at which the Snapshot a binding submits of it is one the
/// boundary admits, and that Snapshot: the terminal marker at the first
/// overrun and no node after it (D15:868, Decision 015-199). It is one below
/// the count unless the marker frames longer than what it takes the place of
/// and so takes the envelope past the limit (D15:870), as the envelope's
/// overrun at a configuration's last node, `schemaVersion`'s value, does;
/// a lower limit then moves the overrun to an earlier node. A bound inspected
/// as it streams has an at-least witness, so the limit need not be one below
/// the count (D15:3485).
fn first_over(tree: &Node, bound: SnapshotBound, count: u64) -> (u64, Node) {
    (1..count)
        .rev()
        .find_map(|limit| {
            let built = overrun(tree.clone(), bound, Bound::new(limit)?)?;
            let report = SnapshotReport::Formal {
                root: submit(&built)?,
                digest: built.digest(),
            };
            read_report(Some(&report), &snapshot_limits(bound, limit))
                .ok()
                .map(|_| (limit, built))
        })
        .expect("a limit below the count admits a first-over Snapshot")
}

/// The storefront capability's `bootstrapOnly.snapshot` bounds, each with
/// room for every Snapshot, but `bound` at `limit`.
fn snapshot_limits(bound: SnapshotBound, limit: u64) -> SnapshotLimits {
    let room: u64 = ROOMY.parse().expect("the room is a count");
    let at = |each| Bound::new(if each == bound { limit } else { room }).expect("a positive bound");
    SnapshotLimits {
        max_nodes: at(SnapshotBound::Nodes),
        max_depth: at(SnapshotBound::Depth),
        max_collection_entries: at(SnapshotBound::CollectionEntries),
        max_total_string_bytes: at(SnapshotBound::TotalStringBytes),
        max_single_string_bytes: at(SnapshotBound::SingleStringBytes),
        max_rejected_markers: at(SnapshotBound::RejectedMarkers),
        max_envelope_canonical_bytes: at(SnapshotBound::EnvelopeCanonicalBytes),
        max_single_marker_canonical_bytes: at(SnapshotBound::SingleMarkerCanonicalBytes),
        max_traversal_units: at(SnapshotBound::TraversalUnits),
    }
}

/// The first-over case of the Snapshot's single-marker bound, which no
/// marker frame reaches (D15:890, Decision 015-219).
const SINGLE_MARKER: &str = "015-entry-snapshot-single-marker-exceeded";

/// The cases of the `bootstrapOnly.snapshot` bounds and the host-only marker
/// reasons, each programmatic-only where its Snapshot holds a marker no file
/// spells (D15:3235). For each bound the storefront's tree reaches, a case
/// one below its count, whose Snapshot holds the terminal marker at the first
/// overrun (D15:868, Decision 015-199), and one at it, paired; for
/// `maxSingleMarkerCanonicalBytes`, which no marker frame reaches, only a
/// case at its minimum whose terminal marker names it in place of the last
/// node (D15:890, Decision 015-219); for `maxRejectedMarkers`, a Snapshot
/// whose default locale and first requested locale are markers, one below
/// and at its two; and for each host-only reason, the default locale as that
/// marker.
fn snapshot_cases(constructed: &ConstructedResolver, storefront: &Storefront) -> Vec<Case> {
    let tree = node(&storefront.config);
    let counted = SnapshotCounts::of(&tree).by_bound();
    let only = || Side::Unpaired("programmatic-entry-snapshot");
    let decisions: &[&str] = &["015-114", "015-199", "015-202"];
    let mut cases = Vec::new();
    for (bound, exceeded, at_bound, check) in &SNAPSHOT_BOUNDS {
        let count = counted
            .iter()
            .find(|(each, _)| each == bound)
            .map(|&(_, count)| count)
            .expect("each bound is counted");
        let name = bound.id().name;
        let (limit, first) = first_over(&tree, *bound, count);
        let over = Storefront::new().with_bootstrap("snapshot", name, limit);
        cases.push(Case {
            id: exceeded,
            common: over.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&first)),
            decisions,
            checks: std::slice::from_ref(check),
            relations: Vec::new(),
        });
        let at = Storefront::new().with_bootstrap("snapshot", name, count);
        cases.push(Case {
            id: at_bound,
            common: at.common(constructed),
            file: Side::Paired(at.file()),
            programmatic: Side::Paired(at.programmatic()),
            decisions,
            checks: &[],
            relations: Vec::new(),
        });
    }
    // No marker frame reaches the single-marker bound's minimum, so no
    // Snapshot sits exactly at it; a terminal marker that names the bound at
    // its minimum, its witness one past it, in place of the configuration's
    // last node, `schemaVersion`'s value, is still admitted (D15:868).
    let single = SnapshotBound::SingleMarkerCanonicalBytes;
    let minimum = BootstrapLimits::MINIMUM
        .snapshot
        .max_single_marker_canonical_bytes
        .get();
    let named = place(
        tree.clone(),
        &[Slot::Member("schemaVersion".to_owned())],
        Node::Marker(Marker::BootstrapLimitExceeded {
            bound: single,
            witness: minimum + 1,
        }),
    )
    .expect("the configuration ends in its schema version");
    let at_minimum = Storefront::new().with_bootstrap("snapshot", single.id().name, minimum);
    cases.push(Case {
        id: SINGLE_MARKER,
        common: at_minimum.common(constructed),
        file: only(),
        programmatic: Side::Paired(snapshot_entry(&named)),
        decisions: &["015-114", "015-199", "015-202", "015-219"],
        checks: &["entry.input.within-snapshot-single-marker-canonical-bytes"],
        relations: Vec::new(),
    });
    let two = mark(
        mark(tree, &DEFAULT, MarkerReason::UnsupportedType),
        &FIRST_REQUESTED,
        MarkerReason::UnsupportedType,
    );
    let (limit, first) = first_over(&two, SnapshotBound::RejectedMarkers, 2);
    for (id, limit, submitted, checks) in [
        (
            "015-entry-snapshot-markers-exceeded",
            limit,
            first,
            &[
                "entry.input.json-compatible",
                "entry.input.within-snapshot-rejected-markers",
            ][..],
        ),
        (
            "015-entry-snapshot-markers-at-bound",
            2,
            two,
            &["entry.input.json-compatible"][..],
        ),
    ] {
        let bounded = Storefront::new().with_bootstrap("snapshot", "maxRejectedMarkers", limit);
        cases.push(Case {
            id,
            common: bounded.common(constructed),
            file: only(),
            programmatic: Side::Paired(snapshot_entry(&submitted)),
            decisions: &["015-098", "015-114", "015-199"],
            checks,
            relations: Vec::new(),
        });
    }
    let common = storefront.common(constructed);
    for (reason, id) in &HOST_MARKERS {
        cases.push(Case {
            id,
            common: common.clone(),
            file: only(),
            programmatic: Side::Paired(storefront.marked(*reason)),
            decisions: &["015-098", "015-202"],
            checks: &["entry.input.json-compatible"],
            relations: Vec::new(),
        });
    }
    cases
}

#[cfg(test)]
mod tests {
    use super::super::all;
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::conformance::resolution::Resolved;
    use crate::construction::resolver::committed;

    /// No marker frames as long as the mandatory minimum of
    /// `maxSingleMarkerCanonicalBytes`: neither an ordinary marker of any
    /// reason nor a terminal marker of any bound with the widest witness, so
    /// no Snapshot has a marker frame exactly at that bound, and the bound has
    /// no exact-bound case (D15:890, 3406, Decision 015-219).
    #[test]
    fn no_marker_frame_reaches_the_single_marker_minimum() {
        let frame =
            |marker| SnapshotCounts::of(&Node::Marker(marker)).single_marker_canonical_bytes;
        let ordinary = MarkerReason::ALL.map(|reason| frame(Marker::Rejected(reason)));
        let terminal = SnapshotBound::ALL.map(|bound| {
            frame(Marker::BootstrapLimitExceeded {
                bound,
                witness: u64::MAX,
            })
        });
        assert_eq!(ordinary.into_iter().max(), Some(37));
        assert_eq!(terminal.into_iter().max(), Some(120));
        let minimum = BootstrapLimits::MINIMUM
            .snapshot
            .max_single_marker_canonical_bytes
            .get();
        assert!(ordinary
            .into_iter()
            .chain(terminal)
            .all(|bytes| bytes < minimum));
    }

    /// The entry cases do what their IDs say. A first-over case's entry
    /// reports its bound one below what the storefront's file counts, and
    /// only the file stops for a raw-input bound; an exact-bound case's
    /// entries are checked; the repeated member is refused for the file; and
    /// each spoiled value is refused for the same reason on both sides
    /// (D15:2290, 3406).
    #[test]
    fn each_entry_case_bounds_or_spoils_what_its_id_says() {
        let counted = counts(&Storefront::new().bytes());
        let value = counted.value;
        let raw = RAW_BOUNDS
            .iter()
            .zip([counted.file_bytes, counted.parser_tokens])
            .map(|(bound, count)| (bound, count, true));
        let root = ROOT_BOUNDS
            .iter()
            .zip([
                value.nodes,
                value.depth,
                value.collection_entries,
                value.total_string_bytes,
                value.single_string_bytes,
            ])
            .map(|(bound, count)| (bound, count, false));
        let first = |done: &Resolved| findings(&done.outcome).first().copied().cloned();
        for ((name, exceeded, at_bound, check), count, file_only) in raw.chain(root) {
            for (side, done) in &run_of(exceeded).1 {
                if file_only && *side == "programmatic" {
                    assert_eq!(done.outcome["outcome"], "checked", "{exceeded}");
                    assert!(first(done).is_none(), "{exceeded}");
                    continue;
                }
                assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}/{side}");
                let finding = first(done).unwrap();
                assert_eq!(finding["key"]["check"], *check, "{exceeded}/{side}");
                let details = &finding["details"];
                assert!(
                    details["bound"].as_str().unwrap().ends_with(name),
                    "{exceeded}/{side}"
                );
                assert_eq!(
                    details["limit"],
                    (count - 1).to_string(),
                    "{exceeded}/{side}"
                );
            }
            for (side, done) in &run_of(at_bound).1 {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
                assert!(first(done).is_none(), "{at_bound}/{side}");
            }
        }
        let (_, done) = run_of("015-entry-member-duplicate");
        let finding = first(&done[0].1).unwrap();
        assert_eq!(finding["key"]["check"], "entry.input.unique-members");
        for (id, reason) in [
            (
                "015-entry-number-not-portable",
                MarkerReason::NonPortableNumber,
            ),
            ("015-entry-string-not-unicode", MarkerReason::InvalidUnicode),
        ] {
            for (side, done) in &run_of(id).1 {
                let finding = first(done).unwrap();
                assert_eq!(
                    finding["key"]["check"], "entry.input.json-compatible",
                    "{id}"
                );
                assert_eq!(finding["details"]["reason"], reason.id(), "{id}/{side}");
            }
        }
        // A Snapshot bound stops only the programmatic entry, whose Snapshot
        // holds the terminal marker; at the bound, both entries are checked.
        let tree = node(&Storefront::new().config);
        let counted = SnapshotCounts::of(&tree).by_bound();
        for (bound, exceeded, at_bound, check) in &SNAPSHOT_BOUNDS {
            let count = counted.iter().find(|(each, _)| each == bound).unwrap().1;
            let (limit, _) = first_over(&tree, *bound, count);
            if *bound != SnapshotBound::EnvelopeCanonicalBytes {
                assert_eq!(limit, count - 1, "{exceeded}");
            }
            let (_, done) = run_of(exceeded);
            assert_eq!(done.len(), 1, "{exceeded}");
            let (side, done) = &done[0];
            assert_eq!(*side, "programmatic", "{exceeded}");
            assert_eq!(done.outcome["outcome"], "blocked", "{exceeded}");
            let finding = first(done).unwrap();
            assert_eq!(finding["key"]["check"], *check, "{exceeded}");
            assert_eq!(finding["details"]["bound"], bound.path(), "{exceeded}");
            assert_eq!(finding["details"]["limit"], limit.to_string(), "{exceeded}");
            for (side, done) in &run_of(at_bound).1 {
                assert_eq!(done.outcome["outcome"], "checked", "{at_bound}/{side}");
                assert!(first(done).is_none(), "{at_bound}/{side}");
            }
        }
        // Two ordinary markers past a limit of one, and at a limit of two,
        // where only the markers' own Finding stays.
        let reported = |id: &str| -> Vec<Value> {
            let (_, done) = run_of(id);
            findings(&done[0].1.outcome)
                .into_iter()
                .map(|finding| finding["key"]["check"].clone())
                .collect()
        };
        let markers = reported("015-entry-snapshot-markers-exceeded");
        assert!(markers.contains(&json!("entry.input.within-snapshot-rejected-markers")));
        assert!(markers.contains(&json!("entry.input.json-compatible")));
        let markers = reported("015-entry-snapshot-markers-at-bound");
        assert!(markers
            .iter()
            .all(|check| check == "entry.input.json-compatible"));
        assert!(!markers.is_empty());
        // A terminal marker that names the single-marker bound at its
        // minimum is admitted, and the bound's check reports it with the
        // witness one past the minimum.
        let (_, done) = run_of(SINGLE_MARKER);
        assert_eq!(done.len(), 1);
        let (side, done) = &done[0];
        assert_eq!(*side, "programmatic");
        assert_eq!(done.outcome["outcome"], "blocked");
        let finding = first(done).unwrap();
        assert_eq!(
            finding["key"]["check"],
            "entry.input.within-snapshot-single-marker-canonical-bytes"
        );
        let bound = SnapshotBound::SingleMarkerCanonicalBytes;
        let minimum = BootstrapLimits::MINIMUM
            .snapshot
            .max_single_marker_canonical_bytes
            .get();
        assert_eq!(finding["details"]["bound"], bound.path());
        assert_eq!(finding["details"]["limit"], minimum.to_string());
        assert_eq!(finding["details"]["actual"], (minimum + 1).to_string());
        // The marker stands in place of the configuration's last node,
        // `schemaVersion`'s value, so the root keeps all its members.
        let (case, _) = run_of(SINGLE_MARKER);
        let Side::Paired(input) = &case.programmatic else {
            panic!("{SINGLE_MARKER} submits its programmatic entry");
        };
        let root = &input["configuration-programmatic"]["input"]["snapshot"]["snapshot"]["object"];
        let keys: Vec<&str> = root
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member[0].as_str().unwrap())
            .collect();
        assert_eq!(keys, ["$schema", "profiles", "schemaVersion"]);
        assert_eq!(root[2][1]["marker"]["boundPath"], bound.path());
        assert_eq!(root[2][1]["marker"]["witness"], (minimum + 1).to_string());
        // Each host-only marker is refused for its own reason.
        for (reason, id) in &HOST_MARKERS {
            let (_, done) = run_of(id);
            let finding = first(&done[0].1).unwrap();
            assert_eq!(finding["details"]["reason"], reason.id(), "{id}");
        }
    }

    /// A programmatic-only case names the reason its programmatic entry is
    /// programmatic-only: its Snapshot holds a marker no file spells, an
    /// ordinary one or the terminal one of a `bootstrapOnly.snapshot` bound
    /// (D15:3235).
    #[test]
    fn a_programmatic_only_case_names_why_its_programmatic_entry_is_programmatic_only() {
        fn holds_marker(node: &Value) -> bool {
            match node {
                Value::Object(members) => {
                    members.contains_key("marker") || members.values().any(holds_marker)
                }
                Value::Array(items) => items.iter().any(holds_marker),
                _ => false,
            }
        }
        let mut programmatic_only = 0;
        for case in all(committed()) {
            let (Side::Unpaired(reason), Side::Paired(programmatic)) =
                (&case.file, &case.programmatic)
            else {
                continue;
            };
            programmatic_only += 1;
            assert_eq!(*reason, "programmatic-entry-snapshot", "{}", case.id);
            let snapshot = &programmatic["configuration-programmatic"]["input"]["snapshot"];
            assert!(holds_marker(&snapshot["snapshot"]), "{}", case.id);
        }
        assert_eq!(
            programmatic_only,
            SNAPSHOT_BOUNDS.len() + 1 + 2 + HOST_MARKERS.len()
        );
    }
}
