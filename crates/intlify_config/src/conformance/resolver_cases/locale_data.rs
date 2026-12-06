// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Resolver Cases of the canonicalization data, which Phase 5 reads
//! under the capability's `bootstrapOnly` `localeData` bounds and admits
//! against the `locale-canonicalization` slot.
//!
//! For each bound, the capability alone sets it one below what the
//! storefront's data counts and at it. The
//! reader counts the manifest's payload entries, the marker payloads'
//! compact bytes, and the conformance payload's validity groups, codes,
//! extension keys, types, corrections, and the work over them, each exactly;
//! a payload's declared length is checked on its own, so past the bound it
//! reports the first-over witness. The generator reads
//! each exact count from the Finding a limit of one reports, and a payload's
//! declared length from its file.
//!
//! Each of the data's reads refuses other data as
//! `project-profile-locale-data-not-admitted`: a manifest whose
//! integrity does not hold, or that names a payload the data does not
//! supply; a markers payload that is no ICU4X 2.2 blob, or
//! that the manifest gives another provider schema, and a conformance
//! payload that is no canonical JSON text; a dataset whose
//! semantic digest differs; and an intact artifact of another
//! specification or of another dataset than the slot admits. A
//! case that changes the manifest seals it again, but for the integrity's
//! case, so that only its own failure stands. The files a case submits that
//! the committed artifact does not hold are in its own directory
//! ([`bodies`]).
//!
//! Each case changes only the capability or the data, common inputs, so
//! each is paired.

use std::iter::once;

use intlify_locale_icu4x::{FileDigest, LocaleCanonicalizationDataArtifact};
use serde_json::{json, Map, Value};

use crate::construction::resolver::ConstructedResolver;
use crate::resolver::origin::SafeOriginKind;

use super::super::resolution::resolved;
use super::{
    data_bodies, data_files, identity, paired, reference, Case, Side, Storefront, FIXTURES,
    MANIFEST, PAYLOADS,
};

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

/// The data's reads, each refusing other data.
const MANIFEST_INTACT: &str = "specification.locale-data.manifest-intact";
const MARKERS_READABLE: &str = "specification.locale-data.markers-readable";
const CONFORMANCE_READABLE: &str = "specification.locale-data.conformance-readable";
const DATASET_INTACT: &str = "specification.locale-data.dataset-intact";
const MATCHING: &str = "specification.locale-data.matching";

/// The reference adapter's fixture artifact, each file by its name: revision
/// "0"'s specification over a small test dataset, which is not the dataset
/// that specification admits.
const OTHER: [(&str, &[u8]); 3] = [
    (
        "manifest.json",
        include_bytes!("../../../../intlify_locale_icu4x/fixtures/artifact/manifest-narrow.json"),
    ),
    (
        "conformance.json",
        include_bytes!("../../../../intlify_locale_icu4x/fixtures/artifact/conformance.json"),
    ),
    (
        "markers-narrow.postcard",
        include_bytes!(
            "../../../../intlify_locale_icu4x/fixtures/artifact/markers-narrow.postcard"
        ),
    ),
];

