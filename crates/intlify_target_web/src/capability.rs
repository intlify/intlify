// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Whether a message fits the first execution profile, and its segments.

use std::fmt;

use intlify_authoring::{MessageBody, MessageProjection, PatternPart, Value};

/// One piece of a supported message: literal text, or the value of one of
/// its parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    /// Literal text, already decoded.
    Text(String),
    /// The value of the parameter at this index of the message's canonical
    /// parameter names.
    Slot(usize),
}

/// Why a message is outside the first execution profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupported {
    /// The message declares `.input` or `.local` values.
    Declarations,
    /// The message selects among variants.
    Matcher,
    /// A placeholder calls a function, such as `:number`.
    Function(String),
    /// A placeholder carries attributes.
    Attributes,
    /// A placeholder's operand is a literal.
    LiteralOperand,
    /// A placeholder has no operand.
    NoOperand,
    /// The message holds markup.
    Markup(String),
    /// A placeholder names a variable the message's parameters do not hold.
    UnknownVariable(String),
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Declarations => f.write_str("declarations are not supported yet"),
            Self::Matcher => f.write_str("selection with .match is not supported yet"),
            Self::Function(name) => write!(f, "the function :{name} is not supported yet"),
            Self::Attributes => f.write_str("attributes are not supported yet"),
            Self::LiteralOperand => f.write_str("literal placeholders are not supported yet"),
            Self::NoOperand => f.write_str("placeholders without an operand are not supported yet"),
            Self::Markup(name) => write!(f, "the markup {{#{name}}} is not supported yet"),
            Self::UnknownVariable(name) => {
                write!(
                    f,
                    "the placeholder {{${name}}} is not one of the message's parameters"
                )
            }
        }
    }
}

/// Check that `message` is one pattern of text and plain variable
/// placeholders, and give its segments. `parameters` are the message's
/// canonical parameter names, which slots index.
pub fn check_message(
    message: &MessageProjection,
    parameters: &[String],
) -> Result<Vec<Segment>, Unsupported> {
    if !message.declarations.is_empty() {
        return Err(Unsupported::Declarations);
    }
    let MessageBody::Pattern(pattern) = &message.body else {
        return Err(Unsupported::Matcher);
    };
    let mut segments = Vec::with_capacity(pattern.parts.len());
    for part in &pattern.parts {
        match part {
            PatternPart::Text(text) => match segments.last_mut() {
                Some(Segment::Text(previous)) => previous.push_str(&text.value),
                _ => segments.push(Segment::Text(text.value.clone())),
            },
            PatternPart::Expression(expression) => {
                if let Some(function) = &expression.function {
                    return Err(Unsupported::Function(function.name.clone()));
                }
                if !expression.attributes.is_empty() {
                    return Err(Unsupported::Attributes);
                }
                match &expression.operand {
                    Some(Value::Variable(variable)) => {
                        let slot = parameters
                            .iter()
                            .position(|name| *name == variable.name)
                            .ok_or_else(|| Unsupported::UnknownVariable(variable.name.clone()))?;
                        segments.push(Segment::Slot(slot));
                    }
                    Some(Value::Literal(_)) => return Err(Unsupported::LiteralOperand),
                    None => return Err(Unsupported::NoOperand),
                }
            }
            PatternPart::Markup(markup) => return Err(Unsupported::Markup(markup.name.clone())),
        }
    }
    Ok(segments)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn message(value: serde_json::Value) -> MessageProjection {
        serde_json::from_value(value).unwrap()
    }

    fn pattern(parts: &serde_json::Value) -> MessageProjection {
        message(json!({ "declarations": [], "body": { "kind": "pattern", "parts": parts } }))
    }

    fn variable(name: &str) -> serde_json::Value {
        json!({ "kind": "expression", "operand": { "kind": "variable", "name": name }, "attributes": [] })
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    #[test]
    fn text_and_plain_placeholders_are_segments() {
        let greeting = pattern(&json!([
            { "kind": "text", "value": "Hello " },
            variable("name"),
            { "kind": "text", "value": ", " },
            variable("name"),
            { "kind": "text", "value": "!" }
        ]));
        assert_eq!(
            check_message(&greeting, &names(&["name"])),
            Ok(vec![
                Segment::Text("Hello ".to_owned()),
                Segment::Slot(0),
                Segment::Text(", ".to_owned()),
                Segment::Slot(0),
                Segment::Text("!".to_owned()),
            ])
        );
        assert_eq!(check_message(&pattern(&json!([])), &[]), Ok(vec![]));
    }

    #[test]
    fn a_slot_is_the_parameters_canonical_position() {
        let message = pattern(&json!([variable("to"), variable("from")]));
        assert_eq!(
            check_message(&message, &names(&["from", "to"])),
            Ok(vec![Segment::Slot(1), Segment::Slot(0)])
        );
        assert_eq!(
            check_message(&message, &names(&["to"])),
            Err(Unsupported::UnknownVariable("from".to_owned()))
        );
    }

    #[test]
    fn anything_beyond_text_and_plain_placeholders_is_refused() {
        let cases = [
            (
                pattern(
                    &json!([{ "kind": "expression", "operand": { "kind": "variable", "name": "n" }, "function": { "name": "number", "options": [] }, "attributes": [] }]),
                ),
                Unsupported::Function("number".to_owned()),
            ),
            (
                pattern(
                    &json!([{ "kind": "expression", "operand": { "kind": "variable", "name": "n" }, "attributes": [{ "name": "translate", "value": "no" }] }]),
                ),
                Unsupported::Attributes,
            ),
            (
                pattern(
                    &json!([{ "kind": "expression", "operand": { "kind": "literal", "value": "x" }, "attributes": [] }]),
                ),
                Unsupported::LiteralOperand,
            ),
            (
                pattern(
                    &json!([{ "kind": "markup", "form": "open", "name": "b", "options": [], "attributes": [] }]),
                ),
                Unsupported::Markup("b".to_owned()),
            ),
        ];
        for (message, reason) in cases {
            assert_eq!(check_message(&message, &names(&["n"])), Err(reason));
        }
    }
}
