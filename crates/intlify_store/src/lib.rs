// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental local Store: one file of selected translations
//! per locale, kept beside the identity registry and reviewed as source.
//!
//! A record names exactly what it translates: the Intent ID, the Intent
//! revision, and the locale, with the MF2 text. A candidate is validated by
//! the same message analysis that reads source declarations, and its
//! parameter names have to be exactly the source's. A build reads a record
//! only for the exact requirement it was selected for, so a record of an
//! older revision never stands in for the current one.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Read as _, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use intlify_authoring::{
    analyze_message, markup_nests, AnalysisWorkspace, AuthoringLimits, ByteRange, Declaration,
    Detail, Diagnostic, Expression, Function, IntegrityDigest, MessageBody, MessageInput,
    MessageProjection, Occurrence, OccurrenceRole, OwnerIdentity, PatternPart, SourceSnapshot,
    Value, VersionedIdentity,
};
use intlify_execution::{compare_translation, prepare, Kind, Unsupported};
use intlify_planning::Requirement;
use intlify_shared_json::encoding::digest_bytes;
use serde::{Deserialize, Serialize};

const FORMAT: &str = "intlify-local-store";
const REVISION: &str = "0";
/// The most bytes one file of the Store takes.
pub const MAX_FILE_BYTES: u64 = 256 * 1024 * 1024;
const TEMPORARY_ATTEMPTS: usize = 64;

/// One selected translation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Translation {
    /// The Intent ID it translates.
    pub intent_id: String,
    /// The Intent revision it was made for.
    pub intent_revision: String,
    /// The locale it is in.
    pub definition_locale: String,
    /// The message, in MF2.
    pub mf2_source: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LocaleFile {
    format: String,
    revision: String,
    locale: String,
    translations: Vec<Translation>,
}

/// Why the Store cannot be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StoreFailure {
    /// The file system refused an operation on this path.
    Io(PathBuf, io::ErrorKind),
    /// A file is not a Store file of this locale, or repeats a requirement.
    Unreadable(PathBuf, String),
    /// The file of a locale would be larger than a Store file may be read.
    TooLarge(PathBuf),
}

impl fmt::Display for StoreFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read or write {}: {kind}", path.display()),
            Self::Unreadable(path, reason) => write!(f, "{}: {reason}", path.display()),
            Self::TooLarge(path) => write!(
                f,
                "{}: the file would be larger than the {} MiB a Store file may hold",
                path.display(),
                MAX_FILE_BYTES / (1024 * 1024)
            ),
        }
    }
}

/// Why a candidate cannot be selected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateFailure {
    /// The candidate is empty.
    Empty,
    /// The candidate is not valid MF2; each diagnostic's code says why, and
    /// where when it names a part of the candidate.
    Invalid(Vec<String>),
    /// The candidate's parameter names are not the source's.
    Parameters {
        /// The source's names.
        expected: Vec<String>,
        /// The candidate's names.
        found: Vec<String>,
    },
    /// The candidate is outside the execution profile under the kinds its
    /// source fixes, such as a numeric function on a text parameter.
    Unsupported(Unsupported),
}

impl fmt::Display for CandidateFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("the candidate is empty"),
            Self::Invalid(codes) => {
                write!(f, "the candidate is not valid MF2 ({})", codes.join(", "))
            }
            Self::Parameters { expected, found } => write!(
                f,
                "the candidate's parameters ({}) are not the source's ({})",
                found.join(", "),
                expected.join(", ")
            ),
            Self::Unsupported(reason) => write!(f, "the candidate cannot be built: {reason}"),
        }
    }
}

/// A candidate that validated, with what it asks of a call that its source
/// does not, and whether it says anything its source does not.
#[derive(Debug, Clone, PartialEq)]
pub struct Validated {
    /// The candidate's projection.
    pub message: MessageProjection,
    /// What a call may find failing in the candidate's locale alone.
    pub warnings: Vec<CandidateWarning>,
    /// Whether the candidate is the source again, with a word in it. That is
    /// a translation into a locale of the same language, and hardly into
    /// another, which only a caller that knows both locales can tell.
    pub unchanged: bool,
}

/// Why a Store supplies no definition for a requirement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupplied {
    /// No translation of the message into the locale is selected.
    Missing,
    /// Only a translation of another revision of the message is selected, as
    /// after its source changed.
    Stale,
    /// The translation selected for the requirement does not pass, for this
    /// reason.
    Invalid(CandidateFailure),
}

/// Something to tell the author of a valid candidate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CandidateWarning {
    /// It asks of a call what its source does not: it formats with a numeric
    /// function a parameter the source leaves unannotated, which a call may
    /// give text.
    NumberFunction(String),
    /// It is the same as its source, for a locale of another language.
    Unchanged,
}

impl fmt::Display for CandidateWarning {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NumberFunction(name) => write!(
                f,
                "the source leaves ${name} unannotated, so a call may give it text, which the candidate formats with a numeric function and fails in this locale alone"
            ),
            Self::Unchanged => {
                f.write_str("the candidate is the same as its source, so the message shows untranslated in this locale")
            }
        }
    }
}

/// An Intent's ID, its revision, and a locale.
type Key = (String, String, String);

/// The selected translations of the requested locales.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store {
    owner: Option<OwnerIdentity>,
    by_requirement: BTreeMap<Key, Translation>,
}

/// The path of a locale's file in a Store directory.
pub fn locale_path(dir: &Path, locale: &str) -> PathBuf {
    dir.join(format!("{locale}.json"))
}

