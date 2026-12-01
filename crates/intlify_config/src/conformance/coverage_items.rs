// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Coverage inventory items each manifest names in its
//! `traceability.coverageItemIds` (D15:3457, 3463).
//!
//! An entry is an inventory item's ID, `015-COV-NNN`, or, for an item with
//! several owners, the ID of the part the manifest verifies,
//! `015-COV-NNN/<owner>` with the manifest's verification owner. A
//! conditional obligation names exactly the items and parts its row of the
//! obligation table names (D15:3378). The report traces each item through
//! the manifests that name it; a manifest this table leaves out names no
//! item yet.

/// The items and parts each obligation's row names, in the row's order,
/// the rows in the order of the obligation table.
const OBLIGATIONS: [(&str, &[&str]); 19] = [
    ("015-XV-001", &["015-COV-114"]),
    ("015-XV-002", &["015-COV-169"]),
    ("015-AD-001", &["015-COV-083"]),
    ("015-AD-002", &["015-COV-158"]),
    ("015-AD-003", &["015-COV-198", "015-COV-200", "015-COV-202"]),
    ("015-AD-004", &["015-COV-145"]),
    ("015-HV-001", &["015-COV-266"]),
    ("015-HV-002", &["015-COV-279"]),
    ("015-HV-003", &["015-COV-326/016"]),
    ("015-HV-004", &["015-COV-300", "015-COV-344/019"]),
    (
        "015-HV-005",
        &[
            "015-COV-219/020",
            "015-COV-228/020",
            "015-COV-231/020",
            "015-COV-234/020",
            "015-COV-236/020",
            "015-COV-313/020",
            "015-COV-326/020",
            "015-COV-341/020",
            "015-COV-343",
            "015-COV-344/020",
        ],
    ),
    ("015-HV-006", &["015-COV-326/021"]),
    (
        "015-HV-007",
        &[
            "015-COV-234/022",
            "015-COV-296/022",
            "015-COV-298/022",
            "015-COV-313/022",
            "015-COV-314",
            "015-COV-325",
        ],
    ),
    ("015-HV-008", &["015-COV-283/023"]),
    (
        "015-HV-009",
        &[
            "015-COV-219/024",
            "015-COV-229/024",
            "015-COV-231/024",
            "015-COV-236/024",
            "015-COV-283/024",
            "015-COV-338/024",
            "015-COV-341/024",
            "015-COV-342/024",
            "015-COV-344/024",
        ],
    ),
    (
        "015-HV-010",
        &[
            "015-COV-219/025",
            "015-COV-231/025",
            "015-COV-232",
            "015-COV-233/025",
            "015-COV-234/025",
            "015-COV-295/025",
            "015-COV-326/025",
            "015-COV-341/025",
            "015-COV-342/025",
            "015-COV-344/025",
        ],
    ),
    (
        "015-HV-011",
        &[
            "015-COV-229/026",
            "015-COV-230/026",
            "015-COV-231/026",
            "015-COV-233/026",
            "015-COV-236/026",
        ],
    ),
    ("015-HV-012", &["015-COV-283/027"]),
    ("015-HV-013", &["015-COV-228/030", "015-COV-230/030"]),
];

/// The items and parts each case covers, for the cases mapped so far, in
/// ascending unsigned byte order of their IDs.
const CASES: [(&str, &[&str]); 1] = [("015-locale-default-not-in-project", &["015-COV-245"])];

/// The items and parts the manifest `id` covers, in the order its
/// `traceability.coverageItemIds` lists them: an obligation's are its
/// row's, and a case's those it is mapped to.
pub(crate) fn of(id: &str) -> &'static [&'static str] {
    OBLIGATIONS
        .iter()
        .chain(&CASES)
        .find(|(of, _)| *of == id)
        .map_or(&[], |(_, items)| items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::conformance::case::OBLIGATIONS as ROWS;

    #[test]
    fn each_obligation_row_has_its_items_and_nothing_else_does() {
        let ids = ROWS.iter().map(|(id, ..)| *id).collect::<Vec<_>>();
        let listed = OBLIGATIONS.iter().map(|(id, _)| *id).collect::<Vec<_>>();
        assert_eq!(listed, ids);
        for (id, items) in OBLIGATIONS {
            assert!(!items.is_empty(), "{id}");
            assert_eq!(of(id), items);
        }
        assert_eq!(of("015-locale-default-not-in-project"), ["015-COV-245"]);
        assert!(of("015-locale-requested-empty").is_empty());
        assert!(of("015-XV-999").is_empty());
    }

    #[test]
    fn every_manifest_names_the_items_its_table_gives_it() {
        let mut manifests = 0;
        for file in crate::conformance::index::written::suite() {
            if !file.path.starts_with("cases/") {
                continue;
            }
            let manifest: serde_json::Value = serde_json::from_slice(&file.bytes).unwrap();
            let id = manifest["id"].as_str().unwrap();
            assert_eq!(
                manifest["traceability"]["coverageItemIds"],
                serde_json::json!(of(id)),
                "{id}"
            );
            manifests += 1;
        }
        assert!(manifests > 0);
    }

    #[test]
    fn each_manifest_the_tables_name_is_in_the_committed_suite() {
        let index: serde_json::Value =
            serde_json::from_str(include_str!("../../conformance/suite-index-v0.json")).unwrap();
        let ids = index
            .as_object()
            .unwrap()
            .values()
            .filter_map(serde_json::Value::as_array)
            .flatten()
            .filter_map(|entry| entry["id"].as_str())
            .collect::<Vec<_>>();
        for (id, _) in OBLIGATIONS.iter().chain(&CASES) {
            assert!(ids.contains(id), "{id}");
        }
        assert!(CASES.windows(2).all(|pair| pair[0].0 < pair[1].0));
    }
}
