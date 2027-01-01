// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The host state kept in one directory, so a later process can resume the
//! binding from it.
//!
//! The directory holds the current registry, the update that produced it and
//! the inventory that update was planned from, and a copy of every source
//! that inventory was analyzed from, which the next update derives its edit
//! evidence against. A copy has marks in it, for Git to tell it from its
//! source. `current.json` names each of them by its digest, so it alone says
//! which state is kept: a file that is not the one it names is never taken for
//! it. A state that lacks one is refused when it is read, never repaired, and
//! never read as a new binding. The directory is meant to be kept under
//! version control, which recovers it.
//!
//! A write puts each file that changes into `pending/`, and leaves those of
//! the state before it as they are. Then it replaces `current.json`, in one
//! step, and only after that does it move each file from `pending/` to its
//! place. So a write that is stopped, wherever that is, leaves either the
//! state there was or the one it wrote: a file `current.json` names is read
//! from `pending/` until it is in its place. The next write does what is left
//! to do first.
//!
//! One write excludes another by a lock, and replaces only the state it was
//! made from. A reader takes no lock. Where a write replaces the files while
//! they are read, their digests tell, and the new state is read instead.
//!
//! No link below the directory is followed. It would lead to the files of
//! another, and a registry may come with a repository that is not trusted.

mod copies;
mod denied;
mod lines;
mod lock;

use std::collections::BTreeSet;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use intlify_authoring::{IntegrityDigest, SourceSnapshot, UnitName};
use intlify_shared_json::encoding::digest_bytes;
use serde::{Deserialize, Serialize};

use self::copies::{marked, unmarked};
use self::denied::once_allowed;
use self::lines::{laid_out, sealed};
pub use self::lock::Lock;
use self::lock::LOCK;

const POINTER: &str = "current.json";
const REGISTRY: &str = "artifacts/registry.json";
const UPDATE: &str = "artifacts/update.json";
const INVENTORY: &str = "artifacts/inventory.json";
const ARTIFACTS: &str = "artifacts";
const SOURCES: &str = "sources";
/// Where a write puts its files before `current.json` names them.
const PENDING: &str = "pending";
const FORMAT: &str = "intlify-local-registry-state";
const REVISION: &str = "0";
/// How many digits of the digest of a unit's name its copy is named by.
const COPY_DIGITS: usize = 32;
/// Why a state of more sources than its limits take is not read, nor written.
const MORE_SOURCES: &str = "it names more sources than a project may have";
/// The same of sources that are larger together.
const LARGER_SOURCES: &str = "it names larger sources than a project may have";
/// How many times a state is read anew because a write replaced it meanwhile.
const READS: usize = 16;
/// How many times in a row the files of one state are looked for before one of
/// them is told as missing.
const LOOKS: usize = 3;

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
    /// No state: the directory does not exist, or holds nothing but what a
    /// first write that was stopped left.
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
    /// files without `current.json`, a missing file or another than the one
    /// `current.json` names, a link, or a `current.json` that is not well
    /// formed.
    Unreadable(PathBuf, &'static str),
    /// This `current.json` has the form an earlier version wrote, which is
    /// read no more.
    Outdated(PathBuf),
    /// A file is larger than this many bytes, the most it may hold.
    TooLarge(PathBuf, u64),
    /// A state exists where a first one was to be created.
    Exists,
    /// Another process writes the state, or replaced it since it was read.
    Overtaken,
}

/// Inclusive bounds on what reading a state takes in, and so on what is
/// written.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StateLimits {
    /// The largest file read, but for the copy of a source.
    pub file_bytes: u64,
    /// The most sources listed.
    pub sources: usize,
    /// The largest copy of a source read, with its marks.
    pub source_bytes: u64,
    /// The most all the sources hold together, without marks.
    pub all_source_bytes: u64,
}

/// What `current.json` holds: which state is kept.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Pointer {
    format: String,
    revision: String,
    registry: IntegrityDigest,
    step: Option<PointerStep>,
    sources: Vec<SourceSnapshot>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PointerStep {
    update: IntegrityDigest,
    inventory: IntegrityDigest,
}

/// What an earlier version wrote as `current.json`, which named no artifact
/// by its digest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OutdatedPointer {
    format: String,
    #[serde(rename = "revision")]
    _revision: String,
    #[serde(rename = "step")]
    _step: bool,
    #[serde(rename = "sources")]
    _sources: serde::de::IgnoredAny,
}

/// A file of a state: where it is, below the directory, and the digest of
/// what it holds.
struct Named {
    path: String,
    digest: IntegrityDigest,
    /// Whether it is an artifact, laid out for reading, and not a copy of a
    /// source.
    is_artifact: bool,
}

impl Named {
    /// The most bytes it may hold.
    const fn most(&self, limits: &StateLimits) -> u64 {
        if self.is_artifact {
            limits.file_bytes
        } else {
            limits.source_bytes
        }
    }

    /// What it is written as where it holds `bytes`.
    fn written(&self, bytes: &[u8]) -> Vec<u8> {
        if self.is_artifact {
            laid_out(bytes)
        } else {
            marked(bytes)
        }
    }

    /// The bytes of the file, when what is `stored` in one is this.
    fn read(&self, stored: Vec<u8>) -> Option<Vec<u8>> {
        let is_this = |bytes: &Vec<u8>| digest_of(bytes) == self.digest;
        if self.is_artifact {
            return Some(sealed(&stored)).filter(is_this);
        }
        // An earlier version wrote a copy without the marks.
        unmarked(&stored)
            .filter(is_this)
            .or_else(|| Some(stored).filter(is_this))
    }
}

impl Pointer {
    fn of(state: &StoredState) -> Self {
        Self {
            format: FORMAT.to_owned(),
            revision: REVISION.to_owned(),
            registry: digest_of(&state.registry),
            step: state.step.as_ref().map(|step| PointerStep {
                update: digest_of(&step.update),
                inventory: digest_of(&step.inventory),
            }),
            sources: state
                .sources
                .iter()
                .map(|source| source.snapshot.clone())
                .collect(),
        }
    }

    /// What tells this state from every other: the digest of `current.json`
    /// without its layout.
    fn digest(&self) -> IntegrityDigest {
        digest_of(&self.sealed())
    }

    fn sealed(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("a pointer always serializes")
    }

    /// Each file of the state, in the order of [`StoredState::files`].
    fn files(&self) -> Vec<Named> {
        let artifact = |path: &str, digest: &IntegrityDigest| Named {
            path: path.to_owned(),
            digest: digest.clone(),
            is_artifact: true,
        };
        let step = self.step.iter().flat_map(|step| {
            [
                artifact(UPDATE, &step.update),
                artifact(INVENTORY, &step.inventory),
            ]
        });
        let copies = self.sources.iter().map(|snapshot| Named {
            path: format!("{SOURCES}/{}", copy_name(snapshot.unit())),
            digest: snapshot.utf8_digest().clone(),
            is_artifact: false,
        });
        std::iter::once(artifact(REGISTRY, &self.registry))
            .chain(step)
            .chain(copies)
            .collect()
    }
}

impl StoredState {
    /// The digest that tells this state from every other, which
    /// [`state_digest`] gives of a directory that keeps it.
    #[must_use]
    pub fn digest(&self) -> IntegrityDigest {
        Pointer::of(self).digest()
    }

    /// The bytes of each file, in the order of [`Pointer::files`].
    fn files(&self) -> impl Iterator<Item = &[u8]> {
        let step = self
            .step
            .iter()
            .flat_map(|step| [step.update.as_slice(), step.inventory.as_slice()]);
        let copies = self.sources.iter().map(|source| source.bytes.as_slice());
        std::iter::once(self.registry.as_slice())
            .chain(step)
            .chain(copies)
    }
}

/// Read the state kept in `dir`.
pub fn read_state(dir: &Path, limits: &StateLimits) -> Result<StateRead, StateFailure> {
    match found(dir)? {
        None => return Ok(StateRead::Absent),
        Some(found) if !found.is_dir() => {
            return Err(StateFailure::Unreadable(dir.to_owned(), "not a directory"));
        }
        Some(_) => {}
    }
    let whole = || {
        read_whole(
            || read_pointer(dir, limits),
            |pointer| read_named(dir, pointer, limits),
        )
    };
    read_or_absent(whole, || holds_no_state(dir))?
        .ok_or_else(|| StateFailure::Unreadable(dir.join(POINTER), "files without current.json"))
}

