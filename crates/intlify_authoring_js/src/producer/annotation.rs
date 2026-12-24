// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the text of an `@intlify` annotation says, wherever the host keeps
//! its comments.
//!
//! The text starts with the marker as a word, followed by one JSON object. It
//! has to decode as one object naming no member twice, name only
//! `sourceLocale`, `surfaceClass`, `description` and `noIntent`, and give
//! each a string that is not blank. What a value means, such as whether a
//! locale canonicalizes or a class is in the vocabulary, is decided by
//! `intlify_authoring`, as it is for a value from anywhere else.

use std::collections::BTreeMap;

use intlify_authoring::Detail;
use intlify_shared_json::json::{decode_unique_json, JsonDecodeErrorKind};
use serde_json::Value;

use crate::detail;
use crate::syntax::is_blank;

/// The word an annotation starts with.
const MARKER: &str = "@intlify";

/// The values one valid annotation supplies, each still as written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Values {
    pub(crate) source_locale: Option<String>,
    pub(crate) surface_class: Option<String>,
    pub(crate) description: Option<String>,
    /// Why the strings of the statement's own are no text to translate.
    pub(crate) no_intent: Option<String>,
}

impl Values {
    /// Whether the annotation says nothing about a message: it only keeps
    /// the strings of its statement as written.
    pub(crate) const fn only_keeps(&self) -> bool {
        self.no_intent.is_some()
            && self.source_locale.is_none()
            && self.surface_class.is_none()
            && self.description.is_none()
    }
}

/// What an annotation says about one declaration.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Annotation {
    /// No annotation belongs to it.
    #[default]
    Absent,
    /// The one annotation that belongs to it is valid.
    Valid(Values),
    /// An annotation belongs to it but was reported, so it is not
    /// established.
    Rejected,
}

/// Return what follows the marker, when `text` starts with it as a word.
pub(crate) fn marked(text: &str) -> Option<&str> {
    let rest = text.strip_prefix(MARKER)?;
    match rest.chars().next() {
        Some(next) if !next.is_whitespace() && next != '{' => None,
        _ => Some(rest),
    }
}

/// Decode and check what follows the marker.
///
/// Members are checked by name, so which problem is reported first does not
/// depend on how the JSON decoder orders an object.
pub(crate) fn values(json: &str) -> Result<Values, Detail> {
    let decoded = decode_unique_json(json).map_err(|failure| match failure.kind() {
        JsonDecodeErrorKind::DuplicateObjectMember => detail::metadata_member_duplicate(),
        JsonDecodeErrorKind::Syntax => detail::metadata_json_malformed(),
    })?;
    let Value::Object(members) = decoded else {
        return Err(detail::metadata_not_object());
    };
    let members: BTreeMap<&str, &Value> = members
        .iter()
        .map(|(name, value)| (name.as_str(), value))
        .collect();
    let mut found = Values::default();
    for (name, value) in members {
        let slot = match name {
            "sourceLocale" => &mut found.source_locale,
            "surfaceClass" => &mut found.surface_class,
            "description" => &mut found.description,
            "noIntent" => &mut found.no_intent,
            _ => return Err(detail::metadata_member_unknown()),
        };
        let Value::String(value) = value else {
            return Err(detail::metadata_value_not_string());
        };
        if is_blank(value) {
            return Err(detail::metadata_value_empty());
        }
        *slot = Some(value.clone());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_marker_counts_only_as_a_word_at_the_start() {
        assert_eq!(marked("@intlify {}"), Some(" {}"));
        assert_eq!(marked("@intlify{}"), Some("{}"));
        assert_eq!(marked("@intlify\n{}"), Some("\n{}"));
        assert_eq!(marked("@intlify"), Some(""));
        assert_eq!(marked("@intlifyish {}"), None);
        assert_eq!(marked("@intlify: {}"), None);
        assert_eq!(marked(" @intlify {}"), None);
        assert_eq!(marked("see @intlify"), None);
    }

    #[test]
    fn an_annotation_is_one_object_of_strings_that_are_not_blank_under_four_names() {
        assert_eq!(
            values(r#" { "sourceLocale": "en", "surfaceClass": "nav", "description": "Pay" } "#),
            Ok(Values {
                source_locale: Some("en".to_owned()),
                surface_class: Some("nav".to_owned()),
                description: Some("Pay".to_owned()),
                no_intent: None,
            })
        );
        assert_eq!(
            values(r#"{ "noIntent": "Locale tags" }"#),
            Ok(Values {
                no_intent: Some("Locale tags".to_owned()),
                ..Values::default()
            })
        );
        assert_eq!(values("{}"), Ok(Values::default()));
        for (json, expected) in [
            ("", detail::metadata_json_malformed()),
            (r#"{ "description": }"#, detail::metadata_json_malformed()),
            (
                r#"{ "description": "Pay" } more"#,
                detail::metadata_json_malformed(),
            ),
            (
                "{ \"description\": \"\x5cuD800\" }",
                detail::metadata_json_malformed(),
            ),
            (r#"["Pay"]"#, detail::metadata_not_object()),
            (r#""Pay""#, detail::metadata_not_object()),
            (
                r#"{ "description": "a", "description": "b" }"#,
                detail::metadata_member_duplicate(),
            ),
            (
                r#"{ "descripton": "Pay" }"#, // spellchecker:disable-line
                detail::metadata_member_unknown(),
            ),
            (
                r#"{ "description": 1 }"#,
                detail::metadata_value_not_string(),
            ),
            (
                r#"{ "description": null }"#,
                detail::metadata_value_not_string(),
            ),
            (
                r#"{ "description": ["Pay"] }"#,
                detail::metadata_value_not_string(),
            ),
            (r#"{ "surfaceClass": "" }"#, detail::metadata_value_empty()),
        ] {
            assert_eq!(values(json), Err(expected), "{json}");
        }
        // Problems are taken by member name, whatever order they are written
        // in, so the same annotation always reports the same one.
        for json in [
            r#"{ "zzz": "x", "description": "" }"#,
            r#"{ "description": "", "zzz": "x" }"#,
        ] {
            assert_eq!(values(json), Err(detail::metadata_value_empty()), "{json}");
        }
    }

    #[test]
    fn a_value_of_whitespace_alone_says_no_more_than_an_empty_one() {
        for name in ["sourceLocale", "surfaceClass", "description", "noIntent"] {
            for blank in [" ", r"\t\n", "\u{3000}", "\u{feff}"] {
                assert_eq!(
                    values(&format!(r#"{{ "{name}": "{blank}" }}"#)),
                    Err(detail::metadata_value_empty()),
                    "{name}: {blank:?}"
                );
            }
        }
    }

    #[test]
    fn a_value_is_taken_with_the_whitespace_around_it() {
        assert_eq!(
            values(r#"{ "noIntent": " Locale tags " }"#),
            Ok(Values {
                no_intent: Some(" Locale tags ".to_owned()),
                ..Values::default()
            })
        );
    }
}
