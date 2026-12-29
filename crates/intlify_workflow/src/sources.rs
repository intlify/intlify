// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which files are source units, and their captured bytes.
//!
//! The units are the JavaScript and TypeScript files under the project's
//! `src` directory: `.ts` and `.mts` read as TypeScript modules, `.js` and
//! `.mjs` as JavaScript modules, and declaration files are left out. A unit is
//! named by the path of its file below the project root, such as
//! `src/routes/[id].ts`, with `/` between the directories on every system and
//! its letters in one spelling, so a moved file is another unit. A path that
//! holds a control character or a `\` names none, and two whose names are the
//! same in that spelling are not told apart everywhere; both are refused,
//! naming each such file, rather than given another name.
//!
//! Each file is read whole, under bounds, and frozen as one snapshot whose
//! revision is taken from its digest, so the same bytes always give the same
//! snapshot. Links and anything else that is not a regular file are refused
//! before they are opened, and hidden directories and `node_modules` are not
//! entered. A file the configuration's patterns exclude, such as a test, is
//! no unit, nor is anything in a directory they exclude whole; neither is
//! opened.

use std::collections::btree_map::{BTreeMap, Entry};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use intlify_authoring::explanation::Explanation;
use intlify_authoring::{IntegrityDigest, OwnerIdentity, SourceSnapshot, UnitName};
use intlify_authoring_js::{Grammar, JsLimitKind};
use intlify_shared_json::encoding::digest_bytes;

use crate::describe;
use crate::exclude::Exclude;
use crate::identity::{About, Warning};
use crate::names::{composed, spelled_out};
use crate::place::{on_one_line, Place};

/// The directory below the project root that holds the units.
pub const SOURCE_DIR: &str = "src";

/// What the warning of a module a build bundles and no analysis reads
/// means, and what to do about it.
pub const MODULE_UNREAD: Explanation = Explanation {
    code: "module-unread",
    meaning: "A module the application loads is not a source file Intlify reads, so its text is shown as written in every locale.",
    fix: "Move the module to a `.ts`, `.mts`, `.js` or `.mjs` file under `src` beside the configuration file, outside a hidden directory, that no pattern of `sources.exclude` matches, import it by the name of that file, and write its UI text with `intent()` from `intlify`, in its functions.",
};

/// The warning that the module at `path`, below the project root, is
/// bundled and not read as a source unit; `file` is the path of its file,
/// when the module is imported by another name, such as one in other
/// letters' case, and `pattern` the pattern of the configuration that
/// excludes it, when one does.
#[must_use]
pub fn module_unread(path: &str, file: Option<&str>, pattern: Option<&str>) -> Warning {
    let about: Vec<String> = file
        .map(|file| format!("its file is {file}"))
        .into_iter()
        .chain(pattern.map(|pattern| format!("excluded by \"{pattern}\"")))
        .collect();
    let place = Place {
        path: path.to_owned(),
        line: 1,
        column: 1,
        text: String::new(),
    };
    let about = (!about.is_empty()).then(|| About::Name(about.join(", ")));
    Warning::explained_by(place, &MODULE_UNREAD, about)
}

/// What a unit is, decided once from its file name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnitKind {
    /// A JavaScript or TypeScript module, read under its grammar.
    Script(Grammar),
}

impl UnitKind {
    /// The grammar the unit's snapshot names and its code is read under.
    #[must_use]
    pub const fn grammar(self) -> Grammar {
        match self {
            Self::Script(grammar) => grammar,
        }
    }
}

/// One captured unit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedUnit {
    /// The path below the project root, with `/` separators.
    pub path: String,
    /// What the unit is.
    pub kind: UnitKind,
    /// The captured bytes.
    pub bytes: Vec<u8>,
    /// The snapshot naming those bytes.
    pub snapshot: SourceSnapshot,
}

/// Inclusive bounds on what capturing takes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureLimits {
    /// The most units.
    pub units: usize,
    /// The largest unit.
    pub unit_bytes: u64,
    /// All units together.
    pub total_bytes: u64,
}

