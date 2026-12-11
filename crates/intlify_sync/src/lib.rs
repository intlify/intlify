// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Explicit localization synchronization of the first increment.
//!
//! The work set holds one work item for every message and requested locale
//! other than the source's that has no translation selected for exactly its
//! Intent ID and revision. It is derived from the current inputs every time,
//! never stored as truth.
//!
//! Exporting writes the work set as a request file: per item, only what a
//! translator may see, with an empty candidate to fill. Exporting dispatches
//! nothing and writes nothing to the Store. Importing a filled file is one
//! complete synchronization: the work set is derived again, each item is
//! answered by the entry with exactly its key, and only when every item has
//! a valid candidate and no entry is unsolicited are they all selected at
//! once. Text, order, or position in the file never associates an entry with
//! an item.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use intlify_authoring::OwnerIdentity;
use intlify_planning::{Requirement, Selections};
use intlify_store::{replace_file, validate_candidate, CandidateFailure, Store, Translation};
use serde::{Deserialize, Serialize};

const FORMAT: &str = "intlify-local-work-set";
const REVISION: &str = "0";
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// What synchronization needs to know about one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMessage {
    /// The Intent ID.
    pub intent_id: String,
    /// The Intent revision.
    pub revision: String,
    /// The message in its source locale, in MF2.
    pub mf2_source: String,
    /// Its canonical parameter names.
    pub parameters: Vec<String>,
    /// What the author said about it, if anything.
    pub description: Option<String>,
}

/// One work item, as the request file carries it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkItem {
    /// The Intent ID.
    pub intent_id: String,
    /// The Intent revision.
    pub intent_revision: String,
    /// The locale to translate into.
    pub locale: String,
    /// The source locale.
    pub source_locale: String,
    /// The message in the source locale, in MF2.
    pub source: String,
    /// The parameter names the translation has to use, exactly.
    pub parameters: Vec<String>,
    /// What the author said about the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The translation, in MF2; empty until filled.
    pub candidate: String,
}

impl WorkItem {
    fn requirement(&self) -> Requirement {
        Requirement {
            intent_id: self.intent_id.clone(),
            revision: self.intent_revision.clone(),
            locale: self.locale.clone(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WorkSetFile {
    format: String,
    revision: String,
    items: Vec<WorkItem>,
}

/// Why synchronization did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncFailure {
    /// The file system refused an operation on this path.
    Io(PathBuf, io::ErrorKind),
    /// The request file is not one.
    Unreadable(PathBuf, String),
    /// Some answers are missing, unsolicited, or invalid; nothing was
    /// selected.
    Rejected(Vec<Rejection>),
}

/// Why one entry or item was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// A work item has no entry.
    Missing(Requirement),
    /// An entry answers no current work item.
    Unsolicited(Requirement),
    /// An entry's candidate is not valid.
    Invalid(Requirement, CandidateFailure),
}

impl fmt::Display for SyncFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read or write {}: {kind}", path.display()),
            Self::Unreadable(path, reason) => write!(f, "{}: {reason}", path.display()),
            Self::Rejected(rejections) => {
                write!(
                    f,
                    "{} problem(s) in the filled work set, so nothing was imported:",
                    rejections.len()
                )?;
                for rejection in rejections {
                    let (requirement, reason) = match rejection {
                        Rejection::Missing(requirement) => {
                            (requirement, "no filled entry answers it".to_owned())
                        }
                        Rejection::Unsolicited(requirement) => (
                            requirement,
                            "the entry answers nothing that needs a translation now".to_owned(),
                        ),
                        Rejection::Invalid(requirement, failure) => {
                            (requirement, failure.to_string())
                        }
                    };
                    write!(
                        f,
                        "\n  {} in {} ({}): {reason}",
                        requirement.intent_id, requirement.locale, requirement.revision
                    )?;
                }
                Ok(())
            }
        }
    }
}

/// Derive the work set: every message in every requested locale other than
/// the source's without a translation selected for exactly it, in Intent ID
/// and locale order.
///
/// A translation counts only as a build would link it: a record that no
/// longer validates, or whose parameter names are not the message's, leaves
/// the message to translate again.
pub fn derive_work_set(
    messages: &[SourceMessage],
    requested: &[String],
    source_locale: &str,
    store: &Store,
) -> Vec<WorkItem> {
    let mut items = Vec::new();
    for locale in requested.iter().filter(|locale| *locale != source_locale) {
        for message in messages {
            let requirement = Requirement {
                intent_id: message.intent_id.clone(),
                revision: message.revision.clone(),
                locale: locale.clone(),
            };
            let linked = store
                .selected(&requirement)
                .is_some_and(|selection| selection.parameters == message.parameters);
            if !linked {
                items.push(WorkItem {
                    intent_id: message.intent_id.clone(),
                    intent_revision: message.revision.clone(),
                    locale: locale.clone(),
                    source_locale: source_locale.to_owned(),
                    source: message.mf2_source.clone(),
                    parameters: message.parameters.clone(),
                    description: message.description.clone(),
                    candidate: String::new(),
                });
            }
        }
    }
    items.sort_by(|left, right| {
        (&left.intent_id, &left.locale).cmp(&(&right.intent_id, &right.locale))
    });
    items
}