/// The bytes of the file at `path`, when there is one: a regular file of at
/// most [`MAX_FILE_BYTES`], read whole.
fn bounded(path: &Path) -> Result<Option<Vec<u8>>, StoreFailure> {
    let refused = |why: String| Err(StoreFailure::Unreadable(path.to_owned(), why));
    let too_large = format!(
        "larger than the {} MiB a Store file may hold",
        MAX_FILE_BYTES / (1024 * 1024)
    );
    match fs::metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(StoreFailure::Io(path.to_owned(), error.kind())),
        Ok(metadata) if !metadata.is_file() => return refused("not a regular file".to_owned()),
        Ok(metadata) if metadata.len() > MAX_FILE_BYTES => return refused(too_large),
        Ok(_) => {}
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| StoreFailure::Io(path.to_owned(), error.kind()))?;
    // The file may have grown since its size was read.
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return refused(too_large);
    }
    Ok(Some(bytes))
}

/// The bytes of one locale's file as [`Store::read_files`] read them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreFile {
    /// The locale.
    pub locale: String,
    /// Where the file is.
    pub path: PathBuf,
    /// Its bytes, or `None` when the locale has no file.
    pub bytes: Option<Vec<u8>>,
}

impl Store {
    /// An empty Store of `owner`'s messages.
    pub fn new(owner: &OwnerIdentity) -> Self {
        Self {
            owner: Some(owner.clone()),
            by_requirement: BTreeMap::new(),
        }
    }

    /// Read the files of `locales` from `dir`. A locale without a file has
    /// no translation.
    pub fn read(
        dir: &Path,
        owner: &OwnerIdentity,
        locales: &[String],
    ) -> Result<Self, StoreFailure> {
        Self::from_files(owner, &Self::read_files(dir, locales)?)
    }

    /// Read the bytes of the file of each of `locales` from `dir`, without
    /// reading what they hold, so that a caller can name the bytes the
    /// Store is made from; [`Store::from_files`] makes it.
    pub fn read_files(dir: &Path, locales: &[String]) -> Result<Vec<StoreFile>, StoreFailure> {
        locales
            .iter()
            .map(|locale| {
                let path = locale_path(dir, locale);
                let bytes = bounded(&path)?;
                Ok(StoreFile {
                    locale: locale.clone(),
                    path,
                    bytes,
                })
            })
            .collect()
    }

    /// The Store of `owner` that `files` hold, as [`Store::read_files`]
    /// read them.
    pub fn from_files(owner: &OwnerIdentity, files: &[StoreFile]) -> Result<Self, StoreFailure> {
        let mut store = Self::new(owner);
        for read in files {
            let Some(bytes) = &read.bytes else {
                continue;
            };
            let (locale, path) = (&read.locale, read.path.clone());
            let file: LocaleFile = serde_json::from_slice(bytes)
                .map_err(|error| StoreFailure::Unreadable(path.clone(), error.to_string()))?;
            if file.format != FORMAT || file.revision != REVISION || file.locale != *locale {
                return Err(StoreFailure::Unreadable(
                    path,
                    format!("not a {FORMAT} file of {locale}"),
                ));
            }
            for translation in file.translations {
                if translation.definition_locale != *locale {
                    return Err(StoreFailure::Unreadable(
                        path,
                        format!(
                            "a translation into {} in the file of {locale}",
                            translation.definition_locale
                        ),
                    ));
                }
                let key = key_of(&translation);
                if store.by_requirement.insert(key, translation).is_some() {
                    return Err(StoreFailure::Unreadable(
                        path,
                        "a requirement is selected twice".to_owned(),
                    ));
                }
            }
        }
        Ok(store)
    }

    /// The translation selected for exactly `requirement`.
    pub fn translation(&self, requirement: &Requirement) -> Option<&Translation> {
        self.by_requirement.get(&(
            requirement.intent_id.clone(),
            requirement.revision.clone(),
            requirement.locale.clone(),
        ))
    }

    /// The translation of `requirement`'s Intent into its locale that is
    /// selected for another revision than `requirement`'s, as after the
    /// source message changed.
    pub fn earlier(&self, requirement: &Requirement) -> Option<&Translation> {
        self.of_intent(&requirement.intent_id)
            .find(|((_, revision, locale), _)| {
                *locale == requirement.locale && *revision != requirement.revision
            })
            .map(|(_, translation)| translation)
    }

    /// The translations of the Intent `intent_id`, with their keys.
    fn of_intent(&self, intent_id: &str) -> impl Iterator<Item = (&Key, &Translation)> {
        // They are together, in the order of their keys.
        let intent_id = intent_id.to_owned();
        let first = (intent_id.clone(), String::new(), String::new());
        self.by_requirement
            .range(first..)
            .take_while(move |((of, _, _), _)| *of == intent_id)
    }

    /// The definition the Store supplies for `requirement`: the translation
    /// selected for exactly it, when it passes, as [`validate_candidate`]
    /// checks it, what a build checks: against its `source` message, the
    /// source's parameter names and kinds, and whether a use `assembles` the
    /// message into DOM nodes. A record that no longer does, as when a use
    /// begins to assemble a message its markup cannot be assembled for,
    /// supplies nothing.
    ///
    /// # Errors
    ///
    /// Returns why the Store supplies nothing for `requirement`.
    pub fn supply(
        &self,
        requirement: &Requirement,
        source: &str,
        parameters: &[String],
        kinds: &[Kind],
        assembles: bool,
    ) -> Result<MessageProjection, Unsupplied> {
        let (Some(owner), Some(translation)) = (&self.owner, self.translation(requirement)) else {
            return Err(if self.earlier(requirement).is_some() {
                Unsupplied::Stale
            } else {
                Unsupplied::Missing
            });
        };
        validate_candidate(
            owner,
            source,
            parameters,
            kinds,
            &translation.mf2_source,
            assembles,
        )
        .map(|validated| validated.message)
        .map_err(Unsupplied::Invalid)
    }