/// Why the sources cannot be captured.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureFailure {
    /// The file system refused an operation on this path.
    Io(PathBuf, io::ErrorKind),
    /// A link where a file or directory was expected.
    Link(PathBuf),
    /// A unit's path names something other than a regular file, such as a
    /// pipe.
    NotFile(PathBuf),
    /// Paths that cannot name a unit.
    UnitNames(Vec<String>),
    /// Paths that give one name to two units, each beside the other of it.
    SameUnits(Vec<(String, String)>),
    /// More units than the bound allows, which is this many.
    TooMany(usize),
    /// The unit at this path is larger than the bound allows, in bytes.
    UnitTooLarge(String, u64),
    /// The units are together larger than the bound allows, in bytes.
    AllTooLarge(u64),
}

impl fmt::Display for CaptureFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read {}: {kind}", path.display()),
            Self::Link(path) => write!(f, "{} is a link, which is not followed", path.display()),
            Self::NotFile(path) => write!(f, "{} is not a regular file", path.display()),
            Self::UnitNames(_) | Self::SameUnits(_) => {
                write!(f, "{}:", self.headline())?;
                for line in self.listed() {
                    write!(f, "\n  {line}")?;
                }
                Ok(())
            }
            Self::TooMany(units) => write!(
                f,
                "there are more than {units} source files, the most a project may have; {}",
                describe::way_past(JsLimitKind::Units)
            ),
            Self::UnitTooLarge(path, bytes) => write!(
                f,
                "{path} is larger than {}, the most a source file may be; {}",
                Bytes(*bytes),
                describe::way_past(JsLimitKind::UnitBytes)
            ),
            Self::AllTooLarge(bytes) => write!(
                f,
                "the source files are together larger than {}, the most they may be; {}",
                Bytes(*bytes),
                describe::way_past(JsLimitKind::TotalBytes)
            ),
        }
    }
}

impl CaptureFailure {
    /// What is wrong and what to do, without the files where
    /// [`Self::listed`] names them.
    pub(crate) fn headline(&self) -> String {
        match self {
            Self::UnitNames(paths) => {
                let (names, them) = if paths.len() == 1 {
                    ("the name of 1 source file holds", "it")
                } else {
                    ("the names of source files hold", "them")
                };
                format!("{names} a control character, a `\\`, or bytes that are not UTF-8, which the registry cannot keep; rename {them}")
            }
            Self::SameUnits(_) => "source files are named the same but for how a letter with a mark, such as `é`, is spelled, and some systems, such as macOS, keep only one of the two; rename one".to_owned(),
            other => other.to_string(),
        }
    }