/// How a read case's data differs from the committed artifact.
#[derive(Clone, Copy)]
enum Altered {
    /// The manifest as the function changes it, not sealed again.
    Unsealed(fn(&mut Value)),
    /// The manifest as the function changes it, sealed again.
    Sealed(fn(&mut Value)),
    /// Without the payload at the address.
    Missing(&'static str),
    /// The payload at the index, in role order, replaced by the bytes, whose
    /// length and digest the manifest, sealed again, names.
    Payload(usize, &'static [u8]),
    /// The payload at the index, in role order, without its last byte, beside
    /// the committed manifest.
    Shortened(usize),
    /// The reference adapter's fixture artifact.
    Other,
}

impl Altered {
    /// The data's files, each by its name: the manifest, then each payload
    /// by the address the data supplies it at.
    fn files(self) -> Vec<(&'static str, Vec<u8>)> {
        let committed = PAYLOADS
            .iter()
            .map(|&(address, bytes)| (address, bytes.to_vec()));
        let manifest = || -> Value {
            serde_json::from_slice(MANIFEST).expect("the committed manifest is JSON")
        };
        match self {
            Self::Unsealed(change) => {
                let mut value = manifest();
                change(&mut value);
                let bytes = serde_json::to_vec(&value).expect("a JSON value encodes");
                once(("manifest.json", bytes)).chain(committed).collect()
            }
            Self::Sealed(change) => {
                let mut value = manifest();
                change(&mut value);
                once(("manifest.json", sealed(value)))
                    .chain(committed)
                    .collect()
            }
            Self::Missing(address) => once(("manifest.json", MANIFEST.to_vec()))
                .chain(committed.filter(|&(name, _)| name != address))
                .collect(),
            Self::Payload(index, bytes) => {
                let mut value = manifest();
                value["payloads"][index]["byteLength"] = json!(bytes.len().to_string());
                value["payloads"][index]["digest"] = json!(FileDigest::of(bytes).as_str());
                let replaced = committed.map(|(name, kept)| {
                    let replacing = name == PAYLOADS[index].0;
                    (name, if replacing { bytes.to_vec() } else { kept })
                });
                once(("manifest.json", sealed(value)))
                    .chain(replaced)
                    .collect()
            }
            Self::Shortened(index) => once(("manifest.json", MANIFEST.to_vec()))
                .chain(committed.map(|(name, mut kept)| {
                    if name == PAYLOADS[index].0 {
                        kept.pop();
                    }
                    (name, kept)
                }))
                .collect(),
            Self::Other => OTHER
                .iter()
                .map(|&(name, bytes)| (name, bytes.to_vec()))
                .collect(),
        }
    }
}

/// The manifest `value`, sealed again.
fn sealed(value: Value) -> Vec<u8> {
    let manifest = serde_json::from_value::<LocaleCanonicalizationDataArtifact>(value)
        .expect("the changed manifest keeps its closed form")
        .seal()
        .expect("a manifest seals");
    serde_json::to_vec(&manifest).expect("a manifest encodes")
}

/// One read case: its ID, the check it is refused for, and its data.
type Read = (&'static str, &'static str, Altered);

/// The read cases, in the order of their checks.
static READS: [Read; 10] = [
    (
        "015-locale-data-integrity-invalid",
        MANIFEST_INTACT,
        Altered::Unsealed(|manifest| {
            manifest["integrityDigest"] = json!(format!("sha256:{}", "e".repeat(64)));
        }),
    ),
    (
        "015-locale-data-payload-missing",
        MANIFEST_INTACT,
        Altered::Missing("markers.postcard"),
    ),
    (
        "015-locale-data-conformance-missing",
        MANIFEST_INTACT,
        Altered::Missing("conformance.json"),
    ),
    (
        "015-locale-data-markers-truncated",
        MANIFEST_INTACT,
        Altered::Shortened(1),
    ),
    (
        "015-locale-data-markers-unreadable",
        MARKERS_READABLE,
        Altered::Payload(1, b"not a marker blob"),
    ),
    (
        "015-locale-data-provider-schema-mismatch",
        MARKERS_READABLE,
        Altered::Sealed(|manifest| {
            manifest["payloads"][1]["format"]["revision"] = json!("2.3");
        }),
    ),
    (
        "015-locale-data-conformance-unreadable",
        CONFORMANCE_READABLE,
        Altered::Payload(0, b"not canonical JSON text"),
    ),
    (
        "015-locale-data-semantic-digest-mismatch",
        DATASET_INTACT,
        Altered::Sealed(|manifest| {
            manifest["dataset"]["semanticDigest"] = json!(format!("sha256:{}", "0".repeat(64)));
        }),
    ),
    (
        "015-locale-data-specification-mismatch",
        MATCHING,
        Altered::Sealed(|manifest| {
            manifest["specification"]["identity"] = json!("intlify-other-canonicalization");
        }),
    ),
    ("015-locale-data-dataset-mismatch", MATCHING, Altered::Other),
];

/// The suite path of the committed artifact's file holding `bytes`.
fn committed_path(bytes: &[u8]) -> Option<String> {
    data_files()
        .into_iter()
        .find(|&(_, committed)| committed == bytes)
        .map(|(path, _)| path)
}

/// The files of the read cases that the committed artifact does not hold,
/// each by its path in its case's own directory.
pub(super) fn bodies() -> Vec<(String, Vec<u8>)> {
    READS
        .iter()
        .flat_map(|&(id, _, altered)| {
            altered
                .files()
                .into_iter()
                .filter(|(_, bytes)| committed_path(bytes).is_none())
                .map(move |(name, bytes)| (format!("{FIXTURES}/{id}/{name}"), bytes))
        })
        .collect()
}

/// The storefront's common input submitting case `id`'s data `files`, the
/// manifest's first: each a reference to the committed artifact's file when
/// it holds the same bytes, else to the case's own.
fn submitting(
    constructed: &ConstructedResolver,
    storefront: &Storefront,
    id: &str,
    files: &[(&str, Vec<u8>)],
) -> Value {
    let referenced = |&(name, ref bytes): &(&str, Vec<u8>)| {
        let path = committed_path(bytes).unwrap_or_else(|| format!("{FIXTURES}/{id}/{name}"));
        reference(&path, bytes)
    };
    let (manifest, payloads) = files.split_first().expect("the data has a manifest");
    let mut common = storefront.common(constructed);
    common[SafeOriginKind::LocaleCanonicalizationData.id()]["input"] = json!({
        "manifest": referenced(manifest),
        "payloads": payloads
            .iter()
            .map(|file| (file.0.to_owned(), referenced(file)))
            .collect::<Map<_, _>>(),
    });
    common
}

/// The read cases on the resolver `constructed`.
fn reads(constructed: &ConstructedResolver) -> impl Iterator<Item = Case> + '_ {
    let storefront = Storefront::new();
    READS.iter().map(move |(id, check, altered)| Case {
        id,
        common: submitting(constructed, &storefront, id, &altered.files()),
        file: Side::Paired(storefront.file()),
        programmatic: Side::Paired(storefront.programmatic()),
        checks: std::slice::from_ref(check),
        relations: Vec::new(),
    })
}

/// The canonicalization data's cases on the resolver `constructed`: each
/// `localeData` bound's first-over and exact-bound cases, then each read's.
pub(super) fn cases(constructed: &ConstructedResolver) -> Vec<Case> {
    let mut cases = Vec::new();
    for &(name, exceeded, at_bound, checks, how) in &BOUNDED {
        let count = count(constructed, name, checks[0], how);
        let over = bounded(name, count - 1);
        cases.push(paired(constructed, exceeded, &over, checks));
        let at = bounded(name, count);
        cases.push(paired(constructed, at_bound, &at, &[]));
    }
    cases.extend(reads(constructed));
    cases
}

#[cfg(test)]
mod tests {
    use super::super::tests::{findings, run_of};
    use super::*;
    use crate::construction::resolver::committed;

