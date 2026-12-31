// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Every diagnostic a report of a project names, by its code.

use intlify_authoring::explanation::{self, Explanation};

use crate::reason::FALLBACK_UNUSED;
use crate::{html, notes, sources, top_level};

/// Each diagnostic whose explanation is the same wherever it is reported:
/// those of the analysis, and then those of the page, of what a build cannot
/// make or does not read, and of what two places say of one text.
#[must_use]
pub fn explanations() -> Vec<Explanation> {
    let mut all = Vec::new();
    all.extend(intlify_authoring_js::explanation::DETAILS);
    all.extend(explanation::DETAILS);
    all.extend(explanation::FAMILIES);
    all.extend([
        html::PAGE_TEXT,
        html::PAGE_UNREAD,
        sources::MODULE_UNREAD,
        notes::TEXT_KEPT_ELSEWHERE,
        notes::MESSAGE_REPEATED,
        top_level::TOP_LEVEL_STATEMENT,
        top_level::TOP_LEVEL_DECLARATION,
        top_level::NAMESPACE_READ,
        top_level::IMPORT_ATTRIBUTES,
    ]);
    all
}

/// The code of each diagnostic: those of [`explanations`], those of a message
/// that is not valid, and that of the configuration.
pub(crate) fn codes() -> Vec<&'static str> {
    let explained = explanations().into_iter().map(|found| found.code);
    explained
        .chain(explanation::mf2_codes())
        .chain([FALLBACK_UNUSED])
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_diagnostic_has_a_code_of_its_own() {
        let mut codes = codes();
        for code in [
            "text-undecided",
            "parameter-missing",
            "authoring-form-unsupported",
            "page-text",
            "module-unread",
            "top-level-statement",
            "unclosed-expression",
            "missing-fallback-variant",
            "fallback_unused",
        ] {
            assert!(codes.contains(&code), "{code}");
        }
        let count = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), count);
    }
}