    /// The paths of the files it is about, when there may be several.
    pub(crate) fn paths(&self) -> Vec<String> {
        match self {
            Self::UnitNames(paths) => paths.clone(),
            Self::SameUnits(pairs) => pairs
                .iter()
                .flat_map(|(one, other)| [one.clone(), other.clone()])
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The files it is about, a line for each, when there may be several.
    pub(crate) fn listed(&self) -> Vec<String> {
        match self {
            Self::UnitNames(paths) => paths.iter().map(|path| on_one_line(path)).collect(),
            Self::SameUnits(pairs) => pairs
                .iter()
                .map(|(one, other)| format!("{} and {}", spelled_out(one), spelled_out(other)))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// A number of bytes as a person reads it.
struct Bytes(u64);

impl fmt::Display for Bytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        const MEBIBYTE: u64 = 1024 * 1024;
        if self.0 > 0 && self.0.is_multiple_of(MEBIBYTE) {
            write!(f, "{} MiB", self.0 / MEBIBYTE)
        } else {
            write!(f, "{} bytes", self.0)
        }
    }
}

/// Capture every unit under `root`'s source directory for `owner`, in the
/// order of their names, but those `exclude` excludes. A project without the
/// directory has no units.
pub fn capture_sources(
    root: &Path,
    owner: &OwnerIdentity,
    limits: &CaptureLimits,
    exclude: &Exclude,
) -> Result<Vec<CapturedUnit>, CaptureFailure> {
    // What is excluded is not looked at, the source directory included.
    if exclude.excluded_by(SOURCE_DIR).is_some() {
        return Ok(Vec::new());
    }
    let mut files = Vec::new();
    let base = root.join(SOURCE_DIR);
    match fs::symlink_metadata(&base) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(CaptureFailure::Io(base, error.kind())),
        Ok(metadata) if metadata.file_type().is_symlink() => {
            return Err(CaptureFailure::Link(base))
        }
        Ok(_) => {
            let below = Relative {
                path: SOURCE_DIR.to_owned(),
                is_whole: true,
            };
            walk(&base, &below, exclude, &mut files)?;
        }
    }
    let named = named(files)?;
    if named.len() > limits.units {
        return Err(CaptureFailure::TooMany(limits.units));
    }
    let mut units = Vec::with_capacity(named.len());
    let mut total = 0_u64;
    for (unit, (path, kind)) in named {
        let Some(bytes) = read_bounded(&root.join(&path), limits.unit_bytes)? else {
            return Err(CaptureFailure::UnitTooLarge(path, limits.unit_bytes));
        };
        total += bytes.len() as u64;
        if total > limits.total_bytes {
            return Err(CaptureFailure::AllTooLarge(limits.total_bytes));
        }
        let snapshot = snapshot_of(owner, &unit, kind.grammar(), &bytes);
        units.push(CapturedUnit {
            path,
            kind,
            bytes,
            snapshot,
        });
    }
    Ok(units)
}

/// Each of `files`, its path and what it is, by the name of its unit.
fn named(
    files: Vec<(Relative, UnitKind)>,
) -> Result<BTreeMap<UnitName, (String, UnitKind)>, CaptureFailure> {
    let mut units: BTreeMap<UnitName, (String, UnitKind)> = BTreeMap::new();
    let mut unusable = Vec::new();
    let mut same = Vec::new();
    for (Relative { path, is_whole }, kind) in files {
        let unit = if is_whole { unit_of(&path) } else { None };
        let Some(unit) = unit else {
            unusable.push(path);
            continue;
        };
        match units.entry(unit) {
            Entry::Vacant(free) => {
                free.insert((path, kind));
            }
            Entry::Occupied(taken) => same.push((taken.get().0.clone(), path)),
        }
    }
    if !unusable.is_empty() {
        return Err(CaptureFailure::UnitNames(unusable));
    }
    if !same.is_empty() {
        return Err(CaptureFailure::SameUnits(same));
    }
    Ok(units)
}

/// The snapshot naming `bytes` as `unit`, at the revision its digest gives.
pub fn snapshot_of(
    owner: &OwnerIdentity,
    unit: &UnitName,
    grammar: Grammar,
    bytes: &[u8],
) -> SourceSnapshot {
    let digest = IntegrityDigest::from_hash(digest_bytes(bytes));
    // "sha256:" and the first 16 hex digits.
    let revision = &digest.as_str()[7..23];
    SourceSnapshot::new(
        owner.clone(),
        unit.as_str(),
        revision,
        grammar.identity(),
        bytes.len() as u64,
        digest.as_str(),
    )
    .expect("a name, hex digits and a digest make a snapshot")
}

/// The name of the unit whose file is at `path` below the project root, when
/// it can name one: that path in one spelling.
#[must_use]
pub fn unit_of(path: &str) -> Option<UnitName> {
    UnitName::new(&composed(path)).ok()
}

/// Where a file or a directory is, below the project root.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Relative {
    /// The path, with `/` separators.
    path: String,
    /// Whether that is the whole of it: the bytes of a name that are no text
    /// are not in it.
    is_whole: bool,
}

impl Relative {
    /// Where what is named `name` in this directory is.
    fn child(&self, name: &OsStr) -> Self {
        Self {
            path: format!("{}/{}", self.path, name.to_string_lossy()),
            is_whole: self.is_whole && name.to_str().is_some(),
        }
    }
}

/// Collect the unit files under `dir`, which is at `below`, but those
/// `exclude` excludes.
fn walk(
    dir: &Path,
    below: &Relative,
    exclude: &Exclude,
    files: &mut Vec<(Relative, UnitKind)>,
) -> Result<(), CaptureFailure> {
    let entries =
        fs::read_dir(dir).map_err(|error| CaptureFailure::Io(dir.to_owned(), error.kind()))?;
    let mut entries = entries
        .map(|entry| entry.map_err(|error| CaptureFailure::Io(dir.to_owned(), error.kind())))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let child = below.child(&name);
        let name = name.to_string_lossy();
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| CaptureFailure::Io(path.clone(), error.kind()))?;
        // What is excluded is not looked at, a link or a pipe included.
        if exclude.excluded_by(&child.path).is_some() {
            continue;
        }
        if file_type.is_symlink() {
            return Err(CaptureFailure::Link(path));
        } else if file_type.is_dir() {
            if !name.starts_with('.') && name != "node_modules" {
                walk(&path, &child, exclude, files)?;
            }
        } else if let Some(kind) = kind_of(&name) {
            // Opening a pipe could wait for a writer forever.
            if !file_type.is_file() {
                return Err(CaptureFailure::NotFile(path));
            }
            files.push((child, kind));
        }
    }
    Ok(())
}

