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
//! left to settle there. `intlify defer` names what to put off by the same two,
//! and any page a build serves besides `index.html` too.

use std::ffi::OsStr;
use std::fs;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Value};

use intlify_sync::place_key;

use crate::args::closest;
use crate::config::ProjectConfig;
use crate::defer::Page;
use crate::diagnostics::codes;
use crate::fit::LINE;
use crate::html::{has_page, is_page, read_page_at, PAGE, PAGE_TEXT};
use crate::identity::{listing, option_words, shell_word};
use crate::names::{self, composed, Directories};
use crate::sources::{unit_of, unit_paths, MODULE_UNREAD};
use crate::text::echoed;

/// The most paths a sentence names.
const NAMED: usize = 3;

/// The part of a project a command lists.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Scope {
    /// Each file, or directory whose files are, in it, by its path below the
    /// project root; none where every file is.
    paths: Vec<String>,
    /// Whether paths were named, such as that of the root, which every file is
    /// in.
    named: bool,
    /// The code of the one kind of diagnostic in it; none where each is.
    kind: Option<String>,
    /// The place its list goes on from, as `path:line:column`; none where that
    /// starts at the first.
    from: Option<String>,
}

/// All of a project.
pub(crate) static WHOLE: Scope = Scope {
    paths: Vec::new(),
    named: false,
    kind: None,
    from: None,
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
    /// them, with its list `from` a place. `pages` are those it may name
    /// besides `index.html`. All of it, where the sources cannot be read: the
    /// command then says that, and lists nothing.
    pub(crate) fn read(
        paths: &[String],
        kind: Option<&str>,
        from: Option<&str>,
        dir: &Path,
        config_file: &Path,
        config: &ProjectConfig,
        pages: &[String],
    ) -> Result<Self, NoScope> {
        let mut scope = Self {
            paths: Vec::new(),
            named: !paths.is_empty(),
            kind: kind.map(kind_of).transpose()?,
            from: from.map(place_of).transpose()?,
        };
        if paths.is_empty() && from.is_none() {
            return Ok(scope);
        }
        let Ok(mut read) = unit_paths(&config.root, &config.exclude) else {
            return Ok(scope);
        };
        let config_name = config_file.file_name().and_then(OsStr::to_str);
        read.extend(config_name.map(str::to_owned));
        // One that cannot be read is told of too.
        if has_page(&config.root) {
            read.push(PAGE.to_owned());
        }
        read.extend_from_slice(pages);
        let bases = [config.root.as_path(), dir];
        if let Some(from) = &mut scope.from {
            // Its file may be gone since the list was made, which goes on from
            // where it was.
            let (path, line, column) = place_key(from);
            let path = named(path, bases, &read).or_else(|| gone(path, bases, &read));
            if let Some(path) = path.filter(|path| !path.is_empty()) {
                *from = format!("{path}:{line}:{column}");
            }
        }
        let mut is_whole = false;
        for path in paths {
            // A page that is a link has the name of the link.
            let page = page_at(path, bases).filter(|page| read.contains(page));
            let Some(found) = page.or_else(|| named(path, bases, &read)) else {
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

    /// The files at `paths`, each as a report writes it.
    pub(crate) fn files(paths: &[&str]) -> Self {
        Self {
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            named: true,
            kind: None,
            from: None,
        }
    }

    /// The part that `paths` and `kind` name, each as a report writes it.
    #[cfg(test)]
    pub(crate) fn of(paths: &[&str], kind: Option<&str>) -> Self {
        Self {
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            named: !paths.is_empty(),
            kind: kind.map(str::to_owned),
            from: None,
        }
    }

    /// The same part, with its list from the first of what is in it.
    pub(crate) fn without_start(&self) -> Self {
        Self {
            from: None,
            ..self.clone()
        }
    }

    /// The same part, with its list from `place`.
    #[cfg(test)]
    pub(crate) fn from(&self, place: &str) -> Self {
        Self {
            from: Some(place.to_owned()),
            ..self.clone()
        }
    }

    /// Whether every file and every kind is in it.
    pub(crate) fn is_whole(&self) -> bool {
        self.paths.is_empty() && self.kind.is_none()
    }

    /// Whether it may have a page of the project at `root` that only a build
    /// knows of, where it does not name that page itself.
    pub(crate) fn may_hold_a_page(&self, root: &Path) -> bool {
        let is_directory = |path: &String| names::found(root, path).is_dir();
        self.has_kind(PAGE_TEXT.code)
            && (self.paths.is_empty() || self.paths.iter().any(is_directory))
    }

    /// Whether a list is of each item in it, however many there are. One of a
    /// project that is asked for no part of it has the items a reader needs
    /// most.
    pub(crate) const fn lists_each(&self) -> bool {
        self.named
    }

    /// Whether the files at `paths`, below the project root, are all it names,
    /// for one kind of diagnostic or for each.
    pub(crate) fn is_of(&self, paths: &[&str]) -> bool {
        let names = |path: &&str| self.paths.iter().any(|own| own == path);
        self.paths.len() == paths.len() && paths.iter().all(names)
    }

    /// The code of the one kind of diagnostic in it, unless each is.
    pub(crate) fn kind(&self) -> Option<&str> {
        self.kind.as_deref()
    }

    /// The place its list goes on from, as `path:line:column`, unless that
    /// starts at the first.
    pub(crate) fn start(&self) -> Option<&str> {
        self.from.as_deref()
    }

    /// The options that name it again, but for where its list starts.
    pub(crate) fn words(&self) -> Vec<String> {
        let root = (self.named && self.paths.is_empty()).then_some(".");
        let paths = self.paths.iter().map(String::as_str).chain(root);
        let paths = paths.map(|path| option_words("--path", path));
        let kind = self.kind.iter().map(|kind| option_words("--kind", kind));
        paths.chain(kind).flatten().collect()
    }

    /// Whether the file at `path`, below the project root, is in it.
    pub(crate) fn holds(&self, path: &str) -> bool {
        self.paths.is_empty() || self.paths.iter().any(|within| is_in(path, within))
    }

    /// Whether the kind of diagnostic whose code is `code` is in it.
    pub(crate) fn has_kind(&self, code: &str) -> bool {
        self.kind.as_deref().is_none_or(|kind| kind == code)
    }

    /// The files it is about, after a space, to go inside a sentence, such as
    /// each of those a report counts something in; empty where every file is in
    /// it.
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
        match self.paths.len() {
            _ if shown.len() <= LINE => format!(" in {shown}"),
            1 => " in the path given".to_owned(),
            many => format!(" in the {many} paths given"),
        }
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

/// Each page of the project at `root` that `paths` name besides `index.html`,
/// for a command that runs in `dir`. Which of its pages a build serves is not
/// known here, so one that is asked for is taken for one of them.
pub(crate) fn pages(paths: &[String], root: &Path, dir: &Path) -> Result<Vec<Page>, NoScope> {
    const NO_NAME: &str = "its path holds a control character or a `\\`, which the record of what is deferred cannot keep; rename it";
    let mut directories = Directories::default();
    let mut pages: Vec<Page> = Vec::new();
    for given in paths {
        let Some(path) = page_at(given, [root, dir]) else {
            continue;
        };
        let read = if unit_of(&path).is_none() {
            Err(NO_NAME)
        } else if pages.iter().any(|page| page.path == path) {
            continue;
        } else {
            read_page_at(&mut directories, root, &path)
        };
        match read {
            Ok(None) => {}
            Ok(Some(source)) => pages.push(Page { path, source }),
            Err(why) => {
                let option = format!("Can't use --path {}", shell_word(&echoed(given)));
                return Err(NoScope::new(format!("{option}: {why}."), None));
            }
        }
    }
    Ok(pages)
}

/// The path, composed, of the page `given` names besides `index.html` below the
/// first of `bases`, the project root, looked for from each of them: as it is
/// written, and then in the directory that the file system finds it in; or,
/// where it differs from that in the case of its letters alone, as the file
/// system has it. A link to a page is one too, by the name of the link.
fn page_at(given: &str, bases: [&Path; 2]) -> Option<String> {
    let [root, _] = bases;
    let written = bases.map(|base| below(root, &base.join(given)));
    let real = fs::canonicalize(root).ok()?;
    let in_real = bases.into_iter().map(|base| {
        let path = base.join(given);
        let dir = fs::canonicalize(path.parent()?).ok()?;
        below(&real, &dir.join(path.file_name()?))
    });
    let spelled = |path: String| composed(&path).into_owned();
    let written = written.into_iter().chain(in_real).flatten().map(spelled);
    let is_there = |path: &String| is_page(path) && names::found(root, path).exists();
    let path = written.into_iter().find(is_there)?;
    let is_same = |real: &String| real.to_lowercase() == path.to_lowercase();
    let real = on_disk(given, bases).map(spelled).find(is_same);
    Some(real.unwrap_or(path)).filter(|path| path != PAGE)
}

/// The code `given` names a kind of diagnostic by.
fn kind_of(given: &str) -> Result<String, NoScope> {
    let shown = echoed(given);
    let shown = shell_word(&shown);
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

/// The place `given` names, such as `src/app.ts:3:25`; that of a whole file has
/// zeros for its line and column.
fn place_of(given: &str) -> Result<String, NoScope> {
    let mut parts = given.rsplitn(3, ':');
    let mut has_number = || {
        parts
            .next()
            .is_some_and(|part| part.parse::<usize>().is_ok())
    };
    let has_both = has_number() && has_number();
    if has_both && parts.next().is_some_and(|path| !path.is_empty()) {
        return Ok(given.to_owned());
    }
    let shown = echoed(given);
    let shown = shell_word(&shown);
    Err(NoScope::new(
        format!("Can't use --next {shown}: it is not a place, path:line:column."),
        None,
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

/// The path below the project root of the file that `given` named and that is
/// gone, as [`named`] would find it if it were there: the first in a directory
/// that holds one of the files `read`, or else the first of all.
fn gone(given: &str, bases: [&Path; 2], read: &[String]) -> Option<String> {
    let root = fs::canonicalize(bases[0]).ok()?;
    let paths = bases.map(|base| below(&root, &would_be(&base.join(given))?));
    let paths: Vec<String> = paths.into_iter().flatten().collect();
    let is_beside_one = |path: &&String| {
        let dir = path.rsplit_once('/').map_or("", |(dir, _)| dir);
        among(read, dir).is_some()
    };
    paths.iter().find(is_beside_one).or(paths.first()).cloned()
}

/// Where the file system finds `path`, or would if it were there: below where
/// it finds the nearest directory that `path` goes through.
fn would_be(path: &Path) -> Option<PathBuf> {
    path.ancestors().find_map(|dir| {
        let real = fs::canonicalize(dir).ok()?;
        Some(real.join(path.strip_prefix(dir).ok()?))
    })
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
    let option = format!("Can't use --path {}", shell_word(&echoed(given)));
    let is_there = |base: &&Path| {
        let at = base.join(given);
        // Its letters may be written another way than the file's name.
        let spelled = below(bases[0], &at).map(|path| names::found(bases[0], &composed(&path)));
        spelled.unwrap_or(at).symlink_metadata().is_ok()
    };
    let Some(base) = bases.into_iter().find(is_there) else {
        return NoScope::new(
            format!("{option}: there is no such file or directory."),
            below(bases[0], &bases[0].join(given)).and_then(|path| near(&path, read)),
        );
    };
    let named = below(bases[0], &base.join(given)).into_iter();
    let named: Vec<String> = named.chain(on_disk(given, bases)).collect();
    if named.is_empty() {
        return NoScope::new(
            format!("{option}: it is outside the project, which is the directory of the configuration file."),
            None,
        );
    }
    let mut named = named.iter();
    let excluded = named.find_map(|path| config.exclude.excluded_by(path));
    NoScope::new(
        match excluded {
            Some(pattern) => format!(
                "{option}: Intlify does not read it, as \"{}\" of sources.exclude matches it.",
                pattern.as_str()
            ),
            None => format!(
                "{option}: Intlify reads nothing there. It reads the .ts, .mts, .js, and .mjs files under src, {PAGE}, and each other page whose own path `intlify defer` was given; a build reads each page it serves."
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
        Scope::read(
            &paths,
            kind,
            None,
            &dir.path().join(cwd),
            &file,
            &config,
            &[],
        )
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

    #[test]
    fn a_path_that_names_a_file_from_both_is_the_one_from_the_configuration() {
        let dir = project();
        let other = dir.path().join("app/src/src/main.ts");
        fs::create_dir_all(other.parent().unwrap()).unwrap();
        fs::write(other, "").unwrap();
        for (written, named) in [
            ("src/main.ts", "src/main.ts"),
            ("./src/src/main.ts", "src/src/main.ts"),
            ("main.ts", "src/main.ts"),
        ] {
            assert_eq!(
                read_from(&dir, "app/src", &[written], None),
                Ok(Scope::of(&[named], None)),
                "{written}"
            );
        }
    }

    #[test]
    fn a_path_is_plain_without_what_leads_nowhere() {
        for (written, plain_one) in [
            ("a/b", "a/b"),
            ("./a", "a"),
            ("a/../b/./c", "b/c"),
            ("a/b/../../c", "c"),
            // What leads out of it is no name to take back.
            ("../a", "../a"),
            ("a/../../b", "../b"),
        ] {
            assert_eq!(plain(Path::new(written)), Path::new(plain_one), "{written}");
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

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_from_the_configuration_and_from_the_directory() {
        let dir = project();
        let link = |to: &str, at: &str| {
            std::os::unix::fs::symlink(dir.path().join(to), dir.path().join(at)).unwrap();
        };
        link("app", "linked");
        link("app/src/ui", "app/menus");
        let written_so = dir.path().join("app/src/menus/menu.ts");
        fs::create_dir_all(written_so.parent().unwrap()).unwrap();
        fs::write(written_so, "").unwrap();
        for (cwd, written, named) in [
            ("", "linked/src/main.ts", "src/main.ts"),
            ("", "menus/menu.ts", "src/ui/menu.ts"),
            ("app", "menus", "src/ui"),
            // What is there as it is written comes before where a link leads.
            ("app/src", "menus/menu.ts", "src/menus/menu.ts"),
        ] {
            assert_eq!(
                read_from(&dir, cwd, &[written], None),
                Ok(Scope::of(&[named], None)),
                "{written} in {cwd}"
            );
        }
        // A test is excluded wherever the link to it is.
        let why = "Intlify does not read it, as \"src/tests\" of sources.exclude matches it.";
        assert_eq!(
            read_from(&dir, "", &["linked/src/tests/menu.ts"], None)
                .unwrap_err()
                .message,
            format!("Can't use --path linked/src/tests/menu.ts: {why}")
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_path_below_a_project_that_a_link_leads_to_is_found() {
        let dir = project();
        std::os::unix::fs::symlink(dir.path().join("app"), dir.path().join("linked")).unwrap();
        let file = dir.path().join("linked/intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let there = dir.path().join("app/src/main.ts");
        let there = [there.to_str().unwrap().to_owned()];
        assert_eq!(
            Scope::read(&there, None, None, dir.path(), &file, &config, &[]),
            Ok(Scope::of(&["src/main.ts"], None))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_configuration_that_is_a_link_is_named_as_it_is_written() {
        let dir = project();
        let file = dir.path().join("app/intlify.config.json");
        let shared = dir.path().join("shared.json");
        fs::rename(&file, &shared).unwrap();
        std::os::unix::fs::symlink(shared, file).unwrap();
        for (cwd, written) in [
            ("app", "intlify.config.json"),
            ("app/src", "../intlify.config.json"),
        ] {
            assert_eq!(
                read_from(&dir, cwd, &[written], None),
                Ok(Scope::of(&["intlify.config.json"], None)),
                "{written} in {cwd}"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leads_nowhere_is_there_and_read_by_nothing() {
        let dir = project();
        for name in ["gone.ts", "gone.test.ts", "src/tests/lost.ts"] {
            std::os::unix::fs::symlink("nowhere", dir.path().join("app").join(name)).unwrap();
        }
        assert!(refused(&dir, "gone.ts")
            .0
            .starts_with("Can't use --path gone.ts: Intlify reads nothing there."));
        assert!(refused(&dir, "gone.test.ts")
            .0
            .starts_with("Can't use --path gone.test.ts: Intlify does not read it, as "));
        // What excludes it is about its path from the project, not from where
        // the command runs.
        assert_eq!(
            read_from(&dir, "app/src/tests", &["lost.ts"], None)
                .unwrap_err()
                .message,
            "Can't use --path lost.ts: Intlify does not read it, as \"src/tests\" of sources.exclude matches it."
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

    /// The pages besides `index.html` that `paths` name for a command that runs
    /// in the directory `cwd` of the project in `dir`.
    fn pages_from(
        dir: &tempfile::TempDir,
        cwd: &str,
        paths: &[&str],
    ) -> Result<Vec<Page>, NoScope> {
        let paths: Vec<String> = paths.iter().map(|path| (*path).to_owned()).collect();
        pages(&paths, &dir.path().join("app"), &dir.path().join(cwd))
    }

    /// The page at `path` with the text `source`.
    fn page(path: &str, source: &str) -> Page {
        Page {
            path: path.to_owned(),
            source: source.to_owned(),
        }
    }

    /// The project of [`project`] with two more pages.
    fn project_with_pages() -> tempfile::TempDir {
        let dir = project();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join("docs")).unwrap();
        fs::write(root.join("about.html"), "About").unwrap();
        fs::write(root.join("docs/guide.html"), "Guide").unwrap();
        dir
    }

    #[test]
    fn another_page_is_named_by_its_path_however_that_is_written() {
        let dir = project_with_pages();
        let about = || page("about.html", "About");
        let absolute = dir.path().join("app/about.html");
        for (cwd, written, named) in [
            ("app", "about.html", about()),
            ("app", "./docs/../about.html", about()),
            ("app", absolute.to_str().unwrap(), about()),
            ("", "app/about.html", about()),
            ("app/docs", "guide.html", page("docs/guide.html", "Guide")),
            // From the configuration first.
            ("app/docs", "about.html", about()),
        ] {
            assert_eq!(
                pages_from(&dir, cwd, &[written]),
                Ok(vec![named]),
                "{written} in {cwd}"
            );
        }
        // Each is one, however often it is named.
        assert_eq!(
            pages_from(
                &dir,
                "app",
                &["about.html", "docs/guide.html", "./about.html"]
            ),
            Ok(vec![about(), page("docs/guide.html", "Guide")])
        );
    }

    #[test]
    fn what_is_no_other_page_is_left_to_be_read_as_a_part_of_the_project() {
        let dir = project_with_pages();
        for written in ["index.html", "src/main.ts", "docs", "gone.html", "."] {
            assert_eq!(pages_from(&dir, "app", &[written]), Ok(vec![]), "{written}");
        }
    }

    #[test]
    fn a_page_that_cannot_be_read_is_refused_with_why() {
        let dir = project_with_pages();
        let root = dir.path().join("app");
        fs::write(root.join("bytes.html"), [0xff, 0xfe]).unwrap();
        fs::create_dir_all(root.join("folder.html")).unwrap();
        for (written, why) in [
            ("bytes.html", "it is not UTF-8 text"),
            ("folder.html", "it is not a regular file"),
        ] {
            assert_eq!(
                pages_from(&dir, "app", &["about.html", written]),
                Err(NoScope {
                    message: format!("Can't use --path {written}: {why}."),
                    suggestion: None,
                })
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_page_that_is_a_link_is_named_as_the_link_is() {
        let dir = project_with_pages();
        let root = dir.path().join("app");
        std::os::unix::fs::symlink("docs/guide.html", root.join("help.html")).unwrap();
        assert_eq!(
            pages_from(&dir, "app", &["help.html"]),
            Ok(vec![page("help.html", "Guide")])
        );
        // One to the page of the project is another page than that.
        std::os::unix::fs::symlink("index.html", root.join("home.html")).unwrap();
        assert_eq!(
            pages_from(&dir, "app", &["home.html"]),
            Ok(vec![page("home.html", "")])
        );
        // So is one in a directory that is a link.
        std::os::unix::fs::symlink("docs", root.join("help")).unwrap();
        assert_eq!(
            pages_from(&dir, "app", &["help/guide.html"]),
            Ok(vec![page("help/guide.html", "Guide")])
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_page_is_named_through_a_link_to_the_project_too() {
        let dir = project_with_pages();
        let root = dir.path().join("app");
        std::os::unix::fs::symlink("about.html", root.join("help.html")).unwrap();
        let linked = dir.path().join("linked");
        std::os::unix::fs::symlink("app", &linked).unwrap();
        for (written, named) in [
            ("about.html", page("about.html", "About")),
            ("docs/guide.html", page("docs/guide.html", "Guide")),
            ("docs/../about.html", page("about.html", "About")),
            // One that is a link there is that link still.
            ("help.html", page("help.html", "About")),
        ] {
            let written = linked.join(written);
            let written = written.to_str().unwrap();
            // And it is read as a part of the project by that name.
            let known = [named.path.as_str(), "about.html"];
            assert_eq!(
                read_with(&dir, written, &known),
                Ok(Scope::of(&known[..1], None))
            );
            assert_eq!(pages_from(&dir, "app", &[written]), Ok(vec![named]));
        }
        for written in ["index.html", "gone.html", "docs", ".."] {
            let written = linked.join(written);
            let written = written.to_str().unwrap();
            assert_eq!(pages_from(&dir, "app", &[written]), Ok(vec![]), "{written}");
        }
    }

    #[test]
    fn a_page_is_named_in_either_spelling_of_its_letters() {
        let (apart, composed) = ("e\u{301}te\u{301}.html", "\u{e9}t\u{e9}.html");
        for there in [apart, composed] {
            let dir = project_with_pages();
            fs::write(dir.path().join("app").join(there), "Menu").unwrap();
            for written in [&[apart][..], &[composed], &[apart, composed]] {
                assert_eq!(
                    pages_from(&dir, "app", written),
                    Ok(vec![page(composed, "Menu")]),
                    "{written:?} where there is {there:?}"
                );
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_page_in_another_case_is_named_as_the_file_system_has_it() {
        let dir = project_with_pages();
        assert_eq!(
            pages_from(&dir, "app", &["Docs/Guide.html"]),
            Ok(vec![page("docs/guide.html", "Guide")])
        );
        // With its letters composed, as they are in the record.
        fs::write(dir.path().join("app/E\u{301}te\u{301}.html"), "Menu").unwrap();
        assert_eq!(
            pages_from(&dir, "app", &["\u{e9}t\u{e9}.html"]),
            Ok(vec![page("\u{c9}t\u{e9}.html", "Menu")])
        );
        // So the page of the project is no other page in any case.
        assert_eq!(pages_from(&dir, "app", &["Index.html"]), Ok(vec![]));
    }

    /// The part of the project in `dir` that `path` names for a command that
    /// runs at its root and knows of `pages` besides `index.html`.
    fn read_with(dir: &tempfile::TempDir, path: &str, pages: &[&str]) -> Result<Scope, NoScope> {
        let root = dir.path().join("app");
        let file = root.join("intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let pages: Vec<String> = pages.iter().map(|page| (*page).to_owned()).collect();
        let paths = [path.to_owned()];
        Scope::read(&paths, None, None, &root, &file, &config, &pages)
    }

    #[test]
    fn a_page_a_command_knows_of_is_a_part_of_the_project() {
        let dir = project_with_pages();
        assert_eq!(
            read_with(&dir, "about.html", &["about.html"]),
            Ok(Scope::of(&["about.html"], None))
        );
        // Though it is there no more.
        assert_eq!(
            read_with(&dir, "./gone.html", &["gone.html"]),
            Ok(Scope::of(&["gone.html"], None))
        );
        assert!(read_with(&dir, "about.html", &[]).is_err());
    }

    #[test]
    fn a_page_that_has_the_path_of_another_in_the_other_spelling_is_refused() {
        let (apart, composed) = ("e\u{301}te\u{301}.html", "\u{e9}t\u{e9}.html");
        // For a command that runs at the root, and for one in a directory.
        for (runs_in, below) in [("app", ""), ("app/docs", "docs/")] {
            let dir = project_with_pages();
            let beside = dir.path().join(runs_in);
            fs::write(beside.join(apart), "Apart").unwrap();
            fs::write(beside.join(composed), "Composed").unwrap();
            // One file system tells the two apart, and another has one file.
            let has_two = fs::read_to_string(beside.join(apart)).unwrap() == "Apart";
            let the_one = [page(&format!("{below}{composed}"), "Composed")];
            for written in [apart, composed] {
                match pages_from(&dir, runs_in, &[written]) {
                    Ok(pages) if !has_two => assert_eq!(pages, the_one),
                    Err(refused) if has_two => {
                        let said = refused
                            .message
                            .contains(": another page has the same path but for");
                        assert!(said, "{}", refused.message);
                    }
                    other => panic!("{other:?} where there are two: {has_two}"),
                }
            }
        }
    }

    #[test]
    fn a_page_is_named_from_a_directory_that_has_another_of_the_name_given() {
        let (apart, composed) = ("e\u{301}te\u{301}.html", "\u{e9}t\u{e9}.html");
        for (at_root, in_docs) in [(apart, composed), (composed, apart)] {
            let dir = project_with_pages();
            let root = dir.path().join("app");
            fs::write(root.join(at_root), "Root").unwrap();
            fs::write(root.join("docs").join(in_docs), "Docs").unwrap();
            // That at the root comes first, in either spelling.
            for written in [apart, composed] {
                let named = pages_from(&dir, "app/docs", &[written]);
                assert_eq!(named, Ok(vec![page(composed, "Root")]), "{written:?}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_page_whose_path_the_record_cannot_keep_is_refused() {
        let dir = project_with_pages();
        for written in ["a\u{1b}[31m.html", "a\nb.html", r"a\b.html"] {
            fs::write(dir.path().join("app").join(written), "Menu").unwrap();
            let refused = pages_from(&dir, "app", &[written]).unwrap_err();
            let (_, why) = refused.message.split_once(": ").unwrap();
            assert!(
                why.starts_with("its path holds a control character"),
                "{why}"
            );
        }
    }

    #[test]
    fn several_paths_are_each_in_it_once_and_the_root_is_all_of_it() {
        let dir = project();
        assert_eq!(
            read_from(&dir, "app", &["src/ui", "src/main.ts", "./src/ui"], None),
            Ok(Scope::of(&["src/ui", "src/main.ts"], None))
        );
        assert_eq!(read_from(&dir, "app", &[], None), Ok(WHOLE.clone()));
        for all in [&["."][..], &["src/main.ts", "./"], &["./", "src/main.ts"]] {
            let root = read_from(&dir, "app", all, None).unwrap();
            assert!(root.is_whole() && root.holds("src/ui/menu.ts"));
            // Named, it has each item of a list, on whichever page.
            assert!(root.lists_each() && !WHOLE.lists_each());
            assert_eq!(root.words(), ["--path", "."]);
        }
        // One kind of all of it is not all of it.
        let kind = read_from(&dir, "app", &["."], Some("page-text")).unwrap();
        assert!(!kind.is_whole());
        assert_eq!(kind.words(), ["--path", ".", "--kind", "page-text"]);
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
    fn what_is_close_to_a_path_is_found_however_the_path_is_written() {
        let dir = project();
        for written in ["./src/mian.ts", "src/ui/../mian.ts", "src//./mian.ts"] {
            assert_eq!(
                refused(&dir, written).1.as_deref(),
                Some("src/main.ts"),
                "{written}"
            );
        }
        // So is one below a configuration that is named that way.
        let file = dir.path().join("app/src/../intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let written = ["src/mian.ts".to_owned()];
        let refused =
            Scope::read(&written, None, None, dir.path(), &file, &config, &[]).unwrap_err();
        assert_eq!(refused.suggestion.as_deref(), Some("src/main.ts"));
    }

    #[test]
    fn a_path_intlify_does_not_read_is_refused_with_why() {
        let dir = project();
        let nothing = "Intlify reads nothing there. It reads the .ts, .mts, .js, and .mjs files under src, index.html, and each other page whose own path `intlify defer` was given; a build reads each page it serves.";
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
            (
                "..",
                "it is outside the project, which is the directory of the configuration file.",
            ),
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
    fn what_is_not_read_is_there_in_either_spelling_of_its_letters() {
        let (apart, composed) = ("src/e\u{301}te\u{301}.css", "src/\u{e9}t\u{e9}.css");
        for there in [apart, composed] {
            let dir = project();
            fs::write(dir.path().join("app").join(there), "").unwrap();
            for written in [apart, composed] {
                let (why, _) = refused(&dir, written);
                assert!(why.contains(": Intlify reads nothing there."), "{why}");
            }
        }
    }

    #[test]
    fn a_page_that_cannot_be_read_is_named_as_its_warning_names_it() {
        let dir = project();
        let page = dir.path().join("app/index.html");
        let named = |dir: &tempfile::TempDir| read_from(dir, "app", &["index.html"], None);
        fs::write(&page, [0xff]).unwrap();
        assert_eq!(named(&dir), Ok(Scope::of(&["index.html"], None)));
        fs::remove_file(&page).unwrap();
        fs::create_dir(&page).unwrap();
        assert_eq!(named(&dir), Ok(Scope::of(&["index.html"], None)));
        fs::remove_dir(&page).unwrap();
        // One that is not there is not told of.
        assert_eq!(
            named(&dir).unwrap_err().message,
            "Can't use --path index.html: there is no such file or directory."
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_page_that_is_a_link_leading_nowhere_is_named_as_its_warning_names_it() {
        let dir = project();
        let page = dir.path().join("app/index.html");
        fs::remove_file(&page).unwrap();
        std::os::unix::fs::symlink("nowhere.html", &page).unwrap();
        assert_eq!(
            read_from(&dir, "app", &["index.html"], None),
            Ok(Scope::of(&["index.html"], None))
        );
    }

    #[test]
    fn why_a_path_is_not_read_is_looked_for_from_the_configuration_and_the_directory() {
        let dir = project();
        let nothing = "Intlify reads nothing there.";
        let excluded = "Intlify does not read it, as \"src/tests\" of sources.exclude matches it.";
        for (cwd, written, why) in [
            ("", "src/main.css", nothing),
            ("", "app/src/main.css", nothing),
            ("app/src", "main.css", nothing),
            ("", "src/tests/menu.ts", excluded),
            ("app/src", "tests/menu.ts", excluded),
        ] {
            let refused = read_from(&dir, cwd, &[written], None).unwrap_err();
            assert!(
                refused
                    .message
                    .starts_with(&format!("Can't use --path {written}: {why}")),
                "{}",
                refused.message
            );
        }
    }

    #[test]
    fn a_page_that_is_not_there_is_no_path_of_the_project() {
        let dir = project();
        fs::remove_file(dir.path().join("app/index.html")).unwrap();
        assert_eq!(
            refused(&dir, "index.html"),
            (
                "Can't use --path index.html: there is no such file or directory.".to_owned(),
                None
            )
        );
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
            let all = read_from(&dir, "app", &["src/main.ts"], None).unwrap();
            assert!(all.is_whole());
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
    fn a_kind_that_an_example_of_a_command_names_is_one() {
        let examples = crate::table::COMMANDS.iter().flat_map(|of| of.examples);
        let kinds: Vec<&str> = examples
            .filter_map(|example| example.split_once(" --kind "))
            .map(|(_, after)| after.split(' ').next().unwrap())
            .collect();
        assert!(!kinds.is_empty());
        for kind in kinds {
            assert_eq!(kind_of(kind).as_deref(), Ok(kind));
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
    fn a_directory_holds_a_file_however_each_spells_its_letters() {
        let (one, other) = ("src/caf\u{e9}", "src/cafe\u{301}");
        for (within, path) in [(one, other), (other, one), (other, other)] {
            assert!(Scope::of(&[within], None).holds(&format!("{path}/a.ts")));
        }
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
        // A report says it more than once, so what takes more than a line of it
        // is counted.
        let long = "d".repeat(LINE);
        assert_eq!(within(&[&long]), format!(" in {long}"));
        assert_eq!(within(&[&format!("{long}d")]), " in the path given");
        assert_eq!(within(&["a", &long]), " in the 2 paths given");
        assert_eq!(
            within(&["a", "b", &long, "c", "d"]),
            " in the 5 paths given"
        );
        assert_eq!(
            within(&["a", "b", "c", "d", &long]),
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

    #[test]
    fn a_list_goes_on_from_a_place_as_a_report_writes_it() {
        let dir = project();
        let file = dir.path().join("app/intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let from =
            |place: &str| Scope::read(&[], None, Some(place), dir.path(), &file, &config, &[]);
        for place in [
            // Its file may be there no more.
            "src/app.ts:3:25",
            "src/main.ts:3:25",
            // A diagnostic about a whole file is at no line of it.
            "src/app.ts:0:0",
            // A path may hold what comes before a line.
            "src/a:1.ts:3:25",
        ] {
            assert_eq!(from(place).unwrap().start(), Some(place));
        }
        // Its path is read as one of the part is, here from beside the project.
        for written in ["./src/main.ts:3:25", "app/src/main.ts:3:25"] {
            let from = from(written).unwrap();
            assert_eq!(from.start(), Some("src/main.ts:3:25"), "{written}");
            assert!(from.is_whole() && !from.lists_each());
        }
        for written in [
            "src/app.ts",
            "src/app.ts:3",
            "src/app.ts:3:",
            "src/app.ts:x:25",
            ":3:25",
            "3:25",
            "",
        ] {
            assert_eq!(
                from(written).unwrap_err(),
                NoScope {
                    message: format!(
                        "Can't use --next {}: it is not a place, path:line:column.",
                        shell_word(written)
                    ),
                    suggestion: None,
                }
            );
        }
        assert_eq!(WHOLE.start(), None);
    }

    /// Where the list goes on that a command, run in the directory `cwd` of
    /// `dir` for the project in its directory `app`, was told to start `from`.
    fn started(dir: &tempfile::TempDir, app: &str, cwd: &str, from: &str) -> String {
        let file = dir.path().join(app).join("intlify.config.json");
        let config = read_config(&file, None).unwrap();
        let scope = Scope::read(
            &[],
            None,
            Some(from),
            &dir.path().join(cwd),
            &file,
            &config,
            &[],
        );
        scope.unwrap().start().unwrap().to_owned()
    }

    #[test]
    fn a_list_goes_on_from_a_file_that_is_gone_however_it_is_written() {
        let dir = project();
        let absolute = |path: &str| dir.path().join(path).to_str().unwrap().to_owned();
        for (cwd, written, path) in [
            ("app", "src/ui/gone.ts".to_owned(), "src/ui/gone.ts"),
            ("app", "./src/ui/gone.ts".to_owned(), "src/ui/gone.ts"),
            ("app", absolute("app/src/ui/gone.ts"), "src/ui/gone.ts"),
            ("", "app/src/ui/gone.ts".to_owned(), "src/ui/gone.ts"),
            ("app/src/ui", "../gone.ts".to_owned(), "src/gone.ts"),
            // So is one whose directory is gone as well.
            ("app", absolute("app/src/old/gone.ts"), "src/old/gone.ts"),
            ("app/src", "src/old/gone.ts".to_owned(), "src/old/gone.ts"),
            // A report writes a path from the project.
            ("app/src", "src/gone.ts".to_owned(), "src/gone.ts"),
            ("app/src", "gone.html".to_owned(), "gone.html"),
        ] {
            assert_eq!(
                started(&dir, "app", cwd, &format!("{written}:3:25")),
                format!("{path}:3:25"),
                "{written} in {cwd}"
            );
        }
        // One outside the project is before all that is in it.
        let outside = absolute("other/gone.ts:3:25");
        assert_eq!(started(&dir, "app", "app", &outside), outside);
    }

    #[test]
    fn a_list_goes_on_from_the_page_that_is_gone() {
        let dir = project();
        fs::remove_file(dir.path().join("app/index.html")).unwrap();
        for cwd in ["app", "app/src", ""] {
            assert_eq!(
                started(&dir, "app", cwd, "index.html:4:2"),
                "index.html:4:2"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_list_goes_on_from_a_file_that_is_gone_through_a_link() {
        let dir = project();
        std::os::unix::fs::symlink(dir.path().join("app"), dir.path().join("linked")).unwrap();
        let absolute = |app: &str| {
            let path = dir.path().join(app).join("src/ui/gone.ts:3:25");
            path.to_str().unwrap().to_owned()
        };
        for (app, cwd, written) in [
            ("app", "app", absolute("linked")),
            ("app", "", "linked/src/ui/gone.ts:3:25".to_owned()),
            ("linked", "app", absolute("app")),
        ] {
            assert_eq!(started(&dir, app, cwd, &written), "src/ui/gone.ts:3:25");
        }
    }

    #[test]
    fn it_is_named_again_without_where_its_list_started() {
        let scope = Scope::of(&["src/ui", "-a.ts"], Some("page-text")).from("src/ui/b.ts:1:1");
        assert_eq!(
            scope.words(),
            ["--path", "src/ui", "--path=-a.ts", "--kind", "page-text"]
        );
        assert!(WHOLE.words().is_empty());
        // What starts later is of the same part.
        assert!(WHOLE.from("src/ui/b.ts:1:1").is_whole());
    }
}
