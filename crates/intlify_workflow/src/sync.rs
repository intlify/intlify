// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify sync` and `intlify import`: the untranslated messages written as
//! a work set to fill, and a filled work set validated into the Store; and
//! `intlify status`: each message with the state of its translations.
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
    answer, derive_work_set, export, keep_filled, read_filled, SourceMessage, SyncFailure,
};

use crate::build::{listed, source_messages, BuildFailure};
use crate::config::ProjectConfig;
use crate::identity::Warning;
use crate::translations::{usable, Judged, TranslationProblem};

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Synced {
    /// The items the work set holds; none removes the file.
    pub items: usize,
    /// Filled candidates kept on the item with exactly their key.
    pub kept: usize,
    /// Filled candidates whose message changed, was removed, or has a
    /// translation now.
    pub dropped: usize,
    /// Whether a work set was there and, with nothing left to translate,
    /// was removed.
    pub removed: bool,
}

/// Write the work set, keeping each candidate already filled in the work set
/// there for the same message, revision, and locale. An empty work set
/// removes the file. A work set there that cannot be read is not replaced,
/// so nothing filled in it is lost.
pub fn sync(config: &ProjectConfig) -> Result<Synced, SyncError> {
    let messages = source_messages(config).map_err(SyncError::Build)?;
    let store = read_store(config).map_err(SyncError::Store)?;
    let mut items = derive_work_set(
        &messages,
        &config.requested_locales,
        &config.default_source_locale,
        &store,
    );
    let path = work_set_path(&config.root);
    let (previous, existed) = match read_filled(&path) {
        Ok(previous) => (previous, true),
        Err(SyncFailure::Io(_, io::ErrorKind::NotFound)) => (Vec::new(), false),
        Err(failure) => return Err(SyncError::Sync(failure)),
    };
    let kept = keep_filled(&mut items, &previous);
    export(&path, &items).map_err(SyncError::Sync)?;
    Ok(Synced {
        items: items.len(),
        kept: kept.kept,
        dropped: kept.dropped,
        removed: existed && items.is_empty(),
    })
}

/// Validate the filled work set into the Store, select every translation at
/// once, remove the file, and return how many translations were selected.
pub fn import(config: &ProjectConfig) -> Result<Imported, SyncError> {
    let messages = source_messages(config).map_err(SyncError::Build)?;
    let mut store = read_store(config).map_err(SyncError::Store)?;
    let current = derive_work_set(
        &messages,
        &config.requested_locales,
        &config.default_source_locale,
        &store,
    );
    let path = work_set_path(&config.root);
    let filled = read_filled(&path).map_err(SyncError::Sync)?;
    // A candidate is checked against the uses the sources have now.
    let assembled: BTreeSet<String> = messages
        .iter()
        .filter(|message| message.assembled)
        .map(|message| message.intent_id.clone())
        .collect();
    let answered = answer(&config.owner, &current, &filled, &assembled).map_err(SyncError::Sync)?;
    let count = answered.translations.len();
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
        warnings: answered.warnings,
    })
}

/// What an import selected: how many translations, and each that asks
/// something of a call its source does not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// How many translations were selected.
    pub count: usize,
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
    /// would supply. One into a locale `Intl` does not accept supplies none,
    /// unless another locale may stand in.
    #[must_use]
    pub fn wants_translation(&self) -> bool {
        match self {
            Self::Lacking { problem, tried } => {
                *problem != TranslationProblem::LocaleRefused || !tried.is_empty()
            }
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
    let requested = config.requested();
    let listed = messages
        .into_iter()
        .map(|message| {
            let locales = requested
                .iter()
                .map(|requested| {
                    (
                        requested.locale.clone(),
                        state(&config.default_source_locale, &store, &message, requested),
                    )
                })
                .collect();
            Listed { message, locales }
        })
        .collect();
    Ok((listed, warnings))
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
        if locale == source_locale {
            Ok(())
        } else {
            usable(store, &judged, locale).map(|_| ())
        }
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
