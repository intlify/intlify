// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Requirement planning and linking for the experimental Web build.
//!
//! A build needs one definition for each message and each requested locale:
//! the requirement is the message's Intent ID, its revision, and the locale.
//! The locale's coverage says what may meet it. A definition in the locale
//! itself always comes first. Where it has none that can be used, a
//! definition in another locale stands in only when the coverage allows a
//! fallback, from the first of its locales that has one that can be used.
//! The order is complete: a locale that stands in brings none of its own.
//!
//! [`resolve`] meets one requirement so, and is the one place that decides
//! it: whoever asks what a build shows, the build itself included, asks it,
//! and supplies only whether a message has a definition in a locale that can
//! be used, and why not. [`link`] meets every requirement of a build. A
//! requirement in the source locale, and a fallback to it, is met by the
//! definition the source declares.
//!
//! Each linked definition keeps the locale it is written in, which locale
//! services format and select it with, whichever locale it is shown for.
//! Nothing after the link looks for another definition.
//!
//! A message also keeps the forms its uses ask for, text or parts. They are
//! not part of a requirement: one selected definition serves a message
//! formatted to text at one use and assembled into DOM nodes at another,
//! and generation reads them to emit only the forms in use.

use intlify_authoring::MessageProjection;

/// One message of a build: its identity, its parameters, the definition its
/// source declares, and the forms its uses ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    /// The Intent ID.
    pub intent_id: String,
    /// The Intent revision.
    pub revision: String,
    /// The canonical parameter names.
    pub parameters: Vec<String>,
    /// The definition the source declares, in the source locale.
    pub source: MessageProjection,
    /// The forms its uses ask for.
    pub outputs: Outputs,
}

/// The forms the uses of a message ask for. A message no use reads asks for
/// neither.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Outputs {
    /// Some use formats the message to text.
    pub text: bool,
    /// Some use assembles the message into DOM nodes, from its parts.
    pub parts: bool,
}

/// What may meet the requirements of a requested locale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Coverage {
    /// Only a definition in the locale itself.
    DirectRequired,
    /// A definition in the locale itself, or, where it has none that can be
    /// used, one in the first of these locales that has.
    FallbackAllowed(Vec<String>),
}

impl Coverage {
    /// The locales that may stand in, in the order they are tried.
    #[must_use]
    pub fn fallback(&self) -> &[String] {
        match self {
            Self::DirectRequired => &[],
            Self::FallbackAllowed(locales) => locales,
        }
    }
}

/// A locale a build is made for, and its coverage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RequestedLocale {
    /// The locale.
    pub locale: String,
    /// What may meet its requirements.
    pub coverage: Coverage,
}

/// One requirement: a message's identity and a locale.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Requirement {
    /// The Intent ID.
    pub intent_id: String,
    /// The Intent revision.
    pub revision: String,
    /// The requested locale.
    pub locale: String,
}

/// How one requirement is met: `D` is a definition, and `U` why a locale has
/// none that can be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution<D, U> {
    /// By the definition in the requested locale itself.
    Direct(D),
    /// By a definition in another locale, which stands in as the coverage
    /// allows.
    Fallback {
        /// The locale the definition is written in.
        locale: String,
        /// The definition.
        definition: D,
        /// Why the requested locale has none that can be used.
        direct: U,
    },
    /// By nothing.
    Unmet {
        /// Why the requested locale has none that can be used.
        direct: U,
        /// Each locale the coverage lets stand in, in the order they were
        /// tried, and why it has none either.
        tried: Vec<(String, U)>,
    },
}

/// Meet one requirement of `requested`: by the definition `usable` gives in
/// the requested locale, else, as its coverage allows, by the first it gives
/// in a locale that may stand in. `usable` gives the message's definition in
/// a locale, or why it has none that can be used.
pub fn resolve<D, U>(
    requested: &RequestedLocale,
    mut usable: impl FnMut(&str) -> Result<D, U>,
) -> Resolution<D, U> {
    let direct = match usable(&requested.locale) {
        Ok(definition) => return Resolution::Direct(definition),
        Err(why) => why,
    };
    let mut tried = Vec::new();
    for locale in requested.coverage.fallback() {
        match usable(locale) {
            Ok(definition) => {
                return Resolution::Fallback {
                    locale: locale.clone(),
                    definition,
                    direct,
                }
            }
            Err(why) => tried.push((locale.clone(), why)),
        }
    }
    Resolution::Unmet { direct, tried }
}

/// One linked definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    /// The definition.
    pub message: MessageProjection,
    /// The locale it is written in.
    pub locale: String,
}

/// One definition per requested locale and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    /// The requested locales, in the order given.
    pub locales: Vec<String>,
    /// For each locale, each message's definition, in message order.
    pub definitions: Vec<Vec<Definition>>,
}

