// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The number and plural execution profile.
//!
//! The profile extends plain text and string placeholders with numbers and
//! selection: `.input` and `.local` declarations, `.match` with one or more
//! selectors, and the functions `:number` and `:integer` with a closed set of
//! literal options. Anything else in a message, such as `:string`, markup, or
//! a placeholder whose operand is a literal, is unsupported and named.
//!
//! The source message fixes the kind of each parameter: a parameter is a
//! number when the source applies `:number` or `:integer` to it, directly or
//! through `.local` declarations that only rename it, and text otherwise. A
//! translation keeps those kinds. It may format a number parameter with
//! other options, select on it, or leave it out of a variant, but it may not
//! apply a numeric function to a text parameter.
//!
//! [`source_kinds`] reads the kinds from a source message, and [`prepare`]
//! checks a source or translated message against the profile under those
//! kinds and gives the form a target generates code from: each declaration
//! with what it reads and the function it applies, each placeholder with
//! what it reads, the variable it names, and its formatting, and each
//! variant with its keys. Nothing here formats or selects; a target does
//! that with the locale services of the definition's locale.

mod model;
mod options;
mod prepare;
#[cfg(test)]
mod test_support;
mod unsupported;

pub use model::{
    Body, Category, Declaration, Function, Grouping, Key, Kind, NumberFormat, NumberOptions,
    Operand, Part, Placeholder, Prepared, Select, Selector, SignDisplay, Variant,
};
pub use prepare::{prepare, source_kinds};
pub use unsupported::Unsupported;
