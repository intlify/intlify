// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The markup of a message, as a use that assembles it into DOM nodes reads
//! it: the names it uses, and whether its open and close markup nest.

use std::collections::BTreeSet;

use super::model::{MarkupForm, MessageBody, MessageProjection, PatternPart};

/// Each pattern of `message`: its one pattern, or each variant's.
fn patterns(message: &MessageProjection) -> Vec<&[PatternPart]> {
    match &message.body {
        MessageBody::Pattern(pattern) => vec![&pattern.parts],
        MessageBody::Match(body) => body
            .variants
            .iter()
            .map(|variant| &*variant.parts)
            .collect(),
    }
}

/// The names of every markup of `message`, in every pattern.
#[must_use]
pub fn markup_names(message: &MessageProjection) -> BTreeSet<&str> {
    patterns(message)
        .into_iter()
        .flatten()
        .filter_map(|part| match part {
            PatternPart::Markup(markup) => Some(markup.name.as_str()),
            PatternPart::Text(_) | PatternPart::Expression(_) => None,
        })
        .collect()
}

/// Whether the open and close markup of each pattern of `message` nest, as
/// elements do: a close markup closes the innermost open markup not yet
/// closed, which has its name, and each open markup is closed in its
/// pattern. A standalone markup needs no partner, and options play no part.
#[must_use]
pub fn markup_nests(message: &MessageProjection) -> bool {
    patterns(message).into_iter().all(|parts| {
        let mut open: Vec<&str> = Vec::new();
        for part in parts {
            let PatternPart::Markup(markup) = part else {
                continue;
            };
            match markup.form {
                MarkupForm::Open => open.push(&markup.name),
                MarkupForm::Close if open.pop() != Some(markup.name.as_str()) => return false,
                MarkupForm::Close | MarkupForm::Standalone => {}
            }
        }
        open.is_empty()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projection::model::{
        CatchAllKey, CatchAllTag, MarkupPart, MarkupTag, MatchBody, MatchTag, PatternBody,
        PatternTag, TextPart, TextTag, Variant, VariantKey,
    };

    fn markup(form: MarkupForm, name: &str) -> PatternPart {
        PatternPart::Markup(MarkupPart {
            kind: MarkupTag::Value,
            form,
            name: name.to_owned(),
            options: Box::new([]),
            attributes: Box::new([]),
        })
    }

    fn open(name: &str) -> PatternPart {
        markup(MarkupForm::Open, name)
    }

    fn close(name: &str) -> PatternPart {
        markup(MarkupForm::Close, name)
    }

    fn text(value: &str) -> PatternPart {
        PatternPart::Text(TextPart {
            kind: TextTag::Value,
            value: value.to_owned(),
        })
    }

    fn pattern(parts: Vec<PatternPart>) -> MessageProjection {
        MessageProjection {
            declarations: Box::new([]),
            body: MessageBody::Pattern(PatternBody {
                kind: PatternTag::Value,
                parts: parts.into(),
            }),
        }
    }

    /// A message choosing among `variants` by a selector, each a catch-all
    /// for these tests, which read only their parts.
    fn matched(variants: Vec<Vec<PatternPart>>) -> MessageProjection {
        MessageProjection {
            declarations: Box::new([]),
            body: MessageBody::Match(MatchBody {
                kind: MatchTag::Value,
                selectors: Box::new(["count".to_owned()]),
                variants: variants
                    .into_iter()
                    .map(|parts| Variant {
                        keys: Box::new([VariantKey::CatchAll(CatchAllKey {
                            kind: CatchAllTag::Value,
                        })]),
                        parts: parts.into(),
                    })
                    .collect(),
            }),
        }
    }

    #[test]
    fn the_names_are_those_of_every_markup_in_every_pattern() {
        let message = matched(vec![
            vec![open("link"), text("docs"), close("link")],
            vec![markup(MarkupForm::Standalone, "icon"), text("help")],
        ]);
        assert_eq!(markup_names(&message), BTreeSet::from(["icon", "link"]));
        assert!(markup_names(&pattern(vec![text("plain")])).is_empty());
    }

    #[test]
    fn markup_nests_as_elements_do() {
        for parts in [
            vec![open("a"), text("x"), close("a")],
            vec![open("a"), open("b"), close("b"), close("a")],
            vec![markup(MarkupForm::Standalone, "icon")],
            vec![text("no markup")],
        ] {
            assert!(markup_nests(&pattern(parts.clone())), "{parts:?}");
        }
        for parts in [
            vec![open("a"), text("x")],
            vec![close("a"), text("x")],
            vec![open("a"), open("b"), close("a"), close("b")],
            vec![open("a"), close("b")],
        ] {
            assert!(!markup_nests(&pattern(parts.clone())), "{parts:?}");
        }
    }

    #[test]
    fn every_variant_has_to_nest_on_its_own() {
        // Each variant closes what it opens; an open markup does not carry
        // into the next variant.
        assert!(markup_nests(&matched(vec![
            vec![open("a"), close("a")],
            vec![text("none")],
        ])));
        assert!(!markup_nests(&matched(vec![
            vec![open("a")],
            vec![close("a")],
        ])));
        // A variant that nests does not stand for one that does not.
        assert!(!markup_nests(&matched(vec![
            vec![open("a"), close("a")],
            vec![open("b")],
        ])));
    }
}