/// Write the work set as a request file; an empty work set removes it. The
/// file is replaced whole, so an import reading it never sees part of it.
pub fn export(path: &Path, items: &[WorkItem]) -> Result<(), SyncFailure> {
    if items.is_empty() {
        return match fs::remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                Err(SyncFailure::Io(path.to_owned(), error.kind()))
            }
            _ => Ok(()),
        };
    }
    let file = WorkSetFile {
        format: FORMAT.to_owned(),
        revision: REVISION.to_owned(),
        items: items.to_vec(),
    };
    let mut bytes = serde_json::to_vec_pretty(&file).expect("a work set serializes");
    bytes.push(b'\n');
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| SyncFailure::Io(parent.to_owned(), error.kind()))?;
    }
    replace_file(path, &bytes).map_err(|error| SyncFailure::Io(path.to_owned(), error.kind()))
}

/// Read a filled request file.
pub fn read_filled(path: &Path) -> Result<Vec<WorkItem>, SyncFailure> {
    let metadata =
        fs::metadata(path).map_err(|error| SyncFailure::Io(path.to_owned(), error.kind()))?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err(SyncFailure::Unreadable(
            path.to_owned(),
            "not a bounded regular file".to_owned(),
        ));
    }
    let bytes = fs::read(path).map_err(|error| SyncFailure::Io(path.to_owned(), error.kind()))?;
    let file: WorkSetFile = serde_json::from_slice(&bytes)
        .map_err(|error| SyncFailure::Unreadable(path.to_owned(), error.to_string()))?;
    if file.format != FORMAT || file.revision != REVISION {
        return Err(SyncFailure::Unreadable(
            path.to_owned(),
            format!("not a {FORMAT} file"),
        ));
    }
    Ok(file.items)
}

