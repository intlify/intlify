// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify sync` and `intlify import`: the messages a translation would
//! serve written as a work set to fill, and a filled work set validated into
//! the Store; and `intlify status`: each message with the state of its
//! translations.
//!
//! What a message needs follows from its state, so an item is required where
//! a build stops, and optional where it falls back, or will once the work set
//! is imported.
//!
//! Each compiles the project against its kept registry first, so it refuses
//! a source the registry does not cover. None runs a build.

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use intlify_planning::{resolve, RequestedLocale, Resolution};
use intlify_store::{Store, StoreFailure};
use intlify_sync::{
    answer, derive_work_set, export, keep_filled, read_filled, Need, SourceMessage, SyncFailure,
    WorkItem,
};

use crate::build::{listed, source_messages, BuildFailure};
use crate::config::ProjectConfig;
use crate::identity::Warning;
use crate::report::refused_locales;
use crate::translations::{translation_mends, usable, Judged, TranslationProblem};

/// Where the Store is kept, below the project root.
pub const STORE_DIR: &str = ".intlify/store";

/// Where the work set is written, below the project root.
pub const WORK_SET: &str = ".intlify/work-set.json";

/// Why synchronization did not complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    /// The project cannot be compiled against its registry.
    Build(BuildFailure),
    /// The Store cannot be read or written.
    Store(StoreFailure),
    /// The work set cannot be written, read, or accepted.
    Sync(SyncFailure),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(failure) => write!(f, "{failure}"),
            Self::Store(failure) => write!(f, "{failure}"),
            Self::Sync(failure) => write!(f, "{failure}"),
        }
    }
}

impl SyncError {
    /// What to tell the developer: an identity failure as the identity
    /// commands report it, each command it suggests given `options`, and
    /// any other failure as it is.
    #[must_use]
    pub fn report_with(&self, options: &[String]) -> String {
        match self {
            Self::Build(BuildFailure::Identity(failure)) => failure.report_with(options, &[]),
            other => other.to_string(),
        }
    }
}

/// The Store directory of a project rooted at `root`.
pub fn store_dir(root: &Path) -> PathBuf {
    root.join(STORE_DIR)
}

/// The work set file of a project rooted at `root`.
pub fn work_set_path(root: &Path) -> PathBuf {
    root.join(WORK_SET)
}

/// What a sync wrote: the items of the work set, and what it kept of the
/// filled candidates of the work set before it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    /// The items that have to be filled, as a build stops without them.
    pub required: usize,
    /// The items that may stay empty, as a build falls back without them, now
    /// or once the required ones are filled.
    pub optional: usize,
    /// Filled candidates kept on the item with exactly their key.
    pub kept: usize,
    /// Filled candidates that no item takes.
    pub dropped: usize,
    /// Whether a work set was there and, with no item left, was removed.
    pub removed: bool,
    /// With no item left, the locales a build still stops for, as `Intl` does
    /// not accept them and no translation mends that.
    pub refused: Vec<String>,
}

impl Synced {
    /// How many items the work set holds; none removes the file.
    #[must_use]
    pub const fn items(&self) -> usize {
        self.required + self.optional
    }
}