/// What the file `name` is as a unit, when it is one.
pub(crate) fn kind_of(name: &str) -> Option<UnitKind> {
    let path = Path::new(name);
    // A declaration file, such as `types.d.ts`, holds no source.
    let declarations = Path::new(path.file_stem()?).extension() == Some("d".as_ref());
    match path.extension()?.to_str()? {
        "ts" | "mts" if !declarations => Some(UnitKind::Script(Grammar::TsModule)),
        "js" | "mjs" => Some(UnitKind::Script(Grammar::JsModule)),
        _ => None,
    }
}

/// The bytes of the file at `path`, unless it is larger than `max`.
fn read_bounded(path: &Path, max: u64) -> Result<Option<Vec<u8>>, CaptureFailure> {
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(max.saturating_add(1)).read_to_end(&mut bytes))
        .map_err(|error| CaptureFailure::Io(path.to_owned(), error.kind()))?;
    Ok((bytes.len() as u64 <= max).then_some(bytes))
}

#[cfg(test)]
mod tests {
    use intlify_authoring::OwnerKind;

    use super::*;

    const LIMITS: CaptureLimits = CaptureLimits {
        units: 16,
        unit_bytes: 1024,
        total_bytes: 4096,
    };

    fn owner() -> OwnerIdentity {
        OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap()
    }

    #[test]
    fn a_module_no_analysis_reads_is_warned_of_by_its_path() {
        let warning = module_unread("lib/banner.ts", None, None);
        assert!(warning.stops_a_check());
        assert_eq!(warning.place.to_string().trim_end(), "lib/banner.ts:1:1");
        assert_eq!(warning.reason, "module-unread");
        let explained = warning.explained.expect("an explanation");
        assert_eq!(explained.about, None);
        assert_eq!(explained.meaning, MODULE_UNREAD.meaning);
        assert_eq!(explained.fix, MODULE_UNREAD.fix);
    }

    #[test]
    fn a_module_says_the_name_of_its_file_and_the_pattern_that_excludes_it() {
        let warnings = [
            module_unread("src/Banner.ts", Some("src/banner.ts"), None),
            module_unread("src/demo.test.ts", None, Some("**/*.test.*")),
            module_unread("src/A.test.ts", Some("src/a.test.ts"), Some("src/**")),
        ];
        assert_eq!(
            crate::identity::grouped(&warnings),
            [format!(
                concat!(
                    "module-unread: {}\nfix: {}",
                    "\n  src/Banner.ts:1:1  (its file is src/banner.ts)",
                    "\n  src/demo.test.ts:1:1  (excluded by \"**/*.test.*\")",
                    "\n  src/A.test.ts:1:1  (its file is src/a.test.ts, excluded by \"src/**\")",
                ),
                MODULE_UNREAD.meaning, MODULE_UNREAD.fix
            )]
        );
    }

