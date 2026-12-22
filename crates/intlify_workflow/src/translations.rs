// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Whether a build can use the translation the Store holds of a message.
//!
//! A production build, a development build, and `intlify status` all ask
//! `usable`, so that one never refuses a translation another takes. What
//! stands in for a translation that cannot be used is the planner's to say.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use intlify_authoring::MessageProjection;
use intlify_execution::{prepare, Kind};
use intlify_planning::Requirement;
use intlify_store::{CandidateFailure, Store, Unsupplied};
use intlify_sync::SourceMessage;
use intlify_target_web::refuses_locale;

use crate::text::count;

/// What judging the translations of a message needs of it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Judged<'a> {
    /// The Intent ID.
    pub(crate) intent_id: &'a str,
    /// The Intent revision.
    pub(crate) revision: &'a str,
    /// The message in its source locale, in MF2.
    pub(crate) mf2_source: &'a str,
    /// Its canonical parameter names.
    pub(crate) parameters: &'a [String],
    /// The kind of each parameter, which the source message fixes.
    pub(crate) kinds: &'a [Kind],
    /// Whether a use assembles it into DOM nodes.
    pub(crate) assembled: bool,
}

impl<'a> From<&'a SourceMessage> for Judged<'a> {
    fn from(message: &'a SourceMessage) -> Self {
        Self {
            intent_id: &message.intent_id,
            revision: &message.revision,
            mf2_source: &message.mf2_source,
            parameters: &message.parameters,
            kinds: &message.kinds,
            assembled: message.assembled,
        }
    }
}

/// Why a build cannot use the translation of a message into a locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TranslationProblem {
    /// No translation is selected.
    Missing,
    /// Only a translation of an earlier revision is selected: the message
    /// changed since it was translated.
    Stale,
    /// A translation of the message is selected, and a build refuses it, for
    /// this reason, as when the Store was edited by hand; another
    /// translation mends it.
    Invalid(String),
    /// A translation of the message is selected and passes what
    /// `intlify import` checks, and a build refuses it: it formats a number
    /// or finds a plural category for a locale the engine's `Intl` does not
    /// accept. No other translation mends it; a locale `Intl` accepts does.
    LocaleRefused,
}

impl TranslationProblem {
    /// The state of the translation, as a report spells it.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Missing => "missing",
            Self::Stale => "stale",
            Self::Invalid(_) | Self::LocaleRefused => "invalid",
        }
    }

    /// What is wrong with the translation into `locale`, as a clause.
    #[must_use]
    pub fn clause(&self, locale: &str) -> String {
        match self {
            Self::Missing => "missing".to_owned(),
            Self::Stale => "stale, as the message changed since it was translated".to_owned(),
            Self::Invalid(why) => format!("not valid, as {why}"),
            Self::LocaleRefused => {
                format!("not valid, as Intl does not accept {locale} as a locale")
            }
        }
    }
}

/// The definition of `message` that `store` selects in `locale`, a locale
/// other than the source's, when a build can use it.
///
/// # Errors
///
/// Returns why a build cannot use the translation into `locale`.
pub(crate) fn usable(
    store: &Store,
    message: &Judged<'_>,
    locale: &str,
) -> Result<MessageProjection, TranslationProblem> {
    let definition = store
        .supply(
            &Requirement {
                intent_id: message.intent_id.to_owned(),
                revision: message.revision.to_owned(),
                locale: locale.to_owned(),
            },
            message.mf2_source,
            message.parameters,
            message.kinds,
            message.assembled,
        )
        .map_err(|why| match why {
            Unsupplied::Missing => TranslationProblem::Missing,
            Unsupplied::Stale => TranslationProblem::Stale,
            Unsupplied::Invalid(failure) => TranslationProblem::Invalid(refusal(&failure)),
        })?;
    let refused = prepare(&definition, message.parameters, message.kinds)
        .is_ok_and(|prepared| refuses_locale(&prepared, locale));
    if refused {
        Err(TranslationProblem::LocaleRefused)
    } else {
        Ok(definition)
    }
}

/// Why no locale that might have stood in for a translation does, as a
/// clause after the translation's own; nothing when none might have.
pub(crate) fn tried_clause(tried: &[(String, TranslationProblem)]) -> String {
    if tried.is_empty() {
        return String::new();
    }
    let each: Vec<String> = tried
        .iter()
        .map(|(locale, problem)| format!("{locale}: {}", problem.clause(locale)))
        .collect();
    format!("; no fallback can be used ({})", each.join("; "))
}