/// A requirement a definition in another locale meets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StandIn<U> {
    /// The requirement.
    pub requirement: Requirement,
    /// The locale the definition is written in.
    pub definition_locale: String,
    /// Why the requested locale has none that can be used.
    pub direct: U,
}

/// A requirement nothing meets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unmet<U> {
    /// The requirement.
    pub requirement: Requirement,
    /// Why the requested locale has no definition that can be used.
    pub direct: U,
    /// Each locale tried in its place, in order, and why it has none either.
    pub tried: Vec<(String, U)>,
}

/// Every requirement of a build, resolved. The requirements are in the
/// order of the requested locales, and of the messages in each.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Link<U> {
    /// One definition per requirement. One that nothing meets holds the
    /// definition its source declares, for a development preview to show;
    /// it is no production link, which [`Link::complete`] gives.
    pub linked: Linked,
    /// The requirements a definition in another locale meets.
    pub stand_ins: Vec<StandIn<U>>,
    /// The requirements nothing meets.
    pub unmet: Vec<Unmet<U>>,
}

impl<U> Link<U> {
    /// The link itself, for a production build, which needs every
    /// requirement met.
    ///
    /// # Errors
    ///
    /// Returns the requirements nothing meets, when there are any.
    pub fn complete(self) -> Result<Self, Vec<Unmet<U>>> {
        if self.unmet.is_empty() {
            Ok(self)
        } else {
            Err(self.unmet)
        }
    }
}

