// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The host state kept in one directory, so a later process can resume the
//! binding from it.
//!
//! The directory holds the current registry, the update that produced it and
//! the inventory that update was planned from, and the bytes of every source
//! that inventory was analyzed from, which the next update derives its edit
//! evidence against. A small `current.json` written last says the state is
//! complete and lists those sources by snapshot.
//!
//! The artifacts check each other: the registry names its update and the
//! update its inventory by digest, and every source is checked against its
//! snapshot when the state is admitted. So a partly written or edited state
//! is refused when it is read back, never repaired, and never read as a new
//! binding: only a directory that does not exist or is empty is absent.
//!
//! Each file is written to a new temporary file beside it and renamed over
//! the old one, and `current.json` comes last. That keeps every file whole,
//! but not the set: a write interrupted between two renames leaves a state
//! the next read refuses. The directory is meant to be kept under version
//! control, which recovers it.

use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use intlify_authoring::SourceSnapshot;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const POINTER: &str = "current.json";
const REGISTRY: &str = "artifacts/registry.json";
const UPDATE: &str = "artifacts/update.json";
const INVENTORY: &str = "artifacts/inventory.json";
const SOURCES: &str = "sources";
const FORMAT: &str = "intlify-local-registry-state";
const REVISION: &str = "0";
/// How many names a temporary file tries before the write fails.
const TEMPORARY_ATTEMPTS: usize = 64;

/// The host state as bytes: what the caller admits before resuming a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredState {
    /// The current registry artifact.
    pub registry: Vec<u8>,
    /// The update artifact that produced it and the inventory artifact the
    /// update was planned from, absent for a genesis.
    pub step: Option<StoredStep>,
    /// The bytes of each source the inventory was analyzed from.
    pub sources: Vec<StoredSource>,
}

/// The update and inventory artifacts behind a registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredStep {
    /// The update artifact.
    pub update: Vec<u8>,
    /// The inventory artifact.
    pub inventory: Vec<u8>,
}

/// One retained source: its snapshot and the bytes the snapshot names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredSource {
    /// The snapshot.
    pub snapshot: SourceSnapshot,
    /// Its bytes.
    pub bytes: Vec<u8>,
}

/// What reading a state directory found.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateRead {
    /// No state: the directory does not exist or is empty.
    Absent,
    /// A complete state, not yet admitted.
    Present(StoredState),
}

/// Why a state directory cannot be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StateFailure {
    /// The file system refused an operation on this path.
    Io(PathBuf, io::ErrorKind),
    /// The directory holds something other than a complete state, such as
    /// files without `current.json`, a file the pointer needs that is
    /// missing, a link, or a pointer that is not well formed.
    Unreadable(PathBuf, &'static str),
    /// A file is larger than the bound.
    TooLarge(PathBuf),
    /// A state exists where a first one was to be created.
    Exists,
}

/// Inclusive bounds on what reading a state takes in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateLimits {
    /// The largest file read.
    pub file_bytes: u64,
    /// The most sources listed.
    pub sources: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pointer {
    format: String,
    revision: String,
    step: bool,
    sources: Vec<SourceSnapshot>,
}

