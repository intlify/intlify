// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What each reason this crate reports means, and what to do about it, for
//! the reader of a report.
//!
//! A diagnostic is reported by its detail when it has one and by its reason
//! family otherwise. Each detail this crate defines, and each family, has one
//! sentence for what happened and one for what to do; MF2 syntax and
//! semantic diagnostics keep the parser's own text. A host producer explains
//! the details it defines itself.

use ox_mf2_parser::{DiagnosticCode, SemanticDiagnosticCode};

use crate::diagnostic::{Detail, DiagnosticOrigin, ReasonFamily};

/// What one reason means and what to do about it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Explanation {
    /// The spelling the reason is reported by.
    pub code: &'static str,
    /// What happened, in one sentence.
    pub meaning: &'static str,
    /// What to do about it, in one sentence.
    pub fix: &'static str,
}

const fn explained(code: &'static str, meaning: &'static str, fix: &'static str) -> Explanation {
    Explanation { code, meaning, fix }
}

/// What to do when the cause is in Intlify rather than in the source.
const REPORT: &str =
    "This is not caused by the source; report it to Intlify with the code that shows it.";

/// Every detail this crate defines.
pub const DETAILS: [Explanation; 15] = [
    explained(
        "parameter-missing",
        "The message uses a parameter that the call does not pass.",
        "Pass a value for it in the parameters, such as `intent('Hello, {$name}!', { name })`.",
    ),
    explained(
        "markup-element-missing",
        "`intentNodes()` has no element for a markup name that the message uses.",
        "Add a function for the name to the mapping, such as `{ link: () => anchor }`, or remove that markup from the message.",
    ),
    explained(
        "markup-unnested",
        "The message's markup does not nest: one element closes before an element opened inside it.",
        "Close each markup element before the element that contains it, such as `{#b}{#i}text{/i}{/b}`.",
    ),
    explained(
        "markup-not-assembled",
        "The message has markup, but it is only formatted to text, so the markup is never shown.",
        "Assemble the message into nodes with `intentNodes()` from `intlify/dom`, and put them into the element with `replaceChildren()`, or remove the markup.",
    ),
    explained(
        "parameter-extra",
        "The call passes a parameter that the message does not use.",
        "Use it in the message as a placeholder, such as `{$name}`, since `{name}` is the word itself, or remove it from the parameters. Where `intent()` chooses between messages, give each its own parameters, such as `count > 0 ? intent(some, { count }) : intent(none)`.",
    ),
    explained(
        "parameter-duplicate",
        "The call passes the same parameter more than once.",
        "Pass each parameter once.",
    ),
    explained(
        "unrepresentable-scalar",
        "The text holds a character that MF2 message text cannot carry.",
        "Remove the character, or pass it as the value of a parameter.",
    ),
    explained(
        "source-locale-absent",
        "No source locale applies to this message.",
        "Set `defaultSourceLocale` in the configuration file.",
    ),
    explained(
        "source-locale-rejected",
        "The source locale an annotation names for this message is not accepted.",
        "Remove the `sourceLocale` annotation, so that the message is in the configuration's `defaultSourceLocale`.",
    ),
    explained(
        "surface-class-absent",
        "No surface class applies to this message.",
        "Remove the `surfaceClass` annotation, so that the default applies.",
    ),
    explained(
        "surface-class-unknown",
        "The surface class an annotation names is not one Intlify knows.",
        "Remove the `surfaceClass` annotation, so that the default applies.",
    ),
    explained(
        "metadata-value-invalid",
        "An annotation's value is empty or longer than allowed.",
        "Give the value some text, or shorten it.",
    ),
    explained(
        "usage-profile-unregistered",
        "A usage was given without a usage profile.",
        REPORT,
    ),
    explained(
        "occurrence-role-invalid",
        "A place was given a role other than a declaration's.",
        REPORT,
    ),
    explained(
        "occurrence-owner-foreign",
        "A place belongs to another project than the one analyzed.",
        REPORT,
    ),
];

