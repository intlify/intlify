// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The part of a project that `intlify status` is asked to list: the files
//! `--path` names, and the kind of diagnostic that `--kind` does.
//!
//! A reader writes a path as a report shows it, from the directory of the
//! configuration file, or as a shell or an editor passes it on: from the
//! directory the command runs in, absolute, with `./` before it or `/` after
//! it, or in the case of letters the file system takes for the same. Each is
//! read as the file it names. A path that names nothing Intlify reads, and a
//! kind there is none of, are refused: an empty list would say that nothing is
//! left to settle there.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use crate::args::closest;
use crate::config::ProjectConfig;
use crate::diagnostics::codes;
use crate::html::PAGE;
use crate::identity::{listing, shell_word};
use crate::names::composed;
use crate::sources::{unit_paths, MODULE_UNREAD};

/// The most paths a sentence names.
const NAMED: usize = 3;

/// The part of a project a command lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scope {
    /// Each file, or directory whose files are, in it, by its path below the
    /// project root; none where every file is.
    paths: Vec<String>,
    /// The code of the one kind of diagnostic in it; none where each is.
    kind: Option<String>,
}

/// All of a project.
pub(crate) static WHOLE: Scope = Scope {
    paths: Vec::new(),
    kind: None,
};

/// Why an option does not say what to list.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct NoScope {
    /// What is wrong, as sentences.
    pub(crate) message: String,
    /// What it suggests in place of the option's value.
    pub(crate) suggestion: Option<String>,
}

impl NoScope {
    /// That `why`, with what is close to it, if anything.
    fn new(why: String, suggestion: Option<String>) -> Self {
        let message = match &suggestion {
            Some(close) => format!("{why} Did you mean {close}?"),
            None => why,
        };
        Self {
            message,
            suggestion,
        }
    }
}

impl Scope {
    /// The part of the project of `config`, read from the file `config_file`,
    /// that `paths` and `kind` name as a command that runs in `dir` is given
    /// them. All of it, where the sources cannot be read: the command then says
    /// that, and lists nothing.
    pub(crate) fn read(
        paths: &[String],
        kind: Option<&str>,
        dir: &Path,
        config_file: &Path,
        config: &ProjectConfig,
    ) -> Result<Self, NoScope> {
        let mut scope = Self {
            paths: Vec::new(),
            kind: kind.map(kind_of).transpose()?,
        };
        if paths.is_empty() {
            return Ok(scope);
        }
        let Ok(mut read) = unit_paths(&config.root, &config.exclude) else {
            return Ok(scope);
        };
        let config_name = config_file.file_name().and_then(OsStr::to_str);
        read.extend(config_name.map(str::to_owned));
        if config.root.join(PAGE).is_file() {
            read.push(PAGE.to_owned());
        }
        let mut is_whole = false;
        for path in paths {
            let bases = [config.root.as_path(), dir];
            let Some(found) = named(path, bases, &read) else {
                return Err(unread(path, bases, config, &read));
            };
            is_whole |= found.is_empty();
            if !scope.paths.contains(&found) {
                scope.paths.push(found);
            }
        }
        if is_whole {
            scope.paths.clear();
        }
        Ok(scope)
    }

    /// The part that `paths` and `kind` name, each as a report writes it.
    #[cfg(test)]
    pub(crate) fn of(paths: &[&str], kind: Option<&str>) -> Self {
        Self {
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            kind: kind.map(str::to_owned),
        }
    }

    /// Whether every file and every kind is in it.
    pub(crate) fn is_whole(&self) -> bool {
        self.paths.is_empty() && self.kind.is_none()
    }

    /// The code of the one kind of diagnostic in it, unless each is.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }

    /// Whether the file at `path`, below the project root, is in it.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.paths.is_empty() || self.paths.iter().any(|within| is_in(path, within))
    }

    /// Whether the kind of diagnostic whose code is `code` is in it.
    pub(crate) fn has_kind(&self, code: &str) -> bool {
        self.kind.as_deref().is_none_or(|kind| kind == code)
    }

    /// The files it is about, after a space, to go inside a sentence; empty
    /// where every file is in it.
    pub(crate) fn within(&self) -> String {
        if self.paths.is_empty() {
            return String::new();
        }
        let shown = if self.paths.len() > NAMED + 1 {
            let more = format!("{} more paths", self.paths.len() - NAMED);
            listing(&[&self.paths[..NAMED], &[more]].concat())
        } else {
            listing(&self.paths)
        };
        format!(" in {shown}")
    }

    /// What it was made from, as a JSON document says it.
    pub(crate) fn json(&self) -> Value {
        json!({ "path": self.paths, "kind": self.kind })
    }
}

/// Whether the file at `path` is `within`, or in that directory, however each
/// spells the letters.
fn is_in(path: &str, within: &str) -> bool {
    composed(path)
        .strip_prefix(composed(within).as_ref())
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

/// The code `given` names a kind of diagnostic by.
fn kind_of(given: &str) -> Result<String, NoScope> {
    let shown = shell_word(given);
    if given == MODULE_UNREAD.code {
        return Err(NoScope::new(
            format!("Can't use --kind {shown}: only a build and the dev server look for it."),
            None,
        ));
    }
    let codes = codes();
    if codes.contains(&given) {
        return Ok(given.to_owned());
    }
    Err(NoScope::new(
        format!("Can't use --kind {shown}: it is not the code of a diagnostic."),
        closest(given, codes.iter()),
    ))
}

/// The path below the project root of what `given` names among the files
/// `read`: a file, or a directory that holds some; empty for the root. It is
/// looked for from each of `bases`, the first of which is the root, as it is
/// written, and then as the file system finds it.
fn named(given: &str, bases: [&Path; 2], read: &[String]) -> Option<String> {
    let [root, _] = bases;
    let written = bases.map(|base| below(root, &base.join(given)));
    let written = written.into_iter().flatten();
    written
        .chain(on_disk(given, bases))
        .find_map(|path| among(read, &path))
}

/// The paths below the project root of what `given` names on the disk, from
/// each of `bases`, the first of which is the root.
fn on_disk(given: &str, bases: [&Path; 2]) -> impl Iterator<Item = String> {
    let root = fs::canonicalize(bases[0]).ok();
    let found = bases.map(|base| fs::canonicalize(base.join(given)).ok());
    found
        .into_iter()
        .flatten()
        .filter_map(move |path| below(root.as_deref()?, &path))
}

/// `path` below `root`, with `/` between its names; `None` for one that is not
/// below it, or whose names are no text.
fn below(root: &Path, path: &Path) -> Option<String> {
    let (root, path) = (plain(root), plain(path));
    let names = path.strip_prefix(root).ok()?.components();
    let names = names.map(|name| name.as_os_str().to_str());
    Some(names.collect::<Option<Vec<_>>>()?.join("/"))
}

/// `path` without `.`, and without each `..` that takes a name back.
fn plain(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if out.file_name().is_some() => {
                out.pop();
            }
            part => out.push(part),
        }
    }
    out
}

/// What `path` names among the files `read`, spelled as they are.
fn among(read: &[String], path: &str) -> Option<String> {
    if path.is_empty() {
        return Some(String::new());
    }
    let file = read.iter().find(|file| is_in(file, path))?;
    let names = file.split('/').take(path.split('/').count());
    Some(names.collect::<Vec<_>>().join("/"))
}

/// What `path`, which names nothing, may have been to name: the one file
/// `read` of its name, or else what is beside where it would be with a name
/// close to its own.
fn near(path: &str, read: &[String]) -> Option<String> {
    let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
    let mut same = read
        .iter()
        .filter(|file| file.rsplit('/').next() == Some(name));
    if let (Some(only), None) = (same.next(), same.next()) {
        return Some(only.clone());
    }
    let within = if dir.is_empty() {
        String::new()
    } else {
        format!("{dir}/")
    };
    let beside = read.iter().filter_map(|file| file.strip_prefix(&within));
    let close = closest(name, beside.filter_map(|rest| rest.split('/').next()))?;
    Some(format!("{within}{close}"))
}

