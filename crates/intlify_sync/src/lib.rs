// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Explicit localization synchronization for the experimental workflow.
//!
//! The work set holds one work item for every message and requested locale
//! other than the source's that has no translation selected for exactly its
//! Intent ID and revision. It is derived from the current inputs every time,
//! never stored as truth.
//!
//! Exporting writes the work set as a request file: per item, only what a
//! translator may see, with an empty candidate to fill. The message is
//! written in the simplest MF2 that means the same, and where it is declared
//! and its source text come along as context, outside the item's key.
//! Exporting dispatches nothing and writes nothing to the Store.
//!
//! Importing a filled file is one complete synchronization: the work set is
//! derived again, each item is answered by the entry with exactly its key,
//! and only when every item has a valid candidate and no entry is
//! unsolicited are they all selected at once. Text, order, or position in
//! the file never associates an entry with an item; a rejection names an
//! item or entry by where its message is declared.

use std::collections::{btree_map, BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use intlify_authoring::{MessageProjection, OwnerIdentity};
use intlify_execution::Kind;
use intlify_planning::Requirement;
use intlify_store::{
    replace_file, validate_candidate, CandidateFailure, CandidateWarning, Store, Translation,
};
use serde::{Deserialize, Serialize};

const FORMAT: &str = "intlify-local-work-set";
const REVISION: &str = "0";
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

/// The most characters a rejection shows of one value of an item or entry.
const SHOWN_CHARS: usize = 80;

/// What synchronization needs to know about one message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceMessage {
    /// The Intent ID.
    pub intent_id: String,
    /// The Intent revision.
    pub revision: String,
    /// The definition its source declares.
    pub definition: MessageProjection,
    /// The same definition, in MF2.
    pub mf2_source: String,
    /// Its canonical parameter names.
    pub parameters: Vec<String>,
    /// The kind of each parameter, which the source message fixes.
    pub kinds: Vec<Kind>,
    /// What the author said about it, if anything.
    pub description: Option<String>,
    /// Where its text is shown, when it was recognized at a sink:
    /// `text-content`, or the name of an attribute such as `aria-label`.
    /// Explicit authoring carries none.
    pub usage: Option<String>,
    /// Where it is declared, as `path:line:column` below the project root.
    pub place: String,
    /// The declaration's source text, shortened.
    pub text: String,
    /// Whether a use assembles it into DOM nodes, so the open and close
    /// markup of a translation have to nest.
    pub assembled: bool,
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
    /// Where the message is declared, as `path:line:column` below the
    /// project root: context for whoever fills the file, never part of the
    /// item's key.
    #[serde(default)]
    pub place: String,
    /// The declaration's source text, shortened; context like `place`.
    #[serde(default)]
    pub text: String,
    /// Where the text is shown, when it was recognized at a sink:
    /// `text-content`, or the name of an attribute such as `aria-label`;
    /// context like `place`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<String>,
    /// The message in the source locale, in the simplest MF2 that means the
    /// same.
    pub source: String,
    /// The parameters the translation has to use, exactly, each with the
    /// kind of value it takes.
    pub parameters: Vec<Parameter>,
    /// What the author said about the message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The translation, in MF2; empty until filled.
    pub candidate: String,
}

/// One parameter of a work item.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Parameter {
    /// Its canonical name.
    pub name: String,
    /// The kind of value it takes: a translation may format a `number`
    /// parameter with `:number` or `:integer` and select on it, inserts a
    /// `text` parameter as it is or with `:string`, and inserts a
    /// `text-or-number` parameter by its value's type.
    pub kind: ParameterKind,
}

/// The kind of value a parameter takes, as the request file spells it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ParameterKind {
    /// A string.
    Text,
    /// A finite number.
    Number,
    /// A string or a finite number.
    #[serde(rename = "text-or-number")]
    TextOrNumber,
    /// An amount of money: a finite number with its currency.
    Amount,
    /// A date, a time, or both.
    #[serde(rename = "date-time")]
    DateTime,
}

impl From<Kind> for ParameterKind {
    fn from(kind: Kind) -> Self {
        match kind {
            Kind::Text => Self::Text,
            Kind::Number => Self::Number,
            Kind::TextOrNumber => Self::TextOrNumber,
            Kind::Amount => Self::Amount,
            Kind::DateTime => Self::DateTime,
        }
    }
}

