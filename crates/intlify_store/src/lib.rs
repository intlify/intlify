// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The local Store of the first increment: one file of selected translations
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
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use intlify_authoring::{
    analyze_message, AnalysisWorkspace, AuthoringLimits, ByteRange, Detail, Diagnostic,
    IntegrityDigest, MessageInput, MessageProjection, Occurrence, OccurrenceRole, OwnerIdentity,
    SourceSnapshot, VersionedIdentity,
};
use intlify_planning::{Requirement, Selection, Selections};
use intlify_shared_json::encoding::digest_bytes;
use serde::{Deserialize, Serialize};

const FORMAT: &str = "intlify-local-store";
const REVISION: &str = "0";
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;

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
}

impl fmt::Display for StoreFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read or write {}: {kind}", path.display()),
            Self::Unreadable(path, reason) => write!(f, "{}: {reason}", path.display()),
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
        }
    }
}

/// The selected translations of the requested locales.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Store {
    owner: Option<OwnerIdentity>,
    by_requirement: BTreeMap<(String, String, String), Translation>,
}

/// The path of a locale's file in a Store directory.
pub fn locale_path(dir: &Path, locale: &str) -> PathBuf {
    dir.join(format!("{locale}.json"))
}

impl Store {
    /// Read the files of `locales` from `dir`. A locale without a file has
    /// no translation.
    pub fn read(
        dir: &Path,
        owner: &OwnerIdentity,
        locales: &[String],
    ) -> Result<Self, StoreFailure> {
        let mut store = Self {
            owner: Some(owner.clone()),
            by_requirement: BTreeMap::new(),
        };
        for locale in locales {
            let path = locale_path(dir, locale);
            let bytes = match fs::metadata(&path) {
                Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                Err(error) => return Err(StoreFailure::Io(path, error.kind())),
                Ok(metadata) if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES => {
                    return Err(StoreFailure::Unreadable(
                        path,
                        "not a bounded regular file".to_owned(),
                    ));
                }
                Ok(_) => {
                    fs::read(&path).map_err(|error| StoreFailure::Io(path.clone(), error.kind()))?
                }
            };
            let file: LocaleFile = serde_json::from_slice(&bytes)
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

    /// Select `translations`, each replacing what was selected for the same
    /// Intent and locale, at any revision.
    pub fn select(&mut self, translations: impl IntoIterator<Item = Translation>) {
        for translation in translations {
            self.by_requirement.retain(|(id, _, locale), _| {
                !(id == &translation.intent_id && locale == &translation.definition_locale)
            });
            self.by_requirement
                .insert(key_of(&translation), translation);
        }
    }

    /// Write the file of each of `locales` into `dir`, in Intent ID order.
    pub fn write(&self, dir: &Path, locales: &[String]) -> Result<(), StoreFailure> {
        fs::create_dir_all(dir).map_err(|error| StoreFailure::Io(dir.to_owned(), error.kind()))?;
        for locale in locales {
            let mut translations: Vec<Translation> = self
                .by_requirement
                .values()
                .filter(|translation| translation.definition_locale == *locale)
                .cloned()
                .collect();
            translations.sort_by(|left, right| left.intent_id.cmp(&right.intent_id));
            let file = LocaleFile {
                format: FORMAT.to_owned(),
                revision: REVISION.to_owned(),
                locale: locale.clone(),
                translations,
            };
            let mut bytes = serde_json::to_vec_pretty(&file).expect("a Store file serializes");
            bytes.push(b'\n');
            replace(&locale_path(dir, locale), &bytes)?;
        }
        Ok(())
    }
}

impl Selections for Store {
    fn selected(&self, requirement: &Requirement) -> Option<Selection> {
        let translation = self.translation(requirement)?;
        let owner = self.owner.as_ref()?;
        // A record that no longer validates is not a selection.
        let (message, parameters) = analyze(owner, &translation.mf2_source).ok()?;
        Some(Selection {
            message,
            parameters,
        })
    }
}

/// Validate a candidate against the source's parameter names, and give its
/// projection.
pub fn validate_candidate(
    owner: &OwnerIdentity,
    source_parameters: &[String],
    mf2: &str,
) -> Result<MessageProjection, CandidateFailure> {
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
    Ok(message)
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

fn key_of(translation: &Translation) -> (String, String, String) {
    (
        translation.intent_id.clone(),
        translation.intent_revision.clone(),
        translation.definition_locale.clone(),
    )
}

fn replace(path: &Path, bytes: &[u8]) -> Result<(), StoreFailure> {
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".tmp");
    let temporary = PathBuf::from(temporary);
    let written = fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, path)) {
        let _ = fs::remove_file(&temporary);
        return Err(StoreFailure::Io(path.to_owned(), error.kind()));
    }
    Ok(())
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
        assert!(validate_candidate(&owner(), &name, "こんにちは、{$name}！").is_ok());
        assert!(validate_candidate(&owner(), &[], "保存").is_ok());
        assert_eq!(
            validate_candidate(&owner(), &[], ""),
            Err(CandidateFailure::Empty)
        );
        let Err(CandidateFailure::Invalid(reasons)) =
            validate_candidate(&owner(), &name, "こんにちは、{$name")
        else {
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
            validate_candidate(&owner(), &name, "こんにちは、{$user}！"),
            Err(CandidateFailure::Parameters {
                expected: name.clone(),
                found: vec!["user".to_owned()],
            })
        );
        assert!(matches!(
            validate_candidate(&owner(), &name, "こんにちは！"),
            Err(CandidateFailure::Parameters { .. })
        ));
    }

    #[test]
    fn a_selection_carries_its_definition_and_parameters() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::read(dir.path(), &owner(), &locales()).unwrap();
        store.select([translation("g", "r1", "ja", "こんにちは、{$name}！")]);
        let selection = store.selected(&requirement("g", "r1", "ja")).unwrap();
        assert_eq!(selection.parameters, ["name"]);
        assert_eq!(store.selected(&requirement("g", "r0", "ja")), None);
    }
}
