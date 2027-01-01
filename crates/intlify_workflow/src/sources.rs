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

use std::cmp::Reverse;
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
use crate::fit::{fitted_in, Form, FAILED};
use crate::identity::{About, Warning};
use crate::limits::Bytes;
use crate::names::{composed, spelled_out};
use crate::place::{on_one_line, Place};
use crate::text::{self, SHOWN};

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
    /// More units than the bound allows.
    TooMany {
        /// How many there are.
        found: usize,
        /// The bound.
        most: usize,
        /// The directories that hold the most, each with how many.
        within: Vec<(String, usize)>,
    },
    /// Units larger than the bound allows.
    UnitsTooLarge {
        /// The path of each, with its size in bytes.
        units: Vec<(String, u64)>,
        /// The bound, in bytes.
        most: u64,
    },
    /// The units are together larger than the bound allows.
    AllTooLarge {
        /// How large they are together, in bytes.
        found: u64,
        /// The bound, in bytes.
        most: u64,
        /// The largest of them, each with its size in bytes.
        largest: Vec<(String, u64)>,
    },
}

/// How many directories or files are named where they are the most of what is
/// over a bound: as many as a report shows with a line for the others.
const NAMED: usize = SHOWN - 1;

impl fmt::Display for CaptureFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(path, kind) => write!(f, "cannot read {}: {kind}", path.display()),
            Self::Link(path) => write!(f, "{} is a link, which is not followed", path.display()),
            Self::NotFile(path) => write!(f, "{} is not a regular file", path.display()),
            _ => f.write_str(&fitted_in(FAILED, 0, 0, |form| self.text(form))),
        }
    }
}

impl CaptureFailure {
    /// The failure as a report in `form` says it: what is wrong and what to
    /// do, then the files it is about, when there may be several.
    pub(crate) fn text(&self, form: Form) -> String {
        match self {
            Self::Io(..) | Self::Link(_) | Self::NotFile(_) => self.to_string(),
            _ => text::below(
                &format!("{}:", self.headline()),
                &text::listed(&self.listed(), form),
            ),
        }
    }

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
            Self::TooMany { found, most, .. } => format!(
                "there are {found} source files, and a project may have {most}; {}",
                describe::way_past(JsLimitKind::Units)
            ),
            Self::UnitsTooLarge { units, most } => {
                let files = match units.len() {
                    1 => "1 source file is".to_owned(),
                    count => format!("{count} source files are"),
                };
                format!(
                    "{files} larger than {}, the most one may be; {}",
                    Bytes(*most),
                    describe::way_past(JsLimitKind::UnitBytes)
                )
            }
            Self::AllTooLarge { found, most, .. } => format!(
                "the source files are together {}, and may be {}; {}",
                Bytes(*found),
                Bytes(*most),
                describe::way_past(JsLimitKind::TotalBytes)
            ),
            Self::Io(..) | Self::Link(_) | Self::NotFile(_) => self.to_string(),
        }
    }

    /// The paths of the files it is about, when there may be several, or of
    /// the directories that hold them where they are too many to name.
    pub(crate) fn paths(&self) -> Vec<String> {
        match self {
            Self::UnitNames(paths) => paths.clone(),
            Self::SameUnits(pairs) => pairs
                .iter()
                .flat_map(|(one, other)| [one.clone(), other.clone()])
                .collect(),
            Self::TooMany { within, .. } => within.iter().map(|(path, _)| path.clone()).collect(),
            Self::UnitsTooLarge { units: files, .. } | Self::AllTooLarge { largest: files, .. } => {
                files.iter().map(|(path, _)| path.clone()).collect()
            }
            Self::Io(..) | Self::Link(_) | Self::NotFile(_) => Vec::new(),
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
            Self::TooMany { found, within, .. } => {
                let rest = found - within.iter().map(|(_, files)| files).sum::<usize>();
                let mut lines: Vec<String> = within
                    .iter()
                    .map(|(path, files)| format!("{path} ({files} files)"))
                    .collect();
                if rest > 0 {
                    lines.push(format!("elsewhere ({rest} files)"));
                }
                lines
            }
            Self::UnitsTooLarge { units, .. } => with_sizes(units),
            Self::AllTooLarge { found, largest, .. } => {
                let rest = found - largest.iter().map(|(_, bytes)| bytes).sum::<u64>();
                let mut lines = with_sizes(largest);
                if rest > 0 {
                    lines.push(format!("the others ({})", Bytes(rest)));
                }
                lines
            }
            Self::Io(..) | Self::Link(_) | Self::NotFile(_) => Vec::new(),
        }
    }
}

