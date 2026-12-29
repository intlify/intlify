// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! One spelling for the names of files.
//!
//! A letter with a mark, such as `é`, is spelled in two ways: as one
//! character, or as a letter and the mark after it. Both look the same, an
//! editor writes either, and some file systems take one for the other while
//! others tell them apart. So the names of files are compared composed, as
//! Unicode's Normalization Form C spells them, and a unit is named by its
//! path in that spelling, which is the same wherever a project is checked
//! out. The path a file is opened by, and shown by, stays as its file system
//! gives it.

use std::borrow::Cow;

use unicode_normalization::UnicodeNormalization as _;

/// `name`, or any text that holds names, composed.
pub(crate) fn composed(name: &str) -> Cow<'_, str> {
    if unicode_normalization::is_nfc(name) {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    }
}

/// `name` with each character that is not ASCII written out by its number,
/// to tell two names apart that look the same.
pub(crate) fn spelled_out(name: &str) -> String {
    name.chars()
        .fold(String::with_capacity(name.len()), |mut out, ch| {
            if ch.is_ascii() {
                out.push(ch);
            } else {
                out.extend(ch.escape_unicode());
            }
            out
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_letter_and_its_mark_become_the_one_character() {
        assert_eq!(composed("src/cafe\u{301}.ts"), "src/caf\u{e9}.ts");
        // A Hangul syllable, which a decomposing file system spells by its
        // letters.
        assert_eq!(composed("src/\u{1100}\u{1161}.ts"), "src/\u{ac00}.ts");
    }

    #[test]
    fn a_name_that_is_composed_stays_as_it_is() {
        for name in ["src/app.ts", "src/caf\u{e9}.ts", "src/保存 [id]$.ts", ""] {
            assert!(matches!(composed(name), Cow::Borrowed(same) if same == name));
        }
    }

    #[test]
    fn names_that_look_the_same_are_told_apart_written_out() {
        assert_eq!(spelled_out("src/caf\u{e9}.ts"), r"src/caf\u{e9}.ts");
        assert_eq!(spelled_out("src/cafe\u{301}.ts"), r"src/cafe\u{301}.ts");
        assert_eq!(spelled_out("src/App [id].ts"), "src/App [id].ts");
    }
}