    fn write(root: &Path, path: &str, text: &str) {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn captured(root: &Path) -> Vec<(String, String, UnitKind)> {
        capture_sources(root, &owner(), &LIMITS, &Exclude::default())
            .unwrap()
            .into_iter()
            .map(|unit| {
                (
                    unit.snapshot.unit().as_str().to_owned(),
                    unit.path,
                    unit.kind,
                )
            })
            .collect()
    }

    #[test]
    fn the_shared_unit_paths_are_captured_exactly() {
        // The Vite integration reads the same table, so the two agree on
        // which files are units.
        let table: serde_json::Value = serde_json::from_str(include_str!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/fixtures/unit-paths.json"
        )))
        .unwrap();
        let rows: Vec<(&str, bool)> = table
            .as_array()
            .unwrap()
            .iter()
            .map(|row| {
                (
                    row["path"].as_str().unwrap(),
                    row["unit"].as_bool().unwrap(),
                )
            })
            .collect();
        let dir = tempfile::tempdir().unwrap();
        for (path, _) in &rows {
            write(dir.path(), path, "a\n");
        }
        let units: Vec<String> = captured(dir.path())
            .into_iter()
            .map(|(_, path, _)| path)
            .collect();
        let mut expected: Vec<String> = rows
            .into_iter()
            .filter(|(_, unit)| *unit)
            .map(|(path, _)| path.to_owned())
            .collect();
        expected.sort();
        assert_eq!(units, expected);
    }

    #[test]
    fn script_files_under_the_source_directory_are_the_units() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/app.ts", "a\n");
        write(root, "src/main.mts", "b\n");
        write(root, "src/legacy.js", "c\n");
        write(root, "src/lib/format.mjs", "d\n");
        write(root, "src/types.d.ts", "e\n");
        write(root, "src/style.css", "f\n");
        write(root, "src/.cache/x.ts", "g\n");
        write(root, "src/node_modules/y.ts", "h\n");
        write(root, "vite.config.ts", "i\n");
        assert_eq!(
            captured(root),
            [
                (
                    "src/app.ts".to_owned(),
                    "src/app.ts".to_owned(),
                    UnitKind::Script(Grammar::TsModule)
                ),
                (
                    "src/legacy.js".to_owned(),
                    "src/legacy.js".to_owned(),
                    UnitKind::Script(Grammar::JsModule)
                ),
                (
                    "src/lib/format.mjs".to_owned(),
                    "src/lib/format.mjs".to_owned(),
                    UnitKind::Script(Grammar::JsModule)
                ),
                (
                    "src/main.mts".to_owned(),
                    "src/main.mts".to_owned(),
                    UnitKind::Script(Grammar::TsModule)
                ),
            ]
        );
    }

    #[test]
    fn a_file_the_patterns_exclude_is_no_unit_and_is_not_looked_at() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(root, "src/app.ts", "a\n");
        write(root, "src/app.test.ts", "b\n");
        write(root, "src/lib/format.spec.mjs", "c\n");
        write(root, "src/__tests__/app.ts", "d\n");
        write(root, "src/lib/__mocks__/fetch.ts", "e\n");
        write(root, "src/lib/format.mjs", "f\n");
        let exclude = Exclude::new(
            [
                "**/*.test.*",
                "**/*.spec.*",
                "**/__tests__/**",
                "**/__mocks__/**",
            ]
            .map(|written| crate::exclude::Pattern::parse(written).unwrap())
            .to_vec(),
        );
        // A link in an excluded directory, which would be refused if it
        // were looked at, is not.
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("src/app.ts"), root.join("src/__tests__/link.ts"))
            .unwrap();
        let paths: Vec<String> = capture_sources(root, &owner(), &LIMITS, &exclude)
            .unwrap()
            .into_iter()
            .map(|unit| unit.path)
            .collect();
        assert_eq!(paths, ["src/app.ts", "src/lib/format.mjs"]);
        // A directory excluded whole is not even read: one that cannot be
        // read is no failure.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mocks = root.join("src/lib/__mocks__");
            fs::set_permissions(&mocks, fs::Permissions::from_mode(0o000)).unwrap();
            let read = capture_sources(root, &owner(), &LIMITS, &exclude);
            fs::set_permissions(&mocks, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(read.unwrap().len(), 2);
        }
        // Without the patterns, each is a unit.
        fs::remove_dir_all(root.join("src/__tests__")).unwrap();
        assert_eq!(
            capture_sources(root, &owner(), &LIMITS, &Exclude::default())
                .unwrap()
                .len(),
            5
        );
    }

    #[test]
    fn a_source_directory_excluded_whole_is_not_looked_at() {
        let dir = tempfile::tempdir().unwrap();
        // No directory, so reading it fails.
        fs::write(dir.path().join(SOURCE_DIR), "").unwrap();
        let read = |written: &str| {
            let exclude = Exclude::new(vec![crate::exclude::Pattern::parse(written).unwrap()]);
            capture_sources(dir.path(), &owner(), &LIMITS, &exclude)
        };
        for written in ["src", "src/**", "**", "s*"] {
            assert_eq!(read(written), Ok(Vec::new()), "{written}");
        }
        assert!(matches!(read("src/*"), Err(CaptureFailure::Io(..))));
    }

    #[test]
    fn what_a_pattern_matches_is_what_a_capture_leaves_out() {
        let dir = tempfile::tempdir().unwrap();
        // In the order of the names of their units.
        let files = [
            "src/app.ts",
            "src/legacy.ts",
            "src/legacy/banner.ts",
            "src/legacy/deep/old.ts",
            "src/lib/a.ts",
            "src/player.spec.parts/play.ts",
        ];
        for file in files {
            write(dir.path(), file, "a\n");
        }
        for written in [
            "src/legacy",
            "src/legacy/**",
            "**/legacy",
            "src/leg*",
            "**/*.spec.*",
            "src/*",
            "src/*/*",
            "src/*.ts",
            "src/lib/a.ts",
            "src",
            "lib",
        ] {
            let exclude = Exclude::new(vec![crate::exclude::Pattern::parse(written).unwrap()]);
            let read: Vec<String> = capture_sources(dir.path(), &owner(), &LIMITS, &exclude)
                .unwrap()
                .into_iter()
                .map(|unit| unit.path)
                .collect();
            let left: Vec<&str> = files
                .into_iter()
                .filter(|file| exclude.excluded_by(file).is_none())
                .collect();
            assert_eq!(read, left, "{written}");
        }
    }

    #[test]
    fn the_same_bytes_give_the_same_snapshot_and_other_bytes_another() {
        let unit = unit_of("src/app.ts").unwrap();
        let one = snapshot_of(&owner(), &unit, Grammar::TsModule, b"a\n");
        assert_eq!(one, snapshot_of(&owner(), &unit, Grammar::TsModule, b"a\n"));
        let other = snapshot_of(&owner(), &unit, Grammar::TsModule, b"b\n");
        assert_ne!(one.revision(), other.revision());
        assert!(one.verify(b"a\n").is_ok());
    }

    /// No file of such a name can be made on macOS.
    #[cfg(unix)]
    #[test]
    fn a_path_is_not_whole_below_a_name_that_is_no_text() {
        use std::os::unix::ffi::OsStrExt;

        let src = Relative {
            path: SOURCE_DIR.to_owned(),
            is_whole: true,
        };
        let whole = |path: &str, is_whole| Relative {
            path: path.to_owned(),
            is_whole,
        };
        assert_eq!(src.child(OsStr::new("lib")), whole("src/lib", true));
        let other = src.child(OsStr::from_bytes(b"men\xfc"));
        assert_eq!(other, whole("src/men\u{fffd}", false));
        assert_eq!(
            other.child(OsStr::new("app.ts")),
            whole("src/men\u{fffd}/app.ts", false)
        );
    }

    /// The names of the units `files` are, each a path and whether that is the
    /// whole of it.
    fn names(files: &[(&str, bool)]) -> Result<Vec<String>, CaptureFailure> {
        let files = files.iter().map(|(path, is_whole)| {
            let path = (*path).to_owned();
            let kind = UnitKind::Script(Grammar::TsModule);
            (
                Relative {
                    path,
                    is_whole: *is_whole,
                },
                kind,
            )
        });
        let units = named(files.collect())?;
        Ok(units.keys().map(|unit| unit.as_str().to_owned()).collect())
    }

    #[test]
    fn a_unit_is_named_by_the_path_of_its_file() {
        let dir = tempfile::tempdir().unwrap();
        // In the order of the names, which is that of their bytes.
        let files = [
            "src/$store.ts",
            "src/(shop)/cart.ts",
            "src/+page.ts",
            "src/App.ts",
            "src/[id].ts",
            "src/a b.ts",
            "src/a#b.ts",
            "src/a%20b.ts",
            "src/caf\u{e9}.ts",
            "src/components/UserMenu.ts",
            "src/it's, {all}; & = @ ~.ts",
            "src/\u{4fdd}\u{5b58}.ts",
        ];
        for file in files {
            write(dir.path(), file, "a\n");
        }
        let kind = UnitKind::Script(Grammar::TsModule);
        assert_eq!(
            captured(dir.path()),
            files.map(|file| (file.to_owned(), file.to_owned(), kind))
        );
    }

    #[test]
    fn a_directory_and_a_dot_in_a_name_are_two_things() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.b.ts", "a\n");
        write(dir.path(), "src/a/b.ts", "b\n");
        let units: Vec<String> = captured(dir.path())
            .into_iter()
            .map(|(unit, ..)| unit)
            .collect();
        assert_eq!(units, ["src/a.b.ts", "src/a/b.ts"]);
    }

    #[test]
    fn a_unit_is_named_in_one_spelling_and_its_file_is_read_by_its_own() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/cafe\u{301}.ts", "a\n");
        let [(unit, path, _)] = &captured(dir.path())[..] else {
            panic!("one unit");
        };
        assert_eq!(unit, "src/caf\u{e9}.ts");
        assert_eq!(path, "src/cafe\u{301}.ts");
    }

    #[test]
    fn each_file_whose_name_cannot_be_kept_is_named() {
        assert_eq!(
            names(&[
                ("src/a\\b.ts", true),
                ("src/app.ts", true),
                ("src/line\nbreak.ts", true),
                ("src/\u{fffd}.ts", false),
                ("src/\u{9b}2J.ts", true),
            ]),
            Err(CaptureFailure::UnitNames(
                [
                    "src/a\\b.ts",
                    "src/line\nbreak.ts",
                    "src/\u{fffd}.ts",
                    "src/\u{9b}2J.ts",
                ]
                .map(str::to_owned)
                .to_vec()
            ))
        );
        // The character that stands for what is no text may be written too.
        assert_eq!(
            names(&[("src/\u{fffd}.ts", true)]),
            Ok(vec!["src/\u{fffd}.ts".to_owned()])
        );
    }

    #[test]
    fn two_files_named_the_same_but_for_the_spelling_are_refused() {
        let (one, other) = ("src/caf\u{e9}.ts", "src/cafe\u{301}.ts");
        assert_eq!(
            names(&[(one, true), ("src/cafe.ts", true), (other, true)]),
            Err(CaptureFailure::SameUnits(vec![(
                one.to_owned(),
                other.to_owned()
            )]))
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_name_that_cannot_be_kept_is_refused_only_where_the_file_is_a_unit() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/app.ts", "a\n");
        write(dir.path(), "src/a\\b.svg", "b\n");
        write(dir.path(), "src/c\\d/e.css", "c\n");
        assert_eq!(captured(dir.path()).len(), 1);
        write(dir.path(), "src/c\\d/e.ts", "d\n");
        write(dir.path(), "src/f\ng.ts", "e\n");
        let failure =
            capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()).unwrap_err();
        assert_eq!(
            failure.to_string(),
            concat!(
                "the names of source files hold a control character, a `\\`, or bytes that are not UTF-8, which the registry cannot keep; rename them:",
                "\n  src/c\\d/e.ts\n  src/f\\ng.ts"
            )
        );
    }

    #[test]
    fn a_name_that_cannot_be_kept_is_told_with_what_to_do() {
        assert_eq!(
            CaptureFailure::UnitNames(vec!["src/a\u{7}.ts".to_owned()]).to_string(),
            concat!(
                "the name of 1 source file holds a control character, a `\\`, or bytes that are not UTF-8, which the registry cannot keep; rename it:",
                "\n  src/a\\x07.ts"
            )
        );
        assert_eq!(
            CaptureFailure::SameUnits(vec![(
                "src/caf\u{e9}.ts".to_owned(),
                "src/cafe\u{301}.ts".to_owned()
            )])
            .to_string(),
            concat!(
                "source files are named the same but for how a letter with a mark, such as `\u{e9}`, is spelled, and some systems, such as macOS, keep only one of the two; rename one:",
                "\n  src/caf\\u{e9}.ts and src/cafe\\u{301}.ts"
            )
        );
    }

    /// What capturing `files` under `src` gives, each of so many bytes.
    fn sized(files: &[(&str, usize)]) -> Result<usize, CaptureFailure> {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            write(dir.path(), &format!("src/{name}"), &"x".repeat(*bytes));
        }
        capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()).map(|units| units.len())
    }

    #[test]
    fn a_source_file_larger_than_the_bound_is_named() {
        assert_eq!(sized(&[("a.ts", 1024)]), Ok(1));
        assert_eq!(
            sized(&[("a.ts", 10), ("b.ts", 1025)]),
            Err(CaptureFailure::UnitTooLarge("src/b.ts".to_owned(), 1024))
        );
    }

    #[test]
    fn the_source_files_are_bounded_together() {
        let each = [("a.ts", 1024), ("b.ts", 1024), ("c.ts", 1024)];
        assert_eq!(sized(&[&each[..], &[("d.ts", 1024)]].concat()), Ok(4));
        assert_eq!(
            sized(&[&each[..], &[("d.ts", 1023), ("e.ts", 2)]].concat()),
            Err(CaptureFailure::AllTooLarge(4096))
        );
    }

    #[test]
    fn there_are_so_many_source_files_at_most() {
        let names: Vec<String> = (0..17).map(|index| format!("u{index}.ts")).collect();
        let files: Vec<(&str, usize)> = names.iter().map(|name| (name.as_str(), 1)).collect();
        assert_eq!(sized(&files[..16]), Ok(16));
        assert_eq!(sized(&files), Err(CaptureFailure::TooMany(16)));
    }

    #[test]
    fn the_largest_bounds_read_each_source_file_whole() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.ts", &"x".repeat(1000));
        let largest = CaptureLimits {
            units: 16,
            unit_bytes: u64::MAX,
            total_bytes: u64::MAX,
        };
        let units = capture_sources(dir.path(), &owner(), &largest, &Exclude::default()).unwrap();
        assert_eq!(units[0].bytes.len(), 1000);
    }

    #[test]
    fn a_bound_that_is_reached_is_said_in_full() {
        assert_eq!(
            CaptureFailure::TooMany(256).to_string(),
            "there are more than 256 source files, the most a project may have; put small modules together in one file, and leave out with `sources.exclude` the files that never reach the page, such as tests"
        );
        assert_eq!(
            CaptureFailure::UnitTooLarge("src/data.ts".to_owned(), 1024 * 1024).to_string(),
            "src/data.ts is larger than 1 MiB, the most a source file may be; split the file, or keep the data in it that no reader sees in a JSON file, which the analysis does not read"
        );
        assert_eq!(
            CaptureFailure::AllTooLarge(16 * 1024 * 1024).to_string(),
            "the source files are together larger than 16 MiB, the most they may be; keep data that no reader sees in JSON files, which the analysis does not read, and leave out with `sources.exclude` the files that never reach the page, such as tests"
        );
    }

    #[test]
    fn a_number_of_bytes_is_said_in_mebibytes_where_it_is_whole() {
        let said = [0, 1024, 1024 * 1024, 1024 * 1024 + 1, 3 * 1024 * 1024]
            .map(|bytes| Bytes(bytes).to_string());
        assert_eq!(
            said,
            ["0 bytes", "1024 bytes", "1 MiB", "1048577 bytes", "3 MiB"]
        );
    }

    #[test]
    fn a_project_without_sources_has_no_units() {
        let dir = tempfile::tempdir().unwrap();
        assert!(captured(dir.path()).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "elsewhere.ts", "a\n");
        fs::create_dir_all(dir.path().join("src")).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("elsewhere.ts"),
            dir.path().join("src/app.ts"),
        )
        .unwrap();
        assert!(matches!(
            capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()),
            Err(CaptureFailure::Link(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_named_like_a_unit_is_refused_without_being_opened() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/app.ts", "a\n");
        let pipe = dir.path().join("src/pipe.ts");
        let made = std::process::Command::new("mkfifo")
            .arg(&pipe)
            .status()
            .unwrap();
        assert!(made.success());
        assert_eq!(
            capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()),
            Err(CaptureFailure::NotFile(pipe))
        );
    }
}
