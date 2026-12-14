// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which locale identifiers the engine's `Intl` accepts.
//!
//! A locale service throws when it is constructed for a tag ECMA-402 does
//! not take as structurally valid: a Unicode BCP 47 locale identifier that
//! starts with a language subtag, repeats no variant and no extension
//! singleton, and repeats no variant in the language of a transformed
//! extension. Letters are compared without case. A tag the engine accepts
//! but has no data for still constructs a service, for a locale it falls
//! back to, so only the grammar decides.

/// Whether the engine's `Intl` accepts `tag` as a locale identifier.
#[must_use]
pub fn accepts(tag: &str) -> bool {
    let subtags: Vec<&str> = tag.split('-').collect();
    let Some(mut rest) = language_id(&subtags) else {
        return false;
    };
    let mut singletons: Vec<u8> = Vec::new();
    while let Some((singleton, after)) = rest.split_first() {
        let [letter] = singleton.as_bytes() else {
            return false;
        };
        let letter = letter.to_ascii_lowercase();
        if !letter.is_ascii_alphanumeric() || singletons.contains(&letter) {
            return false;
        }
        if letter == b'x' {
            // A private use extension runs to the end.
            return !after.is_empty() && after.iter().all(|part| alphanumeric(part, 1, 8));
        }
        singletons.push(letter);
        // No subtag inside an extension has one character.
        let end = after
            .iter()
            .position(|part| part.len() == 1)
            .unwrap_or(after.len());
        let (body, next) = after.split_at(end);
        let valid = match letter {
            b'u' => unicode_extension(body),
            b't' => transformed_extension(body),
            _ => !body.is_empty() && body.iter().all(|part| alphanumeric(part, 2, 8)),
        };
        if !valid {
            return false;
        }
        rest = next;
    }
    true
}

/// Read a language identifier, a language subtag with an optional script,
/// region and variants, from the start of `subtags`. Returns what follows
/// it, or `None` when it is not one or repeats a variant.
fn language_id<'s, 't>(subtags: &'s [&'t str]) -> Option<&'s [&'t str]> {
    let (language, mut rest) = subtags.split_first()?;
    if !is_language(language) {
        return None;
    }
    if let Some((script, after)) = rest.split_first() {
        if alphabetic(script, 4, 4) {
            rest = after;
        }
    }
    if let Some((region, after)) = rest.split_first() {
        if alphabetic(region, 2, 2) || numeric(region, 3) {
            rest = after;
        }
    }
    let mut variants: Vec<String> = Vec::new();
    while let Some((variant, after)) = rest.split_first() {
        if !is_variant(variant) {
            break;
        }
        let variant = variant.to_ascii_lowercase();
        if variants.contains(&variant) {
            return None;
        }
        variants.push(variant);
        rest = after;
    }
    Some(rest)
}

/// Attributes, then keywords, each a key and its types.
fn unicode_extension(body: &[&str]) -> bool {
    if body.is_empty() {
        return false;
    }
    let mut rest = body;
    while let Some((attribute, after)) = rest.split_first() {
        if !alphanumeric(attribute, 3, 8) {
            break;
        }
        rest = after;
    }
    while let Some((key, after)) = rest.split_first() {
        let [first, second] = key.as_bytes() else {
            return false;
        };
        if !first.is_ascii_alphanumeric() || !second.is_ascii_alphabetic() {
            return false;
        }
        let types = after
            .iter()
            .take_while(|part| alphanumeric(part, 3, 8))
            .count();
        rest = &after[types..];
    }
    true
}

/// A language identifier, then fields, each a key and its values; at least
/// one of the two.
fn transformed_extension(body: &[&str]) -> bool {
    let mut rest = body;
    if body.first().is_some_and(|first| is_language(first)) {
        let Some(after) = language_id(body) else {
            return false;
        };
        rest = after;
    } else if body.is_empty() {
        return false;
    }
    while let Some((key, after)) = rest.split_first() {
        let [first, second] = key.as_bytes() else {
            return false;
        };
        if !first.is_ascii_alphabetic() || !second.is_ascii_digit() {
            return false;
        }
        let values = after
            .iter()
            .take_while(|part| alphanumeric(part, 3, 8))
            .count();
        if values == 0 {
            return false;
        }
        rest = &after[values..];
    }
    true
}

/// Two, three, or five to eight letters.
fn is_language(subtag: &str) -> bool {
    alphabetic(subtag, 2, 3) || alphabetic(subtag, 5, 8)
}

/// Five to eight letters and digits, or a digit and three of them.
fn is_variant(subtag: &str) -> bool {
    alphanumeric(subtag, 5, 8)
        || (alphanumeric(subtag, 4, 4) && subtag.as_bytes()[0].is_ascii_digit())
}

fn alphabetic(subtag: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&subtag.len()) && subtag.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn alphanumeric(subtag: &str, min: usize, max: usize) -> bool {
    (min..=max).contains(&subtag.len()) && subtag.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn numeric(subtag: &str, len: usize) -> bool {
    subtag.len() == len && subtag.bytes().all(|byte| byte.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::accepts;

    #[test]
    fn a_language_with_its_script_region_and_variants_is_accepted() {
        for tag in [
            "en",
            "EN-us",
            "und",
            "sr-Latn-RS",
            "es-419",
            "de-1996",
            "sl-rozaj-biske",
            "abcde",
            "en-0abc",
        ] {
            assert!(accepts(tag), "{tag}");
        }
    }

    #[test]
    fn a_tag_without_a_language_subtag_is_refused() {
        for tag in [
            "",
            "x-demo",
            "root",
            "i-klingon",
            "1234",
            "Latn-RS",
            "e",
            "abcdefghi",
        ] {
            assert!(!accepts(tag), "{tag}");
        }
    }

    #[test]
    fn a_subtag_out_of_place_or_empty_is_refused() {
        for tag in ["en--US", "en-", "zh-yue", "en-GB-oed", "en-US-US", "en-abc"] {
            assert!(!accepts(tag), "{tag}");
        }
    }

    #[test]
    fn a_repeated_variant_is_refused() {
        assert!(!accepts("de-1996-1996"));
        assert!(!accepts("de-1996-fonipa-1996"));
        assert!(!accepts("en-t-de-1996-1996"));
        assert!(accepts("de-1996-fonipa"));
    }

    #[test]
    fn extensions_follow_their_own_grammar() {
        for tag in [
            "en-u-ca-gregory",
            "en-u-attr-ca-gregory-nu-latn",
            "en-u-ca",
            "en-t-de",
            "en-t-h0-hybrid",
            "en-t-de-h0-hybrid-m0-ungegn",
            "en-a-bbb-x-a-b",
            "en-x-1",
            "en-u-1a",
        ] {
            assert!(accepts(tag), "{tag}");
        }
        for tag in [
            "en-u",
            "en-u-c",
            "en-u-ca-gregory-c",
            "en-t",
            "en-t-h0",
            "en-t-0h-hybrid",
            "en-a",
            "en-a-b",
            "en-x",
            "en-x-abcdefghi",
        ] {
            assert!(!accepts(tag), "{tag}");
        }
    }

    #[test]
    fn a_repeated_singleton_is_refused() {
        assert!(!accepts("en-a-bbb-a-ccc"));
        assert!(!accepts("en-u-ca-gregory-U-nu-latn"));
        assert!(accepts("en-a-bbb-b-ccc"));
    }
}