/// Each of `files`, a line for each, with its size.
fn with_sizes(files: &[(String, u64)]) -> Vec<String> {
    files
        .iter()
        .map(|(path, bytes)| format!("{path} ({})", Bytes(*bytes)))
        .collect()
}

/// The path of each unit [`capture_sources`] captures, without reading it.
pub(crate) fn unit_paths(root: &Path, exclude: &Exclude) -> Result<Vec<String>, CaptureFailure> {
    let units = named(unit_files(root, exclude)?)?;
    Ok(units.into_values().map(|(path, _)| path).collect())
}

/// The files under `root`'s source directory that are units, but those
/// `exclude` excludes.
fn unit_files(root: &Path, exclude: &Exclude) -> Result<Vec<(Relative, UnitKind)>, CaptureFailure> {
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
    Ok(files)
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
    let named = named(unit_files(root, exclude)?)?;
    if named.len() > limits.units {
        let paths: Vec<&str> = named.values().map(|(path, _)| path.as_str()).collect();
        return Err(CaptureFailure::TooMany {
            found: named.len(),
            most: limits.units,
            within: fullest(&paths),
        });
    }
    let mut units = Vec::with_capacity(named.len());
    let mut sizes = Vec::with_capacity(named.len());
    let mut too_large = Vec::new();
    let mut found = 0_u64;
    for (unit, (path, kind)) in named {
        let bytes = match read_bounded(&root.join(&path), limits.unit_bytes)? {
            Ok(bytes) => bytes,
            Err(size) => {
                too_large.push((path, size));
                continue;
            }
        };
        let size = bytes.len() as u64;
        found += size;
        sizes.push((path.clone(), size));
        // Past a bound the rest are looked at only to say which they are.
        if too_large.is_empty() && found <= limits.total_bytes {
            let snapshot = snapshot_of(owner, &unit, kind.grammar(), &bytes);
            units.push(CapturedUnit {
                path,
                kind,
                bytes,
                snapshot,
            });
        }
    }
    if !too_large.is_empty() {
        return Err(CaptureFailure::UnitsTooLarge {
            units: too_large,
            most: limits.unit_bytes,
        });
    }
    if found > limits.total_bytes {
        sizes.sort_by_key(|(_, size)| Reverse(*size));
        sizes.truncate(NAMED);
        return Err(CaptureFailure::AllTooLarge {
            found,
            most: limits.total_bytes,
            largest: sizes,
        });
    }
    Ok(units)
}

