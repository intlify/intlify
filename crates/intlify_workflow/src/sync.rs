// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify sync` and `intlify import`: the messages a translation would
//! serve written as a work set to fill, and a filled work set validated into
//! the Store; and `intlify status`: each message with the state of its
//! translations.
//!
//! What a message needs follows from its state, so an item is required where
//! a build stops, and optional where it falls back, or will once the work set
//! is imported. A translation there is enters the work set only when it is
//! asked for by the place of its message.
//!
//! Each compiles the project against its kept registry first, so it refuses
//! a source the registry does not cover. None runs a build.

use std::collections::BTreeSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use intlify_planning::{resolve, RequestedLocale, Requirement, Resolution};
use intlify_store::{Store, StoreFailure};
use intlify_sync::{
    answer, derive_work_set, export, in_order, keep_filled, place_key, read_filled, revision, Need,
    SourceMessage, SyncFailure, WorkItem,
};

use crate::build::{declared, listed, BuildFailure, Listing};
use crate::config::ProjectConfig;
use crate::deferred::Deferred;
use crate::place::{is_same, Place};
use crate::report::refused_locales;
use crate::text::echoed;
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
    /// No message is declared at this place, whose translations were to be
    /// revised, and whether one is declared elsewhere in its file.
    NoMessage(String, bool),
}

impl fmt::Display for SyncError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Build(failure) => write!(f, "{failure}"),
            Self::Store(failure) => write!(f, "{failure}"),
            Self::Sync(failure) => write!(f, "{failure}"),
            Self::NoMessage(place, _) => {
                write!(f, "no message is declared at {}", echoed(place))
            }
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
    /// The items that revise a translation there is.
    pub revisions: usize,
    /// The places named to revise whose message has no translation.
    pub untranslated: Vec<String>,
    /// Filled candidates kept on the item with exactly their key.
    pub kept: usize,
    /// Filled candidates that no item takes.
    pub dropped: usize,
    /// Whether a work set was there and, with no item left, was removed.
    pub removed: bool,
    /// With no item left, the locales a build still stops for, as `Intl` does
    /// not accept them and no translation mends that.
    pub refused: Vec<String>,
    /// How much of the project its author put off, which no item is of.
    pub deferred: Deferred,
}

impl Synced {
    /// How many items the work set holds; none removes the file.
    #[must_use]
    pub const fn items(&self) -> usize {
        self.required + self.optional + self.revisions
    }
}

