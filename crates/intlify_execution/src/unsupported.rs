// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Why a message is outside the profile.

use std::fmt;

use crate::model::Kind;

/// Why a message is outside the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsupported {
    /// A placeholder, declaration, or selector uses a function other than
    /// `:number` and `:integer`.
    Function(String),
    /// A numeric function takes an option it does not have here.
    Option {
        /// The function, without the colon.
        function: String,
        /// The option.
        option: String,
    },
    /// `select` takes a variable.
    SelectVariable,
    /// An option's value is not one the option admits.
    OptionValue {
        /// The option.
        option: String,
        /// Its value.
        value: String,
    },
    /// Two options contradict each other: the first is greater than the
    /// second.
    OptionOrder {
        /// The option that should not be the greater.
        minimum: String,
        /// The option that should not be the lesser.
        maximum: String,
    },
    /// A rounding increment other than 1 is set with what it cannot round
    /// with: significant digits, a rounding priority, or two numbers of
    /// fraction digits.
    IncrementWith(String),
    /// `:offset` does not take exactly one of `add` and `subtract`.
    Offset,
    /// `:currency` sets a currency on a parameter the source takes as an
    /// amount, which carries its own.
    CurrencyOverride(String),
    /// `:currency` formats a number, a parameter or a literal, without a
    /// currency.
    NoCurrency(String),
    /// A selector is formatted with `:currency`, which does not select.
    CurrencySelector(String),
    /// A function other than `:currency` formats a parameter the source
    /// takes as an amount.
    AmountParameter(String),
    /// A date and time function formats a parameter the source does not
    /// take as a Date-time.
    NotDateTime(String),
    /// A function other than the date and time functions formats, or an
    /// option reads, a parameter the source takes as a Date-time.
    DateTimeParameter(String),
    /// A date and time option that shapes the result takes a variable.
    ShapeVariable {
        /// The function, without the colon.
        function: String,
        /// The option.
        option: String,
    },
    /// `timeZone=input` annotates a literal without an offset, which has no
    /// time zone of its own.
    InputTimeZone(String),
    /// A selector is formatted with a date and time function, which does
    /// not select.
    DateSelector(String),
    /// A translation applies a function to a parameter that the source
    /// does not apply to it.
    FunctionOf {
        /// The parameter.
        name: String,
        /// The function, without the colon.
        function: String,
    },
    /// A translation formats a parameter without the function the source
    /// formats it with.
    Unannotated {
        /// The parameter.
        name: String,
        /// The source's function, without the colon.
        function: String,
    },
    /// A translation writes an option that fixes what a value means
    /// differently from the source.
    MeaningOption {
        /// The parameter.
        name: String,
        /// The option, such as `add or subtract`.
        option: String,
    },
    /// `:string` annotates a value that resolved through a numeric function,
    /// or a numeric function one that resolved through `:string`.
    Reannotated(String),
    /// A selector takes its `select` from the value its function annotates.
    InheritedSelect(String),
    /// A translation and its source disagree on whether a parameter is an
    /// ordinal number, which `select=ordinal` says.
    Ordinal(String),
    /// A numeric function applies to a parameter the source message uses as
    /// text.
    TextParameter(String),
    /// `:string` applies to a parameter the source message formats as a
    /// number.
    NumberParameter(String),
    /// The source message takes a parameter as values of different kinds,
    /// in the order of [`Kind`]'s nouns: text, a number, an amount, and a
    /// date or a time.
    Kinds {
        /// The parameter.
        name: String,
        /// The kinds it takes.
        kinds: Vec<Kind>,
    },
    /// A selector has no numeric annotation.
    Selector(String),
    /// A variant key is neither an integer nor a plural category.
    Key(String),
    /// A numeric function applies to a literal that is not a number.
    BadOperand(String),
    /// A date and time function applies to a literal that is not a date or
    /// a date and time as MF2 writes one, or names one that does not exist.
    DateLiteral(String),
    /// A placeholder has no operand.
    NoOperand,
    /// Markup, named here, has a `u:dir` option, which MF2 makes a bad
    /// option of markup whatever its value.
    MarkupDirection(String),
    /// A variant of a translation, whose markup is written here, has markup
    /// that no variant of the source has: other names, forms, or options,
    /// or another number of them.
    MarkupMismatch(String),
    /// The open and close markup of a variant do not nest, which a message
    /// assembled into DOM nodes needs.
    MarkupUnnested,
    /// A placeholder names a variable that is neither declared nor one of the
    /// message's parameters.
    UnknownVariable(String),
}

