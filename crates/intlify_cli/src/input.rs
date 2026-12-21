// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! Command-facing input discovery, selection, and physical grouping.
//!
//! This module owns operand expansion, directory/glob traversal, the choice of
//! MF2 files, ignore admission, and symlink/hard-link deduplication into
//! deterministic execution units. It does not read source contents.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use file_id::FileId;
use glob::glob_with;
use serde_json::{json, Value};

use crate::error::OperationalError;
use crate::paths::{
    compare_directory_results, exact_slash_path, glob_match_options, has_glob_meta,
    inspect_physical_identity, normalize_path, normalized_io_kind,
};

const STANDALONE_EXTENSION: &str = ".mf2";
const DEFAULT_EXCLUDED_DIRS: [&str; 8] = [
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "vendor",
    "target",
    "dist",
    "coverage",
];

/// Command-owned ignore behavior applied after the supported inputs are chosen.
pub(crate) trait InputIgnore {
    fn is_ignored(&self, path_label: &str) -> bool;

    /// Permit traversal pruning only when no later negation can select a descendant.
    fn can_prune_directory(&self, path_label: &str) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DiscoveredCandidate {
    pub(crate) logical_path: PathBuf,
    pub(crate) normalized_absolute_path: String,
    pub(crate) label: String,
    pub(crate) origins: Vec<CandidateOrigin>,
}

impl DiscoveredCandidate {
    fn has_direct_origin(&self) -> bool {
        self.origins
            .iter()
            .any(|origin| matches!(origin, CandidateOrigin::DirectFile { .. }))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CandidateOrigin {
    DirectFile { operand_index: usize },
    Directory { operand_index: usize },
    CliGlob { operand_index: usize },
}

#[derive(Debug, Clone)]
pub(crate) struct SelectedTarget {
    pub(crate) candidate: DiscoveredCandidate,
}

#[derive(Debug)]
pub(crate) struct PhysicalFileGroup {
    pub(crate) aliases: Vec<SelectedTarget>,
}

#[derive(Debug)]
pub(crate) struct TargetSelectionError {
    pub(crate) target: SelectedTarget,
    pub(crate) error: OperationalError,
}

#[derive(Debug)]
pub(crate) enum ExecutionUnit {
    Group(PhysicalFileGroup),
    TargetError(Box<TargetSelectionError>),
}

impl ExecutionUnit {
    fn first_path(&self) -> &str {
        match self {
            Self::Group(group) => &group.aliases[0].candidate.normalized_absolute_path,
            Self::TargetError(failure) => &failure.target.candidate.normalized_absolute_path,
        }
    }
}

#[derive(Debug)]
pub(crate) struct FileSelection {
    pub(crate) units: Vec<ExecutionUnit>,
    pub(crate) errors: Vec<OperationalError>,
}

#[derive(Debug)]
pub(crate) enum StdinSelection {
    Selected { label: String },
    Error(OperationalError),
}

#[derive(Debug)]
struct Discovery {
    candidates: BTreeMap<String, DiscoveredCandidate>,
    errors: Vec<OperationalError>,
}

pub(crate) fn select_file_inputs(
    cwd: &Path,
    project_root: &Path,
    operands: &[String],
    ignore: &dyn InputIgnore,
) -> FileSelection {
    let discovery = discover_candidates(cwd, project_root, operands, ignore);
    let mut errors = discovery.errors;
    let mut selected = Vec::new();

    for candidate in discovery.candidates.into_values() {
        if is_mf2(&candidate.logical_path) {
            selected.push(SelectedTarget { candidate });
        } else if candidate.has_direct_origin() {
            // An input named directly is refused; one found by walking a
            // directory or a glob is passed over.
            errors.push(unsupported_input_error(
                &candidate.label,
                &candidate.logical_path,
                &[STANDALONE_EXTENSION],
            ));
        }
    }

    selected.retain(|target| !ignore.is_ignored(&target.candidate.label));
    let mut units = group_physical_targets(selected);
    units.sort_by(|left, right| left.first_path().cmp(right.first_path()));

    FileSelection { units, errors }
}

pub(crate) fn select_stdin_input(
    cwd: &Path,
    project_root: &Path,
    stdin_filepath: &str,
) -> StdinSelection {
    let logical_path = resolve_operand_path(cwd, stdin_filepath);
    if exact_slash_path(&logical_path).is_none() {
        return StdinSelection::Error(unrepresentable_stdin_error());
    }
    let Some(label) = exact_display_path(project_root, &logical_path) else {
        return StdinSelection::Error(unrepresentable_stdin_error());
    };

    // Stdin names its input directly, so any other input is refused.
    if is_mf2(&logical_path) {
        StdinSelection::Selected { label }
    } else {
        StdinSelection::Error(unsupported_input_error(
            &label,
            &logical_path,
            &[STANDALONE_EXTENSION],
        ))
    }
}

fn discover_candidates(
    cwd: &Path,
    project_root: &Path,
    operands: &[String],
    ignore: &dyn InputIgnore,
) -> Discovery {
    let mut discovery = Discovery {
        candidates: BTreeMap::new(),
        errors: Vec::new(),
    };

    for (operand_index, operand) in operands.iter().enumerate() {
        if has_glob_meta(operand) {
            discover_glob(
                cwd,
                project_root,
                operand,
                operand_index,
                ignore,
                &mut discovery,
            );
        } else {
            discover_path(
                cwd,
                project_root,
                operand,
                operand_index,
                ignore,
                &mut discovery,
            );
        }
    }

    discovery
}

fn discover_path(
    cwd: &Path,
    project_root: &Path,
    operand: &str,
    operand_index: usize,
    ignore: &dyn InputIgnore,
    discovery: &mut Discovery,
) {
    let path = resolve_operand_path(cwd, operand);
    if exact_slash_path(&path).is_none() {
        discovery
            .errors
            .push(unrepresentable_operand_error(operand_index));
        return;
    }

    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            discovery
                .errors
                .push(unmatched_input_error(operand, "path"));
            return;
        }
        Err(error) => {
            let label = exact_display_path(project_root, &path).expect("operand path is Unicode");
            discovery.errors.push(input_read_error(&label, &error));
            return;
        }
    };