    /// Each `localeData` first-over case is refused for its bound one past
    /// the limit, counted exactly but for a payload's declared length, which
    /// reports the first-over witness; each exact-bound case is checked.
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

    /// Each read case is refused for its one check, on both sides, as data
    /// that is not admitted.
    #[test]
    fn each_read_case_is_refused_for_its_check() {
        for (id, check, _) in &READS {
            let (_, done) = run_of(id);
            assert_eq!(done.len(), 2, "{id}");
            for (side, done) in done {
                assert_eq!(done.outcome["outcome"], "blocked", "{id}/{side}");
                let reported = findings(&done.outcome);
                assert_eq!(reported.len(), 1, "{id}/{side}");
                let key = &reported[0]["key"];
                assert_eq!(key["check"], *check, "{id}/{side}");
                assert_eq!(
                    key["code"], "project-profile-locale-data-not-admitted",
                    "{id}/{side}"
                );
            }
        }
    }

    /// A read case's own files are only those the committed artifact does
    /// not hold: the manifest it changes, with the payload it replaces, the
    /// payload it shortens, or the other artifact's three, and none when it
    /// only leaves a payload out.
    #[test]
    fn a_read_case_holds_only_the_files_it_changes() {
        let bodies = bodies();
        let own = |id: &str| -> Vec<&str> {
            let directory = format!("{FIXTURES}/{id}/");
            bodies
                .iter()
                .filter_map(|(path, _)| path.strip_prefix(directory.as_str()))
                .collect()
        };
        let expected: [(&str, &[&str]); 10] = [
            ("015-locale-data-integrity-invalid", &["manifest.json"]),
            ("015-locale-data-payload-missing", &[]),
            ("015-locale-data-conformance-missing", &[]),
            ("015-locale-data-markers-truncated", &["markers.postcard"]),
            (
                "015-locale-data-markers-unreadable",
                &["manifest.json", "markers.postcard"],
            ),
            (
                "015-locale-data-provider-schema-mismatch",
                &["manifest.json"],
            ),
            (
                "015-locale-data-conformance-unreadable",
                &["manifest.json", "conformance.json"],
            ),
            (
                "015-locale-data-semantic-digest-mismatch",
                &["manifest.json"],
            ),
            ("015-locale-data-specification-mismatch", &["manifest.json"]),
            (
                "015-locale-data-dataset-mismatch",
                &[
                    "manifest.json",
                    "conformance.json",
                    "markers-narrow.postcard",
                ],
            ),
        ];
        for (id, files) in expected {
            assert_eq!(own(id), files, "{id}");
        }
        assert_eq!(
            bodies.len(),
            expected.iter().map(|(_, files)| files.len()).sum::<usize>()
        );
    }

