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
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::{fs, io};

use unicode_normalization::UnicodeNormalization as _;

/// `name`, or any text that holds names, composed.
pub(crate) fn composed(name: &str) -> Cow<'_, str> {
    if unicode_normalization::is_nfc(name) {
        Cow::Borrowed(name)
    } else {
        Cow::Owned(name.nfc().collect())
    }
}

/// Whether anything is at `path`, whether that can be read or not.
pub(crate) fn is_there(path: &Path) -> bool {
    use io::ErrorKind::{NotADirectory, NotFound};
    let found = fs::symlink_metadata(path);
    !matches!(found, Err(error) if matches!(error.kind(), NotFound | NotADirectory))
}

/// What directories hold, by name, composed. Each is read once, however many
/// files are looked for in it.
#[derive(Debug, Default)]
pub(crate) struct Directories(BTreeMap<PathBuf, BTreeMap<String, Vec<PathBuf>>>);

impl Directories {
    /// Each file at `path`, which is composed, below `root`. A file system that
    /// tells the two spellings of a letter apart may have a name in `path` in
    /// the other one, or in both, and then there may be more than one. Two links
    /// that lead to one file are one.
    pub(crate) fn all_at(&mut self, root: &Path, path: &str) -> Vec<PathBuf> {
        let mut all = vec![root.to_path_buf()];
        for name in path.split('/') {
            all = all.iter().flat_map(|dir| self.named(dir, name)).collect();
        }
        all.dedup_by_key(|at| fs::canonicalize(at).ok());
        all
    }

    /// Each of what `dir` holds whose name is `name` once that is composed, or
    /// else what the file system has by that name, as one that takes a letter
    /// for the same in another case does.
    fn named(&mut self, dir: &Path, name: &str) -> Vec<PathBuf> {
        let held = self.0.entry(dir.to_path_buf());
        if let Some(all) = held.or_insert_with(|| held_by(dir)).get(name) {
            return all.clone();
        }
        let at = dir.join(name);
        is_there(&at).then_some(at).into_iter().collect()
    }
}

/// What `dir` holds, by name, composed; nothing where it cannot be read.
fn held_by(dir: &Path) -> BTreeMap<String, Vec<PathBuf>> {
    let mut held = BTreeMap::<_, Vec<_>>::new();
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        if let Some(name) = entry.file_name().to_str() {
            let same = held.entry(composed(name).into_owned()).or_default();
            same.push(entry.path());
        }
    }
    held
}