/// Read the state kept in `dir`.
pub fn read_state(dir: &Path, limits: &StateLimits) -> Result<StateRead, StateFailure> {
    match fs::symlink_metadata(dir) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(StateRead::Absent),
        Err(error) => return Err(StateFailure::Io(dir.to_owned(), error.kind())),
        Ok(metadata) if !metadata.is_dir() => {
            return Err(StateFailure::Unreadable(dir.to_owned(), "not a directory"));
        }
        Ok(_) => {}
    }
    let pointer_path = dir.join(POINTER);
    if !exists(&pointer_path)? {
        return if is_empty(dir)? {
            Ok(StateRead::Absent)
        } else {
            Err(StateFailure::Unreadable(
                pointer_path,
                "files without current.json",
            ))
        };
    }
    let pointer: Pointer = serde_json::from_slice(&read_file(&pointer_path, limits)?)
        .map_err(|_| StateFailure::Unreadable(pointer_path.clone(), "not a state pointer"))?;
    if pointer.format != FORMAT || pointer.revision != REVISION {
        return Err(StateFailure::Unreadable(
            pointer_path,
            "another state format",
        ));
    }
    if pointer.sources.len() > limits.sources {
        return Err(StateFailure::TooLarge(pointer_path));
    }
    let registry = read_artifact(&dir.join(REGISTRY), limits)?;
    let step = if pointer.step {
        Some(StoredStep {
            update: read_artifact(&dir.join(UPDATE), limits)?,
            inventory: read_artifact(&dir.join(INVENTORY), limits)?,
        })
    } else {
        for stale in [UPDATE, INVENTORY] {
            if exists(&dir.join(stale))? {
                return Err(StateFailure::Unreadable(
                    dir.join(stale),
                    "a step the pointer does not name",
                ));
            }
        }
        None
    };
    let mut sources = Vec::with_capacity(pointer.sources.len());
    for snapshot in pointer.sources {
        let path = dir.join(SOURCES).join(snapshot.unit().as_str());
        let bytes = read_file(&path, limits)?;
        sources.push(StoredSource { snapshot, bytes });
    }
    Ok(StateRead::Present(StoredState {
        registry,
        step,
        sources,
    }))
}

/// Create the first state in `dir`, which must not hold one.
pub fn create_state(dir: &Path, state: &StoredState) -> Result<(), StateFailure> {
    if exists(dir)? && !is_empty(dir)? {
        return Err(StateFailure::Exists);
    }
    write_state(dir, state)
}

/// Replace the state kept in `dir` with `state`.
pub fn write_state(dir: &Path, state: &StoredState) -> Result<(), StateFailure> {
    let sources_dir = dir.join(SOURCES);
    create_dir(&dir.join("artifacts"))?;
    create_dir(&sources_dir)?;
    for source in &state.sources {
        replace(
            &sources_dir.join(source.snapshot.unit().as_str()),
            &source.bytes,
        )?;
    }
    replace(
        &dir.join(REGISTRY),
        &pretty(&dir.join(REGISTRY), &state.registry)?,
    )?;
    if let Some(step) = &state.step {
        replace(&dir.join(UPDATE), &pretty(&dir.join(UPDATE), &step.update)?)?;
        replace(
            &dir.join(INVENTORY),
            &pretty(&dir.join(INVENTORY), &step.inventory)?,
        )?;
    } else {
        remove(&dir.join(UPDATE))?;
        remove(&dir.join(INVENTORY))?;
    }
    let pointer = Pointer {
        format: FORMAT.to_owned(),
        revision: REVISION.to_owned(),
        step: state.step.is_some(),
        sources: state
            .sources
            .iter()
            .map(|source| source.snapshot.clone())
            .collect(),
    };
    let mut bytes = serde_json::to_vec_pretty(&pointer).expect("a pointer always serializes");
    bytes.push(b'\n');
    replace(&dir.join(POINTER), &bytes)?;
    // Sources the new state does not retain go last, once nothing names them.
    let kept: Vec<&str> = state
        .sources
        .iter()
        .map(|source| source.snapshot.unit().as_str())
        .collect();
    for entry in fs::read_dir(&sources_dir).map_err(|error| io_failure(&sources_dir, &error))? {
        let entry = entry.map_err(|error| io_failure(&sources_dir, &error))?;
        let name = entry.file_name();
        if !name.to_str().is_some_and(|name| kept.contains(&name)) {
            remove(&entry.path())?;
        }
    }
    Ok(())
}