/// Write the work set, with an item to revise each translation of the
/// message at each place of `revise`, keeping each candidate already filled
/// in the work set there for the same message, revision, and locale, those
/// that revise a translation included. An empty work set removes the file. A
/// work set there that cannot be read is not replaced, so nothing filled in
/// it is lost.
pub fn sync(config: &ProjectConfig, revise: &[String]) -> Result<Synced, SyncError> {
    let (messages, deferred) = declared(config).map_err(SyncError::Build)?;
    let store = read_store(config).map_err(SyncError::Store)?;
    let path = work_set_path(&config.root);
    let (previous, existed) = match read_filled(&path) {
        Ok(previous) => (previous, true),
        Err(SyncFailure::Io(_, io::ErrorKind::NotFound)) => (Vec::new(), false),
        Err(failure) => return Err(SyncError::Sync(failure)),
    };
    let mut items = work_set(config, &messages, &store, &previous);
    let mut untranslated = Vec::new();
    for place in revise {
        let message = messages
            .iter()
            .find(|message| is_same(&message.place, place))
            .ok_or_else(|| {
                let path = place_key(place).0;
                let mut messages = messages.iter();
                let beside = messages.any(|message| is_same(place_key(&message.place).0, path));
                SyncError::NoMessage(place.clone(), beside)
            })?;
        let revisions: Vec<WorkItem> = config
            .requested_locales
            .iter()
            .filter_map(|locale| revision(message, locale, &config.default_source_locale, &store))
            .collect();
        if revisions.is_empty() && !untranslated.contains(place) {
            untranslated.push(place.clone());
        }
        add_missing(&mut items, revisions);
    }
    // What was filled to revise a translation asks for its item again.
    let revised = previous
        .iter()
        .filter(|entry| !entry.candidate.is_empty() && entry.revised().is_some())
        .filter_map(|entry| revising(config, &messages, &store, entry))
        .collect();
    add_missing(&mut items, revised);
    in_order(&mut items);
    let kept = keep_filled(&mut items, &previous, &store);
    export(&path, &items).map_err(SyncError::Sync)?;
    let revisions = items.iter().filter(|item| item.revised().is_some()).count();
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
        optional: items.len() - required - revisions,
        revisions,
        untranslated,
        kept: kept.kept,
        dropped: kept.dropped,
        removed: existed && items.is_empty(),
        refused,
        deferred,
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

/// The item that revises the translation `store` selects for the message of
/// `entry`, where it selects one for the message as it is now.
fn revising(
    config: &ProjectConfig,
    messages: &[SourceMessage],
    store: &Store,
    entry: &WorkItem,
) -> Option<WorkItem> {
    let message = messages.iter().find(|message| {
        message.intent_id == entry.intent_id && message.revision == entry.intent_revision
    })?;
    revision(message, &entry.locale, &config.default_source_locale, store)
}

/// Add to `items` each of `others` whose key none of them has.
fn add_missing(items: &mut Vec<WorkItem>, others: Vec<WorkItem>) {
    let mut keys: BTreeSet<Requirement> = items.iter().map(WorkItem::requirement).collect();
    for other in others {
        if keys.insert(other.requirement()) {
            items.push(other);
        }
    }
}

/// Validate the filled work set into the Store, select every translation at
/// once, remove the file, and return how many translations were selected. A
/// work set in which nothing is filled, and nothing has to be, is kept as it
/// is, and the Store too.
pub fn import(config: &ProjectConfig) -> Result<Imported, SyncError> {
    let (messages, deferred) = declared(config).map_err(SyncError::Build)?;
    let mut store = read_store(config).map_err(SyncError::Store)?;
    let path = work_set_path(&config.root);
    let filled = read_filled(&path).map_err(SyncError::Sync)?;
    let mut current = work_set(config, &messages, &store, &filled);
    let revised = filled
        .iter()
        .filter(|entry| entry.revised().is_some())
        .filter_map(|entry| revising(config, &messages, &store, entry))
        .collect();
    add_missing(&mut current, revised);
    // A candidate is checked against the uses the sources have now.
    let assembled: BTreeSet<String> = messages
        .iter()
        .filter(|message| message.assembled)
        .map(|message| message.intent_id.clone())
        .collect();
    let answered = answer(
        &config.owner,
        &current,
        &filled,
        &store,
        &assembled,
        |entry| revising(config, &messages, &store, entry),
    )
    .map_err(SyncError::Sync)?;
    let count = answered.translations.len();
    if count == 0 {
        return Ok(Imported {
            count,
            left: answered.left,
            warnings: Vec::new(),
            deferred,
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
        deferred,
    })
}

/// What an import selected: how many translations, and each its author is
/// told something of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    /// How many translations were selected.
    pub count: usize,
    /// How many optional items were left without a candidate.
    pub left: usize,
    /// Each item whose translation asks something of a call, or is the same
    /// as its source, and which.
    pub warnings: Vec<(intlify_sync::Subject, intlify_store::CandidateWarning)>,
    /// How much of the project its author put off, which has no translation.
    pub deferred: Deferred,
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

    /// The state, for a reader: a fallback with the locale shown and, where
    /// there is a translation, what is wrong with it. That there is none is
    /// what a fallback is for, and no problem to name.
    #[must_use]
    pub fn shown(&self) -> String {
        match self {
            Self::Fallback {
                definition_locale,
                problem: TranslationProblem::Missing,
            } => format!("fallback {definition_locale}"),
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

/// Each message the sources declare, in the order they have them, with the
/// state of its translations, the warnings of the analysis, the text the
/// project keeps as written, the strings that are not asked about, in the same
/// order, and what the author put off. Nothing is written.
pub fn list(config: &ProjectConfig) -> Result<Listing<Listed>, SyncError> {
    let Listing {
        mut messages,
        warnings,
        mut kept,
        unasked,
        deferral,
    } = listed(config).map_err(SyncError::Build)?;
    messages.sort_by(|left, right| place_key(&left.place).cmp(&place_key(&right.place)));
    kept.sort_by(|left, right| {
        let key = |place: &Place| (place.line, place.column);
        (left.place.path.as_str(), key(&left.place))
            .cmp(&(right.place.path.as_str(), key(&right.place)))
    });
    let store = read_store(config).map_err(SyncError::Store)?;
    Ok(Listing {
        messages: states(config, &store, messages),
        warnings,
        kept,
        unasked,
        deferral,
    })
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
fn read_store(config: &ProjectConfig) -> Result<Store, StoreFailure> {
    Store::read(
        &store_dir(&config.root),
        &config.owner,
        &config.requested_locales,
    )
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::config::read_config;
    use crate::identity::{init, update};
    use crate::test_support::CONFIG;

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
    fn a_fallback_is_shown_with_what_is_wrong_with_the_translation_there_is() {
        use TranslationProblem::{Invalid, LocaleRefused, Missing, Stale};
        let shown = |problem| {
            LocaleState::Fallback {
                definition_locale: "fr".to_owned(),
                problem,
            }
            .shown()
        };
        assert_eq!(shown(Missing), "fallback fr");
        assert_eq!(shown(Stale), "fallback fr (stale)");
        assert_eq!(
            shown(Invalid("it is empty".to_owned())),
            "fallback fr (invalid)"
        );
        assert_eq!(shown(LocaleRefused), "fallback fr (invalid)");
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
    fn a_revision_names_its_message_in_any_spelling_of_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("intlify.config.json");
        fs::write(&config, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        fs::create_dir(dir.path().join("src")).unwrap();
        let unit = "import { intent } from 'intlify'\nexport const save = () => intent('Save')\n";
        fs::write(dir.path().join("src/cafe\u{301}.ts"), unit).unwrap();
        let config = read_config(&config, None).unwrap();
        init(&config).unwrap();
        update(&config).unwrap();
        let place = declared(&config).unwrap().0[0].place.clone();
        let other = place.replace("src/cafe\u{301}", "src/caf\u{e9}");
        assert_ne!(place, other);
        // It is found, and has no translation yet that could be revised.
        for place in [place.clone(), other] {
            let synced = sync(&config, std::slice::from_ref(&place)).unwrap();
            assert_eq!(synced.untranslated, [place]);
        }
        // One where none is, in no file with a message, and in one with some.
        for (none, beside) in [
            (place.replace("src/cafe\u{301}", "src/cafe"), false),
            (
                place.replace("src/cafe\u{301}", "src/caf\u{e9}") + "0",
                true,
            ),
        ] {
            assert_eq!(
                sync(&config, std::slice::from_ref(&none)).unwrap_err(),
                SyncError::NoMessage(none, beside)
            );
        }
        let given = "a".repeat(1_000);
        assert_eq!(
            SyncError::NoMessage(given.clone(), false).to_string(),
            format!("no message is declared at {}", echoed(&given))
        );
    }

    #[test]
    fn a_message_with_a_definition_of_its_own_needs_nothing() {
        assert_eq!(need("en", LocaleState::Source), None);
        assert_eq!(need("ja", LocaleState::Translated), None);
    }
}