/// Every reason family, which reports a diagnostic that has no detail.
pub const FAMILIES: [Explanation; 11] = [
    explained(
        "authoring-input-invalid",
        "The source or what was read with it is malformed or does not fit together.",
        "Fix the source at this place; if it looks right, report it to Intlify.",
    ),
    explained(
        "authoring-form-unsupported",
        "Intlify's functions or a place Intlify follows are used in a form it does not read.",
        "Write the text with `intent()`, `mf2`, `intentNodes()` or `noIntent()` in the forms the README shows.",
    ),
    explained(
        "authoring-source-dynamic",
        "A message or a reference to one is not known before run time.",
        "Write the message as a literal, or declare it with `mf2` and pass the declaration.",
    ),
    explained(
        "authoring-metadata-invalid",
        "An `@intlify` annotation is malformed, repeated, misplaced, or redefines a message.",
        "Write one annotation as a block comment directly before the statement that declares the message.",
    ),
    explained(
        "authoring-source-locale-missing",
        "No source locale applies to this message.",
        "Set `defaultSourceLocale` in the configuration file.",
    ),
    explained(
        "authoring-source-locale-invalid",
        "The source locale is not one Intlify accepts.",
        "Write a locale such as `en` or `pt-BR`.",
    ),
    explained(
        "authoring-surface-class-invalid",
        "The message's surface class is missing or not one Intlify knows.",
        "Remove the `surfaceClass` annotation, so that the default applies.",
    ),
    explained(
        "authoring-parameter-mismatch",
        "The parameters a call passes do not match the parameters the message uses.",
        "Pass exactly the parameters the message's placeholders name, each once.",
    ),
    explained(
        "authoring-identity-update-required",
        "A new or moved message has no ID in the registry yet.",
        "Run `intlify registry update`. With `devUpdates`, the dev server updates the registry at the next change of a source file.",
    ),
    explained(
        "authoring-identity-conflict",
        "Several IDs compete for one message, or the registry conflicts with the sources.",
        "Undo the edit that caused it, or choose with the `intlify registry confirm` commands the update prints.",
    ),
    explained(
        "authoring-resource-limit",
        "The source exceeds a bound of the analysis.",
        "Split the code or the message into smaller parts.",
    ),
];

/// What to do about a message that is not valid MF2.
pub const MF2_SYNTAX_FIX: &str =
    "Correct the message's MF2 syntax at this place: a value is `{$name}`, and a brace or a backslash to show has a backslash before it, such as `\\{`, which a JavaScript string writes as `\\\\{`. A choice by a number starts with `.input {$count :number}` and `.match $count`; ICU's `{count, plural, ...}` is not MF2.";

/// What to do about a message whose MF2 is valid but inconsistent.
pub const MF2_SEMANTIC_FIX: &str =
    "Correct the message so that its declarations, selectors and variants fit together: a name after `.match` is declared before it with a function, such as `.input {$count :number}`, each variant has one key for each name, and one variant has only `*`.";

/// The explanation of one detail this crate defines; `None` for any other
/// detail, which its host producer explains.
#[must_use]
pub fn of_detail(detail: Detail) -> Option<Explanation> {
    DETAILS
        .into_iter()
        .find(|explanation| explanation.code == detail.as_str())
}

/// The explanation of a reason family.
#[must_use]
pub fn of_family(family: ReasonFamily) -> Explanation {
    FAMILIES
        .into_iter()
        .find(|explanation| explanation.code == family.as_str())
        .expect("every reason family is explained")
}

/// What an MF2 syntax or semantic diagnostic means, in the parser's words,
/// and what to do about it; `None` for an authoring origin, or a code the
/// parser does not define.
#[must_use]
pub fn of_mf2(origin: DiagnosticOrigin) -> Option<(&'static str, &'static str)> {
    match origin {
        DiagnosticOrigin::Authoring(_) => None,
        DiagnosticOrigin::Mf2Syntax(code) => DiagnosticCode::all()
            .iter()
            .find(|known| known.json_code() == code)
            .map(|known| (known.static_message(), MF2_SYNTAX_FIX)),
        DiagnosticOrigin::Mf2Semantic(code) => SemanticDiagnosticCode::all()
            .iter()
            .find(|known| known.json_code() == code)
            .map(|known| (known.static_message(), MF2_SEMANTIC_FIX)),
    }
}

