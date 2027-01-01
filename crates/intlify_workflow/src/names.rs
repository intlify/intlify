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
use std::fs;
use std::path::{Path, PathBuf};

use unicode_normalization::UnicodeNormalization as _;

/// `name`, or any text that holds names, composed.
pub(crate) fn composed(name: &str) -> Cow<'_, str> {
    if unicode_normalization::is_nfc(name) {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    }
}

/// Where the file at `path`, which is composed, is below `root`: a file system
/// that tells the two spellings of a letter apart may have a name in `path` in
/// the other one. Where it has neither, this is where it would be.
pub(crate) fn found(root: &Path, path: &str) -> PathBuf {
    let mut at = root.to_path_buf();
    for name in path.split('/') {
        let composed_name = at.join(name);
        let other = if fs::symlink_metadata(&composed_name).is_ok() {
            None
        } else {
            let entries = fs::read_dir(&at).into_iter().flatten().flatten();
            let mut names = entries.map(|entry| entry.file_name());
            names.find(|other| other.to_str().is_some_and(|other| composed(other) == name))
        };
        at = other.map_or(composed_name, |other| at.join(other));
    }
    at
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
    fn a_file_is_found_by_the_spelling_it_has() {
        let dir = tempfile::tempdir().unwrap();
        for (written, path) in [
            (
                "e\u{301}te\u{301}/nu\u{308}.html",
                "\u{e9}t\u{e9}/n\u{fc}.html",
            ),
            // A letter that is newer than what some file systems compose.
            ("\u{11935}\u{11930}/a.html", "\u{11938}/a.html"),
            ("d\u{e9}j\u{e0}.html", "d\u{e9}j\u{e0}.html"),
            ("plain/a.html", "plain/a.html"),
            // A sign that is a letter of ASCII once it is composed.
            ("\u{212a}.html", "K.html"),
        ] {
            let file = dir.path().join(written);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(&file, written).unwrap();
            let there = fs::read_to_string(found(dir.path(), path));
            assert_eq!(there.as_deref().ok(), Some(written), "{path}");
        }
        // What is nowhere would be at the path as it is.
        for path in ["\u{e9}t\u{e9}/\u{e8}.html", "\u{e8}/a.html", "gone/a.html"] {
            let at = found(dir.path(), path);
            assert!(!at.exists(), "{path}");
            assert_eq!(at.file_name(), Path::new(path).file_name());
        }
    }

    #[test]
    fn names_that_look_the_same_are_told_apart_written_out() {
        assert_eq!(spelled_out("src/caf\u{e9}.ts"), r"src/caf\u{e9}.ts");
        assert_eq!(spelled_out("src/cafe\u{301}.ts"), r"src/cafe\u{301}.ts");
        assert_eq!(spelled_out("src/App [id].ts"), "src/App [id].ts");
    }
}