    /// Select `translations`, each replacing what was selected for the same
    /// Intent and locale, at any revision.
    pub fn select(&mut self, translations: impl IntoIterator<Item = Translation>) {
        for translation in translations {
            let replaced: Vec<Key> = self
                .of_intent(&translation.intent_id)
                .map(|(key, _)| key)
                .filter(|(_, _, locale)| *locale == translation.definition_locale)
                .cloned()
                .collect();
            for key in &replaced {
                self.by_requirement.remove(key);
            }
            self.by_requirement
                .insert(key_of(&translation), translation);
        }
    }

    /// Write the file of each of `locales` into `dir`, in Intent ID order.
    ///
    /// Every file is written and synced under a temporary name of its own
    /// before any of them replaces its locale's file, so a failure while
    /// writing them, a file over the bound included, changes nothing. The
    /// replacements themselves are one rename per file: a failure among
    /// them leaves the locales before it replaced.
    pub fn write(&self, dir: &Path, locales: &[String]) -> Result<(), StoreFailure> {
        self.write_within(dir, locales, MAX_FILE_BYTES)
    }

    /// As [`Self::write`], where a file may hold `most` bytes.
    fn write_within(&self, dir: &Path, locales: &[String], most: u64) -> Result<(), StoreFailure> {
        fs::create_dir_all(dir).map_err(|error| StoreFailure::Io(dir.to_owned(), error.kind()))?;
        let mut staged = Vec::with_capacity(locales.len());
        for locale in locales {
            let path = locale_path(dir, locale);
            let bytes = self.file_bytes(locale);
            let temporary = if bytes.len() as u64 > most {
                Err(StoreFailure::TooLarge(path.clone()))
            } else {
                stage(&path, &bytes).map_err(|error| StoreFailure::Io(path.clone(), error.kind()))
            };
            match temporary {
                Ok(temporary) => staged.push((temporary, path)),
                Err(failure) => {
                    remove_all(staged.iter().map(|(temporary, _)| temporary));
                    return Err(failure);
                }
            }
        }
        let mut renames = staged.into_iter();
        while let Some((temporary, path)) = renames.next() {
            if let Err(error) = fs::rename(&temporary, &path) {
                let _ = fs::remove_file(&temporary);
                remove_all(renames.by_ref().map(|(temporary, _)| temporary));
                return Err(StoreFailure::Io(path, error.kind()));
            }
        }
        Ok(())
    }

    /// The bytes of `locale`'s file: its selected translations in Intent ID
    /// order.
    fn file_bytes(&self, locale: &str) -> Vec<u8> {
        let mut translations: Vec<Translation> = self
            .by_requirement
            .values()
            .filter(|translation| translation.definition_locale == locale)
            .cloned()
            .collect();
        translations.sort_by(|left, right| left.intent_id.cmp(&right.intent_id));
        let file = LocaleFile {
            format: FORMAT.to_owned(),
            revision: REVISION.to_owned(),
            locale: locale.to_owned(),
            translations,
        };
        let mut bytes = serde_json::to_vec_pretty(&file).expect("a Store file serializes");
        bytes.push(b'\n');
        bytes
    }
}

/// Validate a candidate against its `source` message, the source's
/// parameter names, and the kinds the source fixes for them, and give its
/// projection with what it asks of a call that the source does not, and
/// whether it is the source again. The
/// candidate has to use exactly the source's names, fit the execution
/// profile under those kinds, keep whether each parameter is an ordinal
/// number, and keep the source's markup; its declarations, variants, and
/// presentation options may differ from the source's. When a use
/// `assembles` the message into DOM nodes, its open and close markup also
/// have to nest, which only elements need.
pub fn validate_candidate(
    owner: &OwnerIdentity,
    source: &str,
    source_parameters: &[String],
    source_kinds: &[Kind],
    mf2: &str,
    assembles: bool,
) -> Result<Validated, CandidateFailure> {
    if mf2.is_empty() {
        return Err(CandidateFailure::Empty);
    }
    let (message, parameters) = analyze(owner, mf2)?;
    if parameters != source_parameters {
        return Err(CandidateFailure::Parameters {
            expected: source_parameters.to_vec(),
            found: parameters,
        });
    }
    prepare(&message, source_parameters, source_kinds).map_err(CandidateFailure::Unsupported)?;
    let (source, _) = analyze(owner, source)?;
    let numeric = compare_translation(&source, &message, source_parameters)
        .map_err(CandidateFailure::Unsupported)?;
    if assembles && !markup_nests(&message) {
        return Err(CandidateFailure::Unsupported(Unsupported::MarkupUnnested));
    }
    Ok(Validated {
        unchanged: message == source && has_word(&message),
        message,
        warnings: numeric
            .into_iter()
            .map(CandidateWarning::NumberFunction)
            .collect(),
    })
}

/// Whether `message` shows text with a letter in it, which reads otherwise in
/// another language: text of its own, or a literal.
fn has_word(message: &MessageProjection) -> bool {
    let patterns: Vec<&[PatternPart]> = match &message.body {
        MessageBody::Pattern(body) => vec![&body.parts],
        MessageBody::Match(body) => body
            .variants
            .iter()
            .map(|variant| &*variant.parts)
            .collect(),
    };
    patterns
        .into_iter()
        .flatten()
        .filter_map(|part| match part {
            PatternPart::Text(text) => Some(text.value.as_str()),
            PatternPart::Expression(expression) => literal_text(expression, &message.declarations),
            PatternPart::Markup(_) => None,
        })
        .any(|text| text.chars().any(char::is_alphabetic))
}

/// The text of the literal that `expression` shows, itself or by a name that
/// one of `declarations` gives it, unless a function reads it as something
/// else, such as a date.
fn literal_text<'m>(
    expression: &'m Expression,
    declarations: &'m [Declaration],
) -> Option<&'m str> {
    let is_text = |function: &Function| function.name == "string";
    if !expression.function.as_ref().is_none_or(is_text) {
        return None;
    }
    match expression.operand.as_ref()? {
        Value::Literal(literal) => Some(&literal.value),
        Value::Variable(variable) => {
            let mut places = declarations.iter().enumerate();
            let (place, local) = places.find_map(|(place, declaration)| match declaration {
                Declaration::Local(local) if local.name == variable.name => Some((place, local)),
                _ => None,
            })?;
            // It reads only the names declared before it.
            literal_text(&local.expression, &declarations[..place])
        }
    }
}

