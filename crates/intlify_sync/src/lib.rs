// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Explicit localization synchronization for the experimental workflow.
//!
//! The work set holds one work item for every message and requested locale
//! other than the source's that a translation would serve. It is derived from
//! the current inputs every time, never stored as truth. An item is required
//! when a build stops without a translation, and optional when it shows
//! something in the meantime: a definition in another locale, which the
//! configuration lets stand in, or the translation there is, which the item
//! asks to revise. It is optional too when another item of the work set asks
//! for the translation it will show, so a text that several locales share is
//! written once.
//!
//! Exporting writes the work set as a request file: per item, only what a
//! translator may see, with an empty candidate to fill. The message is
//! written in the simplest MF2 that means the same, and where it is declared,
//! its source text, what a build shows now, and the translation of an earlier
//! revision come along as context, outside the item's key. Exporting
//! dispatches nothing and writes nothing to the Store.
//!
//! Importing a filled file is one complete synchronization: the work set is
//! derived again, each item is answered by the entry with exactly its key,
//! and only when every required item has a valid candidate, every optional one
//! a valid candidate or none, and no entry is unsolicited are they all
//! selected at once. Which items are required is what the project says now,
//! given the entries that are filled, never what the file says of an item. Text,
//! order, or position in the file never associates an entry with an item; a
//! rejection names an item or entry by where its message is declared. A
//! revision is taken only while the translation it was made from is still the
//! one selected.

use std::cmp::Reverse;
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
/// The most bytes a work set takes before it is filled in, with room for its
/// translations.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
/// How many times as many bytes a filled one may take: a translation may have
/// more letters than its source, and what fills it in may write each as an
/// escape.
const MOST_FILLED: u64 = 4;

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
    /// Whether the candidate may stay empty, as a build has something to
    /// show without it, now or once the required items are filled. The
    /// project decides that again when the file is imported.
    #[serde(default, skip_serializing_if = "is_false")]
    pub optional: bool,
    /// What a build shows now, for an optional item; none when it shows
    /// nothing until another item is filled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current: Option<Current>,
    /// The translation of an earlier revision of the message, in MF2, when
    /// the message changed since it was translated; context like `place`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous: Option<String>,
    /// The translation, in MF2; empty until filled.
    pub candidate: String,
}

/// What a build shows for a message in a locale before its item is filled.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Current {
    /// The locale the definition is written in: the item's own, when the
    /// item revises its translation, or one that stands in for it.
    pub locale: String,
    /// The definition, in MF2.
    pub message: String,
}