/// Why `given` names nothing among the files `read` of the project of
/// `config`, looked for from each of `bases`.
fn unread(given: &str, bases: [&Path; 2], config: &ProjectConfig, read: &[String]) -> NoScope {
    let option = format!("Can't use --path {}", shell_word(given));
    let is_there = |base: &&Path| base.join(given).symlink_metadata().is_ok();
    let Some(base) = bases.into_iter().find(is_there) else {
        return NoScope::new(
            format!("{option}: there is no such file or directory."),
            below(bases[0], &bases[0].join(given)).and_then(|path| near(&path, read)),
        );
    };
    let excluded = below(bases[0], &base.join(given))
        .into_iter()
        .chain(on_disk(given, bases))
        .find_map(|path| config.exclude.excluded_by(&path));
    NoScope::new(
        match excluded {
            Some(pattern) => format!(
                "{option}: Intlify does not read it, as \"{}\" of sources.exclude matches it.",
                pattern.as_str()
            ),
            None => format!(
                "{option}: Intlify reads nothing there. It reads the .ts, .mts, .js, and .mjs files under src, and {PAGE}."
            ),
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::read_config;
    use crate::test_support::CONFIG;

    /// A project in the directory `app` that reads a page, `src/main.ts`,
    /// `src/ui/menu.ts`, and `src/ui/café.ts`, and does not read a test, a
    /// style sheet, or what is outside its source directory.
    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        for (path, text) in [
            ("intlify.config.json", ""),
            ("index.html", ""),
            ("main.ts", ""),
            ("src/main.ts", ""),
            ("src/main.css", ""),
            ("src/main.test.ts", ""),
            ("src/ui/menu.ts", ""),
            ("src/ui/caf\u{e9}.ts", ""),
            ("src/images/logo.svg", ""),
            ("src/tests/menu.ts", ""),
        ] {
            let path = root.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }
        let excluded = CONFIG.replacen(
            "\"policies\"",
            "\"sources\": { \"exclude\": [\"**/*.test.*\", \"src/tests\"] }, \"policies\"",
            1,
        );
        fs::write(root.join("intlify.config.json"), excluded).unwrap();
        dir
    }

    /// The part of the project in `dir` that `paths` and `kind` name for a
    /// command that runs in the directory `cwd` of it.
    fn read_from(
        dir: &tempfile::TempDir,
        cwd: &str,
        paths: &[&str],
        kind: Option<&str>,
    ) -> Result<Scope, NoScope> {
        let file = dir.path().join("app/intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
        Scope::read(&paths, kind, &dir.path().join(cwd), &file, &config)
    }

    /// Why `path` is refused for a command that runs at the project root, and
    /// what is suggested in its place.
    fn refused(dir: &tempfile::TempDir, path: &str) -> (String, Option<String>) {
        let NoScope {
            message,
            suggestion,
        } = read_from(dir, "app", &[path], None).unwrap_err();
        (message, suggestion)
    }

    #[test]
    fn a_path_names_a_file_or_a_directory_however_it_is_written() {
        let dir = project();
        let absolute = dir.path().join("app/src/ui/menu.ts");
        for (written, named) in [
            ("src/main.ts", "src/main.ts"),
            ("./src/main.ts", "src/main.ts"),
            ("src/ui/../main.ts", "src/main.ts"),
            ("src//ui/./menu.ts", "src/ui/menu.ts"),
            ("src/ui", "src/ui"),
            ("src/ui/", "src/ui"),
            ("src", "src"),
            ("index.html", "index.html"),
            ("intlify.config.json", "intlify.config.json"),
            (absolute.to_str().unwrap(), "src/ui/menu.ts"),
            // Its letters may be written another way than the file's name.
            ("src/ui/cafe\u{301}.ts", "src/ui/caf\u{e9}.ts"),
        ] {
            assert_eq!(
                read_from(&dir, "app", &[written], None),
                Ok(Scope::of(&[named], None)),
                "{written}"
            );
        }
    }

    #[test]
    fn a_path_is_looked_for_from_the_configuration_and_then_from_the_directory() {
        let dir = project();
        for (cwd, written, named) in [
            ("app/src/ui", "menu.ts", "src/ui/menu.ts"),
            ("app/src/ui", "../main.ts", "src/main.ts"),
            ("app/src/ui", "src/ui/menu.ts", "src/ui/menu.ts"),
            ("", "app/src/main.ts", "src/main.ts"),
            ("", "src/main.ts", "src/main.ts"),
        ] {
            assert_eq!(
                read_from(&dir, cwd, &[written], None),
                Ok(Scope::of(&[named], None)),
                "{written} in {cwd}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_path_through_a_link_names_the_file_it_leads_to() {
        let dir = project();
        std::os::unix::fs::symlink(dir.path().join("app"), dir.path().join("linked")).unwrap();
        let through = dir.path().join("linked/src/main.ts");
        assert_eq!(
            read_from(&dir, "app", &[through.to_str().unwrap()], None),
            Ok(Scope::of(&["src/main.ts"], None))
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_path_in_another_case_names_the_file_the_file_system_finds() {
        let dir = project();
        assert_eq!(
            read_from(&dir, "app", &["SRC/Main.ts"], None),
            Ok(Scope::of(&["src/main.ts"], None))
        );
    }

    #[test]
    fn several_paths_are_each_in_it_once_and_the_root_is_all_of_it() {
        let dir = project();
        assert_eq!(
            read_from(&dir, "app", &["src/ui", "src/main.ts", "./src/ui"], None),
            Ok(Scope::of(&["src/ui", "src/main.ts"], None))
        );
        for all in [&[][..], &["."], &["src/main.ts", "./"]] {
            assert_eq!(read_from(&dir, "app", all, None), Ok(WHOLE.clone()));
        }
        // One kind of all of it is not all of it.
        let kind = read_from(&dir, "app", &["."], Some("page-text")).unwrap();
        assert_eq!(kind, Scope::of(&[], Some("page-text")));
        assert!(!kind.is_whole());
    }

    #[test]
    fn a_path_that_names_nothing_is_refused_with_what_is_close_to_it() {
        let dir = project();
        for (written, close) in [
            ("src/ui/mennu.ts", Some("src/ui/menu.ts")),
            // What is beside it, whether a file or a directory.
            ("src/uii", Some("src/ui")),
            ("index.htm", Some("index.html")),
            // One of the same name in another place.
            ("src/menu.ts", Some("src/ui/menu.ts")),
            ("src/settings.ts", None),
            ("../nowhere/deep.ts", None),
        ] {
            let why = format!("Can't use --path {written}: there is no such file or directory.");
            assert_eq!(
                refused(&dir, written),
                (
                    match close {
                        Some(close) => format!("{why} Did you mean {close}?"),
                        None => why,
                    },
                    close.map(str::to_owned)
                )
            );
        }
        // Of several of the same name, none is more likely than the others.
        fs::create_dir_all(dir.path().join("app/src/more")).unwrap();
        fs::write(dir.path().join("app/src/more/menu.ts"), "").unwrap();
        assert_eq!(refused(&dir, "src/other/menu.ts").1, None);
    }

    #[test]
    fn a_path_intlify_does_not_read_is_refused_with_why() {
        let dir = project();
        let nothing = "Intlify reads nothing there. It reads the .ts, .mts, .js, and .mjs files under src, and index.html.";
        for (written, why) in [
            (
                "src/main.test.ts",
                "Intlify does not read it, as \"**/*.test.*\" of sources.exclude matches it.",
            ),
            (
                "src/tests/menu.ts",
                "Intlify does not read it, as \"src/tests\" of sources.exclude matches it.",
            ),
            ("src/main.css", nothing),
            ("src/images", nothing),
            ("main.ts", nothing),
            ("..", nothing),
        ] {
            assert_eq!(
                refused(&dir, written),
                (format!("Can't use --path {written}: {why}"), None)
            );
        }
        // What the shell would split is quoted.
        fs::write(dir.path().join("app/src/a b.css"), "").unwrap();
        assert!(refused(&dir, "src/a b.css")
            .0
            .starts_with("Can't use --path \"src/a b.css\": "));
    }

    #[test]
    fn sources_that_cannot_be_read_are_the_commands_to_report() {
        let dir = project();
        fs::remove_dir_all(dir.path().join("app/src")).unwrap();
        // Without the directory, the page and the configuration are left.
        assert_eq!(
            read_from(&dir, "app", &["index.html"], None),
            Ok(Scope::of(&["index.html"], None))
        );
        assert!(read_from(&dir, "app", &["src/main.ts"], None).is_err());
        #[cfg(unix)]
        {
            // One that is a link stops every command.
            let src = dir.path().join("app/src");
            std::os::unix::fs::symlink(dir.path(), src).unwrap();
            assert_eq!(
                read_from(&dir, "app", &["src/main.ts"], None),
                Ok(WHOLE.clone())
            );
        }
    }

    #[test]
    fn a_kind_is_named_by_its_code() {
        let dir = project();
        let kind = |kind: &str| read_from(&dir, "app", &[], Some(kind));
        for code in ["text-undecided", "sink-value-dynamic", "fallback_unused"] {
            assert_eq!(kind(code), Ok(Scope::of(&[], Some(code))));
        }
        for (written, why, close) in [
            (
                "text-undecide",
                "it is not the code of a diagnostic. Did you mean text-undecided?",
                Some("text-undecided"),
            ),
            (
                "nothing like one",
                "it is not the code of a diagnostic.",
                None,
            ),
            (
                "module-unread",
                "only a build and the dev server look for it.",
                None,
            ),
        ] {
            let refused = kind(written).unwrap_err();
            assert_eq!(
                refused.message,
                format!("Can't use --kind {}: {why}", shell_word(written))
            );
            assert_eq!(refused.suggestion.as_deref(), close);
        }
    }

    #[test]
    fn it_holds_a_file_and_what_is_in_a_directory_and_nothing_beside_them() {
        let part = Scope::of(&["src/ui", "src/main.ts"], Some("page-text"));
        for (path, holds) in [
            ("src/ui/menu.ts", true),
            ("src/ui/more/menu.ts", true),
            ("src/main.ts", true),
            ("src/uid.ts", false),
            ("src/main.tsx", false),
            ("src", false),
        ] {
            assert_eq!(part.holds(path), holds, "{path}");
            assert!(WHOLE.holds(path));
        }
        // Its letters may be written another way than the file's name.
        assert!(Scope::of(&["src/caf\u{e9}"], None).holds("src/cafe\u{301}/a.ts"));
        assert!(part.has_kind("page-text") && !part.has_kind("text-undecided"));
        assert!(WHOLE.has_kind("text-undecided"));
    }

    #[test]
    fn a_sentence_names_the_first_paths_and_counts_the_rest() {
        let within = |paths: &[&str]| Scope::of(paths, None).within();
        assert_eq!(within(&[]), "");
        assert_eq!(within(&["a"]), " in a");
        assert_eq!(within(&["a", "b"]), " in a and b");
        assert_eq!(within(&["a", "b", "c", "d"]), " in a, b, c, and d");
        assert_eq!(
            within(&["a", "b", "c", "d", "e"]),
            " in a, b, c, and 2 more paths"
        );
    }

    #[test]
    fn a_document_says_what_it_was_made_from() {
        assert_eq!(
            Scope::of(&["src/ui"], Some("page-text")).json(),
            json!({ "path": ["src/ui"], "kind": "page-text" })
        );
        assert_eq!(WHOLE.json(), json!({ "path": [], "kind": null }));
    }
}
