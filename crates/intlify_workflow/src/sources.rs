// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Which files are source units, and their captured bytes.
//!
//! The units are the JavaScript and TypeScript files under the project's
//! `src` directory: `.ts` and `.mts` read as TypeScript modules, `.js` and
//! `.mjs` as JavaScript modules, and declaration files are left out. A unit's
//! identity is its path below the project root with `/` written as `.`, so
//! `src/app.ts` is the unit `src.app.ts`; a path that cannot be written that
//! way is refused rather than renamed. The path only locates the bytes: a
//! moved file is another unit, unless both paths are written the same way,
//! as `src/a.b.ts` and `src/a/b.ts` are. Two such files at once are refused.
//!
//! Each file is read whole, under bounds, and frozen as one snapshot whose
//! revision is taken from its digest, so the same bytes always give the same
//! snapshot. Links and anything else that is not a regular file are refused
//! before they are opened, and hidden directories and `node_modules` are not
//! entered. A file the configuration's patterns exclude, such as a test, is
//! no unit, nor is anything in a directory they exclude whole; neither is
//! opened.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use intlify_authoring::explanation::Explanation;
use intlify_authoring::{IntegrityDigest, OwnerIdentity, SourceSnapshot, Token};
use intlify_authoring_js::{Grammar, JsLimitKind};
use intlify_shared_json::encoding::digest_bytes;

use crate::describe;
use crate::exclude::Exclude;
use crate::identity::{About, Warning};
use crate::place::Place;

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
    /// A path that cannot be written as a unit identity.
    UnitName(String),
    /// Two paths that give one unit identity.
    SameUnit(String, String),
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
            Self::UnitName(path) => write!(
                f,
                "{path} cannot name a source unit: use lowercase letters, digits, `.`, `_` and `-`"
            ),
            Self::SameUnit(first, second) => {
                write!(f, "{first} and {second} would be the same source unit")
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

/// Capture every unit under `root`'s source directory for `owner`, in unit
/// order, but those `exclude` excludes. A project without the directory has
/// no units.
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
        Ok(_) => walk(&base, SOURCE_DIR, exclude, &mut files)?,
    }
    let mut units = Vec::with_capacity(files.len());
    let mut total = 0_u64;
    for (path, kind) in files {
        if units.len() == limits.units {
            return Err(CaptureFailure::TooMany(limits.units));
        }
        let unit = unit_of(&path)?;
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
    units.sort_by(|left, right| left.snapshot.unit().cmp(right.snapshot.unit()));
    if let Some(pair) = units
        .windows(2)
        .find(|pair| pair[0].snapshot.unit() == pair[1].snapshot.unit())
    {
        return Err(CaptureFailure::SameUnit(
            pair[0].path.clone(),
            pair[1].path.clone(),
        ));
    }
    Ok(units)
}

/// The snapshot naming `bytes` as `unit`, at the revision its digest gives.
pub fn snapshot_of(
    owner: &OwnerIdentity,
    unit: &Token,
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
    .expect("a token, hex digits and a digest make a snapshot")
}

/// The unit identity a path below the project root gives.
pub fn unit_of(path: &str) -> Result<Token, CaptureFailure> {
    Token::new(&path.replace('/', ".")).map_err(|_| CaptureFailure::UnitName(path.to_owned()))
}

/// Collect the unit files under `dir`, whose path below the root is
/// `relative`, but those `exclude` excludes.
fn walk(
    dir: &Path,
    relative: &str,
    exclude: &Exclude,
    files: &mut Vec<(String, UnitKind)>,
) -> Result<(), CaptureFailure> {
    let entries =
        fs::read_dir(dir).map_err(|error| CaptureFailure::Io(dir.to_owned(), error.kind()))?;
    let mut entries = entries
        .map(|entry| entry.map_err(|error| CaptureFailure::Io(dir.to_owned(), error.kind())))
        .collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            return Err(CaptureFailure::UnitName(format!(
                "{relative}/{}",
                name.to_string_lossy()
            )));
        };
        let path = entry.path();
        let file_type = entry
            .file_type()
            .map_err(|error| CaptureFailure::Io(path.clone(), error.kind()))?;
        let child = format!("{relative}/{name}");
        // What is excluded is not looked at, a link or a pipe included.
        if exclude.excluded_by(&child).is_some() {
            continue;
        }
        if file_type.is_symlink() {
            return Err(CaptureFailure::Link(path));
        } else if file_type.is_dir() {
            if !name.starts_with('.') && name != "node_modules" {
                walk(&path, &child, exclude, files)?;
            }
        } else if let Some(kind) = kind_of(name) {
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
        expected.sort_by_key(|path| path.replace('/', "."));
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
                    "src.app.ts".to_owned(),
                    "src/app.ts".to_owned(),
                    UnitKind::Script(Grammar::TsModule)
                ),
                (
                    "src.legacy.js".to_owned(),
                    "src/legacy.js".to_owned(),
                    UnitKind::Script(Grammar::JsModule)
                ),
                (
                    "src.lib.format.mjs".to_owned(),
                    "src/lib/format.mjs".to_owned(),
                    UnitKind::Script(Grammar::JsModule)
                ),
                (
                    "src.main.mts".to_owned(),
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
            "src/legacy/banner.ts",
            "src/legacy/deep/old.ts",
            "src/legacy.ts",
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

    #[test]
    fn a_path_that_cannot_name_a_unit_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/App.ts", "a\n");
        assert_eq!(
            capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()),
            Err(CaptureFailure::UnitName("src/App.ts".to_owned()))
        );
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "src/a.b.ts", "a\n");
        write(dir.path(), "src/a/b.ts", "b\n");
        assert_eq!(
            capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()),
            Err(CaptureFailure::SameUnit(
                "src/a/b.ts".to_owned(),
                "src/a.b.ts".to_owned()
            ))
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