    /// A shortened payload keeps the committed manifest and every other
    /// payload, and loses its last byte alone; without the conformance
    /// payload, no locale is canonicalized, so each spelling's check waits.
    #[test]
    fn a_shortened_or_missing_payload_keeps_the_rest() {
        let files = Altered::Shortened(1).files();
        assert_eq!(files[0], ("manifest.json", MANIFEST.to_vec()));
        assert_eq!(files[1], (PAYLOADS[0].0, PAYLOADS[0].1.to_vec()));
        let (name, bytes) = &files[2];
        assert_eq!(*name, PAYLOADS[1].0);
        assert_eq!(bytes[..], PAYLOADS[1].1[..PAYLOADS[1].1.len() - 1]);
        for side in ["file", "programmatic"] {
            let (_, done) = run_of("015-locale-data-conformance-missing");
            let (_, done) = done.iter().find(|(own, _)| *own == side).unwrap();
            let canonical = done.outcome["resolutionEvidence"]["shared"]["evaluationStatus"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|row| {
                    row["owner"]["check"]
                        .as_str()
                        .is_some_and(|check| check.ends_with(".canonical"))
                })
                .collect::<Vec<_>>();
            assert!(!canonical.is_empty(), "{side}");
            assert!(canonical
                .iter()
                .all(|row| row["record"]["state"] == "not-evaluated"));
        }
    }

    /// The case without the conformance payload leaves out that payload
    /// alone: the markers payload is still submitted.
    #[test]
    fn the_conformance_missing_case_leaves_out_its_payload_alone() {
        let (case, _) = run_of("015-locale-data-conformance-missing");
        let payloads = case.common[SafeOriginKind::LocaleCanonicalizationData.id()]["input"]
            ["payloads"]
            .as_object()
            .unwrap();
        assert!(!payloads.contains_key("conformance.json"));
        assert!(payloads.contains_key("markers.postcard"));
    }
}
