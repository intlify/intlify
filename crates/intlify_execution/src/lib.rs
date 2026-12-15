// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The execution profile of MF2's default functions.
//!
//! The profile extends plain text and string placeholders with numbers and
//! selection: `.input` and `.local` declarations, `.match` with one or more
//! selectors, `:string`, and the functions `:number` and `:integer` with a
//! closed set of literal options. Anything else in a message, such as
//! markup, or a placeholder whose operand is a literal, is unsupported and
//! named.
//!
//! The source message fixes the kind of each parameter by the function it
//! applies, directly or through `.local` declarations that only rename it: a
//! number for `:number` or `:integer`, text for `:string`, and text or a
//! number, formatted by its type, when it applies none. A translation keeps
//! those kinds. It may format a number parameter with other options, select
//! on it, or leave it out of a variant, and annotate a parameter the source
//! leaves unannotated, but it may not apply a numeric function to a text
//! parameter or `:string` to a number parameter.
//!
//! [`source_kinds`] reads the kinds from a source message, and [`prepare`]
//! checks a source or translated message against the profile under those
//! kinds and gives the form a target generates code from: each declaration
//! with what it reads and the function it applies, each placeholder with
//! what it reads, the variable it names, and its formatting, and each
//! variant with its keys. Nothing here formats or selects; a target does
//! that with the locale services of the definition's locale.

mod dates;
mod model;
mod options;
mod prepare;
#[cfg(test)]
mod test_support;
mod time_zones;
mod unsupported;

pub use model::{
    Body, Category, CurrencyDisplay, CurrencySign, DateFields, DateFunction, DateLength,
    DateTimeFormat, DateTimeKind, DateTimeOptions, DateTimeValue, Declaration, Format, Formatting,
    FractionDigits, Function, Grouping, Isolation, Key, Kind, Literal, Markup, MarkupForm,
    MarkupOption, MarkupValue, NumberFormat, NumberOptions, Offset, Operand, OptionName, Part,
    Placeholder, Prepared, RoundingMode, RoundingPriority, RuntimeOptions, Select, Selector,
    SignDisplay, TimePrecision, TimeZoneStyle, TrailingZeroDisplay, VariableOption, Variant,
    ROUNDING_INCREMENTS,
};
pub use prepare::{compare_translation, prepare, source_kinds};
pub use unsupported::Unsupported;