    if metadata.file_type().is_symlink() {
        match fs::metadata(&path) {
            Ok(target) if target.is_dir() => {}
            Ok(target) if target.is_file() => add_candidate(
                project_root,
                &path,
                CandidateOrigin::DirectFile { operand_index },
                None,
                discovery,
            ),
            Ok(_) => discovery.errors.push(unsupported_input_error(
                &exact_display_path(project_root, &path).expect("operand path is Unicode"),
                &path,
                &[STANDALONE_EXTENSION],
            )),
            // Retain a broken logical file alias so selected inputs receive the
            // target-local metadata failure required by the grouping boundary.
            Err(_) => add_candidate(
                project_root,
                &path,
                CandidateOrigin::DirectFile { operand_index },
                None,
                discovery,
            ),
        }
    } else if metadata.is_dir() {
        collect_directory(project_root, &path, operand_index, ignore, discovery);
    } else if metadata.is_file() {
        add_candidate(
            project_root,
            &path,
            CandidateOrigin::DirectFile { operand_index },
            None,
            discovery,
        );
    } else {
        discovery.errors.push(unsupported_input_error(
            &exact_display_path(project_root, &path).expect("operand path is Unicode"),
            &path,
            &[STANDALONE_EXTENSION],
        ));
    }
}

fn collect_directory(
    project_root: &Path,
    directory: &Path,
    operand_index: usize,
    ignore: &dyn InputIgnore,
    discovery: &mut Discovery,
) {
    let directory_label = exact_display_path(project_root, directory)
        .expect("only representable directories enter traversal");
    if directory != project_root && ignore.can_prune_directory(&directory_label) {
        return;
    }

    let entries = match fs::read_dir(directory) {
        Ok(entries) => entries,
        Err(error) => {
            discovery
                .errors
                .push(input_read_error(&directory_label, &error));
            return;
        }
    };
    let mut entries = entries.collect::<Vec<_>>();
    entries.sort_by(compare_directory_results);

    for entry in entries {
        let entry = match entry {
            Ok(entry) => entry,
            Err(error) => {
                discovery
                    .errors
                    .push(input_read_error(&directory_label, &error));
                continue;
            }
        };
        let path = entry.path();
        if exact_slash_path(&path).is_none() {
            discovery
                .errors
                .push(unrepresentable_discovery_error(&directory_label));
            continue;
        }
        if should_skip_bulk_path(project_root, &path) {
            continue;
        }

        let file_type = match entry.file_type() {
            Ok(file_type) => file_type,
            Err(error) => {
                let label = exact_display_path(project_root, &path).expect("entry path is Unicode");
                discovery.errors.push(input_read_error(&label, &error));
                continue;
            }
        };

        if file_type.is_symlink() {
            match fs::metadata(&path) {
                Ok(target) if target.is_file() => add_candidate(
                    project_root,
                    &path,
                    CandidateOrigin::Directory { operand_index },
                    Some(&directory_label),
                    discovery,
                ),
                Ok(_) => {}
                Err(_) => add_candidate(
                    project_root,
                    &path,
                    CandidateOrigin::Directory { operand_index },
                    Some(&directory_label),
                    discovery,
                ),
            }
        } else if file_type.is_dir() {
            let label = exact_display_path(project_root, &path).expect("entry path is Unicode");
            if !ignore.can_prune_directory(&label) {
                collect_directory(project_root, &path, operand_index, ignore, discovery);
            }
        } else if file_type.is_file() {
            add_candidate(
                project_root,
                &path,
                CandidateOrigin::Directory { operand_index },
                Some(&directory_label),
                discovery,
            );
        }
    }
}

fn discover_glob(
    cwd: &Path,
    project_root: &Path,
    operand: &str,
    operand_index: usize,
    _ignore: &dyn InputIgnore,
    discovery: &mut Discovery,
) {
    let Some(pattern) = resolve_glob_pattern(cwd, operand) else {
        discovery
            .errors
            .push(unrepresentable_operand_error(operand_index));
        return;
    };
    let Ok(entries) = glob_with(&pattern, glob_match_options()) else {
        discovery.errors.push(invalid_glob_error(operand));
        return;
    };

    let mut matched_entries = 0usize;
    for entry in entries {
        matched_entries += 1;
        let path = match entry {
            Ok(path) => path,
            Err(error) => {
                let parent = error.path().parent().unwrap_or(project_root);
                let Some(parent_label) = exact_display_path(project_root, parent) else {
                    discovery
                        .errors
                        .push(unrepresentable_operand_error(operand_index));
                    continue;
                };
                if exact_slash_path(error.path()).is_none() {
                    discovery
                        .errors
                        .push(unrepresentable_discovery_error(&parent_label));
                } else {
                    let label = exact_display_path(project_root, error.path())
                        .expect("glob error path is Unicode");
                    discovery
                        .errors
                        .push(input_read_error(&label, error.error()));
                }
                continue;
            }
        };
        let Some(parent_label) = path
            .parent()
            .and_then(|parent| exact_display_path(project_root, parent))
        else {
            discovery
                .errors
                .push(unrepresentable_operand_error(operand_index));
            continue;
        };
        if exact_slash_path(&path).is_none() {
            discovery
                .errors
                .push(unrepresentable_discovery_error(&parent_label));
            continue;
        }
        if should_skip_bulk_path(project_root, &path) {
            continue;
        }

        match fs::metadata(&path) {
            Ok(metadata) if metadata.is_file() => add_candidate(
                project_root,
                &path,
                CandidateOrigin::CliGlob { operand_index },
                Some(&parent_label),
                discovery,
            ),
            Ok(_) => {}
            Err(_) => add_candidate(
                project_root,
                &path,
                CandidateOrigin::CliGlob { operand_index },
                Some(&parent_label),
                discovery,
            ),
        }
    }

    if matched_entries == 0 {
        discovery
            .errors
            .push(unmatched_input_error(operand, "glob"));
    }
}

fn add_candidate(
    project_root: &Path,
    path: &Path,
    origin: CandidateOrigin,
    discovered_parent: Option<&str>,
    discovery: &mut Discovery,
) {
    let path = normalize_path(path);
    let Some(normalized_absolute_path) = exact_slash_path(&path) else {
        let error = discovered_parent.map_or_else(
            || unrepresentable_operand_error(origin.operand_index()),
            unrepresentable_discovery_error,
        );
        discovery.errors.push(error);
        return;
    };
    let label = exact_display_path(project_root, &path)
        .expect("an exact absolute path has an exact display identity");

    match discovery.candidates.entry(normalized_absolute_path.clone()) {
        std::collections::btree_map::Entry::Vacant(entry) => {
            entry.insert(DiscoveredCandidate {
                logical_path: path,
                normalized_absolute_path,
                label,
                origins: vec![origin],
            });
        }
        std::collections::btree_map::Entry::Occupied(mut entry) => {
            entry.get_mut().origins.push(origin);
        }
    }
}

impl CandidateOrigin {
    const fn operand_index(self) -> usize {
        match self {
            Self::DirectFile { operand_index }
            | Self::Directory { operand_index }
            | Self::CliGlob { operand_index } => operand_index,
        }
    }
}

/// Whether `path` names an MF2 file, the only input `fmt` formats.
fn is_mf2(path: &Path) -> bool {
    has_extension(path, STANDALONE_EXTENSION)
}

fn group_physical_targets(selected: Vec<SelectedTarget>) -> Vec<ExecutionUnit> {
    // `FileId` is device/inode on Unix and native volume/file identity on
    // Windows while keeping platform-specific unsafe code outside this crate.
    let mut groups = BTreeMap::<FileId, Vec<SelectedTarget>>::new();
    let mut units = Vec::new();

    for target in selected {
        match inspect_physical_identity(&target.candidate.logical_path) {
            Ok(identity) => groups.entry(identity).or_default().push(target),
            Err(error) => {
                units.push(ExecutionUnit::TargetError(Box::new(TargetSelectionError {
                    error: metadata_error(&target.candidate.label, &error),
                    target,
                })));
            }
        }
    }

    for (_, mut aliases) in groups {
        aliases.sort_by(|left, right| {
            left.candidate
                .normalized_absolute_path
                .cmp(&right.candidate.normalized_absolute_path)
        });
        units.push(ExecutionUnit::Group(PhysicalFileGroup { aliases }));
    }
    units
}

fn metadata_error(path_label: &str, error: &io::Error) -> OperationalError {
    let mut details = serde_json::Map::new();
    details.insert("reason".to_owned(), json!("metadata_failed"));
    details.insert("ioKind".to_owned(), json!(normalized_io_kind(error)));
    if let Some(raw_os_error) = error.raw_os_error() {
        details.insert("rawOsError".to_owned(), json!(raw_os_error));
    }
    OperationalError {
        kind: "io",
        code: "input_read_failed",
        message: format!("Input file metadata could not be inspected: {path_label}"),
        path: Some(path_label.to_owned()),
        details: Some(Box::new(Value::Object(details))),
    }
}

fn unsupported_input_error(
    path_label: &str,
    path: &Path,
    supported_extensions: &[&str],
) -> OperationalError {
    OperationalError {
        kind: "input",
        code: "unsupported_input_file",
        message: format!("Input file extension is not supported: {path_label}"),
        path: Some(path_label.to_owned()),
        details: Some(Box::new(json!({
            "extension": extension_label(path),
            "supportedExtensions": supported_extensions
        }))),
    }
}

fn invalid_glob_error(input: &str) -> OperationalError {
    OperationalError {
        kind: "input",
        code: "invalid_cli_argument",
        message: format!("Input glob is invalid: {input}"),
        path: None,
        details: Some(Box::new(json!({
            "input": input,
            "kind": "glob",
            "reason": "invalid_glob"
        }))),
    }
}

fn unmatched_input_error(input: &str, kind: &'static str) -> OperationalError {
    OperationalError {
        kind: "input",
        code: "unmatched_input",
        message: format!("Input did not match any filesystem entries: {input}"),
        path: None,
        details: Some(Box::new(json!({ "input": input, "kind": kind }))),
    }
}

fn unrepresentable_operand_error(operand_index: usize) -> OperationalError {
    OperationalError {
        kind: "input",
        code: "input_path_unrepresentable",
        message: "An input operand path is not valid Unicode.".to_owned(),
        path: None,
        details: Some(Box::new(json!({
            "reason": "non_unicode_path",
            "source": "operand",
            "operandIndex": operand_index
        }))),
    }
}

fn unrepresentable_discovery_error(parent_path: &str) -> OperationalError {
    OperationalError {
        kind: "input",
        code: "input_path_unrepresentable",
        message: "A discovered input path is not valid Unicode.".to_owned(),
        path: None,
        details: Some(Box::new(json!({
            "reason": "non_unicode_path",
            "source": "discovery",
            "parentPath": parent_path
        }))),
    }
}

fn unrepresentable_stdin_error() -> OperationalError {
    OperationalError {
        kind: "input",
        code: "input_path_unrepresentable",
        message: "The stdin filepath is not valid Unicode.".to_owned(),
        path: None,
        details: Some(Box::new(json!({
            "reason": "non_unicode_path",
            "source": "stdin-filepath"
        }))),
    }
}

fn input_read_error(path_label: &str, error: &io::Error) -> OperationalError {
    let mut details = serde_json::Map::new();
    details.insert("ioKind".to_owned(), json!(format!("{:?}", error.kind())));
    if let Some(raw_os_error) = error.raw_os_error() {
        details.insert("rawOsError".to_owned(), json!(raw_os_error));
    }
    OperationalError {
        kind: "io",
        code: "input_read_failed",
        message: format!("Input file could not be read: {path_label}"),
        path: Some(path_label.to_owned()),
        details: Some(Box::new(Value::Object(details))),
    }
}

fn extension_label(path: &Path) -> String {
    let Some(basename) = path.file_name().and_then(OsStr::to_str) else {
        return String::new();
    };
    basename
        .char_indices()
        .rev()
        .find_map(|(index, character)| (character == '.').then_some(index))
        .filter(|index| *index != 0 && *index + 1 < basename.len())
        .map_or_else(String::new, |index| basename[index..].to_owned())
}

fn has_extension(path: &Path, extension: &str) -> bool {
    extension_label(path).eq_ignore_ascii_case(extension)
}

fn should_skip_bulk_path(project_root: &Path, path: &Path) -> bool {
    let relative = path.strip_prefix(project_root).unwrap_or(path);
    relative.components().any(|component| match component {
        Component::Normal(part) => part
            .to_str()
            .is_some_and(|part| is_hidden_name(part) || DEFAULT_EXCLUDED_DIRS.contains(&part)),
        _ => false,
    })
}

fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.') && name != "." && name != ".."
}