/// The code of each MF2 syntax and semantic diagnostic.
pub fn mf2_codes() -> impl Iterator<Item = &'static str> {
    let syntax = DiagnosticCode::all().iter().map(|code| code.json_code());
    let semantic = SemanticDiagnosticCode::all().iter();
    syntax.chain(semantic.map(|code| code.json_code()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostic::detail;

    #[test]
    fn every_detail_of_this_crate_is_explained_once() {
        let details = [
            detail::parameter_missing(),
            detail::markup_element_missing(),
            detail::markup_unnested(),
            detail::markup_not_assembled(),
            detail::parameter_extra(),
            detail::parameter_duplicate(),
            detail::unrepresentable_scalar(),
            detail::source_locale_absent(),
            detail::source_locale_rejected(),
            detail::surface_class_absent(),
            detail::surface_class_unknown(),
            detail::metadata_value_invalid(),
            detail::usage_profile_unregistered(),
            detail::occurrence_role_invalid(),
            detail::occurrence_owner_foreign(),
        ];
        for detail in details {
            let explanation = of_detail(detail).unwrap_or_else(|| panic!("{}", detail.as_str()));
            assert_eq!(explanation.code, detail.as_str());
        }
        assert_eq!(details.len(), DETAILS.len());
        assert_eq!(of_detail(Detail::literal("sink-value-dynamic")), None);
    }

    #[test]
    fn every_family_is_explained() {
        for family in [
            ReasonFamily::AuthoringInputInvalid,
            ReasonFamily::AuthoringFormUnsupported,
            ReasonFamily::AuthoringSourceDynamic,
            ReasonFamily::AuthoringMetadataInvalid,
            ReasonFamily::AuthoringSourceLocaleMissing,
            ReasonFamily::AuthoringSourceLocaleInvalid,
            ReasonFamily::AuthoringSurfaceClassInvalid,
            ReasonFamily::AuthoringParameterMismatch,
            ReasonFamily::AuthoringIdentityUpdateRequired,
            ReasonFamily::AuthoringIdentityConflict,
            ReasonFamily::AuthoringResourceLimit,
        ] {
            assert_eq!(of_family(family).code, family.as_str());
        }
    }

    #[test]
    fn each_sentence_is_one_sentence_ending_in_a_period() {
        for explanation in DETAILS.iter().chain(FAMILIES.iter()) {
            for sentence in [explanation.meaning, explanation.fix] {
                assert!(sentence.ends_with('.'), "{}: {sentence}", explanation.code);
                assert!(
                    sentence
                        .chars()
                        .next()
                        .is_some_and(|c| !c.is_lowercase() || sentence.starts_with("intent")),
                    "{}: {sentence}",
                    explanation.code
                );
            }
        }
        let mut codes: Vec<&str> = DETAILS
            .iter()
            .chain(FAMILIES.iter())
            .map(|e| e.code)
            .collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), DETAILS.len() + FAMILIES.len());
    }

    #[test]
    fn the_codes_of_the_parser_are_those_of_its_syntax_and_of_its_meaning() {
        let codes: Vec<&str> = mf2_codes().collect();
        let (syntax, semantic) = (DiagnosticCode::all(), SemanticDiagnosticCode::all());
        assert_eq!(codes.len(), syntax.len() + semantic.len());
        assert!(syntax.iter().all(|code| codes.contains(&code.json_code())));
        assert!(semantic
            .iter()
            .all(|code| codes.contains(&code.json_code())));
    }

    #[test]
    fn mf2_diagnostics_keep_the_parser_text() {
        assert_eq!(
            of_mf2(DiagnosticOrigin::Mf2Syntax("unclosed-expression")),
            Some(("unclosed placeholder expression", MF2_SYNTAX_FIX))
        );
        let semantic = of_mf2(DiagnosticOrigin::Mf2Semantic("duplicate-declaration")).unwrap();
        assert_eq!(semantic.1, MF2_SEMANTIC_FIX);
        assert!(!semantic.0.is_empty());
        assert_eq!(of_mf2(DiagnosticOrigin::Mf2Syntax("no-such-code")), None);
        assert_eq!(
            of_mf2(DiagnosticOrigin::Authoring(
                ReasonFamily::AuthoringInputInvalid
            )),
            None
        );
    }
}