/// The state `whole` reads, or that none is kept where the directory
/// `is_empty`, or nothing where it is neither.
fn read_or_absent(
    mut whole: impl FnMut() -> Result<Option<StoredState>, StateFailure>,
    mut is_empty: impl FnMut() -> Result<bool, StateFailure>,
) -> Result<Option<StateRead>, StateFailure> {
    // What is there may be a first state, put there since it was looked for.
    for _ in 0..LOOKS {
        if let Some(state) = whole()? {
            return Ok(Some(StateRead::Present(state)));
        }
        if is_empty()? {
            return Ok(Some(StateRead::Absent));
        }
    }
    Ok(None)
}

/// Read what `named` finds of the state `pointer` says is kept, whatever
/// replaces it meanwhile, or nothing where none is kept.
fn read_whole(
    mut pointer: impl FnMut() -> Result<Option<Pointer>, StateFailure>,
    mut named: impl FnMut(&Pointer) -> Result<StoredState, StateFailure>,
) -> Result<Option<StoredState>, StateFailure> {
    let mut kept = pointer()?;
    let mut looks = 0;
    for _ in 0..READS {
        let Some(looked_for) = kept else {
            return Ok(None);
        };
        let read = named(&looked_for);
        if read.is_ok() {
            return read.map(Some);
        }
        kept = pointer()?;
        // That the same is kept does not tell that it was all along: another
        // may have been, for a moment in which a file was looked for.
        looks = if kept.as_ref() == Some(&looked_for) {
            looks + 1
        } else {
            0
        };
        if looks == LOOKS {
            return read.map(Some);
        }
    }
    Err(StateFailure::Overtaken)
}

/// The digest of the state kept in `dir`, or nothing where none is. It is that
/// of what `current.json` names, which alone is read.
pub fn state_digest(
    dir: &Path,
    limits: &StateLimits,
) -> Result<Option<IntegrityDigest>, StateFailure> {
    Ok(read_pointer(dir, limits)?.map(|pointer| pointer.digest()))
}

/// Create the first state in `dir`, which must not hold one. Where it cannot
/// be written, no directory is left for it.
pub fn create_state(
    dir: &Path,
    state: &StoredState,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    if let Some(other) = no_directory(dir)? {
        return Err(StateFailure::Unreadable(other, "not a directory"));
    }
    create_dir(dir)?;
    let created = create_in(dir, state, limits);
    if !matches!(
        created,
        Ok(()) | Err(StateFailure::Exists | StateFailure::Overtaken)
    ) {
        // Only an empty one goes.
        let _ = fs::remove_dir(dir);
    }
    created
}

/// Create the first state in `dir`, which is there.
fn create_in(dir: &Path, state: &StoredState, limits: &StateLimits) -> Result<(), StateFailure> {
    let _lock = lock(dir)?;
    if !holds_no_state(dir)? {
        return Err(StateFailure::Exists);
    }
    remove_dir(&dir.join(PENDING))?;
    write(dir, None, state, limits)
}

/// Replace the state kept in `dir`, which must be `kept` still, with `state`.
/// Where it fails, what is kept is `kept`.
pub fn write_state(
    dir: &Path,
    kept: &StoredState,
    state: &StoredState,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    let _lock = lock(dir)?;
    let pointer = Pointer::of(kept);
    still_kept(dir, Some(&pointer), limits)?;
    if exists(&dir.join(PENDING))? {
        settle(dir, &pointer, limits)?;
    }
    write(dir, Some(&pointer), state, limits)
}

/// Do what a write that was stopped left to do in `dir`, where nothing else
/// writes. What is kept there stays as it is.
pub fn settle_state(dir: &Path, limits: &StateLimits) -> Result<(), StateFailure> {
    if !exists(&dir.join(PENDING))? {
        return Ok(());
    }
    let _lock = lock(dir)?;
    match read_pointer(dir, limits)? {
        Some(pointer) => settle(dir, &pointer, limits),
        None => Ok(()),
    }
}

/// Take the lock on `dir`, unless another process goes on writing there.
fn lock(dir: &Path) -> Result<Lock, StateFailure> {
    Lock::take(dir)
        .map_err(|error| io_failure(dir, &error))?
        .ok_or(StateFailure::Overtaken)
}