/// Where a file at `path`, which is composed, is below `root`, in either
/// spelling of its names; or where it would be, if there is none.
pub(crate) fn found(root: &Path, path: &str) -> PathBuf {
    // A name at a time, since a path with a `/` before it would be no more
    // below `root`.
    let names = path.split('/');
    let at = names.fold(root.to_path_buf(), |dir, name| dir.join(name));
    if is_there(&at) {
        return at;
    }
    let all = Directories::default().all_at(root, path);
    all.into_iter().next().unwrap_or(at)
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

    fn all_at(root: &Path, path: &str) -> Vec<PathBuf> {
        Directories::default().all_at(root, path)
    }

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
            assert_eq!(found(dir.path(), path), dir.path().join(path));
            assert_eq!(all_at(dir.path(), path), Vec::<PathBuf>::new());
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_is_below_the_root_however_it_starts() {
        let dir = tempfile::tempdir().unwrap();
        let (root, beside) = (dir.path().join("app"), dir.path().join("a.html"));
        fs::create_dir(&root).unwrap();
        fs::write(&beside, "").unwrap();
        let path = beside.to_str().unwrap();
        assert!(path.starts_with('/'));
        assert!(found(&root, path).starts_with(&root));
        assert_eq!(all_at(&root, path), Vec::<PathBuf>::new());
    }

    /// Whether the file system of a directory for tests has a file for each of
    /// two names that differ in how a letter is spelled alone.
    fn tells_them_apart(dir: &Path) -> bool {
        fs::write(dir.join("probe-e\u{301}"), "").unwrap();
        !dir.join("probe-\u{e9}").exists()
    }

    #[test]
    fn each_file_at_a_path_is_found_whichever_spelling_its_names_have() {
        let dir = tempfile::tempdir().unwrap();
        let (apart, composed) = ("e\u{301}te\u{301}", "\u{e9}t\u{e9}");
        let path = format!("{composed}/a.html");
        let count = || all_at(dir.path(), &path).len();
        fs::create_dir(dir.path().join(apart)).unwrap();
        assert_eq!(count(), 0);
        fs::write(dir.path().join(apart).join("a.html"), "Apart").unwrap();
        assert_eq!(count(), 1);
        // A directory of the other spelling has no such file yet, and then one.
        if !tells_them_apart(dir.path()) {
            return;
        }
        fs::create_dir(dir.path().join(composed)).unwrap();
        assert_eq!(count(), 1);
        let at = found(dir.path(), &path);
        assert_eq!(fs::read_to_string(at).unwrap(), "Apart");
        fs::write(dir.path().join(&path), "Composed").unwrap();
        assert_eq!(count(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn two_links_to_one_file_are_one() {
        let dir = tempfile::tempdir().unwrap();
        if !tells_them_apart(dir.path()) {
            return;
        }
        let (apart, composed) = ("e\u{301}te\u{301}.html", "\u{e9}t\u{e9}.html");
        fs::write(dir.path().join(apart), "Menu").unwrap();
        std::os::unix::fs::symlink(apart, dir.path().join(composed)).unwrap();
        assert_eq!(all_at(dir.path(), composed).len(), 1);
        // A link to another file is not.
        fs::remove_file(dir.path().join(composed)).unwrap();
        fs::write(dir.path().join("menu.html"), "Menu").unwrap();
        std::os::unix::fs::symlink("menu.html", dir.path().join(composed)).unwrap();
        assert_eq!(all_at(dir.path(), composed).len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_is_there_though_its_directory_cannot_be_looked_in() {
        use std::os::unix::fs::PermissionsExt as _;

        let dir = tempfile::tempdir().unwrap();
        let docs = dir.path().join("docs");
        fs::create_dir(&docs).unwrap();
        fs::write(docs.join("a.html"), "").unwrap();
        // One that can be listed alone, one that can be gone through alone, and
        // one that takes neither.
        for mode in [0o400, 0o100, 0o000] {
            fs::set_permissions(&docs, fs::Permissions::from_mode(mode)).unwrap();
            let found = all_at(dir.path(), "docs/a.html");
            fs::set_permissions(&docs, fs::Permissions::from_mode(0o700)).unwrap();
            assert_eq!(found, [docs.join("a.html")], "{mode:o}");
        }
    }

    #[test]
    fn a_directory_is_read_once_however_many_files_are_looked_for_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| dir.path().join(name);
        for name in ["a.html", "b.html"] {
            fs::write(at(name), "").unwrap();
        }
        let mut directories = Directories::default();
        let mut all_at = |name| directories.all_at(dir.path(), name);
        assert_eq!(all_at("a.html"), [at("a.html")]);
        // What it held then is what it is known to hold.
        fs::remove_file(at("b.html")).unwrap();
        assert_eq!(all_at("b.html"), [at("b.html")]);
        assert_eq!(all_at("c.html"), Vec::<PathBuf>::new());
    }

    #[test]
    fn names_that_look_the_same_are_told_apart_written_out() {
        assert_eq!(spelled_out("src/caf\u{e9}.ts"), r"src/caf\u{e9}.ts");
        assert_eq!(spelled_out("src/cafe\u{301}.ts"), r"src/cafe\u{301}.ts");
        assert_eq!(spelled_out("src/App [id].ts"), "src/App [id].ts");
    }
}