/// Whether a member that is off is left out of the file.
#[allow(clippy::trivially_copy_pass_by_ref)]
const fn is_false(value: &bool) -> bool {
    !*value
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

    /// The requirement a translation of it would meet, its key.
    #[must_use]
    pub fn requirement(&self) -> Requirement {
        Requirement {
            intent_id: self.intent_id.clone(),
            revision: self.intent_revision.clone(),
            locale: self.locale.clone(),
        }
    }

    /// The translation it asks to revise, when it does.
    #[must_use]
    pub fn revised(&self) -> Option<&str> {
        self.current
            .as_ref()
            .filter(|current| current.locale == self.locale)
            .map(|current| current.message.as_str())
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
    /// A filled entry is for a message that has a translation, and does not
    /// ask to revise it; the item that would.
    Translated(Subject),
    /// An entry revises a translation other than the one selected now; the
    /// item it answers.
    Changed(Subject),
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
                "{}: with room for its translations, the file would be larger than the {} MiB a work set may take",
                path.display(),
                MAX_FILE_BYTES / (1024 * 1024)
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
                        Rejection::Translated(subject) => {
                            (subject, "it has a translation already".to_owned())
                        }
                        Rejection::Changed(subject) => (
                            subject,
                            "its translation changed since the entry was written".to_owned(),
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

/// What a message needs of a translation, in a requested locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Need {
    /// A build stops until the message has a translation into one of these
    /// locales: the locale itself, when one into it would serve, and those
    /// whose definition may stand in, each of which has a need of its own.
    Required(Vec<String>),
    /// A build shows the definition in this locale without a translation.
    Optional(String),
}

/// Derive the work set: every message in every requested locale other than
/// the source's in which `need` says a translation would serve, the required
/// items first, each in the order the sources have them.
///
/// `need` judges a translation as a build does, so a record that no longer
/// validates, or that a build would refuse against the source message, leaves
/// the message to translate again.
///
/// An item is required when a build stops without its translation and no
/// other required one would serve instead. Of translations that would serve
/// alike, one that `filled`, the entries of a work set, already has is the
/// one required.
pub fn derive_work_set(
    messages: &[SourceMessage],
    requested: &[String],
    source_locale: &str,
    store: &Store,
    need: impl Fn(&SourceMessage, &str) -> Option<Need>,
    filled: &[WorkItem],
) -> Vec<WorkItem> {
    let filled: BTreeSet<Requirement> = filled
        .iter()
        .filter(|entry| !entry.candidate.is_empty())
        .map(WorkItem::requirement)
        .collect();
    let mut items = Vec::new();
    for message in messages {
        let needs: Vec<(&str, Need)> = requested
            .iter()
            .filter(|locale| *locale != source_locale)
            .filter_map(|locale| Some((locale.as_str(), need(message, locale)?)))
            .collect();
        let required = required(&needs, |locale| filled.contains(&needed(message, locale)));
        for (locale, need) in &needs {
            let optional = !required.contains(locale);
            let current = match need {
                Need::Optional(shown) if optional => {
                    definition_in(message, shown, source_locale, store)
                }
                Need::Required(serving) if !serves(serving, locale) => continue,
                Need::Optional(_) | Need::Required(_) => None,
            };
            items.push(item(
                message,
                locale,
                source_locale,
                store,
                optional,
                current,
            ));
        }
    }
    in_order(&mut items);
    items
}

/// The item that asks to revise the translation of `message` into `locale`
/// that `store` selects; `None` when it selects none for this revision.
#[must_use]
pub fn revision(
    message: &SourceMessage,
    locale: &str,
    source_locale: &str,
    store: &Store,
) -> Option<WorkItem> {
    if locale == source_locale {
        return None;
    }
    let current = definition_in(message, locale, source_locale, store)?;
    Some(item(
        message,
        locale,
        source_locale,
        store,
        true,
        Some(current),
    ))
}

/// Put `items` in the order of a work set: what a build stops without, then
/// what was asked to be revised, then what may do without, each in the order
/// of their places, and of their locales at one place.
pub fn in_order(items: &mut [WorkItem]) {
    items.sort_by(|left, right| position(left).cmp(&position(right)));
}

/// What decides where `item` comes in a work set.
fn position(item: &WorkItem) -> impl Ord + '_ {
    (
        item.optional,
        item.revised().is_none(),
        place_key(&item.place),
        &item.locale,
    )
}

/// The order of a place written as `path:line:column`: by its path, then by
/// its line and its column, as numbers.
#[must_use]
pub fn place_key(place: &str) -> (&str, usize, usize) {
    let mut parts = place.rsplitn(3, ':');
    let mut number = || parts.next().and_then(|part| part.parse().ok()).unwrap_or(0);
    let (column, line) = (number(), number());
    (parts.next().unwrap_or_default(), line, column)
}

/// The locales a message has to get a translation into, so that a build stops
/// at none of `needs`. `filled` says whether an entry has the one into a
/// locale already.
fn required<'a>(needs: &'a [(&'a str, Need)], filled: impl Fn(&str) -> bool) -> BTreeSet<&'a str> {
    let mut unmet: Vec<(&str, &[String])> = needs
        .iter()
        .filter_map(|(locale, need)| match need {
            Need::Required(serving) => Some((*locale, serving.as_slice())),
            Need::Optional(_) => None,
        })
        .collect();
    let mut required: BTreeSet<&str> = unmet
        .iter()
        .filter_map(|(_, serving)| match serving {
            [only] => Some(only.as_str()),
            _ => None,
        })
        .collect();
    loop {
        unmet.retain(|(_, serving)| !required.iter().any(|locale| serves(serving, locale)));
        // For the rest, one that is filled comes first, then the one that
        // serves most of them, then one a build does not stop at, as it then
        // shows the translation too, and then the first a build tries.
        let next = unmet
            .iter()
            .flat_map(|(_, serving)| serving.iter().map(String::as_str))
            .min_by_key(|next| {
                let served = unmet.iter().filter(|(_, serving)| serves(serving, next));
                (
                    !filled(next),
                    Reverse(served.count()),
                    unmet.iter().any(|(locale, _)| locale == next),
                )
            });
        let Some(next) = next else {
            return required;
        };
        required.insert(next);
    }
}

/// Whether a translation into `locale` is one of `serving`.
fn serves(serving: &[String], locale: &str) -> bool {
    serving.iter().any(|serving| serving == locale)
}

/// The definition of `message` in `locale`: what its source declares, in the
/// simplest MF2, or the translation `store` selects for this revision.
fn definition_in(
    message: &SourceMessage,
    locale: &str,
    source_locale: &str,
    store: &Store,
) -> Option<Current> {
    let text = if locale == source_locale {
        simplest(&message.mf2_source)
    } else {
        &store.translation(&needed(message, locale))?.mf2_source
    };
    Some(Current {
        locale: locale.to_owned(),
        message: text.to_owned(),
    })
}

/// The requirement of `message` in `locale`.
fn needed(message: &SourceMessage, locale: &str) -> Requirement {
    Requirement {
        intent_id: message.intent_id.clone(),
        revision: message.revision.clone(),
        locale: locale.to_owned(),
    }
}

/// The item for a translation of `message` into `locale`, where a build
/// shows `current` now.
fn item(
    message: &SourceMessage,
    locale: &str,
    source_locale: &str,
    store: &Store,
    optional: bool,
    current: Option<Current>,
) -> WorkItem {
    WorkItem {
        intent_id: message.intent_id.clone(),
        intent_revision: message.revision.clone(),
        locale: locale.to_owned(),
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
        optional,
        current,
        previous: store
            .earlier(&needed(message, locale))
            .map(|translation| translation.mf2_source.clone()),
        candidate: String::new(),
    }
}

/// What writing a work set again kept of the filled candidates of the one
/// before it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Kept {
    /// Filled candidates copied onto the item with exactly their key.
    pub kept: usize,
    /// Filled candidates that no item takes: the message changed, was
    /// removed, or has a translation now; the translation the candidate
    /// revises is not the one selected now; or another entry with the same
    /// key is filled before it.
    pub dropped: usize,
}

/// Copy onto each of `items` the candidate that the filled entry of
/// `previous` with exactly its key (Intent ID, revision, and locale) holds,
/// so that writing the work set again keeps what was filled. The first
/// filled entry of a key counts, as when the work set is answered; an empty
/// candidate is not filled. One that revises a translation is kept for the
/// one it was made from, which `store` says.
pub fn keep_filled(items: &mut [WorkItem], previous: &[WorkItem], store: &Store) -> Kept {
    let mut filled: BTreeMap<Requirement, &WorkItem> = BTreeMap::new();
    let mut all = 0;
    for entry in previous.iter().filter(|entry| !entry.candidate.is_empty()) {
        filled.entry(entry.requirement()).or_insert(entry);
        all += 1;
    }
    let mut kept = 0;
    for item in items.iter_mut() {
        let entry = filled.remove(&item.requirement());
        if let Some(entry) = entry.filter(|entry| made_for(entry, item, store)) {
            entry.candidate.clone_into(&mut item.candidate);
            kept += 1;
        }
    }
    Kept {
        kept,
        dropped: all - kept,
    }
}

/// Whether `entry`, which has the key of `item`, was made for the translation
/// `store` selects. One that revises a translation was when that is still the
/// one selected, or none is; the item shows it only when a build can use it.
/// One that revises none was unless the item asks to revise one.
fn made_for(entry: &WorkItem, item: &WorkItem, store: &Store) -> bool {
    match entry.revised() {
        Some(revised) => store
            .translation(&item.requirement())
            .is_none_or(|selected| selected.mf2_source == revised),
        None => item.revised().is_none(),
    }
}

/// The simplest MF2 that means the same as `mf2`, a valid message: a quoted
/// pattern alone is written as the simple message it quotes, unless that
/// starts with whitespace, a bidirectional mark, or `.`, which a simple
/// message cannot start with.
pub fn simplest(mf2: &str) -> &str {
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
/// file is replaced whole, so an import reading it never sees part of it.
/// One that is too large to fill in is not written, which goes by its items,
/// however far they are filled in: none that was written once is refused
/// while it is translated.
pub fn export(path: &Path, items: &[WorkItem]) -> Result<(), SyncFailure> {
    export_within(path, items, MAX_FILE_BYTES)
}

/// As [`export`], where the file may take `most` bytes before it is filled in.
fn export_within(path: &Path, items: &[WorkItem], most: u64) -> Result<(), SyncFailure> {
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
    // A translation has about as many letters as its source, and one of
    // another script takes up to three bytes.
    let room = |item: &WorkItem| 3 * item.source.chars().count();
    let room: usize = items.iter().map(room).sum();
    let filled: usize = items.iter().map(|item| written(&item.candidate)).sum();
    let size = bytes.len();
    if (size - filled + room) as u64 > most || size as u64 > MOST_FILLED * most {
        return Err(SyncFailure::TooLarge(path.to_owned()));
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| SyncFailure::Io(parent.to_owned(), error.kind()))?;
    }
    replace_file(path, &bytes).map_err(|error| SyncFailure::Io(path.to_owned(), error.kind()))
}

/// How many bytes a work set takes for `candidate`, without its quotes.
fn written(candidate: &str) -> usize {
    let text = serde_json::to_string(candidate).expect("a string serializes");
    text.len() - 2
}

/// Read a filled request file.
pub fn read_filled(path: &Path) -> Result<Vec<WorkItem>, SyncFailure> {
    let metadata =
        fs::metadata(path).map_err(|error| SyncFailure::Io(path.to_owned(), error.kind()))?;
    let refused = |why: String| Err(SyncFailure::Unreadable(path.to_owned(), why));
    if !metadata.is_file() {
        return refused("not a regular file".to_owned());
    }
    let most = MOST_FILLED * MAX_FILE_BYTES;
    if metadata.len() > most {
        return refused(format!(
            "larger than the {} MiB a filled work set may take",
            most / (1024 * 1024)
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

/// Whether `left` and `right` are locales of one language, such as `en` and
/// `en-GB`.
fn share_language(left: &str, right: &str) -> bool {
    let language = |locale: &str| locale.split('-').next().map(str::to_ascii_lowercase);
    language(left) == language(right)
}

/// The translations a filled work set answers, with what to tell the author
/// of each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// The translations to select.
    pub translations: Vec<Translation>,
    /// How many optional items were left without a candidate.
    pub left: usize,
    /// Each item whose candidate its author is told something of, and what:
    /// what it asks of a call that its source does not, or that it is the
    /// same as its source, for a locale of another language.
    pub warnings: Vec<(Subject, CandidateWarning)>,
}

/// Answer the current work set from filled entries. Every required item
/// needs the entry with exactly its key and a valid candidate; an optional
/// one may do without an entry or a candidate, and otherwise needs a valid
/// one too. Every entry has to answer an item, but for one that is not filled
/// and is optional, or is beside another with its key: that asks nothing.
/// Otherwise nothing is returned to select. An entry that revises a
/// translation has to have been written from the one `store` selects now,
/// even when a build refuses that one. A candidate for a message in
/// `assembled`, the Intent IDs of the messages a current use assembles into
/// DOM nodes, also has to nest its open and close markup. `revising` gives
/// the item that would revise the translation there is of an entry's
/// message, to say why a filled entry answers nothing.
pub fn answer(
    owner: &OwnerIdentity,
    current: &[WorkItem],
    filled: &[WorkItem],
    store: &Store,
    assembled: &BTreeSet<String>,
    revising: impl Fn(&WorkItem) -> Option<WorkItem>,
) -> Result<Answer, SyncFailure> {
    let mut entries: BTreeMap<Requirement, &WorkItem> = BTreeMap::new();
    let mut rejections = Vec::new();
    for entry in filled {
        // The first filled entry with a key answers it; a later filled one is
        // unsolicited.
        match entries.entry(entry.requirement()) {
            btree_map::Entry::Vacant(slot) => {
                slot.insert(entry);
            }
            btree_map::Entry::Occupied(_) if entry.candidate.is_empty() => {}
            btree_map::Entry::Occupied(mut slot) if slot.get().candidate.is_empty() => {
                slot.insert(entry);
            }
            btree_map::Entry::Occupied(_) => {
                rejections.push(Rejection::Unsolicited(entry.subject()));
            }
        }
    }
    let mut translations = Vec::with_capacity(current.len());
    let mut warnings = Vec::new();
    let mut left = 0;
    for item in current {
        let entry = entries.remove(&item.requirement());
        if item.optional && entry.is_none_or(|entry| entry.candidate.is_empty()) {
            left += 1;
            continue;
        }
        let Some(entry) = entry else {
            rejections.push(Rejection::Missing(item.subject()));
            continue;
        };
        if !made_for(entry, item, store) {
            rejections.push(Rejection::Changed(item.subject()));
            continue;
        }
        match validate_candidate(
            owner,
            &item.source,
            &item.names(),
            &item.kinds(),
            &entry.candidate,
            assembled.contains(&item.intent_id),
        ) {
            Ok(validated) => {
                let copied =
                    validated.unchanged && !share_language(&item.locale, &item.source_locale);
                warnings.extend(
                    validated
                        .warnings
                        .into_iter()
                        .chain(copied.then_some(CandidateWarning::Unchanged))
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
    rejections.extend(
        entries
            .into_values()
            .filter(|entry| !(entry.optional && entry.candidate.is_empty()))
            .map(|entry| match revising(entry) {
                Some(item) if !entry.candidate.is_empty() => Rejection::Translated(item.subject()),
                _ => Rejection::Unsolicited(entry.subject()),
            }),
    );
    if rejections.is_empty() {
        Ok(Answer {
            translations,
            left,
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

    /// The work set of a project that requires every translation, as the
    /// Store alone judges them.
    fn derived(
        messages: &[SourceMessage],
        requested: &[String],
        source_locale: &str,
        store: &Store,
    ) -> Vec<WorkItem> {
        derive_work_set(
            messages,
            requested,
            source_locale,
            store,
            |message, locale| {
                store
                    .supply(
                        &needed(message, locale),
                        &message.mf2_source,
                        &message.parameters,
                        &message.kinds,
                        message.assembled,
                    )
                    .is_err()
                    .then(|| one_of(&[locale]))
            },
            &[],
        )
    }

    /// What a message needs where a build stops without a translation into
    /// one of `locales`.
    fn one_of(locales: &[&str]) -> Need {
        Need::Required(locales.iter().map(|&locale| locale.to_owned()).collect())
    }

    /// The answer of `filled` where no message has a translation yet.
    fn answered(
        owner: &OwnerIdentity,
        current: &[WorkItem],
        filled: &[WorkItem],
        assembled: &BTreeSet<String>,
    ) -> Result<Answer, SyncFailure> {
        let store = Store::default();
        answer(owner, current, filled, &store, assembled, |_| None)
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
        let items = derived(&messages(), &locales(), "en", &store);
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
        let items = derived(&messages(), &locales(), "en", &store);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].intent_id, "b");
        // A translation of an older revision does not cover the current one.
        let mut changed = messages();
        changed[1].revision = "rev-a2".to_owned();
        assert_eq!(derived(&changed, &locales(), "en", &store).len(), 2);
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
        let items = derived(&messages(), &locales(), "en", &store);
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
            answered(&owner(), &items, &answers, &BTreeSet::new())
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
        let items = derived(&messages(), &locales(), "en", &store);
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
        let items = derived(&[counted], &locales(), "en", &store);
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
        assert!(derived(&[help.clone()], &locales(), "en", &store).is_empty());
        // Once a use assembles the message, its revision unchanged, the
        // record cannot be assembled and the message is listed again.
        help.assembled = true;
        let items = derived(&[help], &locales(), "en", &store);
        assert_eq!(items.len(), 1);
        // An import checks a candidate against the uses the sources have.
        let answers = filled(&items, &[("h", "{/link}ガイド{#link}を読んでください。")]);
        let assembled = BTreeSet::from(["h".to_owned()]);
        let Err(SyncFailure::Rejected(rejections)) =
            answered(&owner(), &items, &answers, &assembled)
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
        assert!(answered(&owner(), &items, &answers, &BTreeSet::new()).is_ok());
        let answers = filled(&items, &[("h", "{#link}ガイド{/link}を読んでください。")]);
        assert!(answered(&owner(), &items, &answers, &assembled).is_ok());
    }

    #[test]
    fn a_candidate_that_formats_a_text_parameter_as_a_number_is_rejected() {
        let items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        let answers = filled(&items, &[("a", "保存"), ("b", "{$name :number} さん")]);
        let Err(SyncFailure::Rejected(rejections)) =
            answered(&owner(), &items, &answers, &BTreeSet::new())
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
        let items = derived(&[counted], &locales(), "en", &Store::new(&owner()));
        let answers = filled(
            &items,
            &[(
                "c",
                ".input {$count :number}\n.match $count\n0 {{ありません}}\n* {{{$count} 件}}",
            )],
        );
        assert_eq!(
            answered(&owner(), &items, &answers, &BTreeSet::new())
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
        let items = derived(&[used], &locales(), "en", &Store::new(&owner()));
        let answers = filled(&items, &[("d", "{$name :number} が使用中")]);
        let answered = answered(&owner(), &items, &answers, &BTreeSet::new()).unwrap();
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
    fn a_candidate_that_is_its_source_is_answered_with_a_warning_in_another_language() {
        let save = message("e", "Save", &[]);
        for (locale, source_locale, warned) in [
            ("ja", "en", true),
            ("en-GB", "en", false),
            ("EN-gb", "en-US", false),
            ("pt", "pt-BR", false),
            ("eng", "en", true),
        ] {
            let items = derived(
                std::slice::from_ref(&save),
                &[source_locale.to_owned(), locale.to_owned()],
                source_locale,
                &Store::new(&owner()),
            );
            let answers = filled(&items, &[("e", "Save")]);
            let answered = answered(&owner(), &items, &answers, &BTreeSet::new()).unwrap();
            assert_eq!(answered.translations.len(), 1, "{locale}");
            let expected: Vec<(Subject, CandidateWarning)> = warned
                .then(|| (items[0].subject(), CandidateWarning::Unchanged))
                .into_iter()
                .collect();
            assert_eq!(answered.warnings, expected, "{locale} from {source_locale}");
        }
    }

    #[test]
    fn writing_the_work_set_again_keeps_each_filled_candidate_of_its_key() {
        let mut items = derived(&messages(), &locales(), "en", &Store::default());
        let mut previous = items.clone();
        previous[0].candidate = "受信トレイ".to_owned();
        assert_eq!(
            keep_filled(&mut items, &previous, &Store::default()),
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
        let mut items = derived(&messages(), &locales(), "en", &Store::default());
        let mut revised = items[0].clone();
        revised.intent_revision = "sha256:another".to_owned();
        revised.candidate = "古い訳".to_owned();
        let mut other_locale = items[0].clone();
        other_locale.locale = "fr".to_owned();
        other_locale.candidate = "Boîte".to_owned();
        let unfilled = items[1].clone();
        assert_eq!(
            keep_filled(
                &mut items,
                &[revised, other_locale, unfilled],
                &Store::default()
            ),
            Kept {
                kept: 0,
                dropped: 2
            }
        );
        assert!(items.iter().all(|item| item.candidate.is_empty()));
    }

    #[test]
    fn the_first_filled_entry_of_a_key_is_kept() {
        let mut items = derived(&messages(), &locales(), "en", &Store::default());
        let mut first = items[0].clone();
        first.candidate = "一つめ".to_owned();
        let mut second = items[0].clone();
        second.candidate = "二つめ".to_owned();
        assert_eq!(
            keep_filled(&mut items, &[first, second], &Store::default()),
            Kept {
                kept: 1,
                dropped: 1
            }
        );
        assert_eq!(items[0].candidate, "一つめ");
    }

    #[test]
    fn a_candidate_is_kept_on_one_item_of_its_key() {
        // As with a locale that is requested twice.
        let mut items = derived(&messages()[1..], &locales(), "en", &Store::default());
        items.push(items[0].clone());
        let previous = filled(&items[..1], &[("a", "保存")]);
        assert_eq!(
            keep_filled(&mut items, &previous, &Store::default()),
            Kept {
                kept: 1,
                dropped: 0
            }
        );
        assert_eq!(items[0].candidate, "保存");
        assert_eq!(items[1].candidate, "");
    }

    #[test]
    fn the_request_file_reads_back_and_an_empty_work_set_removes_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        export(&path, &items).unwrap();
        assert_eq!(read_filled(&path).unwrap(), items);
        export(&path, &[]).unwrap();
        assert!(!path.exists());
        export(&path, &[]).unwrap();
    }

    #[test]
    fn a_work_set_larger_than_a_filled_one_may_be_read_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let mut items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        export(&path, &items).unwrap();
        let written = fs::metadata(&path).unwrap().len();
        let most = 2 * written;
        let export = |items: &[WorkItem]| export_within(&path, items, most);
        // Filled candidates kept by a sync make the work set larger.
        items[0].candidate = "x".repeat((4 * most - written) as usize);
        export(&items).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 4 * most);
        assert_eq!(read_filled(&path).unwrap(), items);
        items[0].candidate.push('x');
        assert_eq!(export(&items), Err(SyncFailure::TooLarge(path.clone())));
        assert_eq!(fs::metadata(&path).unwrap().len(), 4 * most);
    }

    #[test]
    fn a_work_set_without_room_for_its_translations_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let mut items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        // Letters count, not their bytes.
        items[0].source.push('é');
        export(&path, &items).unwrap();
        let written = fs::metadata(&path).unwrap().len();
        let room = |item: &WorkItem| 3 * item.source.chars().count() as u64;
        let most = written + items.iter().map(room).sum::<u64>();
        let export = |items: &[WorkItem]| export_within(&path, items, most);
        export(&items).unwrap();
        let before = fs::read(&path).unwrap();
        items[0].source.push('x');
        let refused = export(&items).unwrap_err();
        assert_eq!(refused, SyncFailure::TooLarge(path.clone()));
        assert_eq!(
            refused.to_string(),
            format!(
                "{}: with room for its translations, the file would be larger than the 256 MiB a work set may take",
                path.display()
            )
        );
        assert_eq!(fs::read(&path).unwrap(), before);
        // What is filled in already leaves no more room for the others.
        items[0].candidate.push('x');
        assert_eq!(export(&items), Err(SyncFailure::TooLarge(path.clone())));
    }

    #[test]
    fn a_work_set_that_was_written_is_written_however_far_it_is_filled_in() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".intlify/work-set.json");
        let mut items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        export(&path, &items).unwrap();
        let written = fs::metadata(&path).unwrap().len();
        let room = |item: &WorkItem| 3 * item.source.chars().count();
        let most = written + items.iter().map(room).sum::<usize>() as u64;
        // One that takes more than the room that is left for it, in signs that
        // JSON writes as two.
        for index in 0..items.len() {
            items[index].candidate = "\"\n".repeat(room(&items[index]));
            export_within(&path, &items, most).unwrap();
            assert_eq!(read_filled(&path).unwrap(), items);
        }
        assert!(fs::metadata(&path).unwrap().len() > most);
    }

    #[test]
    fn what_is_no_work_set_by_its_size_or_its_kind_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        let read = || read_filled(&path).map(|items| items.len());
        let refused = |why: &str| Err(SyncFailure::Unreadable(path.clone(), why.to_owned()));
        fs::create_dir(&path).unwrap();
        assert_eq!(read(), refused("not a regular file"));
        fs::remove_dir(&path).unwrap();
        let file = fs::File::create(&path).unwrap();
        file.set_len(4 * MAX_FILE_BYTES + 1).unwrap();
        assert_eq!(
            read(),
            refused("larger than the 1024 MiB a filled work set may take")
        );
    }

    #[test]
    fn a_complete_filled_work_set_answers_every_item() {
        let current = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut reversed = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        reversed.reverse();
        let translations = answered(&owner(), &current, &reversed, &BTreeSet::new())
            .unwrap()
            .translations;
        assert_eq!(translations.len(), 2);
        assert_eq!(translations[0].intent_id, "a");
        assert_eq!(translations[0].mf2_source, "保存");
    }

    #[test]
    fn a_missing_unsolicited_or_invalid_answer_rejects_them_all() {
        let current = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        // An empty candidate.
        let rejected = answered(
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
        let rejected = answered(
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
            answered(&owner(), &current, &stale, &BTreeSet::new()).unwrap_err()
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
        assert!(answered(&owner(), &current, &twice, &BTreeSet::new()).is_err());
        assert!(rejected
            .to_string()
            .starts_with("1 problem(s) in the filled work set"));
    }

    #[test]
    fn a_later_filled_entry_with_the_same_key_is_unsolicited() {
        let current = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut twice = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        let mut later = twice[0].clone();
        later.place = "src/a.ts:7:9".to_owned();
        twice.push(later);
        let SyncFailure::Rejected(rejections) =
            answered(&owner(), &current, &twice, &BTreeSet::new()).unwrap_err()
        else {
            panic!("rejected");
        };
        assert!(
            matches!(rejections.as_slice(), [Rejection::Unsolicited(r)] if r.place == "src/a.ts:7:9")
        );
    }

    #[test]
    fn an_empty_entry_beside_a_filled_one_asks_nothing() {
        let current = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        let filled = filled(&current, &[("a", "保存"), ("b", "こんにちは、{$name}！")]);
        let empty = WorkItem {
            candidate: String::new(),
            ..filled[0].clone()
        };
        for at in [0, filled.len()] {
            let mut entries = filled.clone();
            entries.insert(at, empty.clone());
            let answer = answered(&owner(), &current, &entries, &BTreeSet::new()).unwrap();
            assert_eq!(answer.translations.len(), 2, "at {at}");
        }
    }

    #[test]
    fn an_invalid_candidate_is_named_by_the_item_it_answers() {
        let current = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        let mut answers = filled(&current, &[("b", "こんにちは、{$name}！")]);
        answers[0].place = "src/elsewhere.ts:1:1".to_owned();
        let SyncFailure::Rejected(rejections) =
            answered(&owner(), &current, &answers, &BTreeSet::new()).unwrap_err()
        else {
            panic!("rejected");
        };
        assert!(
            matches!(rejections.as_slice(), [Rejection::Invalid(r, CandidateFailure::Empty)] if r.place == "src/a.ts:2:9")
        );
    }

    #[test]
    fn each_item_carries_where_its_message_is_declared() {
        let items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
        assert_eq!(items[0].place, "src/a.ts:2:9");
        assert_eq!(items[0].text, "'a'");
    }

    #[test]
    fn each_parameter_carries_the_kind_its_source_fixes() {
        let mut counted = message("c", "{$count :number} by {$name}", &["count", "name"]);
        counted.kinds = vec![Kind::Number, Kind::Text];
        let items = derived(&[counted], &locales(), "en", &Store::new(&owner()));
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
        let items = derived(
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
        let items = derived(&messages(), &locales(), "en", &Store::new(&owner()));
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

    fn translated(id: &str, revision: &str, locale: &str, mf2: &str) -> Translation {
        Translation {
            intent_id: id.to_owned(),
            intent_revision: revision.to_owned(),
            definition_locale: locale.to_owned(),
            mf2_source: mf2.to_owned(),
        }
    }

    /// A Store whose French says `Save` and the greeting.
    fn in_french() -> Store {
        let mut store = Store::new(&owner());
        store.select([
            translated("a", "rev-a", "fr", "Enregistrer"),
            translated("b", "rev-b", "fr", "Bonjour {$name}"),
        ]);
        store
    }

    /// The work set of `store` in Canadian French, where `need` says what
    /// each message may do without.
    fn canadian(store: &Store, need: impl Fn(&str) -> Option<Need>) -> Vec<WorkItem> {
        derive_work_set(
            &messages(),
            &["en".to_owned(), "fr-CA".to_owned()],
            "en",
            store,
            |message, _| need(&message.intent_id),
            &[],
        )
    }

    fn optional(locale: &str) -> Need {
        Need::Optional(locale.to_owned())
    }

    fn current(locale: &str, message: &str) -> Current {
        Current {
            locale: locale.to_owned(),
            message: message.to_owned(),
        }
    }

    #[test]
    fn an_optional_item_says_what_a_build_shows_without_it() {
        let items = canadian(&in_french(), |id| {
            Some(optional(if id == "a" { "en" } else { "fr" }))
        });
        assert!(items.iter().all(|item| item.optional));
        // The source stands in as the simplest message, French as its Store
        // holds it.
        assert_eq!(items[0].current, Some(current("en", "Save")));
        assert_eq!(items[1].current, Some(current("fr", "Bonjour {$name}")));
        // Neither asks to revise a translation into its own locale.
        assert!(items.iter().all(|item| item.revised().is_none()));
        let items = canadian(&in_french(), |_| Some(one_of(&["fr-CA"])));
        assert!(items
            .iter()
            .all(|item| !item.optional && item.current.is_none()));
        assert!(canadian(&in_french(), |_| None).is_empty());
    }

    #[test]
    fn the_required_items_come_first() {
        let items = canadian(&in_french(), |id| {
            if id == "a" {
                Some(optional("fr"))
            } else {
                Some(one_of(&["fr-CA"]))
            }
        });
        assert_eq!(
            items
                .iter()
                .map(|item| (item.intent_id.as_str(), item.optional))
                .collect::<Vec<_>>(),
            [("b", false), ("a", true)]
        );
    }

    #[test]
    fn an_item_shows_the_translation_made_before_its_message_changed() {
        let mut store = in_french();
        store.select([translated("a", "rev-older", "fr-CA", "Sauvegarder")]);
        for need in [one_of(&["fr-CA"]), optional("fr")] {
            let items = canadian(&store, |_| Some(need.clone()));
            let of = |id: &str| items.iter().find(|item| item.intent_id == id).unwrap();
            assert_eq!(of("a").previous.as_deref(), Some("Sauvegarder"), "{need:?}");
            assert_eq!(of("b").previous, None, "{need:?}");
        }
    }

    /// The items of `Save` in the locales of `needs`, requested in this
    /// order, each as its locale and whether it is optional, with `filled`,
    /// a candidate for each locale, to answer them from.
    fn shared(needs: &[(&str, Need)], filled: &[(&str, &str)]) -> Vec<(String, bool)> {
        let message = messages().remove(1);
        assert_eq!(message.intent_id, "a");
        let requested: Vec<String> = needs
            .iter()
            .map(|(locale, _)| (*locale).to_owned())
            .collect();
        let store = in_french();
        let derived = |filled: &[WorkItem]| {
            derive_work_set(
                std::slice::from_ref(&message),
                &requested,
                "en",
                &store,
                |_, locale| {
                    let (_, need) = needs.iter().find(|(each, _)| *each == locale)?;
                    Some(need.clone())
                },
                filled,
            )
        };
        let entries: Vec<WorkItem> = derived(&[])
            .into_iter()
            .filter_map(|item| {
                let (_, candidate) = filled.iter().find(|(locale, _)| *locale == item.locale)?;
                Some(WorkItem {
                    candidate: (*candidate).to_owned(),
                    ..item
                })
            })
            .collect();
        derived(&entries)
            .into_iter()
            .map(|item| (item.locale, item.optional))
            .collect()
    }

    /// `items`, as `shared` returns them.
    fn marks(items: &[(&str, bool)]) -> Vec<(String, bool)> {
        items
            .iter()
            .map(|(locale, optional)| ((*locale).to_owned(), *optional))
            .collect()
    }

    #[test]
    fn a_text_that_two_locales_share_is_required_once() {
        let french = ("fr", one_of(&["fr"]));
        let canadian = ("fr-CA", one_of(&["fr-CA", "fr"]));
        let expected = marks(&[("fr", false), ("fr-CA", true)]);
        assert_eq!(shared(&[french.clone(), canadian.clone()], &[]), expected);
        // The order the locales are requested in makes no difference.
        assert_eq!(shared(&[canadian, french.clone()], &[]), expected);
        // Nor does one that would serve being further down.
        let canadian = ("fr-CA", one_of(&["fr-CA", "ja", "fr"]));
        assert_eq!(
            shared(&[canadian, ("ja", optional("en")), french], &[]),
            marks(&[("fr", false), ("fr-CA", true), ("ja", true)])
        );
    }

    #[test]
    fn a_locale_that_waits_for_another_has_nothing_to_show_yet() {
        let items = derive_work_set(
            &messages()[1..],
            &["fr".to_owned(), "fr-CA".to_owned()],
            "en",
            &Store::new(&owner()),
            |_, locale| {
                Some(if locale == "fr" {
                    one_of(&["fr"])
                } else {
                    one_of(&["fr-CA", "fr"])
                })
            },
            &[],
        );
        assert_eq!(items[1].locale, "fr-CA");
        assert!(items[1].optional);
        assert_eq!(items[1].current, None);
    }

    #[test]
    fn the_translation_that_serves_most_locales_is_required() {
        let canadian = ("fr-CA", one_of(&["fr-CA", "fr"]));
        let belgian = ("fr-BE", one_of(&["fr-BE", "fr"]));
        // French shows English without one, so it serves French as well.
        let french = ("fr", optional("en"));
        let expected = marks(&[("fr", false), ("fr-CA", true)]);
        assert_eq!(shared(&[canadian.clone(), french], &[]), expected);
        // French has one to come from France, which serves neither of the
        // others.
        let french = ("fr", one_of(&["fr", "fr-FR"]));
        let of_france = ("fr-FR", one_of(&["fr-FR"]));
        assert_eq!(
            shared(&[canadian, belgian, french, of_france], &[]),
            marks(&[
                ("fr", false),
                ("fr-FR", false),
                ("fr-BE", true),
                ("fr-CA", true)
            ])
        );
        // A build stops at one of the two that serve Canadian French, and
        // not at the other.
        let canadian = ("fr-CA", one_of(&["fr-CA", "fr-BE", "fr"]));
        let belgian = ("fr-BE", optional("en"));
        let french = ("fr", one_of(&["fr", "ja"]));
        let japanese = ("ja", optional("en"));
        assert_eq!(
            shared(&[canadian, belgian, french, japanese], &[]),
            marks(&[
                ("fr", false),
                ("fr-BE", true),
                ("fr-CA", true),
                ("ja", true)
            ])
        );
    }

    #[test]
    fn the_first_of_two_locales_that_stand_in_for_each_other_is_required() {
        assert_eq!(
            shared(
                &[
                    ("fr-CA", one_of(&["fr-CA", "fr"])),
                    ("fr", one_of(&["fr", "fr-CA"]))
                ],
                &[]
            ),
            marks(&[("fr-CA", false), ("fr", true)])
        );
    }

    #[test]
    fn a_locale_that_no_translation_serves_requires_the_first_that_stands_in() {
        let german = ("de", optional("en"));
        let french = ("fr", optional("en"));
        assert_eq!(
            shared(&[("x-demo", one_of(&["de"])), german.clone()], &[]),
            marks(&[("de", false)])
        );
        assert_eq!(
            shared(&[french, german, ("x-demo", one_of(&["de", "fr"]))], &[]),
            marks(&[("de", false), ("fr", true)])
        );
    }

    #[test]
    fn a_required_item_says_nothing_of_what_a_build_shows() {
        let items = derive_work_set(
            &messages()[1..],
            &["de".to_owned(), "x-demo".to_owned()],
            "en",
            &Store::new(&owner()),
            |_, locale| {
                Some(if locale == "de" {
                    optional("en")
                } else {
                    one_of(&["de"])
                })
            },
            &[],
        );
        let [item] = items.as_slice() else {
            panic!("{items:?}");
        };
        assert_eq!(
            (item.locale.as_str(), item.optional, &item.current),
            ("de", false, &None)
        );
    }

    #[test]
    fn of_translations_that_serve_alike_the_filled_one_is_required() {
        let needs = [("fr", optional("en")), ("fr-CA", one_of(&["fr-CA", "fr"]))];
        assert_eq!(
            shared(&needs, &[("fr-CA", "Sauvegarder")]),
            marks(&[("fr-CA", false), ("fr", true)])
        );
        // An entry that is not filled does not count.
        assert_eq!(
            shared(&needs, &[("fr-CA", "")]),
            marks(&[("fr", false), ("fr-CA", true)])
        );
        let needs = [
            ("fr-CA", one_of(&["fr-CA", "fr"])),
            ("fr", one_of(&["fr", "fr-CA"])),
        ];
        assert_eq!(
            shared(&needs, &[("fr", "Enregistrer")]),
            marks(&[("fr", false), ("fr-CA", true)])
        );
    }

    #[test]
    fn a_translation_that_is_filled_does_not_serve_where_none_may_stand_in() {
        assert_eq!(
            shared(
                &[("fr", one_of(&["fr"])), ("fr-CA", one_of(&["fr-CA", "fr"]))],
                &[("fr-CA", "Sauvegarder")]
            ),
            marks(&[("fr", false), ("fr-CA", true)])
        );
    }

    #[test]
    fn an_entry_of_another_message_or_revision_does_not_count_as_filled() {
        let store = Store::new(&owner());
        let derived = |filled: &[WorkItem]| {
            derive_work_set(
                &messages(),
                &["fr".to_owned(), "fr-CA".to_owned()],
                "en",
                &store,
                |message, locale| {
                    (message.intent_id == "a").then(|| {
                        if locale == "fr" {
                            optional("en")
                        } else {
                            one_of(&["fr-CA", "fr"])
                        }
                    })
                },
                filled,
            )
        };
        let canadian = |items: Vec<WorkItem>| {
            let mut items = items.into_iter();
            items.find(|item| item.locale == "fr-CA").unwrap()
        };
        let optional_after = |id: &str, revision: &str| {
            let entry = WorkItem {
                intent_id: id.to_owned(),
                intent_revision: revision.to_owned(),
                candidate: "Sauvegarder".to_owned(),
                ..canadian(derived(&[]))
            };
            canadian(derived(&[entry])).optional
        };
        assert!(!optional_after("a", "rev-a"));
        assert!(optional_after("b", "rev-a"));
        assert!(optional_after("a", "rev-older"));
    }

    #[test]
    fn a_revision_shows_the_translation_selected_for_the_message() {
        let store = in_french();
        let greeting = &messages()[0];
        let item = revision(greeting, "fr", "en", &store).unwrap();
        assert!(item.optional);
        assert_eq!(item.current, Some(current("fr", "Bonjour {$name}")));
        assert_eq!(item.revised(), Some("Bonjour {$name}"));
        assert_eq!((item.locale.as_str(), item.candidate.as_str()), ("fr", ""));
        // There is none to revise in the source locale, in a locale without
        // a translation, or once the message changed.
        assert_eq!(revision(greeting, "en", "en", &store), None);
        assert_eq!(revision(greeting, "ja", "en", &store), None);
        let mut changed = greeting.clone();
        changed.revision = "rev-b2".to_owned();
        assert_eq!(revision(&changed, "fr", "en", &store), None);
    }

    #[test]
    fn items_are_in_the_order_of_their_places_and_then_in_locale_order() {
        let placed = |id: &str, place: &str| SourceMessage {
            place: place.to_owned(),
            ..message(id, "Save", &[])
        };
        let items = derive_work_set(
            &[
                placed("a", "src/b.ts:1:1"),
                placed("b", "src/a.ts:10:3"),
                placed("c", "src/a.ts:9:30"),
                placed("d", "src/a.ts:9:4"),
            ],
            &["ja".to_owned(), "fr-CA".to_owned()],
            "en",
            &Store::new(&owner()),
            |_, locale| Some(one_of(&[locale])),
            &[],
        );
        assert_eq!(
            items
                .iter()
                .map(|item| (item.intent_id.as_str(), item.locale.as_str()))
                .collect::<Vec<_>>(),
            [
                ("d", "fr-CA"),
                ("d", "ja"),
                ("c", "fr-CA"),
                ("c", "ja"),
                ("b", "fr-CA"),
                ("b", "ja"),
                ("a", "fr-CA"),
                ("a", "ja"),
            ]
        );
    }

    #[test]
    fn a_place_is_ordered_by_its_path_and_then_by_numbers() {
        assert_eq!(place_key("src/app.ts:21:8"), ("src/app.ts", 21, 8));
        // A path may hold a colon itself.
        assert_eq!(place_key("src/a:b.ts:3:40"), ("src/a:b.ts", 3, 40));
        assert!(place_key("src/app.ts:9:30") < place_key("src/app.ts:10:3"));
        assert!(place_key("src/app.ts:9:4") < place_key("src/app.ts:9:30"));
        assert!(place_key("src/app.ts:99:1") < place_key("src/b.ts:1:1"));
    }

    #[test]
    fn a_revision_comes_after_what_is_required_and_before_what_is_optional() {
        let store = in_french();
        let mut items = canadian(&store, |id| {
            Some(if id == "a" {
                optional("fr")
            } else {
                one_of(&["fr-CA"])
            })
        });
        items.push(revision(&messages()[0], "fr", "en", &store).unwrap());
        in_order(&mut items);
        assert_eq!(
            items
                .iter()
                .map(|item| (item.intent_id.as_str(), item.locale.as_str()))
                .collect::<Vec<_>>(),
            [("b", "fr-CA"), ("b", "fr"), ("a", "fr-CA")]
        );
    }

    /// The candidates of `items`, by Intent ID, as `answers` fills them.
    fn answer_of(
        items: &[WorkItem],
        answers: &[(&str, &str)],
    ) -> Result<Vec<(String, String)>, Vec<Rejection>> {
        match answered(&owner(), items, &filled(items, answers), &BTreeSet::new()) {
            Ok(answer) => Ok(answer
                .translations
                .into_iter()
                .map(|translation| (translation.intent_id, translation.mf2_source))
                .collect()),
            Err(SyncFailure::Rejected(rejections)) => Err(rejections),
            Err(other) => panic!("{other}"),
        }
    }

    #[test]
    fn an_optional_item_may_be_left_empty_and_a_required_one_may_not() {
        let items = canadian(&in_french(), |id| {
            if id == "a" {
                Some(optional("fr"))
            } else {
                Some(one_of(&["fr-CA"]))
            }
        });
        assert_eq!(
            answer_of(&items, &[("b", "Allô {$name}")]),
            Ok(vec![("b".to_owned(), "Allô {$name}".to_owned())])
        );
        assert_eq!(
            answer_of(&items, &[("a", "Sauvegarder"), ("b", "Allô {$name}")])
                .unwrap()
                .len(),
            2
        );
        let rejections = answer_of(&items, &[("a", "Sauvegarder")]).unwrap_err();
        assert!(
            matches!(rejections.as_slice(), [Rejection::Invalid(subject, CandidateFailure::Empty)] if subject.requirement.intent_id == "b"),
            "{rejections:?}"
        );
        // A filled one is checked as any other, and refuses them all.
        let rejections = answer_of(&items, &[("a", "{$"), ("b", "Allô {$name}")]).unwrap_err();
        assert!(
            matches!(rejections.as_slice(), [Rejection::Invalid(subject, CandidateFailure::Invalid(_))] if subject.requirement.intent_id == "a"),
            "{rejections:?}"
        );
    }

    #[test]
    fn the_optional_items_left_empty_are_counted_with_or_without_an_entry() {
        let items = canadian(&in_french(), |_| Some(optional("fr")));
        let left = |entries: &[WorkItem]| {
            let answer = answered(&owner(), &items, entries, &BTreeSet::new()).unwrap();
            (answer.translations.len(), answer.left)
        };
        assert_eq!(left(&items), (0, 2));
        assert_eq!(left(&items[..1]), (0, 2));
        assert_eq!(left(&[]), (0, 2));
        assert_eq!(left(&filled(&items, &[("a", "Sauvegarder")])), (1, 1));
    }

    #[test]
    fn the_project_and_not_the_file_says_which_items_are_required() {
        let items = canadian(&in_french(), |_| Some(one_of(&["fr-CA"])));
        // The file was written while the configuration let them fall back,
        // or was edited to say so.
        let mut entries = filled(&items, &[("a", "Sauvegarder")]);
        for entry in &mut entries {
            entry.optional = true;
        }
        let failure = answered(&owner(), &items, &entries, &BTreeSet::new()).unwrap_err();
        assert!(
            matches!(&failure, SyncFailure::Rejected(rejections) if matches!(rejections.as_slice(), [Rejection::Invalid(_, CandidateFailure::Empty)])),
            "{failure}"
        );
    }

    #[test]
    fn a_revision_is_taken_only_from_the_translation_selected_now() {
        let store = in_french();
        let item = revision(&messages()[1], "fr", "en", &store).unwrap();
        let answer = |entry: WorkItem| {
            answer(
                &owner(),
                std::slice::from_ref(&item),
                &[entry],
                &store,
                &BTreeSet::new(),
                |_| None,
            )
        };
        let revised = |shown: Option<Current>, candidate: &str| WorkItem {
            current: shown,
            candidate: candidate.to_owned(),
            ..item.clone()
        };
        let taken = answer(revised(Some(current("fr", "Enregistrer")), "Sauvegarder")).unwrap();
        assert_eq!(taken.translations[0].mf2_source, "Sauvegarder");
        assert_eq!(taken.left, 0);
        // Left empty, it changes nothing, whatever is selected now.
        assert_eq!(
            answer(revised(Some(current("fr", "Autre")), ""))
                .unwrap()
                .left,
            1
        );
        for shown in [Some(current("fr", "Autre")), None] {
            let failure = answer(revised(shown, "Sauvegarder")).unwrap_err();
            assert_eq!(
                failure,
                SyncFailure::Rejected(vec![Rejection::Changed(item.subject())])
            );
            assert!(
                failure
                    .to_string()
                    .ends_with("in fr: its translation changed since the entry was written"),
                "{failure}"
            );
        }
    }

    #[test]
    fn a_revision_of_a_translation_that_is_gone_answers_the_item_it_left() {
        // Another edit removed the translation, so the message needs one.
        let store = in_french();
        let items = canadian(&store, |id| (id == "a").then(|| one_of(&["fr-CA"])));
        let entry = WorkItem {
            optional: true,
            current: Some(current("fr-CA", "Enregistrer")),
            candidate: "Sauvegarder".to_owned(),
            ..items[0].clone()
        };
        assert_eq!(entry.revised(), Some("Enregistrer"));
        // A work set written again keeps the candidate for it as well.
        let mut again = items.clone();
        let kept = keep_filled(&mut again, std::slice::from_ref(&entry), &store);
        assert_eq!((kept.kept, kept.dropped), (1, 0));
        assert_eq!(again[0].candidate, "Sauvegarder");
        let answer = answered(&owner(), &items, &[entry], &BTreeSet::new()).unwrap();
        assert_eq!(answer.translations.len(), 1);
    }

    /// What becomes of a filled revision of the French translation `shown`
    /// where a build refuses the one there is, which its item does not show:
    /// whether a work set written again keeps it, and its answer.
    fn where_a_build_refuses_the_french(shown: &str) -> (bool, Result<Answer, SyncFailure>) {
        let store = in_french();
        let items = derive_work_set(
            &messages()[1..],
            &["fr".to_owned()],
            "en",
            &store,
            |_, locale| Some(one_of(&[locale])),
            &[],
        );
        assert_eq!((items[0].optional, items[0].revised()), (false, None));
        let entry = WorkItem {
            optional: true,
            current: Some(current("fr", shown)),
            candidate: "Sauvegarder".to_owned(),
            ..items[0].clone()
        };
        let mut again = items.clone();
        let kept = keep_filled(&mut again, std::slice::from_ref(&entry), &store);
        assert_eq!(kept.kept + kept.dropped, 1);
        let assembled = BTreeSet::new();
        let answer = answer(&owner(), &items, &[entry], &store, &assembled, |_| None);
        (kept.kept == 1, answer)
    }

    #[test]
    fn a_revision_is_not_taken_over_another_translation_a_build_refuses() {
        let (kept, answer) = where_a_build_refuses_the_french("Autre");
        assert!(!kept);
        assert!(
            matches!(&answer, Err(SyncFailure::Rejected(rejections)) if matches!(rejections.as_slice(), [Rejection::Changed(_)])),
            "{answer:?}"
        );
    }

    #[test]
    fn a_revision_of_the_translation_a_build_has_come_to_refuse_is_taken() {
        // As when a use of the message changed, and the translation did not.
        let (kept, answer) = where_a_build_refuses_the_french("Enregistrer");
        assert!(kept);
        assert_eq!(answer.unwrap().translations[0].mf2_source, "Sauvegarder");
    }

    #[test]
    fn an_entry_that_answers_nothing_says_whether_its_message_is_translated() {
        let items = canadian(&in_french(), |_| Some(optional("fr")));
        let mut entries = filled(&items, &[("a", "Sauvegarder"), ("b", "Allô {$name}")]);
        // An optional one that is not filled asks for nothing.
        entries[1].candidate.clear();
        // What would revise the translation says where its message is now.
        let revising = |entry: &WorkItem| WorkItem {
            place: "src/moved.ts:7:9".to_owned(),
            ..entry.clone()
        };
        let rejections = |entries: &[WorkItem], translated: bool| match answer(
            &owner(),
            &[],
            entries,
            &Store::default(),
            &BTreeSet::new(),
            |entry| translated.then(|| revising(entry)),
        ) {
            Err(SyncFailure::Rejected(rejections)) => rejections,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            rejections(&entries, true),
            [Rejection::Translated(revising(&entries[0]).subject())]
        );
        assert_eq!(
            rejections(&entries, false),
            [Rejection::Unsolicited(entries[0].subject())]
        );
        assert!(SyncFailure::Rejected(rejections(&entries, true))
            .to_string()
            .ends_with("in fr-CA: it has a translation already"));
        // One that is not optional has something to say even when empty, and
        // asks to replace nothing.
        entries[1].optional = false;
        assert_eq!(
            rejections(&entries[1..], true),
            [Rejection::Unsolicited(entries[1].subject())]
        );
    }

    #[test]
    fn a_candidate_is_kept_only_for_the_translation_it_revises() {
        let store = in_french();
        let item = revision(&messages()[1], "fr", "en", &store).unwrap();
        let kept = |shown: Option<Current>| {
            let previous = WorkItem {
                current: shown,
                candidate: "Sauvegarder".to_owned(),
                ..item.clone()
            };
            let mut items = [item.clone()];
            let kept = keep_filled(&mut items, &[previous], &store);
            assert_eq!(items[0].candidate.is_empty(), kept.kept == 0);
            (kept.kept, kept.dropped)
        };
        assert_eq!(kept(Some(current("fr", "Enregistrer"))), (1, 0));
        assert_eq!(kept(Some(current("fr", "Autre"))), (0, 1));
        // One filled before there was a translation was not made to revise
        // it.
        assert_eq!(kept(None), (0, 1));
        assert_eq!(kept(Some(current("en", "Save"))), (0, 1));
    }

    #[test]
    fn the_file_writes_what_an_item_has_and_reads_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        let mut store = in_french();
        store.select([translated("a", "rev-older", "fr-CA", "Sauvegarder")]);
        let items = canadian(&store, |id| {
            if id == "a" {
                Some(optional("fr"))
            } else {
                Some(one_of(&["fr-CA"]))
            }
        });
        export(&path, &items).unwrap();
        assert_eq!(read_filled(&path).unwrap(), items);
        let text = fs::read_to_string(&path).unwrap();
        assert!(
            text.contains(concat!(
                "      \"parameters\": [],\n",
                "      \"optional\": true,\n",
                "      \"current\": {\n",
                "        \"locale\": \"fr\",\n",
                "        \"message\": \"Enregistrer\"\n",
                "      },\n",
                "      \"previous\": \"Sauvegarder\",\n",
                "      \"candidate\": \"\"\n",
            )),
            "{text}"
        );
        // The required one has none of the three.
        for member in ["optional", "current", "previous"] {
            assert_eq!(
                text.matches(&format!("\"{member}\"")).count(),
                1,
                "{member}"
            );
        }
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