fn analyze(
    owner: &OwnerIdentity,
    mf2: &str,
) -> Result<(MessageProjection, Vec<String>), CandidateFailure> {
    let digest = IntegrityDigest::from_hash(digest_bytes(mf2.as_bytes()));
    let snapshot = SourceSnapshot::new(
        owner.clone(),
        "store.candidate",
        &digest.as_str()[7..23],
        VersionedIdentity::literal("intlify-store-candidate", "0"),
        mf2.len() as u64,
        digest.as_str(),
    )
    .map_err(|_| CandidateFailure::Invalid(vec!["snapshot".to_owned()]))?;
    let occurrence = Occurrence::new(
        snapshot,
        ByteRange::new(0, mf2.len() as u64).expect("a whole range"),
        OccurrenceRole::Mf2Declaration,
    )
    .map_err(|_| CandidateFailure::Invalid(vec!["occurrence".to_owned()]))?;
    let analysis = analyze_message(
        MessageInput::Mf2(mf2),
        &occurrence,
        &limits(),
        &mut AnalysisWorkspace::new(),
    )
    .map_err(|failure| CandidateFailure::Invalid(vec![format!("{failure:?}")]))?;
    let Some(facts) = analysis.facts().filter(|_| !analysis.is_blocked()) else {
        return Err(CandidateFailure::Invalid(
            analysis
                .diagnostics()
                .iter()
                .map(|diagnostic| reason(mf2, diagnostic))
                .collect(),
        ));
    };
    Ok((facts.message().clone(), facts.parameters().to_vec()))
}

/// Why `diagnostic` refuses the candidate `mf2`, with the character the
/// part it names starts at. The candidate is the MF2 itself, so a range in
/// the message is a range in the candidate.
fn reason(mf2: &str, diagnostic: &Diagnostic) -> String {
    let code = diagnostic
        .detail()
        .map_or(diagnostic.origin().code(), Detail::as_str);
    match diagnostic.message_range() {
        Some(range) => {
            let start = usize::try_from(range.range().start()).unwrap_or(usize::MAX);
            let before = mf2.get(..start).unwrap_or(mf2);
            format!("{code} at character {}", before.chars().count() + 1)
        }
        None => code.to_owned(),
    }
}

fn limits() -> AuthoringLimits {
    AuthoringLimits {
        declarations: 1,
        message_text_bytes: 64 * 1024,
        emitted_mf2_bytes: 128 * 1024,
        extraction_segments: 4096,
        parameter_names: 64,
        parameter_name_bytes: 256,
        metadata_value_bytes: 16 * 1024,
        vocabulary_members: 256,
        projection_nodes: 1 << 16,
        projection_depth: 64,
        diagnostics: 256,
    }
}

fn key_of(translation: &Translation) -> Key {
    (
        translation.intent_id.clone(),
        translation.intent_revision.clone(),
        translation.definition_locale.clone(),
    )
}