/// Write an artifact indented for reading when reading it back gives the
/// exact bytes it was sealed as, and as those bytes otherwise.
///
/// Sealed bytes hold no line break, since JSON escapes one inside a string,
/// so a stored artifact with one was indented here. Bytes that hold one and
/// do not survive the round trip cannot be kept exactly.
fn pretty(path: &Path, bytes: &[u8]) -> Result<Vec<u8>, StateFailure> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| StateFailure::Unreadable(path.to_owned(), "an artifact that is not JSON"))?;
    let mut indented = serde_json::to_vec_pretty(&value).expect("a JSON value serializes");
    indented.push(b'\n');
    if compact(path, &indented)? == bytes {
        Ok(indented)
    } else if bytes.contains(&b'\n') {
        Err(StateFailure::Unreadable(
            path.to_owned(),
            "an artifact this state cannot keep exactly",
        ))
    } else {
        Ok(bytes.to_vec())
    }
}

/// Read an artifact back as the exact bytes it was sealed as.
fn read_artifact(path: &Path, limits: &StateLimits) -> Result<Vec<u8>, StateFailure> {
    let stored = read_file(path, limits)?;
    let compacted = compact(path, &stored)?;
    Ok(if stored.contains(&b'\n') {
        compacted
    } else {
        stored
    })
}

fn compact(path: &Path, bytes: &[u8]) -> Result<Vec<u8>, StateFailure> {
    let value: Value = serde_json::from_slice(bytes)
        .map_err(|_| StateFailure::Unreadable(path.to_owned(), "an artifact that is not JSON"))?;
    Ok(serde_json::to_vec(&value).expect("a JSON value serializes"))
}

fn read_file(path: &Path, limits: &StateLimits) -> Result<Vec<u8>, StateFailure> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(StateFailure::Unreadable(path.to_owned(), "a missing file"));
        }
        Err(error) => return Err(io_failure(path, &error)),
        Ok(metadata) => metadata,
    };
    if !metadata.is_file() {
        return Err(StateFailure::Unreadable(
            path.to_owned(),
            "not a regular file",
        ));
    }
    if metadata.len() > limits.file_bytes {
        return Err(StateFailure::TooLarge(path.to_owned()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| {
            file.take(limits.file_bytes.saturating_add(1))
                .read_to_end(&mut bytes)
        })
        .map_err(|error| io_failure(path, &error))?;
    if bytes.len() as u64 > limits.file_bytes {
        return Err(StateFailure::TooLarge(path.to_owned()));
    }
    Ok(bytes)
}

fn exists(path: &Path) -> Result<bool, StateFailure> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(io_failure(path, &error)),
    }
}

fn is_empty(dir: &Path) -> Result<bool, StateFailure> {
    Ok(fs::read_dir(dir)
        .map_err(|error| io_failure(dir, &error))?
        .next()
        .is_none())
}

fn create_dir(dir: &Path) -> Result<(), StateFailure> {
    fs::create_dir_all(dir).map_err(|error| io_failure(dir, &error))
}

/// Write `bytes` to a new temporary file beside `path` and rename it over
/// `path`.
fn replace(path: &Path, bytes: &[u8]) -> Result<(), StateFailure> {
    let (temporary, mut file) = create_temporary(path)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(&temporary, path)) {
        let _ = fs::remove_file(&temporary);
        return Err(io_failure(path, &error));
    }
    Ok(())
}

/// Create a file beside `path` under a name this process has not used.
///
/// The file is created only where nothing exists, so whatever is already in
/// the directory under that name, a link or a file the state keeps, is never
/// followed or truncated: the next name is tried instead.
fn create_temporary(path: &Path) -> Result<(PathBuf, fs::File), StateFailure> {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let name = path
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    for _ in 0..TEMPORARY_ATTEMPTS {
        let temporary = path.with_file_name(format!(
            ".{name}.{}-{}.tmp",
            process::id(),
            COUNT.fetch_add(1, Ordering::Relaxed)
        ));
        match fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
        {
            Ok(file) => return Ok((temporary, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(io_failure(&temporary, &error)),
        }
    }
    Err(StateFailure::Io(
        path.to_owned(),
        io::ErrorKind::AlreadyExists,
    ))
}

fn remove(path: &Path) -> Result<(), StateFailure> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_failure(path, &error)),
        _ => Ok(()),
    }
}

fn io_failure(path: &Path, error: &io::Error) -> StateFailure {
    StateFailure::Io(path.to_owned(), error.kind())
}