/// Write the work set, keeping each candidate already filled in the work set
/// there for the same message, revision, and locale. An empty work set
/// removes the file. A work set there that cannot be read is not replaced,
/// so nothing filled in it is lost.
pub fn sync(config: &ProjectConfig) -> Result<Synced, SyncError> {
    let messages = source_messages(config).map_err(SyncError::Build)?;
    let store = read_store(config).map_err(SyncError::Store)?;
    let path = work_set_path(&config.root);
    let (previous, existed) = match read_filled(&path) {
        Ok(previous) => (previous, true),
        Err(SyncFailure::Io(_, io::ErrorKind::NotFound)) => (Vec::new(), false),
        Err(failure) => return Err(SyncError::Sync(failure)),
    };
    let mut items = work_set(config, &messages, &store, &previous);
    let kept = keep_filled(&mut items, &previous);
    export(&path, &items).map_err(SyncError::Sync)?;
    let required = items.iter().filter(|item| !item.optional).count();
    let refused = if items.is_empty() {
        let listed = states(config, &store, messages);
        let refused = refused_locales(&listed).into_iter();
        refused.map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    Ok(Synced {
        required,
        optional: items.len() - required,
        kept: kept.kept,
        dropped: kept.dropped,
        removed: existed && items.is_empty(),
        refused,
    })
}

/// The work set of `messages` against `store`, given the entries that are
/// `filled`: an item for each requested locale in which a translation would
/// serve a message, as `intlify status` tells its state.
fn work_set(
    config: &ProjectConfig,
    messages: &[SourceMessage],
    store: &Store,
    filled: &[WorkItem],
) -> Vec<WorkItem> {
    let requested = config.requested();
    derive_work_set(
        messages,
        &config.requested_locales,
        &config.default_source_locale,
        store,
        |message, locale| {
            requested
                .iter()
                .find(|requested| requested.locale == locale)
                .and_then(|requested| {
                    let source_locale = &config.default_source_locale;
                    need(locale, state(source_locale, store, message, requested))
                })
        },
        filled,
    )
}

/// What a message in `state` in `locale` needs of a translation: into the
/// locale or, where a build stops, into one that may stand in for it, when
/// that mends what is wrong there.
fn need(locale: &str, state: LocaleState) -> Option<Need> {
    match state {
        LocaleState::Source | LocaleState::Translated => None,
        LocaleState::Fallback {
            definition_locale,
            problem,
        } => problem
            .mended_by_translation()
            .then_some(Need::Optional(definition_locale)),
        LocaleState::Lacking { problem, tried } => {
            let serving: Vec<String> = std::iter::once((locale.to_owned(), problem))
                .chain(tried)
                .filter(|(_, problem)| problem.mended_by_translation())
                .map(|(locale, _)| locale)
                .collect();
            (!serving.is_empty()).then_some(Need::Required(serving))
        }
    }
}

/// Validate the filled work set into the Store, select every translation at
/// once, remove the file, and return how many translations were selected. A
/// work set in which nothing is filled, and nothing has to be, is kept as it
/// is, and the Store too.
pub fn import(config: &ProjectConfig) -> Result<Imported, SyncError> {
    let messages = source_messages(config).map_err(SyncError::Build)?;
    let mut store = read_store(config).map_err(SyncError::Store)?;
    let path = work_set_path(&config.root);
    let filled = read_filled(&path).map_err(SyncError::Sync)?;
    let current = work_set(config, &messages, &store, &filled);
    // A candidate is checked against the uses the sources have now.
    let assembled: BTreeSet<String> = messages
        .iter()
        .filter(|message| message.assembled)
        .map(|message| message.intent_id.clone())
        .collect();
    let answered = answer(&config.owner, &current, &filled, &assembled).map_err(SyncError::Sync)?;
    let count = answered.translations.len();
    if count == 0 {
        return Ok(Imported {
            count,
            left: answered.left,
            warnings: Vec::new(),
        });
    }
    store.select(answered.translations);
    let locales: Vec<String> = config
        .requested_locales
        .iter()
        .filter(|locale| **locale != config.default_source_locale)
        .cloned()
        .collect();
    store
        .write(&store_dir(&config.root), &locales)
        .map_err(SyncError::Store)?;
    export(&path, &[]).map_err(SyncError::Sync)?;
    Ok(Imported {
        count,
        left: answered.left,
        warnings: answered.warnings,
    })
}

/// What an import selected: how many translations, and each that asks
/// something of a call its source does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// How many translations were selected.
    pub count: usize,
    /// How many optional items were left without a candidate.
    pub left: usize,
    /// Each item whose translation asks something of a call, and what.
    pub warnings: Vec<(intlify_sync::Subject, intlify_store::CandidateWarning)>,
}

/// The state of one message's translation into one requested locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocaleState {
    /// The locale the message is written in.
    Source,
    /// A translation of the current message is selected, and a build takes
    /// it.
    Translated,
    /// A build cannot use a translation, and shows the definition in another
    /// locale in its place, as the configuration allows.
    Fallback {
        /// The locale the definition is written in.
        definition_locale: String,
        /// Why a build cannot use the translation.
        problem: TranslationProblem,
    },
    /// A build cannot use a translation, and stops.
    Lacking {
        /// Why a build cannot use the translation.
        problem: TranslationProblem,
        /// Each locale whose definition might have stood in, in the order
        /// they were tried, and why a build cannot use that either.
        tried: Vec<(String, TranslationProblem)>,
    },
}

impl LocaleState {
    /// The state, as a report spells it: what a message lacks is named by
    /// what is wrong with its translation.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Translated => "translated",
            Self::Fallback { .. } => "fallback",
            Self::Lacking { problem, .. } => problem.as_str(),
        }
    }

    /// The state, for a reader: a fallback with the locale shown and what is
    /// wrong with the translation.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Self::Fallback {
                definition_locale,
                problem,
            } => format!("fallback {definition_locale} ({})", problem.as_str()),
            state => state.as_str().to_owned(),
        }
    }

    /// Whether a build stops for want of a definition that a translation
    /// would supply, into the locale or into one that may stand in for it.
    #[must_use]
    pub fn wants_translation(&self) -> bool {
        match self {
            Self::Lacking { problem, tried } => translation_mends(problem, tried),
            Self::Source | Self::Translated | Self::Fallback { .. } => false,
        }
    }

    /// Whether a build stops for a locale `Intl` does not accept.
    #[must_use]
    pub fn wants_another_locale(&self) -> bool {
        matches!(
            self,
            Self::Lacking {
                problem: TranslationProblem::LocaleRefused,
                ..
            }
        )
    }
}

