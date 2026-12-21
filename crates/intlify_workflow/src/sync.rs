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

use intlify_execution::prepare;
use intlify_store::{Store, StoreFailure};
use intlify_sync::{answer, derive_work_set, export, keep_filled, read_filled, SyncFailure};

use intlify_planning::Requirement;
use intlify_sync::SourceMessage;
use intlify_target_web::refuses_locale;

use crate::build::{listed, source_messages, BuildFailure};
use crate::config::ProjectConfig;
use crate::identity::Warning;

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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocaleState {
    /// The locale the message is written in.
    Source,
    /// A translation of the current message is selected, and a build takes
    /// it.
    Translated,
    /// A translation of the current message is selected, and a build refuses
    /// it, as when the Store was edited by hand; another translation mends
    /// it.
    Invalid,
    /// A translation of the current message is selected and passes what
    /// `intlify import` checks, and a build refuses it: it formats a number
    /// or finds a plural category for a locale the engine's `Intl` does not
    /// accept. A report spells it `invalid` too; no other translation mends
    /// it, a locale `Intl` accepts does.
    LocaleRefused,
    /// Only a translation of an earlier revision of the message is selected.
    Stale,
    /// No translation is selected.
    Missing,
}

impl LocaleState {
    /// The state, as a report spells it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Source => "source",
            Self::Translated => "translated",
            Self::Invalid | Self::LocaleRefused => "invalid",
            Self::Stale => "stale",
            Self::Missing => "missing",
        }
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
    let listed = messages
        .into_iter()
        .map(|message| {
            let locales = config
                .requested_locales
                .iter()
                .map(|locale| (locale.clone(), state(config, &store, &message, locale)))
                .collect();
            Listed { message, locales }
        })
        .collect();
    Ok((listed, warnings))
}

/// The state of `message` in `locale`, as `store` selects it.
fn state(
    config: &ProjectConfig,
    store: &Store,
    message: &SourceMessage,
    locale: &str,
) -> LocaleState {
    if *locale == config.default_source_locale {
        return LocaleState::Source;
    }
    let requirement = Requirement {
        intent_id: message.intent_id.clone(),
        revision: message.revision.clone(),
        locale: locale.to_owned(),
    };
    let supplied = store.supplied(
        &requirement,
        &message.mf2_source,
        &message.parameters,
        &message.kinds,
        message.assembled,
    );
    match supplied {
        // A build refuses a translation that constructs a locale service for
        // a locale the engine's `Intl` does not accept.
        Some(projection) => {
            let refused = prepare(&projection, &message.parameters, &message.kinds)
                .is_ok_and(|prepared| refuses_locale(&prepared, locale));
            if refused {
                LocaleState::LocaleRefused
            } else {
                LocaleState::Translated
            }
        }
        None if store.translation(&requirement).is_some() => LocaleState::Invalid,
        None if store.selects_another_revision(&requirement) => LocaleState::Stale,
        None => LocaleState::Missing,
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