/// Answer the current work set from filled entries. Every item needs the
/// entry with exactly its key and a valid candidate, and every entry has to
/// answer an item; otherwise nothing is returned to select.
pub fn answer(
    owner: &OwnerIdentity,
    current: &[WorkItem],
    filled: &[WorkItem],
) -> Result<Vec<Translation>, SyncFailure> {
    let mut entries: BTreeMap<Requirement, &WorkItem> = BTreeMap::new();
    let mut rejections = Vec::new();
    for entry in filled {
        if entries.insert(entry.requirement(), entry).is_some() {
            rejections.push(Rejection::Unsolicited(entry.requirement()));
        }
    }
    let mut translations = Vec::with_capacity(current.len());
    for item in current {
        let requirement = item.requirement();
        match entries.remove(&requirement) {
            None => rejections.push(Rejection::Missing(requirement)),
            Some(entry) => match validate_candidate(owner, &item.parameters, &entry.candidate) {
                Ok(_) => translations.push(Translation {
                    intent_id: item.intent_id.clone(),
                    intent_revision: item.intent_revision.clone(),
                    definition_locale: item.locale.clone(),
                    mf2_source: entry.candidate.clone(),
                }),
                Err(failure) => rejections.push(Rejection::Invalid(requirement, failure)),
            },
        }
    }
    rejections.extend(entries.into_keys().map(Rejection::Unsolicited));
    if rejections.is_empty() {
        Ok(translations)
    } else {
        Err(SyncFailure::Rejected(rejections))
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::OwnerKind;

    use super::*;

    fn owner() -> OwnerIdentity {
        OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap()
    }

    fn message(id: &str, mf2: &str, parameters: &[&str]) -> SourceMessage {
        SourceMessage {
            intent_id: id.to_owned(),
            revision: format!("rev-{id}"),
            mf2_source: mf2.to_owned(),
            parameters: parameters.iter().map(|name| (*name).to_owned()).collect(),
            description: None,
        }
    }

    fn messages() -> Vec<SourceMessage> {
        vec![
            message("b", "Hello {$name}!", &["name"]),
            message("a", "{{Save}}", &[]),
        ]
    }

    fn locales() -> Vec<String> {
        vec!["en".to_owned(), "ja".to_owned()]
    }

    fn filled(items: &[WorkItem], answers: &[(&str, &str)]) -> Vec<WorkItem> {
        items
            .iter()
            .map(|item| WorkItem {
                candidate: answers
                    .iter()
                    .find(|(id, _)| *id == item.intent_id)
                    .map_or_else(String::new, |(_, text)| (*text).to_owned()),
                ..item.clone()
            })
            .collect()
    }

    #[test]
    fn the_work_set_is_every_untranslated_message_of_another_locale() {
        let mut store = Store::new(&owner());
        let items = derive_work_set(&messages(), &locales(), "en", &store);
        assert_eq!(
            items
                .iter()
                .map(|item| (item.intent_id.as_str(), item.locale.as_str()))
                .collect::<Vec<_>>(),
            [("a", "ja"), ("b", "ja")]
        );
        assert!(items.iter().all(|item| item.candidate.is_empty()));
        store.select([Translation {
            intent_id: "a".to_owned(),
            intent_revision: "rev-a".to_owned(),
            definition_locale: "ja".to_owned(),
            mf2_source: "保存".to_owned(),
        }]);
        let items = derive_work_set(&messages(), &locales(), "en", &store);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].intent_id, "b");
        // A translation of an older revision does not cover the current one.
        let mut changed = messages();
        changed[1].revision = "rev-a2".to_owned();
        assert_eq!(derive_work_set(&changed, &locales(), "en", &store).len(), 2);
    }

    #[test]
    fn a_record_a_build_cannot_link_is_work_again() {
        let mut store = Store::new(&owner());
        store.select([
            // No longer valid MF2.
            Translation {
                intent_id: "a".to_owned(),
                intent_revision: "rev-a".to_owned(),
                definition_locale: "ja".to_owned(),
                mf2_source: "{{保存".to_owned(),
            },
            // Another parameter name than the message's.
            Translation {
                intent_id: "b".to_owned(),
                intent_revision: "rev-b".to_owned(),
                definition_locale: "ja".to_owned(),
                mf2_source: "こんにちは、{$user}！".to_owned(),
            },
        ]);
        let items = derive_work_set(&messages(), &locales(), "en", &store);
        assert_eq!(
            items
                .iter()
                .map(|item| item.intent_id.as_str())
                .collect::<Vec<_>>(),
            ["a", "b"]
        );
        // Filled again, both items are answered.
        let answers = filled(&items, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        assert_eq!(answer(&owner(), &items, &answers).unwrap().len(), 2);
    }

    #[test]
    fn the_request_file_reads_back_and_an_empty_work_set_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let items = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        export(&path, &items).unwrap();
        assert_eq!(read_filled(&path).unwrap(), items);
        export(&path, &[]).unwrap();
        assert!(!path.exists());
        export(&path, &[]).unwrap();
    }

    #[test]
    fn a_complete_filled_work_set_answers_every_item() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut reversed = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        reversed.reverse();
        let translations = answer(&owner(), &current, &reversed).unwrap();
        assert_eq!(translations.len(), 2);
        assert_eq!(translations[0].intent_id, "a");
        assert_eq!(translations[0].mf2_source, "保存");
    }

    #[test]
    fn a_missing_unsolicited_or_invalid_answer_rejects_them_all() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        // An empty candidate.
        let rejected = answer(&owner(), &current, &filled(&current, &[("a", "保存")])).unwrap_err();
        assert!(
            matches!(&rejected, SyncFailure::Rejected(r) if matches!(r.as_slice(), [Rejection::Invalid(_, CandidateFailure::Empty)]))
        );
        // Another parameter name.
        let rejected = answer(
            &owner(),
            &current,
            &filled(&current, &[("a", "保存"), ("b", "こんにちは、{$user}！")]),
        )
        .unwrap_err();
        assert!(
            matches!(&rejected, SyncFailure::Rejected(r) if matches!(r.as_slice(), [Rejection::Invalid(_, CandidateFailure::Parameters { .. })]))
        );
        // An item without an entry, and an entry for an older revision.
        let mut stale = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        stale[1].intent_revision = "rev-old".to_owned();
        let SyncFailure::Rejected(rejections) = answer(&owner(), &current, &stale).unwrap_err()
        else {
            panic!("rejected");
        };
        assert_eq!(rejections.len(), 2);
        assert!(matches!(&rejections[0], Rejection::Missing(r) if r.intent_id == "b"));
        assert!(matches!(&rejections[1], Rejection::Unsolicited(r) if r.revision == "rev-old"));
        // The same key twice.
        let mut twice = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        twice.push(twice[0].clone());
        assert!(answer(&owner(), &current, &twice).is_err());
        assert!(rejected
            .to_string()
            .starts_with("1 problem(s) in the filled work set"));
    }
}