/// Replace the file at `path` with `bytes`, written and synced under a
/// temporary name of their own beside it and renamed over it, so a reader
/// sees the old file or the new one, whole, and a concurrent writer never
/// writes into this one's temporary file.
pub fn replace_file(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temporary = stage(path, bytes)?;
    fs::rename(&temporary, path).inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

/// Write `bytes` to a new temporary file beside `path`, synced, and give
/// its path. A failure leaves no temporary file behind.
fn stage(path: &Path, bytes: &[u8]) -> io::Result<PathBuf> {
    let (temporary, mut file) = create_temporary(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    match written {
        Ok(()) => Ok(temporary),
        Err(error) => {
            let _ = fs::remove_file(&temporary);
            Err(error)
        }
    }
}

/// Create a file beside `path` under a name this process has not used.
///
/// The file is created only where nothing exists, so whatever is already in
/// the directory under that name, a link or another writer's temporary
/// file, is never followed or truncated: the next name is tried instead.
fn create_temporary(path: &Path) -> io::Result<(PathBuf, fs::File)> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    for _ in 0..TEMPORARY_ATTEMPTS {
        let temporary = path.with_file_name(format!(
            ".{name}.{}-{}.tmp",
            process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

fn remove_all<P: AsRef<Path>>(paths: impl IntoIterator<Item = P>) {
    for path in paths {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::OwnerKind;

    use super::*;

    fn owner() -> OwnerIdentity {
        OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap()
    }

    fn translation(id: &str, revision: &str, locale: &str, mf2: &str) -> Translation {
        Translation {
            intent_id: id.to_owned(),
            intent_revision: revision.to_owned(),
            definition_locale: locale.to_owned(),
            mf2_source: mf2.to_owned(),
        }
    }

    fn requirement(id: &str, revision: &str, locale: &str) -> Requirement {
        Requirement {
            intent_id: id.to_owned(),
            revision: revision.to_owned(),
            locale: locale.to_owned(),
        }
    }

    fn locales() -> Vec<String> {
        vec!["ja".to_owned(), "fr".to_owned()]
    }

    /// The names in `dir`, sorted.
    fn entries(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn a_store_reads_back_what_it_wrote_in_intent_order() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::read(dir.path(), &owner(), &locales()).unwrap();
        assert_eq!(store.translation(&requirement("b", "r1", "ja")), None);
        store.select([
            translation("b", "r1", "ja", "ようこそ"),
            translation("a", "r1", "ja", "保存"),
        ]);
        store.write(dir.path(), &locales()).unwrap();
        let text = fs::read_to_string(locale_path(dir.path(), "ja")).unwrap();
        assert!(text.find("保存").unwrap() < text.find("ようこそ").unwrap());
        let read = Store::read(dir.path(), &owner(), &locales()).unwrap();
        assert_eq!(
            read.translation(&requirement("a", "r1", "ja"))
                .unwrap()
                .mf2_source,
            "保存"
        );
        assert!(fs::read_to_string(locale_path(dir.path(), "fr"))
            .unwrap()
            .contains("\"translations\": []"));
        // No temporary file is left behind.
        assert_eq!(entries(dir.path()), ["fr.json", "ja.json"]);
    }

    #[test]
    fn a_store_is_made_from_the_bytes_read_and_not_the_file_after() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::new(&owner());
        store.select([translation("a", "r1", "ja", "保存")]);
        store.write(dir.path(), &locales()).unwrap();
        let files = Store::read_files(dir.path(), &locales()).unwrap();
        assert_eq!(files[0].locale, "ja");
        assert_eq!(
            files[0].bytes.as_deref(),
            Some(fs::read(locale_path(dir.path(), "ja")).unwrap().as_slice())
        );
        // The file changes after it was read; the Store is what was read.
        store.select([translation("a", "r1", "ja", "保存する")]);
        store.write(dir.path(), &locales()).unwrap();
        let made = Store::from_files(&owner(), &files).unwrap();
        assert_eq!(
            made.translation(&requirement("a", "r1", "ja"))
                .unwrap()
                .mf2_source,
            "保存"
        );
        assert_eq!(
            Store::read(dir.path(), &owner(), &locales()).unwrap(),
            Store::from_files(
                &owner(),
                &Store::read_files(dir.path(), &locales()).unwrap()
            )
            .unwrap()
        );
    }

    #[test]
    fn a_file_over_the_bound_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::File::create(locale_path(dir.path(), "ja"))
            .unwrap()
            .set_len(MAX_FILE_BYTES + 1)
            .unwrap();
        assert_eq!(
            Store::read_files(dir.path(), &locales()),
            Err(StoreFailure::Unreadable(
                locale_path(dir.path(), "ja"),
                "larger than the 256 MiB a Store file may hold".to_owned()
            ))
        );
    }

    #[test]
    fn a_directory_in_the_place_of_a_file_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(locale_path(dir.path(), "ja")).unwrap();
        assert_eq!(
            Store::read_files(dir.path(), &locales()),
            Err(StoreFailure::Unreadable(
                locale_path(dir.path(), "ja"),
                "not a regular file".to_owned()
            ))
        );
    }

    #[test]
    fn a_locale_without_a_file_is_read_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let files = Store::read_files(dir.path(), &locales()).unwrap();
        assert!(files.iter().all(|file| file.bytes.is_none()), "{files:?}");
        assert_eq!(
            files
                .iter()
                .map(|file| file.locale.as_str())
                .collect::<Vec<_>>(),
            ["ja", "fr"]
        );
        assert_eq!(
            Store::from_files(&owner(), &files).unwrap(),
            Store::new(&owner())
        );
    }

    #[test]
    fn a_file_over_the_bound_is_refused_before_any_file_is_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::read(dir.path(), &owner(), &locales()).unwrap();
        store.select([translation("a", "r1", "ja", "保存")]);
        store.write(dir.path(), &locales()).unwrap();
        let before = fs::read(locale_path(dir.path(), "ja")).unwrap();
        // The Japanese file, written first, would change; the French one
        // would be larger than a Store file may be read.
        store.select([
            translation("a", "r1", "ja", "保存する"),
            translation("b", "r1", "fr", &"x".repeat(1024)),
        ]);
        let french = locale_path(dir.path(), "fr");
        let refused = store.write_within(dir.path(), &locales(), 1024);
        let refused = refused.unwrap_err();
        assert_eq!(refused, StoreFailure::TooLarge(french.clone()));
        assert_eq!(
            refused.to_string(),
            format!(
                "{}: the file would be larger than the 256 MiB a Store file may hold",
                french.display()
            )
        );
        assert_eq!(fs::read(locale_path(dir.path(), "ja")).unwrap(), before);
        assert_eq!(entries(dir.path()), ["fr.json", "ja.json"]);
    }

    #[test]
    fn a_failed_rename_leaves_no_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::new(&owner());
        store.select([translation("a", "r1", "ja", "保存")]);
        // Nothing can be renamed over a directory with a file in it.
        fs::create_dir(locale_path(dir.path(), "fr")).unwrap();
        fs::write(locale_path(dir.path(), "fr").join("kept"), "").unwrap();
        assert!(matches!(
            store.write(dir.path(), &locales()),
            Err(StoreFailure::Io(path, _)) if path == locale_path(dir.path(), "fr")
        ));
        // The renames are one per file, so the Japanese file, renamed
        // first, stays replaced.
        assert!(fs::read_to_string(locale_path(dir.path(), "ja"))
            .unwrap()
            .contains("保存"));
        assert_eq!(entries(dir.path()), ["fr.json", "ja.json"]);
    }

    #[test]
    fn a_replacement_writes_under_a_temporary_name_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        fs::write(&path, "old").unwrap();
        // A name another writer could also take is left alone.
        fs::create_dir(dir.path().join("work-set.json.tmp")).unwrap();
        replace_file(&path, b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        assert_eq!(entries(dir.path()), ["work-set.json", "work-set.json.tmp"]);
    }

    #[test]
    fn a_temporary_name_that_is_taken_is_never_written_through() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("work-set.json");
        fs::write(&path, "old").unwrap();
        // Every name this process tries next is taken, as by other writers.
        let taken: Vec<PathBuf> = (0..512)
            .map(|n| {
                dir.path()
                    .join(format!(".work-set.json.{}-{n}.tmp", process::id()))
            })
            .collect();
        for name in &taken {
            fs::write(name, "other").unwrap();
        }
        assert_eq!(
            replace_file(&path, b"new").unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        assert_eq!(fs::read(&path).unwrap(), b"old");
        for name in &taken {
            assert_eq!(fs::read(name).unwrap(), b"other");
        }
    }

    #[test]
    fn a_selection_replaces_the_older_revision_and_answers_only_its_own() {
        let mut store = Store::default();
        store.select([translation("a", "r1", "ja", "保存")]);
        store.select([translation("a", "r2", "ja", "保存する")]);
        assert_eq!(store.translation(&requirement("a", "r1", "ja")), None);
        assert_eq!(
            store
                .translation(&requirement("a", "r2", "ja"))
                .unwrap()
                .mf2_source,
            "保存する"
        );
        assert_eq!(store.translation(&requirement("a", "r2", "fr")), None);
    }

    #[test]
    fn a_selection_leaves_every_other_intent_and_locale() {
        let mut store = Store::default();
        let others = [
            translation("a", "r1", "fr", "Enregistrer"),
            // One ID starts with the other.
            translation("aa", "r1", "ja", "開く"),
            translation("b", "r1", "ja", "閉じる"),
        ];
        store.select(others.clone());
        // More than one revision may be selected, as a file edited by hand may
        // hold them.
        for revision in ["r1", "r3"] {
            let one = translation("a", revision, "ja", "保存");
            store.by_requirement.insert(key_of(&one), one);
        }
        let new = translation("a", "r2", "ja", "保存する");
        store.select([new.clone()]);
        let mut kept: Vec<Translation> = store.by_requirement.into_values().collect();
        let mut expected = Vec::from(others);
        expected.push(new);
        let by_key = |one: &Translation, other: &Translation| key_of(one).cmp(&key_of(other));
        kept.sort_by(by_key);
        expected.sort_by(by_key);
        assert_eq!(kept, expected);
    }

    #[test]
    fn a_store_file_of_another_shape_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        for text in [
            "{",
            r#"{"format":"intlify-local-store","revision":"0","locale":"fr","translations":[]}"#,
            r#"{"format":"intlify-local-store","revision":"0","locale":"ja","translations":[{"intentId":"a","intentRevision":"r","definitionLocale":"fr","mf2Source":"x"}]}"#,
            r#"{"format":"intlify-local-store","revision":"0","locale":"ja","translations":[{"intentId":"a","intentRevision":"r","definitionLocale":"ja","mf2Source":"x"},{"intentId":"a","intentRevision":"r","definitionLocale":"ja","mf2Source":"y"}]}"#,
        ] {
            fs::write(locale_path(dir.path(), "ja"), text).unwrap();
            assert!(
                matches!(
                    Store::read(dir.path(), &owner(), &locales()),
                    Err(StoreFailure::Unreadable(..))
                ),
                "{text}"
            );
        }
    }

    #[test]
    fn a_candidate_is_valid_mf2_with_the_sources_parameters() {
        let name = vec!["name".to_owned()];
        assert!(validate_candidate(
            &owner(),
            "Hello {$name :string}",
            &name,
            &[Kind::Text],
            "こんにちは、{$name}！",
            false
        )
        .is_ok());
        assert!(validate_candidate(&owner(), "Save", &[], &[], "保存", false).is_ok());
        assert_eq!(
            validate_candidate(&owner(), "Save", &[], &[], "", false),
            Err(CandidateFailure::Empty)
        );
        let Err(CandidateFailure::Invalid(reasons)) = validate_candidate(
            &owner(),
            "Hello {$name :string}",
            &name,
            &[Kind::Text],
            "こんにちは、{$name",
            false,
        ) else {
            panic!("an unterminated placeholder is valid");
        };
        // Each reason is a code, and names the character a part starts at.
        assert!(!reasons.is_empty());
        for reason in &reasons {
            assert!(
                !reason.contains("None") && !reason.contains("Some("),
                "{reason}"
            );
        }
        assert!(
            reasons
                .iter()
                .any(|reason| reason.ends_with(" at character 7")),
            "{reasons:?}"
        );
        assert_eq!(
            validate_candidate(
                &owner(),
                "Hello {$name :string}",
                &name,
                &[Kind::Text],
                "こんにちは、{$user}！",
                false
            ),
            Err(CandidateFailure::Parameters {
                expected: name.clone(),
                found: vec!["user".to_owned()],
            })
        );
        assert!(matches!(
            validate_candidate(
                &owner(),
                "Hello {$name :string}",
                &name,
                &[Kind::Text],
                "こんにちは！",
                false
            ),
            Err(CandidateFailure::Parameters { .. })
        ));
    }

    #[test]
    fn a_candidate_that_is_its_source_again_is_told_when_it_has_a_word() {
        let count = vec!["count".to_owned()];
        let unchanged = |source: &str, mf2: &str| {
            let (names, kinds): (&[String], &[Kind]) = if source.contains("$count") {
                (&count, &[Kind::Number])
            } else {
                (&[], &[])
            };
            validate_candidate(&owner(), source, names, kinds, mf2, false)
                .unwrap()
                .unchanged
        };
        for (source, mf2) in [
            ("Save", "Save"),
            // Another spelling of the same message.
            ("Save", "{{Save}}"),
            ("保存", "保存"),
            ("{$count :number} left", "{$count :number} left"),
            // A literal is shown as it is written too.
            ("{|Save|}", "{|Save|}"),
            ("{|Save| :string}", "{Save :string}"),
            (
                ".local $save = {|Save|}\n{{{$save}}}",
                ".local $save = {|Save|}\n{{{$save}}}",
            ),
            (
                ".local $save = {|Save|}\n.local $shown = {$save :string}\n{{{$shown}}}",
                ".local $save = {|Save|}\n.local $shown = {$save :string}\n{{{$shown}}}",
            ),
            (
                ".input {$count :number}\n.match $count\none {{1}}\n* {{{$count} left}}",
                ".input {$count :number}\n.match $count\none {{1}}\n* {{{$count} left}}",
            ),
        ] {
            assert!(unchanged(source, mf2), "{source}: {mf2}");
        }
        for (source, mf2) in [
            ("Save", "保存"),
            ("Save", "save"),
            ("{$count :number} left", "残り {$count :number}"),
            // No word of either could be translated.
            ("12:30", "12:30"),
            ("{|12:30|}", "{|12:30|}"),
            ("{$count :number} / 10", "{$count :number} / 10"),
            // A function reads these as a date, whatever letters they have.
            (
                "{|2026-12-25T09:00:00Z| :datetime}",
                "{|2026-12-25T09:00:00Z| :datetime}",
            ),
            (
                ".local $at = {|2026-12-25T09:00:00Z| :date}\n{{{$at}}}",
                ".local $at = {|2026-12-25T09:00:00Z| :date}\n{{{$at}}}",
            ),
            (
                ".local $at = {|2026-12-25T09:00:00Z|}\n{{{$at :date}}}",
                ".local $at = {|2026-12-25T09:00:00Z|}\n{{{$at :date}}}",
            ),
            // No reader sees what is only declared.
            (
                ".local $save = {|Save|}\n.local $at = {|12:30|}\n{{{$at}}}",
                ".local $save = {|Save|}\n.local $at = {|12:30|}\n{{{$at}}}",
            ),
            (
                ".local $save = {|Save|}\n{{12:30}}",
                ".local $save = {|Save|}\n{{12:30}}",
            ),
            (
                ".input {$count :number}\n.match $count\none {{1}}\n* {{{$count}}}",
                ".input {$count :number}\n.match $count\none {{1}}\n* {{{$count}}}",
            ),
        ] {
            assert!(!unchanged(source, mf2), "{source}: {mf2}");
        }
    }

    #[test]
    fn a_candidate_keeps_whether_a_parameter_is_an_ordinal_and_names_what_it_adds() {
        let rank = vec!["rank".to_owned()];
        let source = ".input {$rank :number select=ordinal}\n.match $rank\none {{{$rank}st}}\n* {{{$rank}th}}";
        let validate =
            |mf2: &str| validate_candidate(&owner(), source, &rank, &[Kind::Number], mf2, false);
        assert!(validate("{$rank} 番目").is_ok());
        assert_eq!(
            validate(".input {$rank :number}\n.match $rank\none {{一}}\n* {{{$rank}}}"),
            Err(CandidateFailure::Unsupported(Unsupported::Ordinal(
                "rank".to_owned()
            )))
        );
        // A numeric function on a parameter the source leaves unannotated is
        // taken, with a warning.
        let name = vec!["name".to_owned()];
        let validated = validate_candidate(
            &owner(),
            "Used by {$name}",
            &name,
            &[Kind::TextOrNumber],
            "{$name :number} が使用中",
            false,
        )
        .unwrap();
        assert_eq!(
            validated.warnings,
            vec![CandidateWarning::NumberFunction("name".to_owned())]
        );
        assert_eq!(
            validated.warnings[0].to_string(),
            "the source leaves $name unannotated, so a call may give it text, which the candidate formats with a numeric function and fails in this locale alone"
        );
        assert_eq!(
            validate_candidate(
                &owner(),
                "Used by {$name}",
                &name,
                &[Kind::TextOrNumber],
                "{$name :string} が使用中",
                false
            )
            .unwrap()
            .warnings,
            vec![]
        );
    }

    #[test]
    fn a_candidate_keeps_the_function_and_the_meaning_its_source_gives_a_value() {
        let share = vec!["share".to_owned()];
        assert!(validate_candidate(
            &owner(),
            "{$share :percent} off",
            &share,
            &[Kind::Number],
            "{$share :percent maximumFractionDigits=1} 引き",
            false
        )
        .is_ok());
        assert_eq!(
            validate_candidate(
                &owner(),
                "{$share :percent} off",
                &share,
                &[Kind::Number],
                "{$share :number} 引き",
                false
            ),
            Err(CandidateFailure::Unsupported(Unsupported::FunctionOf {
                name: "share".to_owned(),
                function: "number".to_owned(),
            }))
        );
        let n = vec!["n".to_owned()];
        assert_eq!(
            validate_candidate(
                &owner(),
                "{$n :currency currency=USD}",
                &n,
                &[Kind::Number],
                "{$n :currency currency=JPY}",
                false
            ),
            Err(CandidateFailure::Unsupported(Unsupported::MeaningOption {
                name: "n".to_owned(),
                option: "currency".to_owned(),
            }))
        );
    }

    #[test]
    fn a_candidate_keeps_the_kinds_its_source_fixes() {
        // The source: `.input {$count :number}`, `.match $count`, `one`, `*`.
        let count = vec!["count".to_owned()];
        let number = [Kind::Number];
        let source = ".input {$count :number}\n.match $count\none {{{$count} message}}\n* {{{$count} messages}}";
        let validate =
            |mf2: &str| validate_candidate(&owner(), source, &count, &number, mf2, false);
        for mf2 in [
            // No selection: the number formats with the defaults.
            "メッセージが {$count} 件あります",
            // Fewer variants than the source.
            ".input {$count :number}\n.match $count\n* {{メッセージが {$count} 件あります}}",
            // Another numeric function and an integer key.
            ".input {$count :integer}\n.match $count\n0 {{ありません}}\n* {{{$count} 件}}",
            // More variants than the source.
            ".input {$count :number}\n.match $count\none {{{$count} сообщение}}\nfew {{{$count} сообщения}}\nmany {{{$count} сообщений}}\n* {{{$count} сообщения}}",
        ] {
            assert!(validate(mf2).is_ok(), "{mf2}");
        }
        for (mf2, reason) in [
            (
                ".input {$count :string}\n.match $count\n* {{{$count} 件}}",
                Unsupported::NumberParameter("count".to_owned()),
            ),
            (
                "メッセージが {$count :unit unit=meter} 件あります",
                Unsupported::Function("unit".to_owned()),
            ),
            (
                "メッセージが {#b}{$count}{/b} 件あります",
                Unsupported::MarkupMismatch("{#b} {/b}".to_owned()),
            ),
        ] {
            assert_eq!(
                validate(mf2),
                Err(CandidateFailure::Unsupported(reason)),
                "{mf2}"
            );
        }
        assert!(matches!(
            validate("メッセージがあります"),
            Err(CandidateFailure::Parameters { .. })
        ));
        assert!(matches!(
            validate(".input {$count :number}\n.match $count\none {{一件}}"),
            Err(CandidateFailure::Invalid(_))
        ));
        // A text parameter takes no numeric function.
        let name = vec!["name".to_owned()];
        assert_eq!(
            validate_candidate(
                &owner(),
                "Hello {$name :string}",
                &name,
                &[Kind::Text],
                "{$name :number} さん",
                false
            ),
            Err(CandidateFailure::Unsupported(Unsupported::TextParameter(
                "name".to_owned()
            )))
        );
        assert_eq!(
            CandidateFailure::Unsupported(Unsupported::TextParameter("name".to_owned())).to_string(),
            "the candidate cannot be built: the source message uses $name as text, so a numeric function cannot format it"
        );
    }

    #[test]
    fn a_candidate_keeps_its_sources_markup_which_nests_where_a_use_assembles_it() {
        let name = vec!["name".to_owned()];
        let source = "Read the {#link}guide{/link}, {$name}.";
        let validate = |mf2: &str, assembles: bool| {
            validate_candidate(
                &owner(),
                source,
                &name,
                &[Kind::TextOrNumber],
                mf2,
                assembles,
            )
        };
        // The link may move with the word order.
        let moved = "{$name}さん、{#link}ガイド{/link}を読んでください。";
        assert!(validate(moved, false).is_ok());
        assert!(validate(moved, true).is_ok());
        // Dropped, it stops at import, whatever the uses.
        assert_eq!(
            validate("{$name}さん、ガイドを読んでください。", false),
            Err(CandidateFailure::Unsupported(Unsupported::MarkupMismatch(
                String::new()
            )))
        );
        // Markup that does not nest shows as text, but cannot be assembled.
        let unnested = "{$name}さん、{/link}ガイド{#link}を読んでください。";
        assert!(validate(unnested, false).is_ok());
        assert_eq!(
            validate(unnested, true),
            Err(CandidateFailure::Unsupported(Unsupported::MarkupUnnested))
        );
    }

    #[test]
    fn a_store_supplies_the_translation_selected_for_exactly_the_requirement() {
        let mut store = Store::new(&owner());
        store.select([translation("g", "r1", "ja", "こんにちは、{$name}！")]);
        let supply = |id: &str, revision: &str, locale: &str| {
            store.supply(
                &requirement(id, revision, locale),
                "Hello, {$name}!",
                &["name".to_owned()],
                &[Kind::TextOrNumber],
                false,
            )
        };
        let (expected, _) = analyze(&owner(), "こんにちは、{$name}！").unwrap();
        assert_eq!(supply("g", "r1", "ja"), Ok(expected));
        // One made for another revision never stands in for this one.
        assert_eq!(supply("g", "r2", "ja"), Err(Unsupplied::Stale));
        assert_eq!(supply("g", "r1", "fr"), Err(Unsupplied::Missing));
        assert_eq!(supply("h", "r1", "ja"), Err(Unsupplied::Missing));
    }

    #[test]
    fn a_translation_that_no_longer_passes_supplies_nothing_and_says_why() {
        let mut store = Store::new(&owner());
        store.select([translation("g", "r1", "ja", "こんにちは、{$nom}！")]);
        assert_eq!(
            store.supply(
                &requirement("g", "r1", "ja"),
                "Hello, {$name}!",
                &["name".to_owned()],
                &[Kind::TextOrNumber],
                false,
            ),
            Err(Unsupplied::Invalid(CandidateFailure::Parameters {
                expected: vec!["name".to_owned()],
                found: vec!["nom".to_owned()],
            }))
        );
        // Markup that does not nest passes until a use assembles it.
        let unnested = "{/link}ガイド{#link}";
        store.select([translation("l", "r1", "ja", unnested)]);
        let supply = |assembles| {
            store.supply(
                &requirement("l", "r1", "ja"),
                "{#link}Guide{/link}",
                &[],
                &[],
                assembles,
            )
        };
        assert!(supply(false).is_ok());
        assert_eq!(
            supply(true),
            Err(Unsupplied::Invalid(CandidateFailure::Unsupported(
                Unsupported::MarkupUnnested
            )))
        );
    }

    #[test]
    fn an_earlier_translation_is_one_of_the_same_intent_and_locale() {
        let mut store = Store::new(&owner());
        // The records of other Intents sort before and after the one asked
        // about, and so does its own in another locale.
        store.select([
            translation("a", "r1", "ja", "別の訳"),
            translation("b", "r1", "fr", "Traduction"),
            translation("b", "r1", "ja", "訳"),
            translation("ba", "r1", "de", "Text"),
        ]);
        let earlier = |id: &str, revision: &str, locale: &str| {
            store
                .earlier(&requirement(id, revision, locale))
                .map(|translation| translation.mf2_source.as_str())
        };
        assert_eq!(earlier("b", "r2", "ja"), Some("訳"));
        assert_eq!(earlier("b", "r0", "ja"), Some("訳"));
        assert_eq!(earlier("b", "r1", "ja"), None);
        assert_eq!(earlier("b", "r2", "de"), None);
        assert_eq!(earlier("c", "r2", "ja"), None);
        assert_eq!(
            Store::new(&owner()).earlier(&requirement("b", "r2", "ja")),
            None
        );
    }
}