impl From<ParameterKind> for Kind {
    fn from(kind: ParameterKind) -> Self {
        match kind {
            ParameterKind::Text => Self::Text,
            ParameterKind::Number => Self::Number,
            ParameterKind::TextOrNumber => Self::TextOrNumber,
            ParameterKind::Amount => Self::Amount,
            ParameterKind::DateTime => Self::DateTime,
        }
    }
}

impl WorkItem {
    /// The names of its parameters, in canonical order.
    fn names(&self) -> Vec<String> {
        self.parameters
            .iter()
            .map(|parameter| parameter.name.clone())
            .collect()
    }

    /// The kinds of its parameters, in canonical order.
    fn kinds(&self) -> Vec<Kind> {
        self.parameters
            .iter()
            .map(|parameter| parameter.kind.into())
            .collect()
    }

    fn requirement(&self) -> Requirement {
        Requirement {
            intent_id: self.intent_id.clone(),
            revision: self.intent_revision.clone(),
            locale: self.locale.clone(),
        }
    }

    fn subject(&self) -> Subject {
        Subject {
            requirement: self.requirement(),
            place: self.place.clone(),
            text: self.text.clone(),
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
    /// The work set would be larger than a request file may be read.
    TooLarge(PathBuf),
    /// Some answers are missing, unsolicited, or invalid; nothing was
    /// selected.
    Rejected(Vec<Rejection>),
}

/// Why one entry or item was rejected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Rejection {
    /// A work item has no entry.
    Missing(Subject),
    /// An entry answers no current work item.
    Unsolicited(Subject),
    /// An entry's candidate is not valid; the item it answers.
    Invalid(Subject, CandidateFailure),
}

/// The item or entry a rejection names: its key, and where its message is
/// declared as the work set or the filled file says, which may be empty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subject {
    /// The key.
    pub requirement: Requirement,
    /// Where the message is declared, as `path:line:column`.
    pub place: String,
    /// The declaration's source text, shortened.
    pub text: String,
}

impl fmt::Display for Subject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Requirement {
            intent_id,
            revision,
            locale,
        } = &self.requirement;
        if self.place.is_empty() {
            return write!(
                f,
                "{} in {} ({})",
                Shown(intent_id),
                Shown(locale),
                Shown(revision)
            );
        }
        write!(f, "{}", Shown(&self.place))?;
        if !self.text.is_empty() {
            write!(f, "  {}", Shown(&self.text))?;
        }
        write!(f, "  in {}", Shown(locale))
    }
}

/// One value of an item or entry, shown on one line of a diagnostic: its
/// control characters escaped, and cut short past [`SHOWN_CHARS`].
struct Shown<'a>(&'a str);

impl fmt::Display for Shown<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, c) in self.0.chars().enumerate() {
            if index == SHOWN_CHARS {
                return f.write_char('…');
            }
            if c.is_control() {
                write!(f, "{}", c.escape_default())?;
            } else {
                f.write_char(c)?;
            }
        }
        Ok(())
    }
}

