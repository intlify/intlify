// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Requirement planning and linking for the experimental Web build.
//!
//! A build needs one definition for each message and each requested locale:
//! the requirement is the message's Intent ID, its revision, and the locale.
//! A requirement in the message's source locale is linked to the definition
//! the compiler derived from source. Any other requirement is linked only to
//! a definition selected for exactly that Intent ID, revision and locale;
//! there is no fallback to another locale or revision, and a requirement
//! without one fails the link, listed with every other.
//!
//! Each linked definition keeps the locale it is written in, which locale
//! services format and select it with: the source locale for a source
//! definition, even where a development link shows it for another locale.
//!
//! A message also keeps the forms its uses ask for, text or parts. They are
//! not part of a requirement: one selected definition serves a message
//! formatted to text at one use and assembled into DOM nodes at another,
//! and generation reads them to emit only the forms in use.

use std::fmt;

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

/// A selected definition and the parameter names it requires.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    /// The definition.
    pub message: MessageProjection,
    /// Its canonical parameter names.
    pub parameters: Vec<String>,
}

/// Where selected translations are read from.
pub trait Selections {
    /// The definition selected for exactly this requirement, if any.
    fn selected(&self, requirement: &Requirement) -> Option<Selection>;
}

/// No translation is selected.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoSelections;

impl Selections for NoSelections {
    fn selected(&self, _requirement: &Requirement) -> Option<Selection> {
        None
    }
}

/// One linked definition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    /// The definition.
    pub message: MessageProjection,
    /// The locale it is written in.
    pub locale: String,
}

/// Every requirement linked: one definition per locale and message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Linked {
    /// The requested locales, in the order given.
    pub locales: Vec<String>,
    /// For each locale, each message's definition, in message order.
    pub definitions: Vec<Vec<Definition>>,
}

/// Why a link failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LinkFailure {
    /// These requirements have no definition, or one whose parameter names
    /// are not the source's.
    Missing(Vec<Requirement>),
}

impl fmt::Display for LinkFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing(requirements) => {
                write!(
                    f,
                    "{} message(s) have no selected definition:",
                    requirements.len()
                )?;
                for requirement in requirements {
                    write!(
                        f,
                        "\n  {} ({}) in {}",
                        requirement.intent_id, requirement.revision, requirement.locale
                    )?;
                }
                Ok(())
            }
        }
    }
}

/// Link every message for every requested locale.
pub fn link(
    messages: &[Message],
    requested: &[String],
    source_locale: &str,
    selections: &dyn Selections,
) -> Result<Linked, LinkFailure> {
    let mut missing = Vec::new();
    let mut definitions = Vec::with_capacity(requested.len());
    for locale in requested {
        let mut linked = Vec::with_capacity(messages.len());
        for message in messages {
            if locale == source_locale {
                linked.push(source_definition(message, source_locale));
                continue;
            }
            let requirement = Requirement {
                intent_id: message.intent_id.clone(),
                revision: message.revision.clone(),
                locale: locale.clone(),
            };
            match selections.selected(&requirement) {
                Some(selection) if selection.parameters == message.parameters => {
                    linked.push(Definition {
                        message: selection.message,
                        locale: locale.clone(),
                    });
                }
                _ => missing.push(requirement),
            }
        }
        definitions.push(linked);
    }
    if missing.is_empty() {
        Ok(Linked {
            locales: requested.to_vec(),
            definitions,
        })
    } else {
        missing.sort();
        Err(LinkFailure::Missing(missing))
    }
}

/// Link for a development preview: a requirement without a definition is
/// linked to the message's source definition instead, and reported.
///
/// This is never a production link. The reported requirements are what a
/// developer sees as untranslated or stale while the preview shows the
/// source text in their place.
pub fn link_for_development(
    messages: &[Message],
    requested: &[String],
    source_locale: &str,
    selections: &dyn Selections,
) -> (Linked, Vec<Requirement>) {
    let mut missing = Vec::new();
    let mut definitions = Vec::with_capacity(requested.len());
    for locale in requested {
        let mut linked = Vec::with_capacity(messages.len());
        for message in messages {
            if locale == source_locale {
                linked.push(source_definition(message, source_locale));
                continue;
            }
            let requirement = Requirement {
                intent_id: message.intent_id.clone(),
                revision: message.revision.clone(),
                locale: locale.clone(),
            };
            match selections.selected(&requirement) {
                Some(selection) if selection.parameters == message.parameters => {
                    linked.push(Definition {
                        message: selection.message,
                        locale: locale.clone(),
                    });
                }
                _ => {
                    linked.push(source_definition(message, source_locale));
                    missing.push(requirement);
                }
            }
        }
        definitions.push(linked);
    }
    missing.sort();
    (
        Linked {
            locales: requested.to_vec(),
            definitions,
        },
        missing,
    )
}

