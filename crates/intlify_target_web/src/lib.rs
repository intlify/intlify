// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The experimental Web target: the ahead-of-time module that formats each
//! locale's messages, the services module those modules share, and the
//! lowering of the application module.
//!
//! A message reaches the generator already prepared under the number and
//! plural profile, so anything outside that profile was refused before
//! anything is generated, never rewritten into another placeholder language.
//!
//! The generated locale module holds one function per message over its
//! slots. Each placeholder writes its value, or its formatted number, between
//! U+2068 FIRST STRONG ISOLATE and U+2069 POP DIRECTIONAL ISOLATE, so a value
//! never reorders the text around it. The functions receive values that the
//! runtime has already checked; they do not parse, look anything up, or
//! convert a value. A number format or plural rules is created by the
//! services module the first time a message uses it, and every locale
//! module shares it. A message whose numbers or plural forms would be found
//! for a locale the engine's `Intl` does not accept is refused rather than
//! generated, since it would throw when first formatted.

pub mod aot;
pub mod intl;
pub mod lower;

pub use aot::{
    emit_locale_module, emit_services_module, refuses_locale, LocaleMessage, RefusedLocale,
};
pub use lower::map::{Export, Import, ImportBinding, Links, StatementKind, TopStatement, UnitMap};
pub use lower::named::NamedFiles;
pub use lower::{
    imports_values_from, lower_module, lower_module_for_release, lower_module_recording, refusals,
    Admission, LoweringFailure, Need, Refusal, Refused, Site,
};