fn exact_display_path(project_root: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(project_root)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .map_or_else(|| exact_slash_path(path), exact_slash_path)
}

fn resolve_operand_path(cwd: &Path, operand: &str) -> PathBuf {
    let path = Path::new(operand);
    if path.is_absolute() {
        normalize_path(path)
    } else {
        let absolute_cwd = if cwd.is_absolute() {
            normalize_path(cwd)
        } else {
            let process_cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
            normalize_path(&process_cwd.join(cwd))
        };
        normalize_path(&absolute_cwd.join(path))
    }
}

fn resolve_glob_pattern(cwd: &Path, operand: &str) -> Option<String> {
    exact_slash_path(&resolve_operand_path(cwd, operand))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use serde_json::json;

    use super::{
        select_file_inputs, select_stdin_input, CandidateOrigin, ExecutionUnit, FileSelection,
        InputIgnore, StdinSelection,
    };
    use crate::test_support::TempRoot;

    struct NoIgnore;

    impl InputIgnore for NoIgnore {
        fn is_ignored(&self, _: &str) -> bool {
            false
        }

        fn can_prune_directory(&self, _: &str) -> bool {
            false
        }
    }

    struct IgnoreAll;

    impl InputIgnore for IgnoreAll {
        fn is_ignored(&self, _: &str) -> bool {
            true
        }

        fn can_prune_directory(&self, _: &str) -> bool {
            false
        }
    }

    fn write(path: &Path, source: &str) {
        fs::create_dir_all(path.parent().expect("fixture parent"))
            .expect("fixture parent should be created");
        fs::write(path, source).expect("fixture should be written");
    }

    fn selection_ignoring(
        root: &Path,
        operands: &[&str],
        ignore: &dyn InputIgnore,
    ) -> FileSelection {
        let operands = operands
            .iter()
            .map(|operand| (*operand).to_owned())
            .collect::<Vec<_>>();
        select_file_inputs(root, root, &operands, ignore)
    }

    fn selection(root: &Path, operands: &[&str]) -> FileSelection {
        selection_ignoring(root, operands, &NoIgnore)
    }

    fn selected_aliases(selection: &FileSelection) -> Vec<&super::SelectedTarget> {
        selection
            .units
            .iter()
            .filter_map(|unit| match unit {
                ExecutionUnit::Group(group) => Some(group.aliases.iter()),
                ExecutionUnit::TargetError(_) => None,
            })
            .flatten()
            .collect()
    }

    #[test]
    fn merges_direct_and_bulk_origins() {
        let root = TempRoot::new("origins");
        write(&root.join("messages/en.mf2"), "Hello");

        let selection = selection(&root, &["messages", "messages/en.mf2"]);
        let aliases = selected_aliases(&selection);

        assert!(selection.errors.is_empty());
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].candidate.label, "messages/en.mf2");
        assert_eq!(
            aliases[0].candidate.origins,
            [
                CandidateOrigin::Directory { operand_index: 0 },
                CandidateOrigin::DirectFile { operand_index: 1 }
            ]
        );
    }

    #[test]
    fn bulk_discovery_selects_only_mf2_files() {
        let root = TempRoot::new("bulk-mf2");
        write(&root.join("messages/a.mf2"), "Hello");
        write(&root.join("messages/b.json"), "{}");
        write(&root.join("messages/c.txt"), "notes");

        let selection = selection(&root, &["."]);
        let aliases = selected_aliases(&selection);

        assert!(selection.errors.is_empty());
        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].candidate.label, "messages/a.mf2");
    }

    #[test]
    fn stdin_selects_mf2_and_refuses_other_extensions() {
        let root = TempRoot::new("stdin-selection");

        let StdinSelection::Selected { label } =
            select_stdin_input(&root, &root, "virtual/message.MF2")
        else {
            panic!("MF2 stdin should be selected");
        };
        assert_eq!(label, "virtual/message.MF2");

        for stdin_filepath in ["virtual/en.json", "virtual/messages"] {
            let StdinSelection::Error(error) = select_stdin_input(&root, &root, stdin_filepath)
            else {
                panic!("{stdin_filepath} should be refused");
            };
            assert_eq!(error.code, "unsupported_input_file");
            assert_eq!(error.path.as_deref(), Some(stdin_filepath));
            assert_eq!(
                error.details.expect("details")["supportedExtensions"],
                json!([".mf2"])
            );
        }
    }

    #[test]
    fn direct_extension_selection_is_case_insensitive_and_explicit() {
        let root = TempRoot::new("direct-extensions");
        write(&root.join("upper.MF2"), "Hello");
        write(&root.join("upper.JSON"), "{}");
        write(&root.join("future.yaml"), "message: Hello");
        write(&root.join("messages"), "Hello");
        write(&root.join("trailing."), "Hello");
        write(&root.join(".json"), "{}");
        write(&root.join("unknown.txt"), "Hello");

        let selection = selection(
            &root,
            &[
                "upper.MF2",
                "upper.JSON",
                "future.yaml",
                "messages",
                "trailing.",
                ".json",
                "unknown.txt",
            ],
        );
        let aliases = selected_aliases(&selection);

        assert_eq!(aliases.len(), 1);
        assert_eq!(aliases[0].candidate.label, "upper.MF2");
        assert_eq!(selection.errors.len(), 6);
        assert!(selection
            .errors
            .iter()
            .all(|error| error.code == "unsupported_input_file"));
        for error in &selection.errors {
            assert_eq!(
                error.details.as_ref().expect("details")["supportedExtensions"],
                json!([".mf2"])
            );
        }
        assert_eq!(
            selection
                .errors
                .iter()
                .find(|error| error.path.as_deref() == Some(".json"))
                .and_then(|error| error.details.as_ref())
                .expect("dot file error")["extension"],
            ""
        );
        assert_eq!(
            selection
                .errors
                .iter()
                .find(|error| error.path.as_deref() == Some("trailing."))
                .and_then(|error| error.details.as_ref())
                .expect("trailing dot error")["extension"],
            ""
        );
    }

    #[test]
    fn refused_inputs_are_not_hidden_by_ordinary_ignore() {
        let root = TempRoot::new("refusal-before-ignore");
        write(&root.join("other.json"), "{}");

        let selection = selection_ignoring(&root, &["other.json"], &IgnoreAll);

        assert_eq!(selection.errors.len(), 1);
        assert_eq!(selection.errors[0].code, "unsupported_input_file");
        assert!(selection.units.is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn direct_file_outside_the_project_root_keeps_its_absolute_label() {
        let root = TempRoot::new("outside-root");
        let external = TempRoot::new("outside-root-file");
        write(&external.join("message.MF2"), "Hello");
        let external_path = external.join("message.MF2");
        let operand = external_path.to_string_lossy().into_owned();

        let selection = selection(&root, &[operand.as_str()]);
        let aliases = selected_aliases(&selection);

        assert!(selection.errors.is_empty());
        assert_eq!(aliases.len(), 1);
        assert_eq!(
            aliases[0].candidate.label,
            super::exact_slash_path(&external_path).expect("external path should be Unicode")
        );
    }

    #[cfg(unix)]
    #[test]
    fn symlink_and_hardlink_aliases_share_one_physical_group() {
        use std::os::unix::fs::symlink;

        let root = TempRoot::new("physical-group");
        write(&root.join("a.mf2"), "Hello");
        fs::hard_link(root.join("a.mf2"), root.join("b.mf2")).expect("hard link should be created");
        symlink(root.join("a.mf2"), root.join("c.mf2")).expect("symlink should be created");

        let selection = selection(&root, &["c.mf2", "b.mf2", "a.mf2"]);

        assert!(selection.errors.is_empty());
        assert_eq!(selection.units.len(), 1);
        let ExecutionUnit::Group(group) = &selection.units[0] else {
            panic!("aliases should form a physical group");
        };
        assert_eq!(
            group
                .aliases
                .iter()
                .map(|alias| alias.candidate.label.as_str())
                .collect::<Vec<_>>(),
            ["a.mf2", "b.mf2", "c.mf2"]
        );
    }

    #[cfg(unix)]
    #[cfg(unix)]
    #[test]
    fn broken_selected_symlink_is_a_target_local_metadata_failure() {
        use std::os::unix::fs::symlink;

        let root = TempRoot::new("broken-symlink");
        symlink(root.join("missing.mf2"), root.join("broken.mf2"))
            .expect("symlink should be created");

        let selection = selection(&root, &["broken.mf2"]);

        assert!(selection.errors.is_empty());
        assert_eq!(selection.units.len(), 1);
        let ExecutionUnit::TargetError(failure) = &selection.units[0] else {
            panic!("broken symlink should be a target-local error");
        };
        assert_eq!(failure.error.code, "input_read_failed");
        let details = failure.error.details.as_ref().expect("details");
        assert_eq!(details["reason"], "metadata_failed");
        assert_eq!(details["ioKind"], "not_found");
    }

    #[test]
    fn discovery_errors_precede_path_sorted_refusals() {
        let root = TempRoot::new("error-order");
        write(&root.join("z.txt"), "notes");
        write(&root.join("a.txt"), "notes");

        let selection = selection(&root, &["missing", "z.txt", "a.txt"]);

        assert_eq!(selection.errors.len(), 3);
        assert_eq!(selection.errors[0].code, "unmatched_input");
        assert_eq!(selection.errors[1].path.as_deref(), Some("a.txt"));
        assert_eq!(selection.errors[2].path.as_deref(), Some("z.txt"));
    }

    #[cfg(unix)]
    #[test]
    fn direct_operand_preserves_non_not_found_metadata_errors() {
        let root = TempRoot::new("operand-metadata-error");
        write(&root.join("not-a-directory"), "ordinary file");

        let selection = selection(&root, &["not-a-directory/message.mf2"]);

        assert!(selection.units.is_empty());
        assert_eq!(selection.errors.len(), 1);
        let error = &selection.errors[0];
        assert_eq!(error.code, "input_read_failed");
        assert_eq!(error.path.as_deref(), Some("not-a-directory/message.mf2"));
        let details = error.details.as_ref().expect("details");
        assert_eq!(details["ioKind"], "NotADirectory");
        assert!(details["rawOsError"].is_number());
    }

    #[test]
    fn cli_glob_with_only_json_is_zero_target_success() {
        let root = TempRoot::new("glob-zero-target");
        write(&root.join("locales/en.json"), "{}");

        let selection = selection(&root, &["locales/*.json"]);

        assert!(selection.units.is_empty());
        assert!(selection.errors.is_empty());
    }

    #[test]
    fn shared_execution_values_are_send() {
        fn assert_send<T: Send>() {}

        assert_send::<super::DiscoveredCandidate>();
        assert_send::<super::CandidateOrigin>();
        assert_send::<super::SelectedTarget>();
        assert_send::<super::PhysicalFileGroup>();
        assert_send::<super::TargetSelectionError>();
        assert_send::<super::ExecutionUnit>();
        assert_send::<super::FileSelection>();
        assert_send::<super::StdinSelection>();
    }

    // APFS rejects arbitrary non-UTF-8 file names before discovery can observe them.
    #[cfg(target_os = "linux")]
    #[test]
    fn non_unicode_discovered_entry_is_reported_without_lossy_path() {
        use std::ffi::OsString;
        use std::os::unix::ffi::OsStringExt;

        let root = TempRoot::new("non-unicode");
        let invalid = OsString::from_vec(vec![b'b', b'a', b'd', 0xff]);
        fs::write(root.join(invalid), b"Hello").expect("fixture should be written");

        let selection = selection(&root, &["."]);

        assert_eq!(selection.errors.len(), 1);
        let error = &selection.errors[0];
        assert_eq!(error.code, "input_path_unrepresentable");
        assert!(error.path.is_none());
        let details = error.details.as_ref().expect("details");
        assert_eq!(details["source"], "discovery");
        assert_eq!(details["parentPath"], root.to_string_lossy().as_ref());
    }
}