/// Link every message for every requested locale. `usable` gives the
/// definition of the message at an index of `messages` in a locale, the one
/// its source declares in `source_locale` among them, or why there is none
/// that can be used.
pub fn link<U>(
    messages: &[Message],
    requested: &[RequestedLocale],
    source_locale: &str,
    mut usable: impl FnMut(usize, &str) -> Result<MessageProjection, U>,
) -> Link<U> {
    let mut definitions = Vec::with_capacity(requested.len());
    let mut stand_ins = Vec::new();
    let mut unmet = Vec::new();
    for requested in requested {
        let mut linked = Vec::with_capacity(messages.len());
        for (index, message) in messages.iter().enumerate() {
            let resolution = resolve(requested, |locale| usable(index, locale));
            let requirement = || Requirement {
                intent_id: message.intent_id.clone(),
                revision: message.revision.clone(),
                locale: requested.locale.clone(),
            };
            linked.push(match resolution {
                Resolution::Direct(definition) => Definition {
                    message: definition,
                    locale: requested.locale.clone(),
                },
                Resolution::Fallback {
                    locale,
                    definition,
                    direct,
                } => {
                    stand_ins.push(StandIn {
                        requirement: requirement(),
                        definition_locale: locale.clone(),
                        direct,
                    });
                    Definition {
                        message: definition,
                        locale,
                    }
                }
                Resolution::Unmet { direct, tried } => {
                    unmet.push(Unmet {
                        requirement: requirement(),
                        direct,
                        tried,
                    });
                    Definition {
                        message: message.source.clone(),
                        locale: source_locale.to_owned(),
                    }
                }
            });
        }
        definitions.push(linked);
    }
    Link {
        linked: Linked {
            locales: requested
                .iter()
                .map(|requested| requested.locale.clone())
                .collect(),
            definitions,
        },
        stand_ins,
        unmet,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    /// Why a locale has no definition, in the tests: what a caller says.
    type Why = &'static str;

    fn direct(locale: &str) -> RequestedLocale {
        RequestedLocale {
            locale: locale.to_owned(),
            coverage: Coverage::DirectRequired,
        }
    }

    fn falling_back(locale: &str, to: &[&str]) -> RequestedLocale {
        RequestedLocale {
            locale: locale.to_owned(),
            coverage: Coverage::FallbackAllowed(to.iter().map(|to| (*to).to_owned()).collect()),
        }
    }

    /// A definition in each locale of `usable`, and `missing` in any other.
    fn having(usable: &[&'static str]) -> impl Fn(&str) -> Result<Why, Why> {
        let usable = usable.to_vec();
        move |locale| {
            usable
                .iter()
                .copied()
                .find(|other| *other == locale)
                .ok_or("missing")
        }
    }

    #[test]
    fn a_definition_in_the_requested_locale_comes_before_any_that_may_stand_in() {
        assert_eq!(
            resolve(
                &falling_back("fr-CA", &["fr", "en"]),
                having(&["en", "fr", "fr-CA"])
            ),
            Resolution::Direct("fr-CA")
        );
    }

    #[test]
    fn the_first_locale_in_order_that_has_a_definition_stands_in() {
        let requested = falling_back("fr-CA", &["fr", "en"]);
        assert_eq!(
            resolve(&requested, having(&["en", "fr"])),
            Resolution::Fallback {
                locale: "fr".to_owned(),
                definition: "fr",
                direct: "missing",
            }
        );
        assert_eq!(
            resolve(&requested, having(&["en"])),
            Resolution::Fallback {
                locale: "en".to_owned(),
                definition: "en",
                direct: "missing",
            }
        );
    }

    #[test]
    fn nothing_stands_in_where_a_translation_is_required() {
        let mut asked = Vec::new();
        let resolution = resolve(&direct("fr-CA"), |locale| {
            asked.push(locale.to_owned());
            having(&["fr", "en"])(locale)
        });
        assert_eq!(
            resolution,
            Resolution::Unmet {
                direct: "missing",
                tried: vec![],
            }
        );
        assert_eq!(asked, ["fr-CA"]);
    }

    #[test]
    fn each_locale_tried_is_named_with_why_it_has_no_definition() {
        let requested = falling_back("fr-CA", &["fr", "de"]);
        let resolution = resolve(&requested, |locale| -> Result<Why, Why> {
            Err(match locale {
                "fr" => "stale",
                "de" => "invalid",
                _ => "missing",
            })
        });
        assert_eq!(
            resolution,
            Resolution::Unmet {
                direct: "missing",
                tried: vec![("fr".to_owned(), "stale"), ("de".to_owned(), "invalid")],
            }
        );
        // An order that is empty tries nothing.
        assert_eq!(
            resolve(&falling_back("fr-CA", &[]), having(&["fr"])),
            Resolution::Unmet {
                direct: "missing",
                tried: vec![],
            }
        );
    }

    fn text(value: &str) -> MessageProjection {
        serde_json::from_value(json!({
            "declarations": [],
            "body": { "kind": "pattern", "parts": [{ "kind": "text", "value": value }] }
        }))
        .unwrap()
    }

    fn defined(value: &str, locale: &str) -> Definition {
        Definition {
            message: text(value),
            locale: locale.to_owned(),
        }
    }

    fn message(id: &str, source: &str) -> Message {
        Message {
            intent_id: id.to_owned(),
            revision: format!("rev-{id}"),
            parameters: vec![],
            source: text(source),
            outputs: Outputs {
                text: true,
                parts: false,
            },
        }
    }

    fn requirement(id: &str, locale: &str) -> Requirement {
        Requirement {
            intent_id: id.to_owned(),
            revision: format!("rev-{id}"),
            locale: locale.to_owned(),
        }
    }

    /// The definitions of `messages`: what each source declares in English,
    /// those `selected` holds by message and locale, and `missing` for any
    /// other.
    fn selected<'a>(
        messages: &'a [Message],
        selected: &[(&str, &str, &str)],
    ) -> impl Fn(usize, &str) -> Result<MessageProjection, Why> + 'a {
        let selected: BTreeMap<(String, String), MessageProjection> = selected
            .iter()
            .map(|(id, locale, value)| (((*id).to_owned(), (*locale).to_owned()), text(value)))
            .collect();
        move |index, locale| {
            if locale == "en" {
                return Ok(messages[index].source.clone());
            }
            selected
                .get(&(messages[index].intent_id.clone(), locale.to_owned()))
                .cloned()
                .ok_or("missing")
        }
    }

    #[test]
    fn the_source_locale_links_the_source_definitions() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let Link {
            linked, stand_ins, ..
        } = link(&messages, &[direct("en")], "en", selected(&messages, &[]))
            .complete()
            .unwrap();
        assert_eq!(linked.locales, ["en"]);
        assert_eq!(
            linked.definitions,
            [vec![defined("Save", "en"), defined("Welcome", "en")]]
        );
        assert!(stand_ins.is_empty());
    }

    #[test]
    fn a_required_translation_that_is_missing_is_unmet() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let requested = [direct("en"), direct("ja")];
        assert_eq!(
            link(
                &messages,
                &requested,
                "en",
                selected(&messages, &[("a", "ja", "保存")])
            )
            .complete(),
            Err(vec![Unmet {
                requirement: requirement("b", "ja"),
                direct: "missing",
                tried: vec![],
            }])
        );
        let Link { linked, .. } = link(
            &messages,
            &requested,
            "en",
            selected(&messages, &[("a", "ja", "保存"), ("b", "ja", "ようこそ")]),
        )
        .complete()
        .unwrap();
        assert_eq!(
            linked.definitions[1],
            [defined("保存", "ja"), defined("ようこそ", "ja")]
        );
    }

    #[test]
    fn a_definition_that_stands_in_keeps_its_locale_and_says_why() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let Link {
            linked, stand_ins, ..
        } = link(
            &messages,
            &[
                direct("en"),
                falling_back("fr", &["en"]),
                falling_back("fr-CA", &["fr", "en"]),
            ],
            "en",
            selected(&messages, &[("a", "fr", "Enregistrer")]),
        )
        .complete()
        .unwrap();
        // The definition the source declares stands in as one in the
        // source locale.
        assert_eq!(
            linked.definitions[1],
            [defined("Enregistrer", "fr"), defined("Welcome", "en")]
        );
        assert_eq!(
            linked.definitions[2],
            [defined("Enregistrer", "fr"), defined("Welcome", "en")]
        );
        let stand_in = |id: &str, locale: &str, definition_locale: &str| StandIn {
            requirement: requirement(id, locale),
            definition_locale: definition_locale.to_owned(),
            direct: "missing",
        };
        assert_eq!(
            stand_ins,
            [
                stand_in("b", "fr", "en"),
                stand_in("a", "fr-CA", "fr"),
                stand_in("b", "fr-CA", "en"),
            ]
        );
    }

    #[test]
    fn a_source_definition_that_cannot_be_used_stands_in_for_nothing() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let requested = [
            falling_back("fr", &["en", "de"]),
            falling_back("fr-CA", &["en"]),
        ];
        let having = selected(
            &messages,
            &[("a", "de", "Speichern"), ("b", "de", "Willkommen")],
        );
        // The source of the first message is refused, not of the second.
        let link = link(&messages, &requested, "en", |index, locale| {
            if locale == "en" && index == 0 {
                Err("refused")
            } else {
                having(index, locale)
            }
        });
        assert_eq!(
            link.linked.definitions[0],
            [defined("Speichern", "de"), defined("Welcome", "en")]
        );
        assert_eq!(
            link.unmet,
            [Unmet {
                requirement: requirement("a", "fr-CA"),
                direct: "missing",
                tried: vec![("en".to_owned(), "refused")],
            }]
        );
    }

    #[test]
    fn a_locale_that_stands_in_brings_no_fallback_of_its_own() {
        let messages = [message("a", "Save")];
        let unmet = link(
            &messages,
            &[
                direct("en"),
                falling_back("fr", &["en"]),
                falling_back("fr-CA", &["fr"]),
            ],
            "en",
            selected(&messages, &[]),
        )
        .complete()
        .unwrap_err();
        // French shows the source; Canadian French names French alone.
        assert_eq!(
            unmet,
            [Unmet {
                requirement: requirement("a", "fr-CA"),
                direct: "missing",
                tried: vec![("fr".to_owned(), "missing")],
            }]
        );
    }

    #[test]
    fn every_unmet_requirement_is_listed_by_locale_and_then_message() {
        let messages = [message("b", "Welcome"), message("a", "Save")];
        let unmet = link(
            &messages,
            &[direct("fr"), direct("ja")],
            "en",
            selected(&messages, &[]),
        )
        .complete()
        .unwrap_err();
        let listed: Vec<&Requirement> = unmet.iter().map(|unmet| &unmet.requirement).collect();
        assert_eq!(
            listed,
            [
                &requirement("b", "fr"),
                &requirement("a", "fr"),
                &requirement("b", "ja"),
                &requirement("a", "ja"),
            ]
        );
    }

    #[test]
    fn a_link_shows_the_source_for_what_is_unmet_and_reports_it() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let link = link(
            &messages,
            &[direct("en"), direct("ja")],
            "en",
            selected(&messages, &[("a", "ja", "保存")]),
        );
        // The source definition keeps its locale, so it is formatted as
        // English inside the Japanese module.
        assert_eq!(
            link.linked.definitions[1],
            [defined("保存", "ja"), defined("Welcome", "en")]
        );
        assert_eq!(link.unmet.len(), 1);
        assert_eq!(link.unmet[0].requirement, requirement("b", "ja"));
        // What is unmet is no fallback.
        assert!(link.stand_ins.is_empty());
    }

    #[test]
    fn the_forms_a_message_is_used_in_are_not_part_of_its_requirements() {
        let requested = [direct("en"), direct("ja"), direct("fr")];
        let linked = |outputs| {
            let mut used = message("a", "Save");
            used.outputs = outputs;
            let messages = [used];
            link(
                &messages,
                &requested,
                "en",
                selected(&messages, &[("a", "ja", "保存")]),
            )
        };
        let text_only = linked(Outputs {
            text: true,
            parts: false,
        });
        // A message also assembled into DOM nodes, or only assembled, or
        // read by no use, links the same definitions and misses the same
        // requirements.
        for outputs in [
            Outputs {
                text: true,
                parts: true,
            },
            Outputs {
                text: false,
                parts: true,
            },
            Outputs::default(),
        ] {
            assert_eq!(linked(outputs), text_only, "{outputs:?}");
        }
        assert_eq!(text_only.unmet.len(), 1);
    }
}