impl fmt::Display for Unsupported {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Function(name) => write!(f, "the function :{name} is not supported yet"),
            Self::Option { function, option } => {
                write!(f, "the option {option} of :{function} is not supported yet")
            }
            Self::SelectVariable => f.write_str(
                "the option select takes a variable, but its variants are written for one way of selecting, so it takes only a literal",
            ),
            Self::OptionValue { option, value } => {
                write!(f, "the option {option}={value} is not supported")
            }
            Self::OptionOrder { minimum, maximum } => {
                write!(f, "the option {minimum} is greater than {maximum}")
            }
            Self::Offset => f.write_str(
                "the function :offset takes exactly one of the options add and subtract",
            ),
            Self::CurrencyOverride(name) => write!(
                f,
                "${name} is an amount, which carries its own currency, so :currency cannot set one"
            ),
            Self::NoCurrency(operand) => write!(
                f,
                "{operand} is a number, which :currency formats only with the option currency"
            ),
            Self::FunctionOf { name, function } => write!(
                f,
                "the translation formats ${name} with :{function}, which the source does not apply to it"
            ),
            Self::Unannotated { name, function } => write!(
                f,
                "the translation formats ${name} without :{function}, which the source formats it with"
            ),
            Self::MeaningOption { name, option } => write!(
                f,
                "the translation writes the {option} of ${name} differently from the source, which fixes what its value means"
            ),
            Self::NotDateTime(name) => write!(
                f,
                "the source message does not format ${name} as a date or a time, so a date and time function cannot format it"
            ),
            Self::DateTimeParameter(name) => write!(
                f,
                "the source message formats ${name} as a date or a time, so only :date, :time, and :datetime can read it"
            ),
            Self::ShapeVariable { function, option } => write!(
                f,
                "the option {option} of :{function} shapes the result, so it takes only a literal"
            ),
            Self::InputTimeZone(literal) => write!(
                f,
                "the literal |{literal}| has no time zone of its own, so timeZone=input cannot take it"
            ),
            Self::DateSelector(name) => write!(
                f,
                "the selector ${name} is formatted as a date or a time, which does not select"
            ),
            Self::AmountParameter(name) => write!(
                f,
                "the source message formats ${name} as an amount, so only :currency can format it"
            ),
            Self::CurrencySelector(name) => write!(
                f,
                "the selector ${name} is formatted with :currency, which does not select"
            ),
            Self::IncrementWith(conflict) => write!(
                f,
                "the option roundingIncrement rounds to one number of fraction digits, so it cannot be used with {conflict}"
            ),
            Self::Reannotated(name) => write!(
                f,
                "${name} already resolved through another kind of function; :string, :currency, and the other numeric functions do not annotate each other's values"
            ),
            Self::Ordinal(name) => write!(
                f,
                "the translation and the source disagree on whether ${name} is an ordinal number (select=ordinal)"
            ),
            Self::InheritedSelect(name) => write!(
                f,
                "the selector ${name} takes select from the value its function annotates, which MF2 does not select on"
            ),
            Self::TextParameter(name) => write!(
                f,
                "the source message uses ${name} as text, so a numeric function cannot format it"
            ),
            Self::NumberParameter(name) => write!(
                f,
                "the source message formats ${name} as a number, so :string cannot format it"
            ),
            Self::Kinds { name, kinds } => {
                let ways: Vec<String> = kinds
                    .iter()
                    .map(|kind| format!("as {}", kind.noun()))
                    .collect();
                match ways.as_slice() {
                    [first, second] => write!(
                        f,
                        "the source message takes ${name} both {first} and {second}"
                    ),
                    [rest @ .., last] if !rest.is_empty() => write!(
                        f,
                        "the source message takes ${name} {}, and {last}",
                        rest.join(", ")
                    ),
                    _ => write!(
                        f,
                        "the source message takes ${name} as values of different kinds"
                    ),
                }
            }
            Self::Selector(name) => {
                write!(f, "the selector ${name} has no annotation to select by")
            }
            Self::Key(key) => {
                write!(f, "the key {key} is neither an integer nor a plural category")
            }
            Self::BadOperand(literal) => {
                write!(f, "the literal |{literal}| is not a number a numeric function takes")
            }
            Self::DateLiteral(literal) => write!(
                f,
                "the literal |{literal}| is not a date or a date and time that exists as MF2 writes one, such as 2026-12-14 or 2026-12-14T09:30:00"
            ),
            Self::NoOperand => f.write_str("placeholders without an operand are not supported yet"),
            Self::MarkupDirection(name) => write!(
                f,
                "the markup {{#{name}}} has a u:dir option, which MF2 makes a bad option of markup"
            ),
            Self::MarkupMismatch(markup) if markup.is_empty() => write!(
                f,
                "a variant has no markup, while every variant of the source message has some"
            ),
            Self::MarkupMismatch(markup) => write!(
                f,
                "a variant has the markup {markup}, which no variant of the source message has in the same names, forms, options, and number"
            ),
            Self::MarkupUnnested => write!(
                f,
                "the open and close markup of a variant do not nest, which a message assembled into DOM nodes needs"
            ),
            Self::UnknownVariable(name) => write!(
                f,
                "the placeholder {{${name}}} is not one of the message's parameters"
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_reason_names_what_is_unsupported() {
        for (reason, text) in [
            (
                Unsupported::Function("datetime".to_owned()),
                "the function :datetime is not supported yet",
            ),
            (
                Unsupported::Option {
                    function: "integer".to_owned(),
                    option: "minimumFractionDigits".to_owned(),
                },
                "the option minimumFractionDigits of :integer is not supported yet",
            ),
            (
                Unsupported::SelectVariable,
                "the option select takes a variable, but its variants are written for one way of selecting, so it takes only a literal",
            ),
            (
                Unsupported::OptionValue {
                    option: "select".to_owned(),
                    value: "cardinal".to_owned(),
                },
                "the option select=cardinal is not supported",
            ),
            (
                Unsupported::OptionOrder {
                    minimum: "minimumFractionDigits".to_owned(),
                    maximum: "maximumFractionDigits".to_owned(),
                },
                "the option minimumFractionDigits is greater than maximumFractionDigits",
            ),
            (
                Unsupported::Reannotated("count".to_owned()),
                "$count already resolved through another kind of function; :string, :currency, and the other numeric functions do not annotate each other's values",
            ),
            (
                Unsupported::Offset,
                "the function :offset takes exactly one of the options add and subtract",
            ),
            (
                Unsupported::CurrencyOverride("price".to_owned()),
                "$price is an amount, which carries its own currency, so :currency cannot set one",
            ),
            (
                Unsupported::NoCurrency("|42|".to_owned()),
                "|42| is a number, which :currency formats only with the option currency",
            ),
            (
                Unsupported::CurrencySelector("price".to_owned()),
                "the selector $price is formatted with :currency, which does not select",
            ),
            (
                Unsupported::FunctionOf {
                    name: "share".to_owned(),
                    function: "number".to_owned(),
                },
                "the translation formats $share with :number, which the source does not apply to it",
            ),
            (
                Unsupported::Unannotated {
                    name: "share".to_owned(),
                    function: "percent".to_owned(),
                },
                "the translation formats $share without :percent, which the source formats it with",
            ),
            (
                Unsupported::MeaningOption {
                    name: "n".to_owned(),
                    option: "currency".to_owned(),
                },
                "the translation writes the currency of $n differently from the source, which fixes what its value means",
            ),
            (
                Unsupported::AmountParameter("price".to_owned()),
                "the source message formats $price as an amount, so only :currency can format it",
            ),
            (
                Unsupported::IncrementWith("maximumSignificantDigits".to_owned()),
                "the option roundingIncrement rounds to one number of fraction digits, so it cannot be used with maximumSignificantDigits",
            ),
            (
                Unsupported::Ordinal("rank".to_owned()),
                "the translation and the source disagree on whether $rank is an ordinal number (select=ordinal)",
            ),
            (
                Unsupported::InheritedSelect("bad".to_owned()),
                "the selector $bad takes select from the value its function annotates, which MF2 does not select on",
            ),
            (
                Unsupported::TextParameter("year".to_owned()),
                "the source message uses $year as text, so a numeric function cannot format it",
            ),
            (
                Unsupported::NumberParameter("count".to_owned()),
                "the source message formats $count as a number, so :string cannot format it",
            ),
            (
                Unsupported::Kinds {
                    name: "x".to_owned(),
                    kinds: vec![Kind::Text, Kind::Number],
                },
                "the source message takes $x both as text and as a number",
            ),
            (
                Unsupported::Kinds {
                    name: "at".to_owned(),
                    kinds: vec![Kind::Text, Kind::Amount, Kind::DateTime],
                },
                "the source message takes $at as text, as an amount, and as a date or a time",
            ),
            (
                Unsupported::Selector("count".to_owned()),
                "the selector $count has no annotation to select by",
            ),
            (
                Unsupported::Key("1.5".to_owned()),
                "the key 1.5 is neither an integer nor a plural category",
            ),
            (
                Unsupported::BadOperand("horse".to_owned()),
                "the literal |horse| is not a number a numeric function takes",
            ),
            (
                Unsupported::DateLiteral("tomorrow".to_owned()),
                "the literal |tomorrow| is not a date or a date and time that exists as MF2 writes one, such as 2026-12-14 or 2026-12-14T09:30:00",
            ),
            (
                Unsupported::NoOperand,
                "placeholders without an operand are not supported yet",
            ),
            (
                Unsupported::MarkupDirection("b".to_owned()),
                "the markup {#b} has a u:dir option, which MF2 makes a bad option of markup",
            ),
            (
                Unsupported::MarkupMismatch("{#b} {/b}".to_owned()),
                "a variant has the markup {#b} {/b}, which no variant of the source message has in the same names, forms, options, and number",
            ),
            (
                Unsupported::MarkupMismatch(String::new()),
                "a variant has no markup, while every variant of the source message has some",
            ),
            (
                Unsupported::MarkupUnnested,
                "the open and close markup of a variant do not nest, which a message assembled into DOM nodes needs",
            ),
            (
                Unsupported::UnknownVariable("from".to_owned()),
                "the placeholder {$from} is not one of the message's parameters",
            ),
        ] {
            assert_eq!(reason.to_string(), text);
        }
    }
}
