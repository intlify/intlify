// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Web target of the first increment: what one selected message may
//! contain, and the ahead-of-time module that formats it.
//!
//! A message is supported when its body is one pattern of literal text and
//! unannotated variable placeholders, such as `Hello {$name}!`. Everything
//! else, declarations, a matcher, functions, attributes, literal operands or
//! markup, is refused before anything is generated, never rewritten into
//! another placeholder language.
//!
//! The generated locale module holds one straight-line function per message
//! over its text slots. Each placeholder writes its value between U+2068
//! FIRST STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE, so a value never
//! reorders the text around it. The functions receive values that the
//! runtime has already checked; they do not parse, look anything up, or
//! convert a value.

pub mod aot;
pub mod capability;
pub mod lower;

pub use aot::{emit_locale_module, LocaleMessage};
pub use capability::{check_message, Segment, Unsupported};
pub use lower::{imports_values_from, lower_module, LoweringFailure, Site};