impl fmt::Display for SyncFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read or write {}: {kind}", path.display()),
            Self::Unreadable(path, reason) => write!(f, "{}: {reason}", path.display()),
            Self::TooLarge(path) => write!(
                f,
                "{}: the file would be larger than the {MAX_FILE_BYTES} bytes a work set may hold",
                path.display()
            ),
            Self::Rejected(rejections) => {
                write!(
                    f,
                    "{} problem(s) in the filled work set, so nothing was imported:",
                    rejections.len()
                )?;
                for rejection in rejections {
                    let (subject, reason) = match rejection {
                        Rejection::Missing(subject) => {
                            (subject, "no filled entry answers it".to_owned())
                        }
                        Rejection::Unsolicited(subject) => (
                            subject,
                            "the entry answers nothing that needs a translation now".to_owned(),
                        ),
                        Rejection::Invalid(subject, failure) => (subject, failure.to_string()),
                    };
                    write!(f, "\n  {subject}: {reason}")?;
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
/// A translation counts only as a build would link and check it: a record
/// that no longer validates, whose parameter names are not the message's,
/// that a build would refuse against the source message, or whose markup
/// does not nest where a use now assembles the message, leaves the message
/// to translate again.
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
            let supplied = store.supply(
                &requirement,
                &message.mf2_source,
                &message.parameters,
                &message.kinds,
                message.assembled,
            );
            if supplied.is_err() {
                items.push(WorkItem {
                    intent_id: message.intent_id.clone(),
                    intent_revision: message.revision.clone(),
                    locale: locale.clone(),
                    source_locale: source_locale.to_owned(),
                    place: message.place.clone(),
                    text: message.text.clone(),
                    usage: message.usage.clone(),
                    source: simplest(&message.mf2_source).to_owned(),
                    parameters: message
                        .parameters
                        .iter()
                        .zip(&message.kinds)
                        .map(|(name, kind)| Parameter {
                            name: name.clone(),
                            kind: (*kind).into(),
                        })
                        .collect(),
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

/// What writing a work set again kept of the filled candidates of the one
/// before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    /// Filled candidates copied onto the item with exactly their key.
    pub kept: usize,
    /// Filled candidates whose key no item has any more: the message
    /// changed, was removed, or has a translation now.
    pub dropped: usize,
}

/// Copy onto each of `items` the candidate that the filled entry of
/// `previous` with exactly its key (Intent ID, revision, and locale) holds,
/// so that writing the work set again keeps what was filled. The first
/// filled entry of a key counts, as when the work set is answered; an empty
/// candidate is not filled.
pub fn keep_filled(items: &mut [WorkItem], previous: &[WorkItem]) -> Kept {
    let mut filled: BTreeMap<Requirement, &str> = BTreeMap::new();
    for entry in previous.iter().filter(|entry| !entry.candidate.is_empty()) {
        filled
            .entry(entry.requirement())
            .or_insert(entry.candidate.as_str());
    }
    let mut kept = 0;
    for item in items.iter_mut() {
        if let Some(candidate) = filled.remove(&item.requirement()) {
            candidate.clone_into(&mut item.candidate);
            kept += 1;
        }
    }
    Kept {
        kept,
        dropped: filled.len(),
    }
}

/// The simplest MF2 that means the same as `mf2`, a valid message: a quoted
/// pattern alone is written as the simple message it quotes, unless that
/// starts with whitespace, a bidirectional mark, or `.`, which a simple
/// message cannot start with.
fn simplest(mf2: &str) -> &str {
    let Some(pattern) = mf2
        .strip_prefix("{{")
        .and_then(|rest| rest.strip_suffix("}}"))
    else {
        return mf2;
    };
    match pattern.chars().next() {
        Some(first) if first == '.' || first.is_whitespace() || is_bidi_mark(first) => mf2,
        _ => pattern,
    }
}

/// Whether `c` is one of the bidirectional marks MF2 lets surround syntax.
const fn is_bidi_mark(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{2066}'..='\u{2069}'
    )
}

/// Write the work set as a request file; an empty work set removes it. The
/// file is replaced whole, so an import reading it never sees part of it,
/// and a work set larger than a request file may be read is not written.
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
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(SyncFailure::TooLarge(path.to_owned()));
    }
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

/// The translations a filled work set answers, with what each asks of a call
/// that its source does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The translations to select.
    pub translations: Vec<Translation>,
    /// Each item whose candidate asks something of a call, and what.
    pub warnings: Vec<(Subject, CandidateWarning)>,
}

/// Answer the current work set from filled entries. Every item needs the
/// entry with exactly its key and a valid candidate, and every entry has to
/// answer an item; otherwise nothing is returned to select. A candidate for
/// a message in `assembled`, the Intent IDs of the messages a current use
/// assembles into DOM nodes, also has to nest its open and close markup.
pub fn answer(
    owner: &OwnerIdentity,
    current: &[WorkItem],
    filled: &[WorkItem],
    assembled: &BTreeSet<String>,
) -> Result<Answer, SyncFailure> {
    let mut entries: BTreeMap<Requirement, &WorkItem> = BTreeMap::new();
    let mut rejections = Vec::new();
    for entry in filled {
        // The first entry with a key answers it; a later one is unsolicited.
        match entries.entry(entry.requirement()) {
            btree_map::Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            btree_map::Entry::Occupied(_) => {
                rejections.push(Rejection::Unsolicited(entry.subject()));
            }
        }
    }
    let mut translations = Vec::with_capacity(current.len());
    let mut warnings = Vec::new();
    for item in current {
        let requirement = item.requirement();
        match entries.remove(&requirement) {
            None => rejections.push(Rejection::Missing(item.subject())),
            Some(entry) => {
                match validate_candidate(
                    owner,
                    &item.source,
                    &item.names(),
                    &item.kinds(),
                    &entry.candidate,
                    assembled.contains(&item.intent_id),
                ) {
                    Ok(validated) => {
                        warnings.extend(
                            validated
                                .warnings
                                .into_iter()
                                .map(|warning| (item.subject(), warning)),
                        );
                        translations.push(Translation {
                            intent_id: item.intent_id.clone(),
                            intent_revision: item.intent_revision.clone(),
                            definition_locale: item.locale.clone(),
                            mf2_source: entry.candidate.clone(),
                        });
                    }
                    Err(failure) => rejections.push(Rejection::Invalid(item.subject(), failure)),
                }
            }
        }
    }
    rejections.extend(
        entries
            .into_values()
            .map(|entry| Rejection::Unsolicited(entry.subject())),
    );
    if rejections.is_empty() {
        Ok(Answer {
            translations,
            warnings,
        })
    } else {
        Err(SyncFailure::Rejected(rejections))
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::OwnerKind;
    use intlify_execution::Unsupported;

    use super::*;

    fn owner() -> OwnerIdentity {
        OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap()
    }

    fn message(id: &str, mf2: &str, parameters: &[&str]) -> SourceMessage {
        SourceMessage {
            intent_id: id.to_owned(),
            revision: format!("rev-{id}"),
            definition: serde_json::from_value(serde_json::json!({
                "declarations": [],
                "body": { "kind": "pattern", "parts": [] }
            }))
            .unwrap(),
            mf2_source: mf2.to_owned(),
            parameters: parameters.iter().map(|name| (*name).to_owned()).collect(),
            kinds: vec![Kind::Text; parameters.len()],
            description: None,
            usage: None,
            place: format!("src/{id}.ts:2:9"),
            text: format!("'{id}'"),
            assembled: false,
        }
    }

    fn subject(place: &str, text: &str) -> Subject {
        Subject {
            requirement: Requirement {
                intent_id: "a".to_owned(),
                revision: "rev-a".to_owned(),
                locale: "ja".to_owned(),
            },
            place: place.to_owned(),
            text: text.to_owned(),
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
        assert_eq!(
            answer(&owner(), &items, &answers, &BTreeSet::new())
                .unwrap()
                .translations
                .len(),
            2
        );
    }

    #[test]
    fn a_record_outside_the_profile_under_the_source_kinds_is_work_again() {
        let mut store = Store::new(&owner());
        // `name` is text in the source; the record formats it as a number.
        store.select([Translation {
            intent_id: "b".to_owned(),
            intent_revision: "rev-b".to_owned(),
            definition_locale: "ja".to_owned(),
            mf2_source: "{$name :number} さん".to_owned(),
        }]);
        let items = derive_work_set(&messages(), &locales(), "en", &store);
        assert!(items.iter().any(|item| item.intent_id == "b"));
    }

    #[test]
    fn a_record_a_build_would_refuse_against_its_source_is_work_again() {
        let mut counted = message(
            "c",
            ".input {$count :number select=ordinal}\n.match $count\none {{{$count}st}}\n* {{{$count}th}}",
            &["count"],
        );
        counted.kinds = vec![Kind::Number];
        let mut store = Store::new(&owner());
        // The record selects by plural categories where the source selects
        // by ordinal ones, which the build refuses.
        store.select([Translation {
            intent_id: "c".to_owned(),
            intent_revision: "rev-c".to_owned(),
            definition_locale: "ja".to_owned(),
            mf2_source: ".input {$count :number}\n.match $count\n* {{{$count} 番目}}".to_owned(),
        }]);
        let items = derive_work_set(&[counted], &locales(), "en", &store);
        assert_eq!(items.len(), 1);
    }

    #[test]
    fn a_record_whose_markup_a_use_now_assembles_without_nesting_is_work_again() {
        let mut help = message("h", "Read the {#link}guide{/link}.", &[]);
        let mut store = Store::new(&owner());
        store.select([Translation {
            intent_id: "h".to_owned(),
            intent_revision: "rev-h".to_owned(),
            definition_locale: "ja".to_owned(),
            mf2_source: "{/link}ガイド{#link}を読んでください。".to_owned(),
        }]);
        // Formatted to text only, the markup shows nothing, and the record
        // supplies the message.
        assert!(derive_work_set(&[help.clone()], &locales(), "en", &store).is_empty());
        // Once a use assembles the message, its revision unchanged, the
        // record cannot be assembled and the message is listed again.
        help.assembled = true;
        let items = derive_work_set(&[help], &locales(), "en", &store);
        assert_eq!(items.len(), 1);
        // An import checks a candidate against the uses the sources have.
        let answers = filled(&items, &[("h", "{/link}ガイド{#link}を読んでください。")]);
        let assembled = BTreeSet::from(["h".to_owned()]);
        let Err(SyncFailure::Rejected(rejections)) = answer(&owner(), &items, &answers, &assembled)
        else {
            panic!("rejected");
        };
        assert!(
            matches!(
                rejections.as_slice(),
                [Rejection::Invalid(
                    _,
                    CandidateFailure::Unsupported(Unsupported::MarkupUnnested)
                )]
            ),
            "{rejections:?}"
        );
        assert!(answer(&owner(), &items, &answers, &BTreeSet::new()).is_ok());
        let answers = filled(&items, &[("h", "{#link}ガイド{/link}を読んでください。")]);
        assert!(answer(&owner(), &items, &answers, &assembled).is_ok());
    }

    #[test]
    fn a_candidate_that_formats_a_text_parameter_as_a_number_is_rejected() {
        let items = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        let answers = filled(&items, &[("a", "保存"), ("b", "{$name :number} さん")]);
        let Err(SyncFailure::Rejected(rejections)) =
            answer(&owner(), &items, &answers, &BTreeSet::new())
        else {
            panic!("rejected");
        };
        assert!(
            matches!(
                rejections.as_slice(),
                [Rejection::Invalid(_, CandidateFailure::Unsupported(_))]
            ),
            "{rejections:?}"
        );
    }

    #[test]
    fn a_candidate_may_select_on_a_number_parameter() {
        let mut counted = message("c", "{$count :number} items", &["count"]);
        counted.kinds = vec![Kind::Number];
        let items = derive_work_set(&[counted], &locales(), "en", &Store::new(&owner()));
        let answers = filled(
            &items,
            &[(
                "c",
                ".input {$count :number}\n.match $count\n0 {{ありません}}\n* {{{$count} 件}}",
            )],
        );
        assert_eq!(
            answer(&owner(), &items, &answers, &BTreeSet::new())
                .unwrap()
                .translations
                .len(),
            1
        );
    }

    #[test]
    fn a_candidate_that_formats_an_unannotated_parameter_as_a_number_is_answered_with_a_warning() {
        let mut used = message("d", "Used by {$name}", &["name"]);
        used.kinds = vec![Kind::TextOrNumber];
        let items = derive_work_set(&[used], &locales(), "en", &Store::new(&owner()));
        let answers = filled(&items, &[("d", "{$name :number} が使用中")]);
        let answered = answer(&owner(), &items, &answers, &BTreeSet::new()).unwrap();
        assert_eq!(answered.translations.len(), 1);
        assert_eq!(
            answered.warnings,
            vec![(
                items[0].subject(),
                CandidateWarning::NumberFunction("name".to_owned())
            )]
        );
    }

    #[test]
    fn writing_the_work_set_again_keeps_each_filled_candidate_of_its_key() {
        let mut items = derive_work_set(&messages(), &locales(), "en", &Store::default());
        let mut previous = items.clone();
        previous[0].candidate = "受信トレイ".to_owned();
        assert_eq!(
            keep_filled(&mut items, &previous),
            Kept {
                kept: 1,
                dropped: 0
            }
        );
        assert_eq!(items[0].candidate, "受信トレイ");
        assert!(items[1..].iter().all(|item| item.candidate.is_empty()));
    }

    #[test]
    fn a_filled_candidate_of_another_revision_or_locale_is_dropped() {
        let mut items = derive_work_set(&messages(), &locales(), "en", &Store::default());
        let mut revised = items[0].clone();
        revised.intent_revision = "sha256:another".to_owned();
        revised.candidate = "古い訳".to_owned();
        let mut other_locale = items[0].clone();
        other_locale.locale = "fr".to_owned();
        other_locale.candidate = "Boîte".to_owned();
        let unfilled = items[1].clone();
        assert_eq!(
            keep_filled(&mut items, &[revised, other_locale, unfilled]),
            Kept {
                kept: 0,
                dropped: 2
            }
        );
        assert!(items.iter().all(|item| item.candidate.is_empty()));
    }

    #[test]
    fn the_first_filled_entry_of_a_key_is_kept() {
        let mut items = derive_work_set(&messages(), &locales(), "en", &Store::default());
        let mut first = items[0].clone();
        first.candidate = "一つめ".to_owned();
        let mut second = items[0].clone();
        second.candidate = "二つめ".to_owned();
        assert_eq!(
            keep_filled(&mut items, &[first, second]),
            Kept {
                kept: 1,
                dropped: 0
            }
        );
        assert_eq!(items[0].candidate, "一つめ");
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
    fn a_work_set_larger_than_a_request_file_may_be_read_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let mut items = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        export(&path, &items).unwrap();
        let before = fs::read(&path).unwrap();
        // Filled candidates kept by a sync make the work set larger.
        items[0].candidate = "x".repeat(MAX_FILE_BYTES as usize);
        assert_eq!(
            export(&path, &items),
            Err(SyncFailure::TooLarge(path.clone()))
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        // The bound is the size a request file may be read at.
        items[0].candidate.clear();
        let mut bytes = serde_json::to_vec_pretty(&WorkSetFile {
            format: FORMAT.to_owned(),
            revision: REVISION.to_owned(),
            items: items.clone(),
        })
        .unwrap();
        bytes.push(b'\n');
        items[0].candidate = "x".repeat(MAX_FILE_BYTES as usize - bytes.len());
        export(&path, &items).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), MAX_FILE_BYTES);
        assert_eq!(read_filled(&path).unwrap(), items);
    }

    #[test]
    fn a_complete_filled_work_set_answers_every_item() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut reversed = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        reversed.reverse();
        let translations = answer(&owner(), &current, &reversed, &BTreeSet::new())
            .unwrap()
            .translations;
        assert_eq!(translations.len(), 2);
        assert_eq!(translations[0].intent_id, "a");
        assert_eq!(translations[0].mf2_source, "保存");
    }

    #[test]
    fn a_missing_unsolicited_or_invalid_answer_rejects_them_all() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        // An empty candidate.
        let rejected = answer(
            &owner(),
            &current,
            &filled(&current, &[("a", "保存")]),
            &BTreeSet::new(),
        )
        .unwrap_err();
        assert!(
            matches!(&rejected, SyncFailure::Rejected(r) if matches!(r.as_slice(), [Rejection::Invalid(_, CandidateFailure::Empty)]))
        );
        // Another parameter name.
        let rejected = answer(
            &owner(),
            &current,
            &filled(&current, &[("a", "保存"), ("b", "こんにちは、{$user}！")]),
            &BTreeSet::new(),
        )
        .unwrap_err();
        assert!(
            matches!(&rejected, SyncFailure::Rejected(r) if matches!(r.as_slice(), [Rejection::Invalid(_, CandidateFailure::Parameters { .. })]))
        );
        // An item without an entry, and an entry for an older revision.
        let mut stale = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        stale[1].intent_revision = "rev-old".to_owned();
        let SyncFailure::Rejected(rejections) =
            answer(&owner(), &current, &stale, &BTreeSet::new()).unwrap_err()
        else {
            panic!("rejected");
        };
        assert_eq!(rejections.len(), 2);
        assert!(
            matches!(&rejections[0], Rejection::Missing(r) if r.requirement.intent_id == "b" && r.place == "src/b.ts:2:9")
        );
        assert!(
            matches!(&rejections[1], Rejection::Unsolicited(r) if r.requirement.revision == "rev-old" && r.text == "'b'")
        );
        // The same key twice.
        let mut twice = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        twice.push(twice[0].clone());
        assert!(answer(&owner(), &current, &twice, &BTreeSet::new()).is_err());
        assert!(rejected
            .to_string()
            .starts_with("1 problem(s) in the filled work set"));
    }

    #[test]
    fn a_later_entry_with_the_same_key_is_unsolicited() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut twice = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        let mut later = twice[0].clone();
        later.place = "src/a.ts:7:9".to_owned();
        later.candidate = String::new();
        twice.push(later);
        let SyncFailure::Rejected(rejections) =
            answer(&owner(), &current, &twice, &BTreeSet::new()).unwrap_err()
        else {
            panic!("rejected");
        };
        assert!(
            matches!(rejections.as_slice(), [Rejection::Unsolicited(r)] if r.place == "src/a.ts:7:9")
        );
    }

    #[test]
    fn an_invalid_candidate_is_named_by_the_item_it_answers() {
        let current = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut answers = filled(&current, &[("b", "こんにちは、{$name}！")]);
        answers[0].place = "src/elsewhere.ts:1:1".to_owned();
        let SyncFailure::Rejected(rejections) =
            answer(&owner(), &current, &answers, &BTreeSet::new()).unwrap_err()
        else {
            panic!("rejected");
        };
        assert!(
            matches!(rejections.as_slice(), [Rejection::Invalid(r, CandidateFailure::Empty)] if r.place == "src/a.ts:2:9")
        );
    }

    #[test]
    fn each_item_carries_where_its_message_is_declared() {
        let items = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        assert_eq!(items[0].place, "src/a.ts:2:9");
        assert_eq!(items[0].text, "'a'");
    }

    #[test]
    fn each_parameter_carries_the_kind_its_source_fixes() {
        let mut counted = message("c", "{$count :number} by {$name}", &["count", "name"]);
        counted.kinds = vec![Kind::Number, Kind::Text];
        let items = derive_work_set(&[counted], &locales(), "en", &Store::new(&owner()));
        assert_eq!(
            items[0].parameters,
            [
                Parameter {
                    name: "count".to_owned(),
                    kind: ParameterKind::Number,
                },
                Parameter {
                    name: "name".to_owned(),
                    kind: ParameterKind::Text,
                },
            ]
        );
        // The request file spells each kind in lower case.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        export(&path, &items).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(
                r#""parameters": [
        {
          "name": "count",
          "kind": "number"
        },"#
            ),
            "{text}"
        );
        assert_eq!(read_filled(&path).unwrap(), items);
    }

    #[test]
    fn an_item_carries_where_its_text_is_shown_when_a_sink_says() {
        let mut labelled = message("l", "Search", &[]);
        labelled.usage = Some("aria-label".to_owned());
        let explicit = message("e", "Searching", &[]);
        let items = derive_work_set(
            &[labelled, explicit],
            &locales(),
            "en",
            &Store::new(&owner()),
        );
        let usage = |id: &str| {
            items
                .iter()
                .find(|item| item.intent_id == id)
                .and_then(|item| item.usage.as_deref())
        };
        assert_eq!(usage("l"), Some("aria-label"));
        assert_eq!(usage("e"), None);
        // An item without a usage has no member for it, and the file reads
        // back as it was written.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        export(&path, &items).unwrap();
        let text = fs::read_to_string(&path).unwrap();
        // One item, in ja, has a usage.
        assert_eq!(text.matches("\"usage\"").count(), 1);
        assert!(text.contains(r#""usage": "aria-label","#), "{text}");
        assert_eq!(read_filled(&path).unwrap(), items);
    }

    #[test]
    fn kinds_convert_both_ways() {
        for kind in [
            Kind::Text,
            Kind::Number,
            Kind::TextOrNumber,
            Kind::Amount,
            Kind::DateTime,
        ] {
            assert_eq!(Kind::from(ParameterKind::from(kind)), kind);
        }
        assert_eq!(
            serde_json::to_string(&ParameterKind::DateTime).unwrap(),
            "\"date-time\""
        );
        assert_eq!(
            serde_json::to_string(&ParameterKind::TextOrNumber).unwrap(),
            "\"text-or-number\""
        );
    }

    #[test]
    fn an_item_holds_its_message_in_the_simplest_mf2() {
        let items = derive_work_set(&messages(), &locales(), "en", &Store::new(&owner()));
        assert_eq!(items[0].source, "Save");
        assert_eq!(items[1].source, "Hello {$name}!");
    }

    #[test]
    fn a_filled_file_without_place_and_text_reads_them_as_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        fs::write(
            &path,
            concat!(
                r#"{"format":"intlify-local-work-set","revision":"0","items":[{"intentId":"a","#,
                r#""intentRevision":"rev-a","locale":"ja","sourceLocale":"en","source":"Save","#,
                r#""parameters":[],"candidate":"保存"}]}"#
            ),
        )
        .unwrap();
        let items = read_filled(&path).unwrap();
        assert_eq!((items[0].place.as_str(), items[0].text.as_str()), ("", ""));
    }

    #[test]
    fn a_quoted_pattern_alone_is_written_as_the_simple_message_it_quotes() {
        assert_eq!(simplest("{{Cancel}}"), "Cancel");
    }

    #[test]
    fn a_pattern_starting_with_a_placeholder_is_simple_too() {
        assert_eq!(simplest("{{{$count} items}}"), "{$count} items");
    }

    #[test]
    fn escapes_stay_as_they_are() {
        assert_eq!(simplest(r"{{\{a|b\}}}"), r"\{a|b\}");
    }

    #[test]
    fn an_empty_quoted_pattern_is_the_empty_message() {
        assert_eq!(simplest("{{}}"), "");
    }

    #[test]
    fn a_pattern_starting_with_whitespace_stays_quoted() {
        assert_eq!(simplest("{{ Cancel}}"), "{{ Cancel}}");
    }

    #[test]
    fn a_pattern_starting_with_a_full_stop_stays_quoted() {
        assert_eq!(simplest("{{.5 km}}"), "{{.5 km}}");
    }

    #[test]
    fn a_pattern_starting_with_a_bidirectional_mark_stays_quoted() {
        for mark in ['\u{061C}', '\u{200E}', '\u{200F}', '\u{2066}', '\u{2069}'] {
            let mf2 = format!("{{{{{mark}Cancel}}}}");
            assert_eq!(simplest(&mf2), mf2);
        }
    }

    #[test]
    fn a_quoted_pattern_with_whitespace_after_it_stays_as_it_is() {
        assert_eq!(simplest("{{Cancel}} "), "{{Cancel}} ");
    }

    #[test]
    fn a_message_with_declarations_stays_as_it_is() {
        let mf2 = ".input {$count :number}\n{{{$count} items}}";
        assert_eq!(simplest(mf2), mf2);
    }

    #[test]
    fn a_simple_message_stays_as_it_is() {
        assert_eq!(simplest("Hello {$name}!"), "Hello {$name}!");
    }

    #[test]
    fn a_rejection_names_an_item_by_its_place_and_text() {
        assert_eq!(
            subject("src/app.ts:29:24", "'Cancel'").to_string(),
            "src/app.ts:29:24  'Cancel'  in ja"
        );
    }

    #[test]
    fn a_place_without_text_is_shown_alone() {
        assert_eq!(
            subject("src/app.ts:29:24", "").to_string(),
            "src/app.ts:29:24  in ja"
        );
    }

    #[test]
    fn without_a_place_a_rejection_names_the_id() {
        assert_eq!(subject("", "'Cancel'").to_string(), "a in ja (rev-a)");
    }

    #[test]
    fn control_characters_of_a_value_are_escaped() {
        assert_eq!(
            subject("src/app.ts:1:1", "'\u{1b}[31mx'").to_string(),
            r"src/app.ts:1:1  '\u{1b}[31mx'  in ja"
        );
    }

    #[test]
    fn a_long_value_is_cut_short() {
        let shown = subject(&"p".repeat(SHOWN_CHARS + 1), "").to_string();
        assert_eq!(shown, format!("{}…  in ja", "p".repeat(SHOWN_CHARS)));
    }

    #[test]
    fn every_rejection_is_listed_with_its_subject_and_reason() {
        let failure = SyncFailure::Rejected(vec![
            Rejection::Missing(subject("src/a.ts:2:9", "'a'")),
            Rejection::Unsolicited(subject("src/a.ts:2:9", "'a'")),
            Rejection::Invalid(subject("src/a.ts:2:9", "'a'"), CandidateFailure::Empty),
        ]);
        assert_eq!(
            failure.to_string(),
            concat!(
                "3 problem(s) in the filled work set, so nothing was imported:\n",
                "  src/a.ts:2:9  'a'  in ja: no filled entry answers it\n",
                "  src/a.ts:2:9  'a'  in ja: the entry answers nothing that needs a translation now\n",
                "  src/a.ts:2:9  'a'  in ja: the candidate is empty"
            )
        );
    }
}