/// The definition `message`'s source declares, in the source locale.
fn source_definition(message: &Message, source_locale: &str) -> Definition {
    Definition {
        message: message.source.clone(),
        locale: source_locale.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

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

    struct Table(BTreeMap<(String, String, String), MessageProjection>);

    impl Selections for Table {
        fn selected(&self, requirement: &Requirement) -> Option<Selection> {
            self.0
                .get(&(
                    requirement.intent_id.clone(),
                    requirement.revision.clone(),
                    requirement.locale.clone(),
                ))
                .map(|message| Selection {
                    message: message.clone(),
                    parameters: if requirement.intent_id == "p" {
                        vec!["name".to_owned()]
                    } else {
                        vec![]
                    },
                })
        }
    }

    fn locales(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn the_source_locale_links_the_source_definitions() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let linked = link(&messages, &locales(&["en"]), "en", &NoSelections).unwrap();
        assert_eq!(linked.locales, ["en"]);
        assert_eq!(
            linked.definitions,
            [vec![defined("Save", "en"), defined("Welcome", "en")]]
        );
    }

    #[test]
    fn another_locale_links_only_exact_selections() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let table = Table(BTreeMap::from([
            (
                ("a".to_owned(), "rev-a".to_owned(), "ja".to_owned()),
                text("保存"),
            ),
            // Another revision does not stand in.
            (
                ("b".to_owned(), "rev-old".to_owned(), "ja".to_owned()),
                text("ようこそ"),
            ),
        ]));
        assert_eq!(
            link(&messages, &locales(&["en", "ja"]), "en", &table),
            Err(LinkFailure::Missing(vec![Requirement {
                intent_id: "b".to_owned(),
                revision: "rev-b".to_owned(),
                locale: "ja".to_owned(),
            }]))
        );
        let table = Table(BTreeMap::from([
            (
                ("a".to_owned(), "rev-a".to_owned(), "ja".to_owned()),
                text("保存"),
            ),
            (
                ("b".to_owned(), "rev-b".to_owned(), "ja".to_owned()),
                text("ようこそ"),
            ),
        ]));
        let linked = link(&messages, &locales(&["en", "ja"]), "en", &table).unwrap();
        assert_eq!(
            linked.definitions[1],
            [defined("保存", "ja"), defined("ようこそ", "ja")]
        );
    }

    #[test]
    fn every_missing_requirement_is_listed() {
        let messages = [message("b", "Welcome"), message("a", "Save")];
        let failure = link(&messages, &locales(&["fr", "ja"]), "en", &NoSelections).unwrap_err();
        let LinkFailure::Missing(missing) = &failure;
        assert_eq!(missing.len(), 4);
        assert_eq!(missing[0].intent_id, "a");
        assert!(failure
            .to_string()
            .starts_with("4 message(s) have no selected definition:"));
    }

    #[test]
    fn a_selection_with_other_parameters_is_no_selection() {
        let messages = [message("a", "Save")];
        let mut with_parameter = messages[0].clone();
        with_parameter.intent_id = "p".to_owned();
        with_parameter.revision = "rev-p".to_owned();
        let table = Table(BTreeMap::from([(
            ("p".to_owned(), "rev-p".to_owned(), "ja".to_owned()),
            text("保存"),
        )]));
        // The source of p takes no parameter, the selection one.
        assert!(matches!(
            link(&[with_parameter], &locales(&["ja"]), "en", &table),
            Err(LinkFailure::Missing(missing)) if missing.len() == 1
        ));
    }

    #[test]
    fn the_forms_a_message_is_used_in_are_not_part_of_its_requirements() {
        let table = Table(BTreeMap::from([(
            ("a".to_owned(), "rev-a".to_owned(), "ja".to_owned()),
            text("保存"),
        )]));
        let requested = locales(&["en", "ja", "fr"]);
        let linked = |outputs| {
            let mut used = message("a", "Save");
            used.outputs = outputs;
            (
                link_for_development(&[used.clone()], &requested, "en", &table),
                link(&[used], &requested, "en", &table),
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
        assert_eq!(text_only.0 .1.len(), 1);
    }

    #[test]
    fn a_development_link_shows_the_source_for_what_is_missing_and_reports_it() {
        let messages = [message("a", "Save"), message("b", "Welcome")];
        let table = Table(BTreeMap::from([(
            ("a".to_owned(), "rev-a".to_owned(), "ja".to_owned()),
            text("保存"),
        )]));
        let (linked, missing) =
            link_for_development(&messages, &locales(&["en", "ja"]), "en", &table);
        // The source definition keeps its locale, so it is formatted as
        // English inside the Japanese module.
        assert_eq!(
            linked.definitions[1],
            [defined("保存", "ja"), defined("Welcome", "en")]
        );
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].intent_id, "b");
    }
}