/// Whether `dir` holds nothing, but for what a first write that was stopped
/// left there and the lock.
fn holds_no_state(dir: &Path) -> Result<bool, StateFailure> {
    for entry in once_allowed(|| fs::read_dir(dir)).map_err(|error| io_failure(dir, &error))? {
        let entry = entry.map_err(|error| io_failure(dir, &error))?;
        if ![PENDING, LOCK]
            .iter()
            .any(|name| entry.file_name() == *name)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Read which state is kept in `dir`, when one is.
fn read_pointer(dir: &Path, limits: &StateLimits) -> Result<Option<Pointer>, StateFailure> {
    let path = dir.join(POINTER);
    let Some(bytes) = read_file(&path, limits.file_bytes)? else {
        return Ok(None);
    };
    let Ok(pointer) = serde_json::from_slice::<Pointer>(&bytes) else {
        let outdated = serde_json::from_slice::<OutdatedPointer>(&bytes);
        return Err(match outdated {
            Ok(pointer) if pointer.format == FORMAT => StateFailure::Outdated(path),
            _ => StateFailure::Unreadable(path, "not a state pointer"),
        });
    };
    if pointer.format != FORMAT || pointer.revision != REVISION {
        return Err(StateFailure::Unreadable(path, "another state format"));
    }
    if pointer.sources.len() > limits.sources {
        return Err(StateFailure::Unreadable(path, MORE_SOURCES));
    }
    if let Some(other) = no_directory(dir)? {
        return Err(StateFailure::Unreadable(other, "not a directory"));
    }
    Ok(Some(pointer))
}

/// Read each file `pointer` names.
fn read_named(
    dir: &Path,
    pointer: &Pointer,
    limits: &StateLimits,
) -> Result<StoredState, StateFailure> {
    let pending = dir.join(PENDING);
    let is_pending = holds_pending(&pending)?;
    let mut files = Vec::new();
    let mut room = limits.all_source_bytes;
    for file in pointer.files() {
        // One that is not in `pending/` was moved to its place before that
        // was looked at, so there it is.
        let found = if is_pending {
            read_kept(&pending, &file, limits)?
        } else {
            None
        };
        let bytes = match found {
            Some(bytes) => bytes,
            None => read_kept(dir, &file, limits)?.ok_or_else(|| missing(dir, &file))?,
        };
        if !file.is_artifact {
            room = room
                .checked_sub(bytes.len() as u64)
                .ok_or_else(|| StateFailure::Unreadable(dir.join(POINTER), LARGER_SOURCES))?;
        }
        files.push(bytes);
    }
    let mut files = files.into_iter();
    let mut next = || files.next().expect("a file was read for each one named");
    Ok(StoredState {
        registry: next(),
        step: pointer.step.as_ref().map(|_| StoredStep {
            update: next(),
            inventory: next(),
        }),
        sources: pointer
            .sources
            .iter()
            .map(|snapshot| StoredSource {
                snapshot: snapshot.clone(),
                bytes: next(),
            })
            .collect(),
    })
}

/// Read `file` below `dir`, or nothing where there is none or another.
fn read_kept(
    dir: &Path,
    file: &Named,
    limits: &StateLimits,
) -> Result<Option<Vec<u8>>, StateFailure> {
    let stored = read_file(&dir.join(&file.path), file.most(limits))?;
    Ok(stored.and_then(|stored| file.read(stored)))
}

/// That `file` is not in `dir`, or another is in its place.
fn missing(dir: &Path, file: &Named) -> StateFailure {
    let path = dir.join(&file.path);
    let why = if fs::symlink_metadata(&path).is_ok() {
        "not what current.json names"
    } else {
        "a missing file"
    };
    StateFailure::Unreadable(path, why)
}

/// Make `state` the one kept in `dir`, where nothing is pending and `kept` is
/// what is named, or nothing. Where it fails, what was kept is kept still.
fn write(
    dir: &Path,
    kept: Option<&Pointer>,
    state: &StoredState,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    fits(dir, state, limits)?;
    let pointer = Pointer::of(state);
    let pending = dir.join(PENDING);
    let replaced = write_pending(dir, state, &pointer, limits).and_then(|()| {
        // Version control, which takes no lock, may have put another state in
        // its place by now.
        still_kept(dir, kept, limits)?;
        place(dir, kept, POINTER, limits)
    });
    if let Err(failure) = replaced {
        let _ = remove_dir(&pending);
        return Err(failure);
    }
    // The state is kept from here on, and read with its files where they are.
    // So a failure to move one is none to keep it, and is the next write's to
    // tell of, which does this first.
    let _ = settle(dir, &pointer, limits);
    Ok(())
}

/// That reading takes in as many sources as `state` holds, and as large ones
/// together. How large each file is, is looked at where it is written.
fn fits(dir: &Path, state: &StoredState, limits: &StateLimits) -> Result<(), StateFailure> {
    let bytes = state.sources.iter().map(|source| source.bytes.len() as u64);
    let why = if state.sources.len() > limits.sources {
        MORE_SOURCES
    } else if bytes.sum::<u64>() > limits.all_source_bytes {
        LARGER_SOURCES
    } else {
        return Ok(());
    };
    Err(StateFailure::Unreadable(dir.join(POINTER), why))
}

/// Write to `pending/` what `pointer`, that of `state`, names and is not in
/// its place yet, and `pointer` itself.
fn write_pending(
    dir: &Path,
    state: &StoredState,
    pointer: &Pointer,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    let pending = dir.join(PENDING);
    for directory in [&pending, &pending.join(ARTIFACTS), &pending.join(SOURCES)] {
        create_dir(directory)?;
    }
    for (file, bytes) in pointer.files().iter().zip(state.files()) {
        let written = file.written(bytes);
        // What is there may be read as this and be in another form, that of an
        // earlier version or of a tool. It is written anew.
        if read_file(&dir.join(&file.path), file.most(limits))?.as_ref() == Some(&written) {
            continue;
        }
        let path = pending.join(&file.path);
        if file.is_artifact && sealed(&written) != bytes {
            return Err(StateFailure::Unreadable(
                path,
                "an artifact this state cannot keep exactly",
            ));
        }
        write_file(&path, &written, file.most(limits))?;
    }
    write_file(
        &pending.join(POINTER),
        &laid_out(&pointer.sealed()),
        limits.file_bytes,
    )
}

/// Move each file `pointer` names that is in `pending/` to its place, remove
/// those of the state before it that it does not name, and then `pending/`.
/// While that is there, something is left to do.
fn settle(dir: &Path, pointer: &Pointer, limits: &StateLimits) -> Result<(), StateFailure> {
    let pending = dir.join(PENDING);
    for directory in [ARTIFACTS, SOURCES] {
        create_dir(&dir.join(directory))?;
    }
    let files = pointer.files();
    if holds_pending(&pending)? {
        for file in &files {
            if read_kept(&pending, file, limits)?.is_some() {
                place(dir, Some(pointer), &file.path, limits)?;
            }
        }
    }
    let mut others = vec![UPDATE.to_owned(), INVENTORY.to_owned()];
    let copies = dir.join(SOURCES);
    let kept =
        once_allowed(|| fs::read_dir(&copies)).map_err(|error| io_failure(&copies, &error))?;
    for entry in kept {
        let name = entry
            .map_err(|error| io_failure(&copies, &error))?
            .file_name();
        if let Some(name) = name.to_str().filter(|name| is_copy_name(name)) {
            others.push(format!("{SOURCES}/{name}"));
        }
    }
    let named: BTreeSet<&str> = files.iter().map(|file| file.path.as_str()).collect();
    for path in others.iter().filter(|path| !named.contains(path.as_str())) {
        remove(dir, pointer, path, limits)?;
    }
    remove_dir(&pending)
}

/// The `sha256:` digest of `bytes`.
fn digest_of(bytes: &[u8]) -> IntegrityDigest {
    IntegrityDigest::from_hash(digest_bytes(bytes))
}

/// The name of the file that holds the copy of `unit`: the start of the digest
/// of its name. A file system that takes `App.ts` for `app.ts`, or no name as
/// long as a path is, keeps each apart, and no tool takes the copy for a
/// source.
fn copy_name(unit: &UnitName) -> String {
    let digest = digest_of(unit.as_str().as_bytes());
    let digits = digest.as_str().trim_start_matches("sha256:");
    format!("{}.txt", &digits[..COPY_DIGITS])
}

/// Whether a file named `name` is one [`copy_name`] names.
fn is_copy_name(name: &str) -> bool {
    name.strip_suffix(".txt").is_some_and(|digits| {
        digits.len() == COPY_DIGITS
            && digits
                .bytes()
                .all(|digit| matches!(digit, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// Whether the files of a write are below `pending`, which is that directory.
fn holds_pending(pending: &Path) -> Result<bool, StateFailure> {
    Ok(exists(pending)? && no_directory(pending)?.is_none())
}

/// What is at `base`, or in it where files of a state are, and is no
/// directory. A link to one is none: it leads to the files of another, which
/// are not to be read as those of the state, moved, or written over.
fn no_directory(base: &Path) -> Result<Option<PathBuf>, StateFailure> {
    for path in [base.to_owned(), base.join(ARTIFACTS), base.join(SOURCES)] {
        if found(&path)?.is_some_and(|found| !found.is_dir()) {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// Read the regular file at `path`, of `most` bytes or fewer, or nothing where
/// there is none.
fn read_file(path: &Path, most: u64) -> Result<Option<Vec<u8>>, StateFailure> {
    let Some(metadata) = found(path)? else {
        return Ok(None);
    };
    if !metadata.is_file() {
        return Err(StateFailure::Unreadable(
            path.to_owned(),
            "not a regular file",
        ));
    }
    let file = match once_allowed(|| fs::File::open(path)) {
        // A write that goes on moved it to its place.
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(io_failure(path, &error)),
        Ok(file) => file,
    };
    let mut bytes = Vec::new();
    file.take(most.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| io_failure(path, &error))?;
    if bytes.len() as u64 > most {
        return Err(StateFailure::TooLarge(path.to_owned(), most));
    }
    Ok(Some(bytes))
}

fn exists(path: &Path) -> Result<bool, StateFailure> {
    Ok(found(path)?.is_some())
}

/// What is at `path`, a link itself and not where it leads, or nothing.
fn found(path: &Path) -> Result<Option<fs::Metadata>, StateFailure> {
    match once_allowed(|| fs::symlink_metadata(path)) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_failure(path, &error)),
    }
}

/// Write `bytes`, of which there may be `most`, to a new file at `path`.
fn write_file(path: &Path, bytes: &[u8], most: u64) -> Result<(), StateFailure> {
    if bytes.len() as u64 > most {
        return Err(StateFailure::TooLarge(path.to_owned(), most));
    }
    before(path, bytes);
    once_allowed(|| fs::File::create_new(path))
        .and_then(|mut file| {
            file.write_all(bytes)?;
            // What this waits for, the disk, no test looks at.
            if cfg!(test) {
                Ok(())
            } else {
                file.sync_all()
            }
        })
        .map_err(|error| io_failure(path, &error))
}

fn create_dir(dir: &Path) -> Result<(), StateFailure> {
    before(dir, &[]);
    once_allowed(|| fs::create_dir_all(dir)).map_err(|error| io_failure(dir, &error))
}

/// That `kept` is what is named in `dir` still, or nothing.
fn still_kept(
    dir: &Path,
    kept: Option<&Pointer>,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    if read_pointer(dir, limits)?.as_ref() == kept {
        Ok(())
    } else {
        Err(StateFailure::Overtaken)
    }
}

/// Move the file at `path` in `pending/` to its place in `dir`, over what is
/// there, where `kept` is what is named, or nothing.
fn place(
    dir: &Path,
    kept: Option<&Pointer>,
    path: &str,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    let (from, to) = (dir.join(PENDING).join(path), dir.join(path));
    change(dir, kept, &to, limits, || fs::rename(&from, &to))
}

/// Remove the file at `path` in `dir`, where `kept` is what is named, when one
/// is there.
fn remove(
    dir: &Path,
    kept: &Pointer,
    path: &str,
    limits: &StateLimits,
) -> Result<(), StateFailure> {
    let path = dir.join(path);
    change(dir, Some(kept), &path, limits, || {
        match fs::remove_file(&path) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            removed => removed,
        }
    })
}

/// Do `what` to the file at `path`, one that version control may change in
/// `dir` too, where `kept` is what is named there, or nothing.
///
/// Where it is denied, what has the file open may be version control, which
/// puts another state there. So what is named is looked at again before it is
/// done again. That tells of the other state once `current.json` is replaced.
/// Git may write the artifacts before that, and a state that is only on its way
/// there is not told of yet.
fn change(
    dir: &Path,
    kept: Option<&Pointer>,
    path: &Path,
    limits: &StateLimits,
    what: impl Fn() -> io::Result<()>,
) -> Result<(), StateFailure> {
    before(path, &[]);
    let mut is_again = false;
    let mut is_kept = Ok(());
    once_allowed(|| {
        if is_again {
            is_kept = still_kept(dir, kept, limits);
            if is_kept.is_err() {
                return Ok(());
            }
        } else {
            is_again = true;
            #[cfg(test)]
            tests::denied()?;
        }
        what()
    })
    .map_err(|error| io_failure(path, &error))?;
    is_kept
}

/// Remove the directory `dir` with all in it, when one is there, or what is in
/// its place. A link there is not followed.
fn remove_dir(dir: &Path) -> Result<(), StateFailure> {
    before(dir, &[]);
    let removed = match once_allowed(|| fs::remove_dir_all(dir)) {
        Err(error) if error.kind() == io::ErrorKind::NotADirectory => {
            once_allowed(|| fs::remove_file(dir))
        }
        removed => removed,
    };
    match removed {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(io_failure(dir, &error)),
        _ => Ok(()),
    }
}

fn io_failure(path: &Path, error: &io::Error) -> StateFailure {
    StateFailure::Io(path.to_owned(), error.kind())
}

/// Each change to the files comes here first, with where it is made and what
/// is to be written there, so that a test can stop a write before any of them.
#[cfg(not(test))]
const fn before(_path: &Path, _bytes: &[u8]) {}
#[cfg(test)]
use self::tests::before;

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::panic::{catch_unwind, resume_unwind, AssertUnwindSafe};
    use std::sync::atomic::{AtomicBool, Ordering};

    use intlify_authoring::{OwnerIdentity, OwnerKind, VersionedIdentity};

    use super::*;

    const LIMITS: StateLimits = StateLimits {
        file_bytes: 1024 * 1024,
        sources: 16,
        source_bytes: 1024,
        all_source_bytes: 3 * 1024,
    };

    /// What each file below a directory holds, by its path there.
    type Files = BTreeMap<String, Vec<u8>>;

    thread_local! {
        /// How many more changes are made before the write is stopped.
        static LEFT: Cell<Option<usize>> = const { Cell::new(None) };
        /// Each file written, in order.
        static WRITTEN: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
        /// The files version control puts in the directory while a write is on
        /// its way to the change that decides.
        static MEANWHILE: RefCell<Option<(PathBuf, Files)>> = const { RefCell::new(None) };
        /// How many more changes to the files of a state are made before one
        /// is denied, once, and the files version control puts in the
        /// directory while it is.
        static DENIED: RefCell<Option<(usize, PathBuf, Files)>> = const { RefCell::new(None) };
    }

    /// Deny the change that is about to be made, when that is its turn. It is
    /// asked once for each change, however often the system denies that too.
    pub(super) fn denied() -> io::Result<()> {
        let turn = DENIED.with_borrow_mut(|denied| {
            if let Some((left @ 1.., ..)) = denied {
                *left -= 1;
                return None;
            }
            denied.take()
        });
        turn.map_or(Ok(()), |(_, dir, files)| {
            put_back(&dir, &files);
            Err(io::ErrorKind::PermissionDenied.into())
        })
    }

    /// Stop the write here, as a process that is killed stops, once it made
    /// the changes it was let. A file that is being written may hold a part
    /// by then.
    pub(super) fn before(path: &Path, bytes: &[u8]) {
        if LEFT.get() == Some(0) {
            LEFT.set(None);
            if !bytes.is_empty() {
                fs::write(path, &bytes[..bytes.len() / 2]).unwrap();
            }
            resume_unwind(Box::new(()));
        }
        LEFT.set(LEFT.get().map(|left| left - 1));
        let decides = |(dir, _): &mut (PathBuf, _)| *path == dir.join(PENDING).join(POINTER);
        if let Some((dir, files)) = MEANWHILE.with_borrow_mut(|files| files.take_if(decides)) {
            put_back(&dir, &files);
        }
        if !bytes.is_empty() {
            WRITTEN.with_borrow_mut(|written| written.push(path.to_owned()));
        }
    }

    /// Run `write` until it made `changes`, and stop it there. Whether it came
    /// to its end before that.
    fn stopped_after(
        changes: usize,
        write: impl FnOnce() -> Result<(), StateFailure>,
    ) -> Option<()> {
        LEFT.set(Some(changes));
        let ended = catch_unwind(AssertUnwindSafe(write));
        LEFT.set(None);
        ended.ok().map(Result::unwrap)
    }

    fn snapshot(unit: &str, bytes: &[u8]) -> SourceSnapshot {
        SourceSnapshot::new(
            OwnerIdentity::new(OwnerKind::Application, "storefront").unwrap(),
            unit,
            "1",
            VersionedIdentity::literal("grammar", "1"),
            bytes.len() as u64,
            digest_of(bytes).as_str(),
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

    /// The state an update numbered `number` gives, of `sources`.
    fn updated(number: usize, sources: &[(&str, &str)]) -> StoredState {
        StoredState {
            registry: format!(r#"{{"kind":"registry","entries":[{{"id":"a{number}"}}]}}"#)
                .into_bytes(),
            step: Some(StoredStep {
                update: format!(r#"{{"kind":"update","n":{number}}}"#).into_bytes(),
                inventory: format!(r#"{{"kind":"inventory","text":"\u00e9\n","n":[{number}]}}"#)
                    .into_bytes(),
            }),
            sources: sources
                .iter()
                .map(|(unit, text)| source(unit, text))
                .collect(),
        }
    }

    fn first() -> StoredState {
        updated(
            1,
            &[
                ("src/app.ts", "a = 'Save'\n"),
                ("src/lib/menu.ts", "b = 'Open'\n"),
                ("src/old.ts", "c = 'Old'\n"),
            ],
        )
    }

    /// What [`first`] becomes once a source changed, one is gone and one new.
    fn second() -> StoredState {
        updated(
            2,
            &[
                ("src/app.ts", "a = 'Save draft'\n"),
                ("src/lib/menu.ts", "b = 'Open'\n"),
                ("src/new.ts", "d = 'New'\n"),
            ],
        )
    }

    fn third() -> StoredState {
        updated(3, &[("src/app.ts", "a = 'Third'\n")])
    }

    /// A directory that holds `state`.
    fn holding(state: &StoredState) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        create_state(dir.path(), state, &LIMITS).unwrap();
        dir
    }

    fn present(dir: &Path) -> StoredState {
        match read_state(dir, &LIMITS).unwrap() {
            StateRead::Present(state) => state,
            StateRead::Absent => panic!("no state"),
        }
    }

    /// Why no state can be read in `dir`.
    fn unreadable(dir: &Path) -> &'static str {
        match read_state(dir, &LIMITS) {
            Err(StateFailure::Unreadable(_, why)) => why,
            other => panic!("{other:?}"),
        }
    }

    /// Each file below `dir`, by its path there.
    fn files_in(dir: &Path) -> Files {
        let mut files = BTreeMap::new();
        let mut open = vec![(dir.to_owned(), String::new())];
        while let Some((dir, below)) = open.pop() {
            for entry in fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let name = format!("{below}{}", path.file_name().unwrap().to_str().unwrap());
                if path.is_dir() {
                    open.push((path, format!("{name}/")));
                } else {
                    files.insert(name, fs::read(&path).unwrap());
                }
            }
        }
        files
    }

    /// Put `files` back in `dir` as version control does, which leaves what it
    /// does not know.
    fn put_back(dir: &Path, files: &Files) {
        for (path, bytes) in files {
            let path = dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, bytes).unwrap();
        }
    }

    fn copy_of(unit: &str) -> String {
        format!("{SOURCES}/{}", copy_name(&UnitName::new(unit).unwrap()))
    }

    #[test]
    fn a_state_reads_back_as_the_exact_bytes_it_was_written_with() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("registry");
        assert_eq!(read_state(&state, &LIMITS).unwrap(), StateRead::Absent);
        create_state(&state, &genesis(), &LIMITS).unwrap();
        assert_eq!(present(&state), genesis());
        write_state(&state, &genesis(), &first(), &LIMITS).unwrap();
        assert_eq!(present(&state), first());
    }

    #[test]
    fn an_artifact_is_laid_out_and_a_copy_has_a_mark_before_each_line() {
        let dir = holding(&first());
        let files = files_in(dir.path());
        assert_eq!(
            String::from_utf8_lossy(&files[INVENTORY]),
            "{\n  \"kind\": \"inventory\",\n  \"text\": \"\\u00e9\\n\",\n  \"n\": [\n    1\n  ]\n}\n"
        );
        assert_eq!(files[&copy_of("src/app.ts")], b"|a = 'Save'\n");
    }

    #[test]
    fn what_is_kept_in_another_form_is_read_and_written_anew() {
        let dir = holding(&first());
        // An earlier version wrote a copy without the marks, and a tool may lay
        // an artifact out its own way.
        for source in &first().sources {
            let copy = copy_of(source.snapshot.unit().as_str());
            fs::write(dir.path().join(copy), &source.bytes).unwrap();
        }
        let inventory = first().step.unwrap().inventory;
        fs::write(dir.path().join(INVENTORY), inventory).unwrap();
        assert_eq!(present(dir.path()), first());
        // The inventory and the source of `src/lib/menu.ts` stay as they are.
        let next = StoredState {
            step: first().step,
            ..second()
        };
        write_state(dir.path(), &first(), &next, &LIMITS).unwrap();
        assert_eq!(files_in(dir.path()), files_in(holding(&next).path()));
    }

    #[test]
    fn the_pointer_names_each_file_by_its_digest_with_a_line_for_a_source() {
        let dir = holding(&first());
        let pointer = fs::read_to_string(dir.path().join(POINTER)).unwrap();
        let digest = |bytes: &[u8]| digest_of(bytes).as_str().to_owned();
        let step = first().step.unwrap();
        for line in [
            format!("  \"registry\": \"{}\",", digest(&first().registry)),
            format!("    \"update\": \"{}\",", digest(&step.update)),
            format!("    \"inventory\": \"{}\"", digest(&step.inventory)),
        ] {
            assert!(pointer.lines().any(|own| own == line), "{line}\n{pointer}");
        }
        let sources = pointer.lines().filter(|line| line.contains("\"unit\":"));
        assert_eq!(sources.count(), 3);
    }

    #[test]
    fn a_digest_tells_a_state_from_another_whatever_its_layout() {
        let dir = holding(&first());
        let digest = || state_digest(dir.path(), &LIMITS).unwrap();
        assert_eq!(digest(), Some(first().digest()));
        let (mut edited, mut planned) = (first(), first());
        edited.sources[0] = source("src/app.ts", "a = 'Saved'\n");
        planned.step = second().step;
        for other in [second(), edited, planned, genesis()] {
            assert_ne!(first().digest(), other.digest());
        }
        let path = dir.path().join(POINTER);
        let text = fs::read_to_string(&path).unwrap();
        fs::write(&path, text.replace("  ", "\t")).unwrap();
        assert_eq!(digest(), Some(first().digest()));
        fs::remove_file(&path).unwrap();
        assert_eq!(digest(), None);
    }

    #[test]
    fn a_copy_is_named_by_the_digest_of_the_name_of_its_unit() {
        // `printf src/app.ts | shasum -a 256`
        assert_eq!(
            copy_of("src/app.ts"),
            "sources/841254fe75488c1bd4cd7f68f00b4be0.txt"
        );
    }

    #[test]
    fn units_that_differ_in_case_alone_or_by_a_directory_are_kept_apart() {
        let state = updated(
            1,
            &[
                ("src/App.ts", "a\n"),
                ("src/a.b.ts", "b\n"),
                ("src/a/b.ts", "c\n"),
                ("src/app.ts", "d\n"),
            ],
        );
        assert_eq!(present(holding(&state).path()), state);
    }

    #[test]
    fn an_artifact_that_cannot_be_kept_exactly_is_not_written() {
        let dir = holding(&first());
        let mut state = second();
        state.registry = b"{\n\"kind\" : \"registry\"}".to_vec();
        assert!(matches!(
            write_state(dir.path(), &first(), &state, &LIMITS),
            Err(StateFailure::Unreadable(
                _,
                "an artifact this state cannot keep exactly"
            ))
        ));
        assert_eq!(files_in(dir.path()), files_in(holding(&first()).path()));
    }

    #[test]
    fn a_file_that_could_not_be_read_again_is_not_written() {
        let dir = holding(&first());
        // With a mark in each line, the copy holds as many.
        let of_size = |bytes: u64| {
            let last = usize::try_from(bytes - 2 * 500 - 1).unwrap();
            let text = "\n".repeat(500) + &"a".repeat(last);
            updated(2, &[("src/app.ts", &text)])
        };
        let one_more = of_size(LIMITS.source_bytes + 1);
        assert!(matches!(
            write_state(dir.path(), &first(), &one_more, &LIMITS),
            Err(StateFailure::TooLarge(_, most)) if most == LIMITS.source_bytes
        ));
        assert_eq!(files_in(dir.path()), files_in(holding(&first()).path()));
        // One as large as may be read is.
        let most = of_size(LIMITS.source_bytes);
        write_state(dir.path(), &first(), &most, &LIMITS).unwrap();
        // Not shown when it differs, as it is large.
        let is_most = present(dir.path()) == most;
        assert!(is_most);
    }

    #[test]
    fn a_new_state_drops_what_it_no_longer_keeps() {
        let dir = holding(&first());
        write_state(dir.path(), &first(), &third(), &LIMITS).unwrap();
        assert_eq!(files_in(dir.path()), files_in(holding(&third()).path()));
        write_state(dir.path(), &third(), &genesis(), &LIMITS).unwrap();
        assert_eq!(files_in(dir.path()), files_in(holding(&genesis()).path()));
    }

    #[test]
    fn a_file_that_is_no_copy_is_left_where_it_is() {
        let dir = holding(&first());
        // The last two are nearly named as a copy is: too short, and no digest.
        let long = format!("sources/{}.txt", "g".repeat(COPY_DIGITS));
        let stray = [
            "sources/notes.txt",
            "sources/src.app.ts",
            "README.md",
            "sources/decade.txt",
            &long,
        ];
        for stray in stray {
            fs::write(dir.path().join(stray), "mine").unwrap();
        }
        write_state(dir.path(), &first(), &second(), &LIMITS).unwrap();
        for stray in stray {
            assert_eq!(fs::read(dir.path().join(stray)).unwrap(), b"mine");
        }
    }

    #[test]
    fn only_the_files_that_change_are_written() {
        let dir = holding(&first());
        WRITTEN.take();
        write_state(dir.path(), &first(), &second(), &LIMITS).unwrap();
        let pending = dir.path().join(PENDING);
        let (app, new) = (copy_of("src/app.ts"), copy_of("src/new.ts"));
        let changed = [REGISTRY, UPDATE, INVENTORY, &app, &new, POINTER];
        assert_eq!(WRITTEN.take(), changed.map(|path| pending.join(path)));
    }

    #[test]
    fn a_write_stopped_anywhere_leaves_the_state_there_was_or_the_one_it_wrote() {
        let whole = files_in(holding(&third()).path());
        let mut changes = 0;
        let (mut kept, mut replaced) = (0, 0);
        loop {
            let dir = holding(&first());
            let write = || write_state(dir.path(), &first(), &second(), &LIMITS);
            let is_done = stopped_after(changes, write).is_some();
            let now = present(dir.path());
            if now == first() {
                kept += 1;
                assert_eq!(replaced, 0, "after {changes} changes");
            } else {
                replaced += 1;
                assert_eq!(now, second(), "after {changes} changes");
            }
            // The next write does the rest, and leaves nothing of either.
            write_state(dir.path(), &now, &third(), &LIMITS).unwrap();
            assert_eq!(files_in(dir.path()), whole, "after {changes} changes");
            if is_done {
                break;
            }
            changes += 1;
        }
        // Six files are written and moved, and one copy is removed.
        assert!(kept > 6 && replaced > 6, "{kept} {replaced}");
    }

    #[test]
    fn a_write_stopped_while_it_does_the_rest_of_another_leaves_a_state_too() {
        for first_stop in 0.. {
            let dir = holding(&first());
            let write = || write_state(dir.path(), &first(), &second(), &LIMITS);
            let is_done = stopped_after(first_stop, write).is_some();
            let files = files_in(dir.path());
            let was = present(dir.path());
            for second_stop in 0.. {
                let dir = tempfile::tempdir().unwrap();
                put_back(dir.path(), &files);
                let write = || write_state(dir.path(), &was, &third(), &LIMITS);
                let is_done = stopped_after(second_stop, write).is_some();
                let now = present(dir.path());
                assert!(now == was || now == third(), "{first_stop} {second_stop}");
                if is_done {
                    break;
                }
            }
            if is_done {
                break;
            }
        }
    }

    #[test]
    fn the_files_there_were_can_be_put_back_wherever_a_write_was_stopped() {
        for changes in 0.. {
            let dir = holding(&first());
            let before = files_in(dir.path());
            let write = || write_state(dir.path(), &first(), &second(), &LIMITS);
            let is_done = stopped_after(changes, write).is_some();
            put_back(dir.path(), &before);
            assert_eq!(present(dir.path()), first(), "after {changes} changes");
            write_state(dir.path(), &first(), &third(), &LIMITS).unwrap();
            assert_eq!(present(dir.path()), third(), "after {changes} changes");
            if is_done {
                break;
            }
        }
    }

    #[test]
    fn a_first_write_that_was_stopped_can_be_made_again() {
        for changes in 0.. {
            let dir = tempfile::tempdir().unwrap();
            let state = dir.path().join("registry");
            let write = || create_state(&state, &genesis(), &LIMITS);
            let is_done = stopped_after(changes, write).is_some();
            match read_state(&state, &LIMITS).unwrap() {
                StateRead::Absent => create_state(&state, &genesis(), &LIMITS).unwrap(),
                StateRead::Present(now) => assert_eq!(now, genesis()),
            }
            assert_eq!(present(&state), genesis(), "after {changes} changes");
            if is_done {
                break;
            }
        }
    }

    #[test]
    fn a_first_state_that_cannot_be_written_leaves_no_directory() {
        let dir = tempfile::tempdir().unwrap();
        let state = dir.path().join("registry");
        let small = StateLimits {
            file_bytes: 1,
            ..LIMITS
        };
        let failure = create_state(&state, &genesis(), &small).unwrap_err();
        assert!(
            matches!(failure, StateFailure::TooLarge(_, 1)),
            "{failure:?}"
        );
        assert!(!state.exists());
        // One that holds something stays, whatever that is.
        fs::create_dir(&state).unwrap();
        fs::write(state.join("notes.txt"), "kept").unwrap();
        assert_eq!(
            create_state(&state, &genesis(), &LIMITS),
            Err(StateFailure::Exists)
        );
        assert!(state.join("notes.txt").exists());
    }

    #[test]
    fn what_a_stopped_write_left_can_be_done_with_no_other_write() {
        for changes in 0.. {
            let dir = holding(&first());
            let write = || write_state(dir.path(), &first(), &second(), &LIMITS);
            let is_done = stopped_after(changes, write).is_some();
            let now = present(dir.path());
            settle_state(dir.path(), &LIMITS).unwrap();
            assert_eq!(files_in(dir.path()), files_in(holding(&now).path()));
            if is_done {
                break;
            }
        }
    }

    #[test]
    fn a_state_replaced_since_it_was_read_is_not_written_over() {
        let mut overtaken = 0;
        for changes in 0.. {
            let dir = holding(&first());
            let write = || write_state(dir.path(), &first(), &second(), &LIMITS);
            let is_done = stopped_after(changes, write).is_some();
            // Its files may be pending still, which are not this write's to
            // move, or to remove.
            if present(dir.path()) == second() {
                overtaken += 1;
                assert_eq!(
                    write_state(dir.path(), &first(), &third(), &LIMITS),
                    Err(StateFailure::Overtaken)
                );
                assert_eq!(present(dir.path()), second());
                settle_state(dir.path(), &LIMITS).unwrap();
                assert_eq!(files_in(dir.path()), files_in(holding(&second()).path()));
            }
            if is_done {
                break;
            }
        }
        assert!(overtaken > 1);
    }

    #[test]
    fn a_state_version_control_puts_there_during_a_write_is_not_written_over() {
        let checked_out = files_in(holding(&third()).path());
        let put_in = |dir: &Path| {
            MEANWHILE.set(Some((dir.to_owned(), checked_out.clone())));
        };
        let dir = holding(&first());
        put_in(dir.path());
        assert_eq!(
            write_state(dir.path(), &first(), &second(), &LIMITS),
            Err(StateFailure::Overtaken)
        );
        let empty = tempfile::tempdir().unwrap();
        put_in(empty.path());
        assert_eq!(
            create_state(empty.path(), &genesis(), &LIMITS),
            Err(StateFailure::Overtaken)
        );
        for dir in [dir, empty] {
            assert_eq!(present(dir.path()), third());
            assert!(!dir.path().join(PENDING).exists());
        }
    }

    /// What becomes of [`first`] when [`second`] is to replace it and a change
    /// is denied for a moment in which version control puts `files` there, for
    /// each of the changes, one after another.
    fn denied_at_each_change(files: &Files) -> Vec<(tempfile::TempDir, Result<(), StateFailure>)> {
        let mut all = Vec::new();
        loop {
            let dir = holding(&first());
            DENIED.set(Some((all.len(), dir.path().to_owned(), files.clone())));
            let written = write_state(dir.path(), &first(), &second(), &LIMITS);
            if DENIED.take().is_some() {
                // `current.json` and five others are moved, and a copy is
                // removed.
                assert_eq!(all.len(), 7);
                return all;
            }
            all.push((dir, written));
        }
    }

    #[test]
    fn what_is_denied_for_a_moment_is_changed_after_it() {
        let whole = files_in(holding(&second()).path());
        for (change, (dir, written)) in denied_at_each_change(&Files::new()).iter().enumerate() {
            assert_eq!(*written, Ok(()), "{change}");
            assert_eq!(files_in(dir.path()), whole, "{change}");
        }
    }

    #[test]
    fn a_state_version_control_puts_there_while_a_file_is_denied_is_not_written_over() {
        // It has the copy that the write would remove.
        let other = updated(
            4,
            &[
                ("src/app.ts", "a = 'Fourth'\n"),
                ("src/old.ts", "c = 'Old'\n"),
            ],
        );
        let checked_out = files_in(holding(&other).path());
        for (change, (dir, written)) in denied_at_each_change(&checked_out).iter().enumerate() {
            assert_eq!(present(dir.path()), other, "{change}");
            // Once `current.json` was replaced, the state was written.
            let is_written = change > 0;
            assert_eq!(*written == Ok(()), is_written, "{change}: {written:?}");
            assert_eq!(
                *written == Err(StateFailure::Overtaken),
                !is_written,
                "{change}: {written:?}"
            );
            // The next write is made from it, and leaves nothing of the other.
            write_state(dir.path(), &other, &second(), &LIMITS).unwrap();
            assert_eq!(
                files_in(dir.path()),
                files_in(holding(&second()).path()),
                "{change}"
            );
        }
    }

    #[test]
    fn nothing_is_written_while_another_writes() {
        let dir = holding(&first());
        fs::create_dir(dir.path().join(PENDING)).unwrap();
        let other = Lock::take(dir.path()).unwrap().unwrap();
        let writes: [&(dyn Fn() -> Result<(), StateFailure> + Sync); 3] = [
            &|| write_state(dir.path(), &first(), &second(), &LIMITS),
            &|| create_state(dir.path(), &second(), &LIMITS),
            &|| settle_state(dir.path(), &LIMITS),
        ];
        std::thread::scope(|scope| {
            for write in writes.map(|write| scope.spawn(write)) {
                assert_eq!(write.join().unwrap(), Err(StateFailure::Overtaken));
            }
        });
        assert_eq!(present(dir.path()), first());
        assert!(dir.path().join(PENDING).exists());
        drop(other);
        write_state(dir.path(), &first(), &second(), &LIMITS).unwrap();
        assert_eq!(files_in(dir.path()), files_in(holding(&second()).path()));
    }

    #[test]
    fn a_state_that_is_replaced_while_it_is_read_is_read_as_one() {
        let dir = holding(&first());
        // Else a write that fails would leave the reads waiting for a state.
        let is_over = AtomicBool::new(false);
        let written = std::thread::scope(|scope| {
            let reads = scope.spawn(|| {
                let mut read = [0_usize; 2];
                while read.iter().any(|times| *times < 50) && !is_over.load(Ordering::Relaxed) {
                    match read_state(dir.path(), &LIMITS) {
                        Ok(StateRead::Present(now)) if now == first() => read[0] += 1,
                        Ok(StateRead::Present(now)) if now == second() => read[1] += 1,
                        // Replaced again each time it was read anew.
                        Err(StateFailure::Overtaken) => {}
                        other => panic!("{other:?}"),
                    }
                }
            });
            let mut written = Ok(());
            while written.is_ok() && !reads.is_finished() {
                written = write_state(dir.path(), &first(), &second(), &LIMITS)
                    .and_then(|()| write_state(dir.path(), &second(), &first(), &LIMITS));
            }
            is_over.store(true, Ordering::Relaxed);
            written
        });
        assert_eq!(written, Ok(()));
    }

    /// What [`read_or_absent`] gives where no state is found the first `none`
    /// times and [`first`] is then, in a directory that `is_empty` or not.
    fn found_after(none: usize, is_empty: bool) -> Option<StateRead> {
        let mut looks = 0;
        let whole = || {
            looks += 1;
            Ok((looks > none).then(first))
        };
        read_or_absent(whole, || Ok(is_empty)).unwrap()
    }

    #[test]
    fn a_first_state_that_is_put_there_while_it_is_looked_for_is_read() {
        assert_eq!(found_after(1, false), Some(StateRead::Present(first())));
        assert_eq!(found_after(2, false), Some(StateRead::Present(first())));
        assert_eq!(found_after(1, true), Some(StateRead::Absent));
        assert_eq!(found_after(usize::MAX, false), None);
    }

    /// What [`read_whole`] gives where `kept` is said to be kept, one after
    /// another and the last from then on, and the first `failures` readings of
    /// its files fail; and how often its files are read.
    fn read_as(
        kept: &[Option<StoredState>],
        failures: usize,
    ) -> (Result<Option<StoredState>, StateFailure>, usize) {
        let mut said = kept.iter().chain(std::iter::repeat(kept.last().unwrap()));
        let mut reads = 0;
        let read = read_whole(
            || Ok(said.next().unwrap().as_ref().map(Pointer::of)),
            |pointer| {
                reads += 1;
                if reads <= failures {
                    return Err(StateFailure::Unreadable(REGISTRY.into(), "a missing file"));
                }
                let mut states = kept.iter().flatten();
                Ok(states
                    .find(|state| Pointer::of(state) == *pointer)
                    .unwrap()
                    .clone())
            },
        );
        (read, reads)
    }

    #[test]
    fn a_file_that_is_missing_only_for_a_moment_is_looked_for_again() {
        // Another state was kept meanwhile, and this one is again.
        let kept = [Some(first())];
        assert_eq!(read_as(&kept, 0), (Ok(Some(first())), 1));
        assert_eq!(read_as(&kept, 1), (Ok(Some(first())), 2));
        assert_eq!(read_as(&kept, 2), (Ok(Some(first())), 3));
    }

    #[test]
    fn a_file_that_goes_on_missing_is_told_as_missing() {
        assert_eq!(
            read_as(&[Some(first())], usize::MAX),
            (
                Err(StateFailure::Unreadable(REGISTRY.into(), "a missing file")),
                LOOKS
            )
        );
    }

    #[test]
    fn the_looks_for_one_state_are_not_those_for_another() {
        // Each is looked for as often as may be but once, and then the next.
        let one = |state: StoredState| vec![Some(state); LOOKS - 1];
        let kept = [one(first()), one(second()), one(third())].concat();
        assert_eq!(
            read_as(&kept, 3 * (LOOKS - 1)),
            (Ok(Some(third())), 3 * (LOOKS - 1) + 1)
        );
    }

    #[test]
    fn a_state_replaced_each_time_it_is_read_is_overtaken() {
        let kept: Vec<_> = [first(), second()]
            .into_iter()
            .cycle()
            .take(READS + 1)
            .map(Some)
            .collect();
        assert_eq!(
            read_as(&kept, usize::MAX),
            (Err(StateFailure::Overtaken), READS)
        );
        assert_eq!(read_as(&kept, READS - 1).1, READS);
        assert!(read_as(&kept, READS - 1).0.is_ok());
    }

    #[test]
    fn a_state_that_is_gone_when_it_is_read_again_is_none() {
        assert_eq!(read_as(&[Some(first()), None], 1), (Ok(None), 1));
        assert_eq!(read_as(&[None], 0), (Ok(None), 0));
    }

    /// One that is removed while it is open elsewhere is there, and denied to
    /// all, until it is closed there too.
    #[cfg(windows)]
    #[test]
    fn a_file_that_is_being_removed_is_read_as_none() {
        use std::os::windows::fs::OpenOptionsExt;

        /// `FILE_FLAG_DELETE_ON_CLOSE`.
        const DELETE_ON_CLOSE: u32 = 0x0400_0000;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("registry.json");
        fs::write(&path, b"{}").unwrap();
        let open = fs::File::open(&path).unwrap();
        let removed = fs::File::options()
            .read(true)
            .custom_flags(DELETE_ON_CLOSE)
            .open(&path)
            .unwrap();
        drop(removed);
        std::thread::scope(|scope| {
            let read = scope.spawn(|| read_file(&path, LIMITS.file_bytes));
            std::thread::sleep(std::time::Duration::from_millis(20));
            drop(open);
            assert_eq!(read.join().unwrap(), Ok(None));
        });
    }

    #[test]
    fn only_an_absent_or_empty_directory_reads_as_no_state() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_state(dir.path(), &LIMITS).unwrap(), StateRead::Absent);
        fs::write(dir.path().join("stray"), b"x").unwrap();
        assert_eq!(unreadable(dir.path()), "files without current.json");
        assert_eq!(
            create_state(dir.path(), &genesis(), &LIMITS),
            Err(StateFailure::Exists)
        );
    }

    #[test]
    fn only_a_directory_holds_a_state() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("registry");
        fs::write(&file, b"x").unwrap();
        assert_eq!(unreadable(&file), "not a directory");
        #[cfg(unix)]
        {
            let kept = holding(&first());
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(kept.path(), &link).unwrap();
            assert_eq!(unreadable(&link), "not a directory");
        }
    }

    #[test]
    fn a_state_is_created_in_a_directory_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("registry");
        fs::write(&file, b"x").unwrap();
        let refused = |path: &Path| Err(StateFailure::Unreadable(path.into(), "not a directory"));
        assert_eq!(create_state(&file, &genesis(), &LIMITS), refused(&file));
        assert_eq!(fs::read(&file).unwrap(), b"x");
        #[cfg(unix)]
        {
            // What a write that was stopped would have left there is another's.
            let elsewhere = tempfile::tempdir().unwrap();
            fs::create_dir(elsewhere.path().join(PENDING)).unwrap();
            fs::write(elsewhere.path().join(PENDING).join("a.txt"), b"mine").unwrap();
            let link = dir.path().join("link");
            std::os::unix::fs::symlink(elsewhere.path(), &link).unwrap();
            assert_eq!(create_state(&link, &genesis(), &LIMITS), refused(&link));
            let kept = Files::from([("pending/a.txt".to_owned(), b"mine".to_vec())]);
            assert_eq!(files_in(elsewhere.path()), kept);
            assert!(link.is_symlink());
        }
    }

    #[test]
    fn a_state_is_not_created_over_another() {
        let dir = holding(&first());
        assert_eq!(
            create_state(dir.path(), &genesis(), &LIMITS),
            Err(StateFailure::Exists)
        );
        assert_eq!(present(dir.path()), first());
    }

    #[test]
    fn a_damaged_state_is_refused_not_repaired() {
        type Damage = fn(&Path);
        let copy = |dir: &Path| dir.join(copy_of("src/app.ts"));
        let cases: [(&str, Damage); 8] = [
            ("a missing file", |dir| {
                fs::remove_file(dir.join(UPDATE)).unwrap();
            }),
            ("a missing file", |dir| {
                fs::remove_file(dir.join(copy_of("src/app.ts"))).unwrap();
            }),
            ("not what current.json names", |dir| {
                let other = files_in(holding(&second()).path());
                fs::write(dir.join(REGISTRY), &other[REGISTRY]).unwrap();
            }),
            ("not what current.json names", |dir| {
                fs::write(dir.join(copy_of("src/app.ts")), "|a = 'Save'\r\n").unwrap();
            }),
            ("not a state pointer", |dir| {
                fs::write(dir.join(POINTER), b"{}").unwrap();
            }),
            ("not a state pointer", |dir| {
                fs::write(dir.join(POINTER), b"<<<<<<< HEAD\n{}\n").unwrap();
            }),
            ("another state format", |dir| {
                let text = fs::read_to_string(dir.join(POINTER)).unwrap();
                let other = text.replace("\"revision\": \"0\"", "\"revision\": \"1\"");
                assert_ne!(other, text);
                fs::write(dir.join(POINTER), other).unwrap();
            }),
            ("another state format", |dir| {
                let text = fs::read_to_string(dir.join(POINTER)).unwrap();
                let other = text.replace(FORMAT, "other-registry-state");
                assert_ne!(other, text);
                fs::write(dir.join(POINTER), other).unwrap();
            }),
        ];
        for (why, damage) in cases {
            let dir = holding(&first());
            assert!(copy(dir.path()).exists());
            damage(dir.path());
            assert_eq!(unreadable(dir.path()), why);
        }
    }

    #[test]
    fn a_state_in_the_form_of_an_earlier_version_is_said_to_be_one() {
        let dir = tempfile::tempdir().unwrap();
        let pointer = dir.path().join(POINTER);
        let earlier =
            r#"{"format":"intlify-local-registry-state","revision":"0","step":true,"sources":[]}"#;
        fs::write(&pointer, earlier).unwrap();
        assert_eq!(
            read_state(dir.path(), &LIMITS),
            Err(StateFailure::Outdated(pointer.clone()))
        );
        fs::write(&pointer, earlier.replace("intlify-", "other-")).unwrap();
        assert_eq!(unreadable(dir.path()), "not a state pointer");
    }

    #[test]
    fn an_artifact_a_tool_laid_out_anew_is_read_as_it_was() {
        let dir = holding(&first());
        for path in [REGISTRY, UPDATE, INVENTORY, POINTER] {
            let path = dir.path().join(path);
            let text = fs::read_to_string(&path).unwrap();
            fs::write(&path, text.replace('\n', "\r\n").replace("  ", "\t")).unwrap();
        }
        assert_eq!(present(dir.path()), first());
    }

    #[test]
    fn reading_stays_within_its_bounds() {
        let dir = holding(&first());
        let pointer = dir.path().join(POINTER);
        // The largest file of this state.
        let largest = fs::metadata(&pointer).unwrap().len();
        let reads = |file_bytes| {
            let limits = StateLimits {
                file_bytes,
                ..LIMITS
            };
            read_state(dir.path(), &limits)
        };
        assert_eq!(reads(largest), Ok(StateRead::Present(first())));
        assert_eq!(
            reads(largest - 1),
            Err(StateFailure::TooLarge(pointer, largest - 1))
        );
        // The largest bound reads a file whole instead of overflowing.
        assert_eq!(reads(u64::MAX), Ok(StateRead::Present(first())));
    }

    #[test]
    fn the_sources_read_are_those_a_project_may_have() {
        let dir = holding(&first());
        // The sources of the first state hold 11, 11 and 10 bytes, and each
        // copy one more.
        let reads = |sources, source_bytes, all_source_bytes| {
            let limits = StateLimits {
                sources,
                source_bytes,
                all_source_bytes,
                ..LIMITS
            };
            read_state(dir.path(), &limits)
        };
        assert_eq!(reads(3, 12, 32), Ok(StateRead::Present(first())));
        let app = copy_name(first().sources[0].snapshot.unit());
        let app = dir.path().join(SOURCES).join(app);
        assert_eq!(reads(3, 11, 32), Err(StateFailure::TooLarge(app, 11)));
        let refused = |why| Err(StateFailure::Unreadable(dir.path().join(POINTER), why));
        assert_eq!(
            reads(2, 12, 32),
            refused("it names more sources than a project may have")
        );
        assert_eq!(
            reads(3, 12, 31),
            refused("it names larger sources than a project may have")
        );
    }

    #[test]
    fn no_state_is_written_that_could_not_be_read_again() {
        // The sources of the first state hold 11, 11 and 10 bytes.
        let within = |sources, all_source_bytes| StateLimits {
            sources,
            all_source_bytes,
            ..LIMITS
        };
        for (limits, why) in [
            (
                within(2, 32),
                "it names more sources than a project may have",
            ),
            (
                within(3, 31),
                "it names larger sources than a project may have",
            ),
        ] {
            let dir = holding(&third());
            let (before, pointer) = (files_in(dir.path()), dir.path().join(POINTER));
            assert_eq!(
                write_state(dir.path(), &third(), &first(), &limits),
                Err(StateFailure::Unreadable(pointer, why))
            );
            assert_eq!(files_in(dir.path()), before);
            let empty = tempfile::tempdir().unwrap();
            assert!(create_state(empty.path(), &first(), &limits).is_err());
            assert!(!empty.path().exists());
        }
        let dir = holding(&third());
        write_state(dir.path(), &third(), &first(), &within(3, 32)).unwrap();
        assert_eq!(present(dir.path()), first());
    }

    #[cfg(unix)]
    #[test]
    fn writing_never_follows_a_link_in_the_place_of_a_file() {
        let dir = holding(&first());
        let outside = tempfile::tempdir().unwrap();
        let (file, folder) = (outside.path().join("a.ts"), outside.path().join("b"));
        fs::write(&file, b"untouched").unwrap();
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("c.ts"), b"untouched").unwrap();
        // The new source's copy, and the directory of what is pending.
        std::os::unix::fs::symlink(&file, dir.path().join(copy_of("src/new.ts"))).unwrap();
        std::os::unix::fs::symlink(&folder, dir.path().join(PENDING)).unwrap();
        write_state(dir.path(), &first(), &second(), &LIMITS).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"untouched");
        assert_eq!(fs::read(folder.join("c.ts")).unwrap(), b"untouched");
        assert_eq!(files_in(dir.path()), files_in(holding(&second()).path()));
    }

    #[test]
    fn a_file_in_the_place_of_a_directory_is_told_as_that() {
        for place in ["artifacts", "sources"] {
            let dir = holding(&first());
            let directory = dir.path().join(place);
            fs::remove_dir_all(&directory).unwrap();
            fs::write(&directory, b"x").unwrap();
            assert_eq!(unreadable(dir.path()), "not a directory", "{place}");
        }
    }

    #[test]
    fn a_file_in_the_place_of_what_is_pending_goes() {
        let dir = holding(&first());
        fs::write(dir.path().join(PENDING), b"x").unwrap();
        assert_eq!(present(dir.path()), first());
        write_state(dir.path(), &first(), &second(), &LIMITS).unwrap();
        assert_eq!(files_in(dir.path()), files_in(holding(&second()).path()));
    }

    /// A registry that holds [`second`] and one more that does, where a link
    /// in `place` of the first leads to the same place of the other.
    #[cfg(unix)]
    fn linked(place: &str) -> (tempfile::TempDir, tempfile::TempDir) {
        let (dir, other) = (holding(&second()), holding(&second()));
        let below = place.strip_prefix(PENDING).unwrap_or(place);
        let target = other.path().join(below.trim_start_matches('/'));
        let link = dir.path().join(place);
        if link.exists() {
            fs::remove_dir_all(&link).unwrap();
        }
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(target, link).unwrap();
        (dir, other)
    }

    #[cfg(unix)]
    #[test]
    fn the_files_of_another_registry_are_not_taken_through_a_link_to_it() {
        for place in ["pending", "pending/artifacts", "pending/sources"] {
            let (dir, other) = linked(place);
            assert_eq!(present(dir.path()), second(), "{place}");
            settle_state(dir.path(), &LIMITS).unwrap();
            assert_eq!(present(other.path()), second(), "{place}");
            assert_eq!(files_in(dir.path()), files_in(other.path()), "{place}");
        }
    }

    /// The next write would not move it to its place either.
    #[cfg(unix)]
    #[test]
    fn a_file_that_only_a_link_leads_to_is_missing() {
        for place in ["pending", "pending/artifacts"] {
            let (dir, _other) = linked(place);
            fs::remove_file(dir.path().join(UPDATE)).unwrap();
            assert_eq!(unreadable(dir.path()), "a missing file", "{place}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_registry_that_a_link_leads_out_of_is_neither_read_nor_written() {
        for place in ["artifacts", "sources"] {
            let (dir, other) = linked(place);
            let refused = StateFailure::Unreadable(dir.path().join(place), "not a directory");
            let read = read_state(dir.path(), &LIMITS);
            assert_eq!(read.as_ref(), Err(&refused), "{place}");
            let written = write_state(dir.path(), &second(), &third(), &LIMITS);
            assert_eq!(written, Err(refused), "{place}");
            assert_eq!(files_in(other.path()), files_in(holding(&second()).path()));
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_not_read_as_a_state_file() {
        let dir = holding(&first());
        let elsewhere = dir.path().join("elsewhere");
        fs::rename(dir.path().join(REGISTRY), &elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, dir.path().join(REGISTRY)).unwrap();
        assert_eq!(unreadable(dir.path()), "not a regular file");
    }
}
