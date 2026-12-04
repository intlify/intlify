// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Every spelling locale resolution hands its canonicalization, in the order
//! it hands them, recorded for a benchmark that times that canonicalization
//! apart from the checks around it. A spelling is recorded where locale
//! resolution hands it over, so one past the identifier bound, which never
//! reaches the provider, is recorded too. Nothing is recorded unless the
//! benchmark opens a recording on its own thread; with none open on any
//! thread, a spelling costs one load.

use std::cell::RefCell;
use std::sync::atomic::{AtomicUsize, Ordering};

/// How many recordings are open, on any thread.
static OPEN: AtomicUsize = AtomicUsize::new(0);

thread_local! {
    /// What the recording open on this thread holds so far.
    static RECORDED: RefCell<Option<Vec<Box<str>>>> = const { RefCell::new(None) };
}

/// Runs `run` with a recording open on this thread, and returns what it
/// returned with every spelling handed to the canonicalization meanwhile, in
/// order. A recording already open on this thread is set aside until `run`
/// returns or unwinds.
pub(crate) fn recorded<T>(run: impl FnOnce() -> T) -> (T, Vec<Box<str>>) {
    let open = Open::new();
    let result = run();
    let spellings = RECORDED
        .with(|recorded| recorded.borrow_mut().take())
        .unwrap_or_default();
    drop(open);
    (result, spellings)
}

/// Records `raw` when a recording is open on this thread.
pub(super) fn note(raw: &str) {
    if OPEN.load(Ordering::Relaxed) == 0 {
        return;
    }
    RECORDED.with(|recorded| {
        if let Some(spellings) = recorded.borrow_mut().as_mut() {
            spellings.push(raw.into());
        }
    });
}

/// A recording open on this thread, and the one it set aside, which it
/// restores when it closes.
struct Open {
    outer: Option<Vec<Box<str>>>,
}

impl Open {
    fn new() -> Self {
        OPEN.fetch_add(1, Ordering::Relaxed);
        let outer = RECORDED.with(|recorded| recorded.replace(Some(Vec::new())));
        Self { outer }
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        let outer = self.outer.take();
        RECORDED.with(|recorded| recorded.replace(outer));
        OPEN.fetch_sub(1, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::fixtures::complete_config;
    use crate::resolver::declaration_observer::fixtures::Observed;
    use crate::resolver::evaluation::Evaluation;
    use crate::resolver::locales::fixtures::{canonicalizer, declaration, policy};
    use crate::resolver::locales::{resolve_locales, LocaleFields};

    fn strings(spellings: &[Box<str>]) -> Vec<&str> {
        spellings.iter().map(AsRef::as_ref).collect()
    }

    #[test]
    fn a_recording_keeps_what_was_handed_over_while_it_was_open_in_order() {
        note("before");
        let (result, spellings) = recorded(|| {
            note("en");
            note("EN-us");
            note("en");
            3
        });
        assert_eq!(result, 3);
        assert_eq!(strings(&spellings), ["en", "EN-us", "en"]);
        note("after");
        let ((), spellings) = recorded(|| ());
        assert!(spellings.is_empty());
    }

    /// An inner recording keeps its own spellings, and the one it set aside
    /// goes on once it closes.
    #[test]
    fn an_inner_recording_sets_the_outer_one_aside() {
        let (inner, outer) = recorded(|| {
            note("de");
            let ((), inner) = recorded(|| note("fr"));
            note("ja");
            inner
        });
        assert_eq!(strings(&inner), ["fr"]);
        assert_eq!(strings(&outer), ["de", "ja"]);
    }

    /// A run that unwinds closes its recording: what it recorded is dropped
    /// and nothing more is recorded on the thread.
    #[test]
    fn an_unwinding_run_closes_its_recording() {
        let unwound = std::panic::catch_unwind(|| {
            recorded(|| {
                note("en");
                panic!("the run unwinds");
            })
        });
        assert!(unwound.is_err());
        assert!(RECORDED.with(|recorded| recorded.borrow().is_none()));
        note("en");
        assert!(RECORDED.with(|recorded| recorded.borrow().is_none()));
    }

    /// A declaration spelling a different locale in each role locale
    /// resolution canonicalizes, a fallback candidate it leaves to locale
    /// policy resolution, and the coverage selectors of the complete
    /// configuration, which it leaves there too.
    fn every_role() -> serde_json::Value {
        let mut config = complete_config();
        let app = &mut config["profiles"]["app"];
        app["requestedLocales"] = json!(["de", "EN"]);
        app["defaultRequestedLocale"] = json!("EN");
        app["defaultSourceLocale"] = json!("und");
        app["localeNegotiation"] = json!({"aliases": {"fr": "de"}});
        app["messageFallback"] = json!({"zz": ["en-x-brand"]});
        app["targetProfiles"]["browser"]["requestedLocales"] = json!(["iw-IL"]);
        app["targetProfiles"]["browser"]["defaultRequestedLocale"] = json!("iw-IL");
        app["targetProfiles"]["server"]["requestedLocales"] = json!(["zh-Hant-TW"]);
        config
    }

    /// What locale resolution records over [`every_role`] under an
    /// identifier bound and an occurrence bound, observing the declaration
    /// in its file.
    fn resolved(identifier_bytes: u64, occurrences: u64) -> Vec<Box<str>> {
        let config = every_role();
        let declaration = declaration(&config, |_| {});
        let fields = LocaleFields::declared(&declaration);
        let policy = policy(identifier_bytes, occurrences, 100);
        let canonicalizer = canonicalizer(identifier_bytes);
        let mut evaluation = Evaluation::default();
        let (resolved, spellings) = Observed::new(&config).app(|observer| {
            recorded(|| {
                resolve_locales(
                    &mut evaluation,
                    Ok(&policy),
                    Ok(&canonicalizer),
                    &fields,
                    Some(&observer.with_locales(&canonicalizer)),
                )
            })
        });
        resolved.unwrap();
        spellings
    }

    /// The project's requested locales, its default and its source, the
    /// alias keys and then their values, the fallback keys, and each
    /// target's requested locales and default, in the order locale
    /// resolution canonicalizes them; never a fallback candidate or a
    /// coverage selector.
    #[test]
    fn locale_resolution_records_each_spelling_it_canonicalizes_in_its_order() {
        let order = [
            "de",
            "EN",
            "EN",
            "und",
            "fr",
            "de",
            "zz",
            "iw-IL",
            "iw-IL",
            "zh-Hant-TW",
        ];
        assert_eq!(strings(&resolved(64, 100)), order);
        // A spelling past the identifier bound is handed over all the same,
        // though the provider never sees it.
        assert_eq!(strings(&resolved(2, 100)), order);
        // Past the occurrence bound, nothing is canonicalized.
        assert!(resolved(64, 9).is_empty());
    }
}