/// What a requested locale shows in other locales, as one sentence without
/// its period: how many messages, in which locales, the most used first, and
/// how many have a translation that cannot be used rather than none.
/// `fallbacks` has the locale each such message is shown in and why its
/// translation cannot be used; `None` when there is none.
pub(crate) fn fallback_line(
    requested: &str,
    fallbacks: &[(&str, &TranslationProblem)],
) -> Option<String> {
    let mut shown: BTreeMap<&str, usize> = BTreeMap::new();
    for (locale, _) in fallbacks {
        *shown.entry(*locale).or_default() += 1;
    }
    let mut shown: Vec<(&str, usize)> = shown.into_iter().collect();
    // The sort is stable, so locales as often shown stay in name order.
    shown.sort_by_key(|(_, messages)| std::cmp::Reverse(*messages));
    let messages = count(fallbacks.len(), "message", "messages");
    let mut line = match shown.as_slice() {
        [] => return None,
        [(locale, _)] => format!("{requested} falls back to {locale} for {messages}"),
        several => format!(
            "{requested} falls back for {messages}: {}",
            several
                .iter()
                .map(|(locale, messages)| format!("{messages} to {locale}"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    let having = |state: &str| {
        fallbacks
            .iter()
            .filter(|(_, problem)| problem.as_str() == state)
            .count()
    };
    let unusable: Vec<String> = [
        (having("stale"), "a stale translation"),
        (having("invalid"), "a translation that is not valid"),
    ]
    .into_iter()
    .filter(|(messages, _)| *messages > 0)
    .map(|(messages, what)| format!("{messages} with {what}"))
    .collect();
    if !unusable.is_empty() {
        let _ = write!(line, " ({})", unusable.join(", "));
    }
    Some(line)
}

/// Why `intlify import` refuses a translation, as a clause.
fn refusal(failure: &CandidateFailure) -> String {
    match failure {
        CandidateFailure::Empty => "it is empty".to_owned(),
        CandidateFailure::Invalid(codes) => format!("it is not valid MF2 ({})", codes.join(", ")),
        CandidateFailure::Parameters { expected, found } => {
            let names = |names: &[String]| {
                names
                    .iter()
                    .map(|name| format!("${name}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            format!(
                "its parameters ({}) are not the message's ({})",
                names(found),
                names(expected)
            )
        }
        CandidateFailure::Unsupported(reason) => reason.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{OwnerIdentity, OwnerKind};
    use intlify_execution::Unsupported;
    use intlify_store::Translation;

    use super::*;

    /// A Store that holds `mf2` as the translation of revision `r1` of the
    /// message `g` into `locale`.
    fn holding(locale: &str, mf2: &str) -> Store {
        let owner = OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap();
        let mut store = Store::new(&owner);
        store.select([Translation {
            intent_id: "g".to_owned(),
            intent_revision: "r1".to_owned(),
            definition_locale: locale.to_owned(),
            mf2_source: mf2.to_owned(),
        }]);
        store
    }

    /// What judging the translation of `Hello, {$name}!`, at `revision`,
    /// says of `store` in `locale`.
    fn judged(
        store: &Store,
        revision: &str,
        locale: &str,
    ) -> Result<MessageProjection, TranslationProblem> {
        usable(
            store,
            &Judged {
                intent_id: "g",
                revision,
                mf2_source: "Hello, {$name}!",
                parameters: &["name".to_owned()],
                kinds: &[Kind::TextOrNumber],
                assembled: false,
            },
            locale,
        )
    }

    #[test]
    fn a_translation_of_this_revision_that_passes_can_be_used() {
        let store = holding("ja", "こんにちは、{$name}！");
        assert!(judged(&store, "r1", "ja").is_ok());
    }

    #[test]
    fn a_translation_that_is_absent_or_earlier_cannot_be_used() {
        let store = holding("ja", "こんにちは、{$name}！");
        assert_eq!(judged(&store, "r1", "fr"), Err(TranslationProblem::Missing));
        assert_eq!(judged(&store, "r2", "ja"), Err(TranslationProblem::Stale));
    }

    #[test]
    fn a_translation_the_import_would_refuse_cannot_be_used() {
        let store = holding("ja", "こんにちは、{$nom}！");
        assert_eq!(
            judged(&store, "r1", "ja"),
            Err(TranslationProblem::Invalid(
                "its parameters ($nom) are not the message's ($name)".to_owned()
            ))
        );
    }

    #[test]
    fn a_translation_for_a_locale_intl_refuses_cannot_be_used() {
        // A placeholder without an annotation may format a number.
        let store = holding("x-demo", "Hello, {$name}!");
        assert_eq!(
            judged(&store, "r1", "x-demo"),
            Err(TranslationProblem::LocaleRefused)
        );
        // One that formats none needs no locale service.
        let store = holding("x-demo", "Hello, {$name :string}!");
        assert!(judged(&store, "r1", "x-demo").is_ok());
    }

    #[test]
    fn each_problem_is_named_and_said_as_a_clause() {
        let said = |problem: &TranslationProblem| (problem.as_str(), problem.clause("x-demo"));
        assert_eq!(
            said(&TranslationProblem::Missing),
            ("missing", "missing".to_owned())
        );
        assert_eq!(
            said(&TranslationProblem::Stale),
            (
                "stale",
                "stale, as the message changed since it was translated".to_owned()
            )
        );
        assert_eq!(
            said(&TranslationProblem::Invalid("it is empty".to_owned())),
            ("invalid", "not valid, as it is empty".to_owned())
        );
        assert_eq!(
            said(&TranslationProblem::LocaleRefused),
            (
                "invalid",
                "not valid, as Intl does not accept x-demo as a locale".to_owned()
            )
        );
    }

    #[test]
    fn the_locales_tried_are_named_in_order_with_what_is_wrong_in_each() {
        assert_eq!(tried_clause(&[]), "");
        assert_eq!(
            tried_clause(&[
                ("fr".to_owned(), TranslationProblem::Stale),
                ("x-demo".to_owned(), TranslationProblem::LocaleRefused),
            ]),
            "; no fallback can be used (fr: stale, as the message changed since it was translated; x-demo: not valid, as Intl does not accept x-demo as a locale)"
        );
    }

    #[test]
    fn a_line_says_how_many_messages_fall_back_and_where_to() {
        let missing = TranslationProblem::Missing;
        assert_eq!(fallback_line("fr-CA", &[]), None);
        assert_eq!(
            fallback_line("fr-CA", &[("fr", &missing)]).as_deref(),
            Some("fr-CA falls back to fr for 1 message")
        );
        assert_eq!(
            fallback_line("fr-CA", &[("fr", &missing), ("fr", &missing)]).as_deref(),
            Some("fr-CA falls back to fr for 2 messages")
        );
        // The locale shown most comes first, then by name.
        assert_eq!(
            fallback_line(
                "fr-CA",
                &[
                    ("de", &missing),
                    ("en", &missing),
                    ("fr", &missing),
                    ("fr", &missing),
                ]
            )
            .as_deref(),
            Some("fr-CA falls back for 4 messages: 2 to fr, 1 to de, 1 to en")
        );
    }

    #[test]
    fn a_line_says_how_many_have_a_translation_that_cannot_be_used() {
        let (missing, stale) = (TranslationProblem::Missing, TranslationProblem::Stale);
        let invalid = TranslationProblem::Invalid("it is empty".to_owned());
        let refused = TranslationProblem::LocaleRefused;
        assert_eq!(
            fallback_line("fr-CA", &[("fr", &stale), ("fr", &missing)]).as_deref(),
            Some("fr-CA falls back to fr for 2 messages (1 with a stale translation)")
        );
        assert_eq!(
            fallback_line(
                "fr-CA",
                &[
                    ("fr", &stale),
                    ("en", &stale),
                    ("fr", &invalid),
                    ("fr", &refused),
                ]
            )
            .as_deref(),
            Some("fr-CA falls back for 4 messages: 3 to fr, 1 to en (2 with a stale translation, 2 with a translation that is not valid)")
        );
    }

    #[test]
    fn each_refusal_of_an_import_is_said_as_a_clause() {
        assert_eq!(refusal(&CandidateFailure::Empty), "it is empty");
        assert_eq!(
            refusal(&CandidateFailure::Invalid(vec![
                "one".to_owned(),
                "two".to_owned()
            ])),
            "it is not valid MF2 (one, two)"
        );
        assert_eq!(
            refusal(&CandidateFailure::Parameters {
                expected: vec!["a".to_owned(), "b".to_owned()],
                found: vec!["c".to_owned()],
            }),
            "its parameters ($c) are not the message's ($a, $b)"
        );
        assert_eq!(
            refusal(&CandidateFailure::Unsupported(Unsupported::MarkupUnnested)),
            Unsupported::MarkupUnnested.to_string()
        );
    }
}