#[cfg(test)]
mod tests {
    use intlify_authoring::{IntegrityDigest, OwnerIdentity, OwnerKind, VersionedIdentity};
    use intlify_shared_json::encoding::digest_bytes;

    use super::*;

    const LIMITS: StateLimits = StateLimits {
        file_bytes: 1024 * 1024,
        sources: 16,
    };

    fn snapshot(unit: &str, bytes: &[u8]) -> SourceSnapshot {
        SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            unit,
            "1",
            VersionedIdentity::literal("grammar", "1"),
            bytes.len() as u64,
            IntegrityDigest::from_hash(digest_bytes(bytes)).as_str(),
        )
        .unwrap()
    }

    fn source(unit: &str, text: &str) -> StoredSource {
        StoredSource {
            snapshot: snapshot(unit, text.as_bytes()),
            bytes: text.as_bytes().to_vec(),
        }
    }

    fn genesis() -> StoredState {
        StoredState {
            registry: br#"{"kind":"registry","entries":[]}"#.to_vec(),
            step: None,
            sources: vec![],
        }
    }

    fn updated() -> StoredState {
        StoredState {
            registry: br#"{"kind":"registry","entries":[{"id":"a"}]}"#.to_vec(),
            step: Some(StoredStep {
                update: br#"{"kind":"update","n":1}"#.to_vec(),
                inventory: br#"{"kind":"inventory","text":"\u00e9\n"}"#.to_vec(),
            }),
            sources: vec![source("src.app.ts", "a = 'Save'\n")],
        }
    }

    fn present(dir: &Path) -> StoredState {
        match read_state(dir, &LIMITS).unwrap() {
            StateRead::Present(state) => state,
            StateRead::Absent => panic!("no state"),
        }
    }

    #[test]
    fn a_state_reads_back_as_the_exact_bytes_it_was_written_with() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("registry");
        assert_eq!(read_state(&state, &LIMITS).unwrap(), StateRead::Absent);
        create_state(&state, &genesis()).unwrap();
        assert_eq!(present(&state), genesis());
        write_state(&state, &updated()).unwrap();
        assert_eq!(present(&state), updated());
        // An artifact is indented for reading, yet reads back sealed; one
        // that would not survive the round trip is kept as it is.
        let registry = fs::read_to_string(state.join(REGISTRY)).unwrap();
        assert!(registry.contains("\n  \"kind\": \"registry\""));
        let inventory = fs::read(state.join(INVENTORY)).unwrap();
        assert_eq!(inventory, updated().step.unwrap().inventory);
    }

    #[test]
    fn an_artifact_that_cannot_be_kept_exactly_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = genesis();
        state.registry = b"{\n\"kind\" : \"registry\"}".to_vec();
        assert!(matches!(
            write_state(dir.path(), &state),
            Err(StateFailure::Unreadable(
                _,
                "an artifact this state cannot keep exactly"
            ))
        ));
    }

    #[test]
    fn a_new_state_drops_what_it_no_longer_keeps() {
        let dir = tempfile::tempdir().unwrap();
        write_state(dir.path(), &updated()).unwrap();
        let mut next = updated();
        next.sources = vec![source("src.main.ts", "main()\n")];
        write_state(dir.path(), &next).unwrap();
        assert!(!dir.path().join("sources/src.app.ts").exists());
        assert_eq!(present(dir.path()), next);
        write_state(dir.path(), &genesis()).unwrap();
        assert!(!dir.path().join(UPDATE).exists());
        assert_eq!(present(dir.path()), genesis());
    }

    #[test]
    fn only_an_absent_or_empty_directory_reads_as_no_state() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_state(dir.path(), &LIMITS).unwrap(), StateRead::Absent);
        fs::write(dir.path().join("stray"), b"x").unwrap();
        assert!(matches!(
            read_state(dir.path(), &LIMITS),
            Err(StateFailure::Unreadable(_, "files without current.json"))
        ));
        assert_eq!(
            create_state(dir.path(), &genesis()),
            Err(StateFailure::Exists)
        );
    }

    #[test]
    fn a_damaged_state_is_refused_not_repaired() {
        type Damage = fn(&Path);
        let cases: [(&str, Damage); 5] = [
            ("a missing artifact", |dir| {
                fs::remove_file(dir.join(UPDATE)).unwrap();
            }),
            ("a missing source", |dir| {
                fs::remove_file(dir.join("sources/src.app.ts")).unwrap();
            }),
            ("a pointer that is not one", |dir| {
                fs::write(dir.join(POINTER), b"{}").unwrap();
            }),
            ("another format", |dir| {
                let text = fs::read_to_string(dir.join(POINTER)).unwrap();
                fs::write(dir.join(POINTER), text.replace("\"0\"", "\"1\"")).unwrap();
            }),
            ("an artifact that is not JSON", |dir| {
                fs::write(dir.join(REGISTRY), b"{").unwrap();
            }),
        ];
        for (label, damage) in cases {
            let dir = tempfile::tempdir().unwrap();
            write_state(dir.path(), &updated()).unwrap();
            damage(dir.path());
            assert!(
                matches!(
                    read_state(dir.path(), &LIMITS),
                    Err(StateFailure::Unreadable(..))
                ),
                "{label}"
            );
        }
        // A step the pointer does not name is left over, not ignored.
        let dir = tempfile::tempdir().unwrap();
        write_state(dir.path(), &updated()).unwrap();
        let text = fs::read_to_string(dir.path().join(POINTER)).unwrap();
        fs::write(
            dir.path().join(POINTER),
            text.replace("\"step\": true", "\"step\": false"),
        )
        .unwrap();
        assert!(matches!(
            read_state(dir.path(), &LIMITS),
            Err(StateFailure::Unreadable(
                _,
                "a step the pointer does not name"
            ))
        ));
    }

    #[test]
    fn reading_stays_within_its_bounds() {
        let dir = tempfile::tempdir().unwrap();
        write_state(dir.path(), &updated()).unwrap();
        let small = StateLimits {
            file_bytes: 16,
            ..LIMITS
        };
        assert!(matches!(
            read_state(dir.path(), &small),
            Err(StateFailure::TooLarge(_))
        ));
        let few = StateLimits {
            sources: 0,
            ..LIMITS
        };
        assert!(matches!(
            read_state(dir.path(), &few),
            Err(StateFailure::TooLarge(_))
        ));
        // The largest bound reads a file whole instead of overflowing.
        let largest = StateLimits {
            file_bytes: u64::MAX,
            ..LIMITS
        };
        assert_eq!(
            read_state(dir.path(), &largest).unwrap(),
            StateRead::Present(updated())
        );
    }

    #[test]
    fn writing_never_truncates_a_kept_file_named_like_a_temporary_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = updated();
        state.sources = vec![
            source("src.app.ts.tmp", "kept = 'Kept'\n"),
            source("src.app.ts", "a = 'Save'\n"),
        ];
        write_state(dir.path(), &state).unwrap();
        assert_eq!(present(dir.path()), state);
    }

    #[cfg(unix)]
    #[test]
    fn writing_never_follows_a_link_beside_a_state_file() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("registry");
        write_state(&state, &updated()).unwrap();
        let outside = dir.path().join("outside.ts");
        fs::write(&outside, b"untouched").unwrap();
        std::os::unix::fs::symlink(&outside, state.join("artifacts/registry.json.tmp")).unwrap();
        write_state(&state, &updated()).unwrap();
        assert_eq!(fs::read(&outside).unwrap(), b"untouched");
        assert_eq!(present(&state), updated());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_read_as_a_state_file() {
        let dir = tempfile::tempdir().unwrap();
        write_state(dir.path(), &updated()).unwrap();
        let elsewhere = dir.path().join("elsewhere");
        fs::rename(dir.path().join(REGISTRY), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(REGISTRY)).unwrap();
        assert!(matches!(
            read_state(dir.path(), &LIMITS),
            Err(StateFailure::Unreadable(_, "not a regular file"))
        ));
    }
}
