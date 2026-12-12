// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Path helpers that input selection, the formatter, configuration loading and
//! the project inventory share: lexical normalization, exact slash-separated
//! labels, native directory order, glob matching options, and the physical
//! identity of a selected file.
//!
//! The project inventory depends on these, so `build.rs` hashes this file into
//! the resource definition revision along with `src/messages`.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::fs::{self, DirEntry};
use std::io;
use std::path::{Component, Path, PathBuf};

use file_id::FileId;
use glob::MatchOptions;

/// Remove `.` and resolve `..` against the components before it, without
/// consulting the file system. A `..` at the root stays at the root.
pub(crate) fn normalize_path(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(component.as_os_str()),
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
}

/// Spell `path` with `/` between its components, keeping every `..` and
/// dropping `.`, or `None` when a component is not valid Unicode. A Windows
/// prefix keeps its text with `\` written as `/`.
pub(crate) fn exact_slash_path(path: &Path) -> Option<String> {
    let mut normalized = String::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => {
                normalized.push_str(&prefix.as_os_str().to_str()?.replace('\\', "/"));
            }
            Component::RootDir => {
                if !normalized.ends_with('/') {
                    normalized.push('/');
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                if !normalized.is_empty() && !normalized.ends_with('/') {
                    normalized.push('/');
                }
                normalized.push_str("..");
            }
            Component::Normal(part) => {
                if !normalized.is_empty() && !normalized.ends_with('/') {
                    normalized.push('/');
                }
                normalized.push_str(part.to_str()?);
            }
        }
    }
    Some(normalized)
}

/// Whether a path operand is a glob pattern rather than a literal path.
pub(crate) fn has_glob_meta(input: &str) -> bool {
    input.contains('*') || input.contains('?') || input.contains('[')
}

/// The options every glob is matched with: case-sensitive, `*` never crosses
/// a `/`, and a leading `.` needs no literal match.
pub(crate) fn glob_match_options() -> MatchOptions {
    MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: false,
    }
}

/// Order directory entries by their native names, with failed entries last.
pub(crate) fn compare_directory_results(
    left: &Result<DirEntry, io::Error>,
    right: &Result<DirEntry, io::Error>,
) -> Ordering {
    match (left, right) {
        (Ok(left), Ok(right)) => compare_native_os_str(&left.file_name(), &right.file_name()),
        (Ok(_), Err(_)) => Ordering::Less,
        (Err(_), Ok(_)) => Ordering::Greater,
        (Err(_), Err(_)) => Ordering::Equal,
    }
}

#[cfg(unix)]
fn compare_native_os_str(left: &OsStr, right: &OsStr) -> Ordering {
    use std::os::unix::ffi::OsStrExt;

    left.as_bytes().cmp(right.as_bytes())
}

#[cfg(windows)]
fn compare_native_os_str(left: &OsStr, right: &OsStr) -> Ordering {
    use std::os::windows::ffi::OsStrExt;

    left.encode_wide().cmp(right.encode_wide())
}

#[cfg(not(any(unix, windows)))]
fn compare_native_os_str(left: &OsStr, right: &OsStr) -> Ordering {
    left.as_encoded_bytes().cmp(right.as_encoded_bytes())
}

/// The physical identity of the regular file at `path`, following symbolic
/// links. Anything else fails with `IsADirectory`.
pub(crate) fn inspect_physical_identity(path: &Path) -> io::Result<FileId> {
    let metadata = fs::metadata(path)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "selected path is not a regular file",
        ));
    }
    file_id::get_file_id(path)
}