/// The directories that hold the most of the files at `paths`, each with how
/// many: those side by side where the files first part, rather than one that
/// holds them all.
fn fullest(paths: &[&str]) -> Vec<(String, usize)> {
    let mut dir = SOURCE_DIR;
    loop {
        let mut held: BTreeMap<&str, usize> = BTreeMap::new();
        for path in paths {
            let name = dir.len() + 1;
            let below = path[name..].find('/').map(|end| &path[..name + end]);
            *held.entry(below.unwrap_or(dir)).or_default() += 1;
        }
        match held.first_key_value() {
            Some((&only, _)) if held.len() == 1 && only != dir => dir = only,
            _ => {
                let mut held: Vec<_> = held.into_iter().collect();
                held.sort_by_key(|(_, files)| Reverse(*files));
                held.truncate(NAMED);
                return held
                    .into_iter()
                    .map(|(dir, files)| (dir.to_owned(), files))
                    .collect();
            }
        }
    }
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

/// The bytes of the file at `path`, or how many it has where that is more
/// than `max`.
fn read_bounded(path: &Path, max: u64) -> Result<Result<Vec<u8>, u64>, CaptureFailure> {
    let refused = |error: io::Error| CaptureFailure::Io(path.to_owned(), error.kind());
    let mut file = fs::File::open(path).map_err(refused)?;
    let mut bytes = Vec::new();
    (&mut file)
        .take(max.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(refused)?;
    let read = bytes.len() as u64;
    if read <= max {
        return Ok(Ok(bytes));
    }
    // It may have been cut since, but more than `max` was read of it.
    let size = file.metadata().map_err(refused)?.len();
    Ok(Err(size.max(read)))
}

#[cfg(test)]
mod tests {
    use intlify_authoring::OwnerKind;

    use super::*;
    use crate::fit::Lists;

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
            crate::kinds::kinds(&warnings)
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>(),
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

    #[test]
    fn a_path_that_cannot_be_read_is_told_in_one_sentence() {
        let short = Form {
            lists: Lists::First(1),
            ..Form::WHOLE
        };
        for (failure, said) in [
            (
                CaptureFailure::Io("src".into(), io::ErrorKind::PermissionDenied),
                "cannot read src: permission denied",
            ),
            (
                CaptureFailure::Link("src".into()),
                "src is a link, which is not followed",
            ),
            (
                CaptureFailure::NotFile("src/a.ts".into()),
                "src/a.ts is not a regular file",
            ),
        ] {
            assert_eq!(failure.to_string(), said);
            assert_eq!(failure.text(Form::WHOLE), said);
            assert_eq!(failure.text(short), said);
        }
    }

    #[test]
    fn the_first_of_very_many_names_that_cannot_be_kept_are_told() {
        let name = |n: usize| format!("src/{n}\\{}.ts", "a".repeat(60));
        let said = |count| CaptureFailure::UnitNames((0..count).map(name).collect()).to_string();
        assert_eq!(said(100).lines().count(), 101);
        let many = said(300);
        let lines: Vec<&str> = many.lines().skip(1).collect();
        let first: Vec<String> = (0..5).map(|n| format!("  {}", name(n))).collect();
        assert_eq!(lines[..5], first);
        assert_eq!(lines[5..], ["  and 295 more"]);
    }

    #[test]
    fn as_many_names_that_cannot_be_kept_are_told_as_a_failure_has_room_for() {
        let name = |n: usize| format!("src/{n}\\{}.ts", "a".repeat(20));
        let said = |count| CaptureFailure::UnitNames((0..count).map(name).collect()).to_string();
        let whole = |count: &usize| !said(*count).ends_with(" more");
        let most = (1..1_000).take_while(whole).last().unwrap();
        let len = said(most).len();
        assert!((FAILED - 100..=FAILED).contains(&len), "{len}");
    }

    /// What capturing `files` under `src` gives, each of so many bytes.
    fn sized(files: &[(&str, usize)]) -> Result<usize, CaptureFailure> {
        let dir = tempfile::tempdir().unwrap();
        for (name, bytes) in files {
            write(dir.path(), &format!("src/{name}"), &"x".repeat(*bytes));
        }
        capture_sources(dir.path(), &owner(), &LIMITS, &Exclude::default()).map(|units| units.len())
    }

    /// Each of `named` as a failure names it.
    fn named_with<T: Copy>(named: &[(&str, T)]) -> Vec<(String, T)> {
        named
            .iter()
            .map(|(path, held)| ((*path).to_owned(), *held))
            .collect()
    }

    #[test]
    fn each_source_file_larger_than_the_bound_is_named_with_its_size() {
        assert_eq!(sized(&[("a.ts", 1024)]), Ok(1));
        assert_eq!(
            sized(&[("a.ts", 10), ("b.ts", 1025)]),
            Err(CaptureFailure::UnitsTooLarge {
                units: named_with(&[("src/b.ts", 1025)]),
                most: 1024
            })
        );
        let several = sized(&[("a.ts", 9000), ("b.ts", 1024), ("c/d.ts", 5000)]).unwrap_err();
        assert_eq!(
            several,
            CaptureFailure::UnitsTooLarge {
                units: named_with(&[("src/a.ts", 9000), ("src/c/d.ts", 5000)]),
                most: 1024
            }
        );
        assert_eq!(several.paths(), ["src/a.ts", "src/c/d.ts"]);
        // And before how large the others are together.
        let others: Vec<String> = (0..5).map(|index| format!("u{index}.ts")).collect();
        let mut files: Vec<(&str, usize)> =
            others.iter().map(|name| (name.as_str(), 1024)).collect();
        files.push(("z.ts", 1025));
        assert_eq!(
            sized(&files),
            Err(CaptureFailure::UnitsTooLarge {
                units: named_with(&[("src/z.ts", 1025)]),
                most: 1024
            })
        );
    }

    #[test]
    fn the_source_files_are_bounded_together() {
        let each = [("a.ts", 1024), ("b.ts", 1000), ("c.ts", 1024)];
        let whole = [("d.ts", 1024), ("e.ts", 24)];
        assert_eq!(sized(&[&each[..], &whole].concat()), Ok(5));
        let rest = [("d.ts", 1023), ("e.ts", 20), ("f.ts", 2), ("g.ts", 4)];
        assert_eq!(
            sized(&[&each[..], &rest].concat()),
            Err(CaptureFailure::AllTooLarge {
                found: 4097,
                most: 4096,
                largest: named_with(&[
                    ("src/a.ts", 1024),
                    ("src/c.ts", 1024),
                    ("src/d.ts", 1023),
                    ("src/b.ts", 1000),
                ])
            })
        );
    }

    #[test]
    fn there_are_so_many_source_files_at_most() {
        let names: Vec<String> = (0..19).map(|index| format!("u{index}.ts")).collect();
        let files: Vec<(&str, usize)> = names.iter().map(|name| (name.as_str(), 1)).collect();
        assert_eq!(sized(&files[..16]), Ok(16));
        for found in [17, 19] {
            assert_eq!(
                sized(&files[..found]),
                Err(CaptureFailure::TooMany {
                    found,
                    most: 16,
                    within: named_with(&[("src", found)])
                })
            );
        }
    }

    #[test]
    fn the_directories_that_hold_the_most_files_are_named_where_they_part() {
        assert_eq!(
            fullest(&["src/a/x.ts", "src/b.ts", "src/c/x.ts", "src/c/y/z.ts"]),
            named_with(&[("src/c", 2), ("src", 1), ("src/a", 1)])
        );
        // Those that hold them all are gone through.
        assert_eq!(
            fullest(&[
                "src/app/lib/a/x.ts",
                "src/app/lib/b/x.ts",
                "src/app/lib/b/y.ts"
            ]),
            named_with(&[("src/app/lib/b", 2), ("src/app/lib/a", 1)])
        );
        assert_eq!(
            fullest(&["src/app/x.ts", "src/app/y.ts"]),
            named_with(&[("src/app", 2)])
        );
        let many: Vec<String> = (0..9).map(|index| format!("src/{index}/a.ts")).collect();
        let many: Vec<&str> = many.iter().map(String::as_str).collect();
        assert_eq!(fullest(&many).len(), 4);
    }

    #[test]
    fn a_report_shows_all_that_is_said_of_what_is_over_a_bound() {
        let names: Vec<String> = (0..17).map(|index| format!("{index}/a.ts")).collect();
        let files: Vec<(&str, usize)> = names.iter().map(|name| (name.as_str(), 1)).collect();
        let too_many = sized(&files).unwrap_err().listed();
        assert_eq!(too_many.last().unwrap(), "elsewhere (13 files)");
        assert!(too_many.len() <= SHOWN, "{too_many:?}");
        let files: Vec<(&str, usize)> = names[..9].iter().map(|name| (&**name, 500)).collect();
        let too_large = sized(&files).unwrap_err().listed();
        assert_eq!(too_large.last().unwrap(), "the others (0.1 MiB)");
        assert!(too_large.len() <= SHOWN, "{too_large:?}");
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
    fn what_is_over_a_bound_is_said_with_how_far_and_by_which_files() {
        const MEBIBYTE: u64 = 1024 * 1024;
        assert_eq!(
            CaptureFailure::TooMany {
                found: 5574,
                most: 4096,
                within: named_with(&[("src/icons", 5001), ("src/pages", 543)])
            }
            .to_string(),
            concat!(
                "there are 5574 source files, and a project may have 4096; put small modules together in one file, and leave out with `sources.exclude` the files that never reach the page, such as tests:",
                "\n  src/icons (5001 files)\n  src/pages (543 files)\n  elsewhere (30 files)"
            )
        );
        let large = named_with(&[
            ("src/data.ts", 5 * MEBIBYTE),
            ("src/icons.ts", 4 * MEBIBYTE + 1),
        ]);
        let too_large = |units: &[(String, u64)]| {
            let units = units.to_vec();
            CaptureFailure::UnitsTooLarge {
                units,
                most: 4 * MEBIBYTE,
            }
            .to_string()
        };
        let way = "split a file so large, or keep the data in it that no reader sees in a JSON file, which the analysis does not read";
        assert_eq!(
            too_large(&large[..1]),
            format!("1 source file is larger than 4 MiB, the most one may be; {way}:\n  src/data.ts (5 MiB)")
        );
        assert_eq!(
            too_large(&large),
            format!("2 source files are larger than 4 MiB, the most one may be; {way}:\n  src/data.ts (5 MiB)\n  src/icons.ts (4.1 MiB)")
        );
        assert_eq!(
            CaptureFailure::AllTooLarge {
                found: 114_398_600,
                most: 64 * MEBIBYTE,
                largest: large
            }
            .to_string(),
            concat!(
                "the source files are together 109.1 MiB, and may be 64 MiB; keep data that no reader sees in JSON files, which the analysis does not read, and leave out with `sources.exclude` the files that never reach the page, such as tests:",
                "\n  src/data.ts (5 MiB)\n  src/icons.ts (4.1 MiB)\n  the others (100.1 MiB)"
            )
        );
    }

    #[test]
    fn nothing_is_said_of_the_others_when_every_file_is_named() {
        assert_eq!(
            CaptureFailure::TooMany {
                found: 17,
                most: 16,
                within: named_with(&[("src/a", 9), ("src/b", 8)])
            }
            .listed(),
            ["src/a (9 files)", "src/b (8 files)"]
        );
        assert_eq!(
            CaptureFailure::AllTooLarge {
                found: 5 << 20,
                most: 4 << 20,
                largest: named_with(&[("src/a.ts", 3 << 20), ("src/b.ts", 2 << 20)])
            }
            .listed(),
            ["src/a.ts (3 MiB)", "src/b.ts (2 MiB)"]
        );
    }

    #[test]
    fn each_file_or_directory_a_failure_lists_is_named_by_its_path() {
        let largest = || named_with(&[("src/b.ts", 3 << 20), ("src/a.ts", 1 << 20)]);
        for (failure, paths) in [
            (
                CaptureFailure::TooMany {
                    found: 17,
                    most: 16,
                    within: named_with(&[("src/b", 9), ("src/a", 7)]),
                },
                vec!["src/b", "src/a"],
            ),
            (
                CaptureFailure::UnitsTooLarge {
                    units: largest(),
                    most: 1,
                },
                vec!["src/b.ts", "src/a.ts"],
            ),
            (
                CaptureFailure::AllTooLarge {
                    found: 9 << 20,
                    most: 1,
                    largest: largest(),
                },
                vec!["src/b.ts", "src/a.ts"],
            ),
            (CaptureFailure::NotFile("src".into()), vec![]),
        ] {
            assert_eq!(failure.paths(), paths, "{failure}");
        }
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