/// One message, with the state of its translation into each requested
/// locale, in their order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    /// The message.
    pub message: SourceMessage,
    /// Each requested locale and the state of the message in it.
    pub locales: Vec<(String, LocaleState)>,
}

/// Each message the sources declare, in Intent ID order, with the state of
/// its translations, and the warnings of the analysis. Nothing is written.
pub fn list(config: &ProjectConfig) -> Result<(Vec<Listed>, Vec<Warning>), SyncError> {
    let (messages, warnings) = listed(config).map_err(SyncError::Build)?;
    let store = read_store(config).map_err(SyncError::Store)?;
    Ok((states(config, &store, messages), warnings))
}

/// Each of `messages`, with the state of its translations in `store`.
fn states(config: &ProjectConfig, store: &Store, messages: Vec<SourceMessage>) -> Vec<Listed> {
    let requested = config.requested();
    messages
        .into_iter()
        .map(|message| {
            let locales = requested
                .iter()
                .map(|requested| {
                    (
                        requested.locale.clone(),
                        state(&config.default_source_locale, store, &message, requested),
                    )
                })
                .collect();
            Listed { message, locales }
        })
        .collect()
}

/// The state of `message` in the locale `requested` names, resolved as a
/// build resolves it: the source declares the definition in `source_locale`,
/// and `store` holds the others.
fn state(
    source_locale: &str,
    store: &Store,
    message: &SourceMessage,
    requested: &RequestedLocale,
) -> LocaleState {
    if requested.locale == source_locale {
        return LocaleState::Source;
    }
    let judged = Judged::from(message);
    let resolution = resolve(requested, |locale| {
        usable(store, &judged, source_locale, locale).map(|_| ())
    });
    match resolution {
        Resolution::Direct(()) => LocaleState::Translated,
        Resolution::Fallback { locale, direct, .. } => LocaleState::Fallback {
            definition_locale: locale,
            problem: direct,
        },
        Resolution::Unmet { direct, tried } => LocaleState::Lacking {
            problem: direct,
            tried,
        },
    }
}

/// The project's Store, under its owner and requested locales.
pub(crate) fn read_store(config: &ProjectConfig) -> Result<Store, StoreFailure> {
    Store::read(
        &store_dir(&config.root),
        &config.owner,
        &config.requested_locales,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lacking(problem: TranslationProblem, tried: &[(&str, TranslationProblem)]) -> LocaleState {
        LocaleState::Lacking {
            problem,
            tried: tried
                .iter()
                .map(|(locale, problem)| ((*locale).to_owned(), problem.clone()))
                .collect(),
        }
    }

    fn one_of(locales: &[&str]) -> Need {
        Need::Required(locales.iter().map(|&locale| locale.to_owned()).collect())
    }

    #[test]
    fn a_message_a_build_stops_at_needs_a_translation_that_mends_that() {
        use TranslationProblem::{Invalid, LocaleRefused, Missing, Stale};
        assert_eq!(need("ja", lacking(Missing, &[])), Some(one_of(&["ja"])));
        assert_eq!(
            need(
                "ja",
                lacking(Stale, &[("fr", Invalid(String::new())), ("de", Missing)])
            ),
            Some(one_of(&["ja", "fr", "de"]))
        );
        // None into a locale `Intl` does not accept mends anything.
        assert_eq!(
            need("ja", lacking(Missing, &[("x-demo", LocaleRefused)])),
            Some(one_of(&["ja"]))
        );
        assert_eq!(
            need("x-demo", lacking(LocaleRefused, &[("ja", Missing)])),
            Some(one_of(&["ja"]))
        );
        assert_eq!(
            need(
                "x-demo",
                lacking(LocaleRefused, &[("x-other", LocaleRefused)])
            ),
            None
        );
    }

    #[test]
    fn a_message_that_falls_back_needs_a_translation_when_one_mends_that() {
        let fallback = |problem| LocaleState::Fallback {
            definition_locale: "en".to_owned(),
            problem,
        };
        for problem in [
            TranslationProblem::Missing,
            TranslationProblem::Stale,
            TranslationProblem::Invalid(String::new()),
        ] {
            assert_eq!(
                need("ja", fallback(problem)),
                Some(Need::Optional("en".to_owned()))
            );
        }
        assert_eq!(
            need("x-demo", fallback(TranslationProblem::LocaleRefused)),
            None
        );
    }

    #[test]
    fn a_message_with_a_definition_of_its_own_needs_nothing() {
        assert_eq!(need("en", LocaleState::Source), None);
        assert_eq!(need("ja", LocaleState::Translated), None);
    }
}