/// The `ioKind` token that input selection and the project inventory report.
pub(crate) fn normalized_io_kind(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::NotFound => "not_found",
        io::ErrorKind::PermissionDenied => "permission_denied",
        io::ErrorKind::IsADirectory => "not_file",
        io::ErrorKind::NotADirectory => "not_directory",
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::io;
    use std::path::Path;

    use glob::Pattern;

    use super::*;

    #[test]
    fn normalizing_drops_dots_and_resolves_parents_lexically() {
        assert_eq!(normalize_path(Path::new("/a/./b/../c")), Path::new("/a/c"));
        assert_eq!(normalize_path(Path::new("/a/../..")), Path::new("/"));
        assert_eq!(normalize_path(Path::new("a/../../b")), Path::new("b"));
        assert_eq!(normalize_path(Path::new("./a/")), Path::new("a"));
    }

    #[test]
    fn exact_slash_paths_keep_parents_and_drop_current_dirs() {
        assert_eq!(
            exact_slash_path(Path::new("/a/./b/../c")).as_deref(),
            Some("/a/b/../c")
        );
        assert_eq!(exact_slash_path(Path::new("../a")).as_deref(), Some("../a"));
        assert_eq!(exact_slash_path(Path::new("a/b")).as_deref(), Some("a/b"));
        assert_eq!(exact_slash_path(Path::new("/")).as_deref(), Some("/"));
        assert_eq!(exact_slash_path(Path::new("")).as_deref(), Some(""));
    }

    #[cfg(unix)]
    #[test]
    fn a_component_that_is_not_unicode_has_no_exact_slash_path() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        let path = Path::new(OsStr::from_bytes(b"a/\xff"));
        assert_eq!(exact_slash_path(path), None);
    }

    #[test]
    fn each_glob_meta_character_marks_a_pattern() {
        for operand in ["*.json", "a?.json", "[ab].json"] {
            assert!(has_glob_meta(operand), "{operand}");
        }
        assert!(!has_glob_meta("locales/en.json"));
    }

    #[test]
    fn a_glob_star_stays_within_one_directory_and_matches_dot_files() {
        let options = glob_match_options();
        let pattern = Pattern::new("*.json").unwrap();
        assert!(pattern.matches_with(".hidden.json", options));
        assert!(!pattern.matches_with("nested/en.json", options));
        assert!(!pattern.matches_with("EN.JSON", options));
    }

    #[cfg(unix)]
    #[test]
    fn native_names_compare_by_bytes() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(
            compare_native_os_str(OsStr::new("B"), OsStr::new("a")),
            Ordering::Less
        );
        assert_eq!(
            compare_native_os_str(OsStr::new("a"), OsStr::from_bytes(b"\xff")),
            Ordering::Less
        );
        assert_eq!(
            compare_native_os_str(OsStr::new("a"), OsStr::new("a")),
            Ordering::Equal
        );
    }

    #[test]
    fn directory_entries_sort_by_name_with_failures_last() {
        let root = tempfile::tempdir().unwrap();
        for name in ["b", "a"] {
            fs::write(root.path().join(name), b"").unwrap();
        }
        let mut entries = fs::read_dir(root.path()).unwrap().collect::<Vec<_>>();
        entries.push(Err(io::Error::other("unreadable entry")));
        entries.rotate_right(1);
        entries.sort_by(compare_directory_results);
        let names = entries
            .iter()
            .map(|entry| entry.as_ref().map(DirEntry::file_name).ok())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [Some("a".into()), Some("b".into()), None],
            "entries sort by name and a failure sorts after them"
        );
    }

    #[test]
    fn only_a_regular_file_has_a_physical_identity() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("en.json");
        fs::write(&file, b"{}").unwrap();

        let identity = inspect_physical_identity(&file).unwrap();
        let through_parent = root.path().join(".").join("en.json");
        assert_eq!(
            inspect_physical_identity(&through_parent).unwrap(),
            identity
        );

        let directory = inspect_physical_identity(root.path()).unwrap_err();
        assert_eq!(directory.kind(), io::ErrorKind::IsADirectory);
        let missing = inspect_physical_identity(&root.path().join("missing")).unwrap_err();
        assert_eq!(missing.kind(), io::ErrorKind::NotFound);
    }

    #[test]
    fn io_kinds_map_to_their_reported_tokens() {
        for (kind, token) in [
            (io::ErrorKind::NotFound, "not_found"),
            (io::ErrorKind::PermissionDenied, "permission_denied"),
            (io::ErrorKind::IsADirectory, "not_file"),
            (io::ErrorKind::NotADirectory, "not_directory"),
            (io::ErrorKind::InvalidData, "unknown"),
        ] {
            assert_eq!(normalized_io_kind(&io::Error::from(kind)), token);
        }
    }
}
