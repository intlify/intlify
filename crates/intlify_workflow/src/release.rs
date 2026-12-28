// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The Release of a production Web build.
//!
//! A production build is prepared once, and its basis says from what: the
//! configuration it read, the identity registry, the Store, and the sources,
//! each as a digest. Every module of the build is made from that one
//! preparation, so that a build writes one state of its project. The files
//! are read again before the build writes its outputs and before its manifest
//! names them, and the build stops where that is not the state they are in.
//!
//! The definition each requirement selected, the generated locale modules,
//! and the revisions of the specifications give the link identity, which
//! the catalog, each locale module, and each lowered unit carry, for the
//! runtime to refuse a module of another build. It follows only what the
//! modules and the units agree on, so an edit that changes no message keeps
//! it, and the locale modules keep their bytes. The Release manifest records
//! the basis, the selections, and the link identity with the integrity of
//! each output, and the Release identity is the digest of the whole
//! manifest without that identity. Nothing in a manifest names a place on
//! disk or a time, so the same inputs give the same bytes.
//!
//! A copy of the outputs, such as a deployment, is checked against its
//! manifest by [`verify`]: the manifest's identity has to be the digest of
//! its content, and each file it names has to be there with the bytes of
//! its digest.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io::{self, Read as _};
use std::path::Path;

use intlify_authoring::MessageProjection;
use intlify_planning::Coverage;
use intlify_shared_json::encoding::{
    digest_bytes, digest_reader, encoded_length, hash, Domain, EncodingFailure,
};
use intlify_shared_json::token::IntegrityDigest;
use intlify_store::StoreFile;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::config::ProjectConfig;
use crate::limits::STATE_LIMITS;
use crate::project::STATE_DIR;
use crate::sources::CapturedUnit;

/// What a Release manifest is.
pub const FORMAT: &str = "intlify-web-release";

/// The manifest's file, at the top of a build's output.
pub const MANIFEST_FILE: &str = "intlify-release.json";

/// The largest manifest [`verify`] reads.
const MAX_MANIFEST_BYTES: u64 = 64 * 1024 * 1024;

/// The revision of the manifest's form and of the generated modules' form.
/// Both stay at `0` until Intlify works end to end.
pub const REVISION: &str = "0";

/// What a production build read, each part as a `sha256:` digest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Basis {
    /// The members of the configuration the build read.
    pub configuration: String,
    /// The files of the identity registry.
    pub registry: String,
    /// The Store file of each requested locale.
    pub store: String,
    /// The bytes of each source unit.
    pub sources: String,
}

impl Basis {
    /// What changed from `pinned` to `self`, by what a reader calls it:
    /// the first part that differs, or `None` when nothing did.
    #[must_use]
    pub fn changed_from(&self, pinned: &Self) -> Option<&'static str> {
        [
            (&self.configuration, &pinned.configuration, "configuration"),
            (&self.registry, &pinned.registry, "identity registry"),
            (&self.store, &pinned.store, "Store"),
            (&self.sources, &pinned.sources, "sources"),
        ]
        .into_iter()
        .find_map(|(now, then, part)| (now != then).then_some(part))
    }
}

/// The definition one requirement selected.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Selection {
    /// The message's Intent ID.
    pub intent_id: String,
    /// Its revision.
    pub revision: String,
    /// The requested locale.
    pub locale: String,
    /// The locale the selected definition is written in: the requested
    /// locale itself, or one that stands in for it as the configuration
    /// allows.
    pub definition_locale: String,
    /// The digest of the definition, as the build parsed it.
    pub definition: String,
}

/// What the build's outputs carry and its manifest records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// What the build read.
    pub basis: Basis,
    /// Each requirement's selected definition, by Intent ID and locale.
    pub selections: Vec<Selection>,
    /// The identity every generated module and lowered unit carries.
    pub link: String,
}

/// One file of the build's output, as the build tool names and hashes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Output {
    /// The file's path below the output directory, with `/` separators.
    pub file: String,
    /// What it holds, each once in this order: `catalog`, `locale`,
    /// `services`, `unit`.
    pub roles: Vec<String>,
    /// The locales of the locale modules it holds, if it holds any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub locales: Vec<String>,
    /// The `sha256:` digest of its bytes.
    pub integrity: String,
}

/// The manifest a production build writes beside its outputs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: String,
    /// Always [`REVISION`].
    pub revision: String,
    /// The digest of the manifest without this member.
    pub identity: String,
    /// The identity the generated modules and lowered units carry.
    pub link: String,
    /// What the build read.
    pub basis: Basis,
    /// The revisions of what the outputs follow.
    pub specification: Specification,
    /// The locale message text is written in.
    pub source_locale: String,
    /// The requested locales, in the configuration's order.
    pub locales: Vec<String>,
    /// Each requirement's selected definition.
    pub selections: Vec<Selection>,
    /// The outputs that hold generated modules or lowered units.
    pub outputs: Vec<Output>,
}

/// The revisions of what a build's outputs follow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Specification {
    /// The manifest's form.
    pub release: String,
    /// The form of the generated Web modules.
    pub target_web: String,
    /// The version of the Intlify build that made them.
    pub intlify: String,
}

impl Specification {
    /// The revisions of this build.
    #[must_use]
    pub fn current() -> Self {
        Self {
            release: REVISION.to_owned(),
            target_web: REVISION.to_owned(),
            intlify: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }
}

/// Why a file of the basis cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The file system refused it.
    Io(io::ErrorKind),
    /// It is not a regular file.
    NotAFile,
    /// It is larger than its reader takes.
    TooLarge,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(kind) => write!(f, "{kind}"),
            Self::NotAFile => f.write_str("it is not a regular file"),
            Self::TooLarge => f.write_str("it is larger than a build reads"),
        }
    }
}

/// A file of the basis that cannot be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    /// The path below the project root of what could not be read.
    pub path: String,
    /// Why.
    pub refusal: Refusal,
}

/// Why a Release cannot be assembled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReleaseFailure {
    /// A file of the basis cannot be read.
    Unreadable(Unreadable),
    /// A record cannot be digested, for this reason.
    Encoding(&'static str),
}

impl fmt::Display for ReleaseFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable(unreadable) => {
                write!(f, "cannot read {}: {}", unreadable.path, unreadable.refusal)
            }
            Self::Encoding(why) => write!(f, "the Release cannot be recorded: {why}"),
        }
    }
}

fn encoding(failure: EncodingFailure) -> ReleaseFailure {
    ReleaseFailure::Encoding(match failure {
        EncodingFailure::Number => "a record holds a number",
        EncodingFailure::Depth => "a record nests too deeply",
        EncodingFailure::Capacity | EncodingFailure::Overflow | EncodingFailure::Allocation => {
            "a record is too large"
        }
        EncodingFailure::Serialization | EncodingFailure::RecordShape => {
            "a record cannot be serialized"
        }
    })
}

fn presented(bytes: [u8; 32]) -> String {
    IntegrityDigest::from_hash(bytes).as_str().to_owned()
}

/// `H(D, V)` of `value` in the `domain` of one release record, presented as
/// `sha256:`.
fn hashed(domain: &'static str, value: &Value) -> Result<String, ReleaseFailure> {
    hash(Domain::literal(domain), value)
        .map(presented)
        .map_err(encoding)
}

/// How many encoded bytes one group of [`hashed_list`] holds at most,
/// unless one item alone is larger.
const GROUP_BYTES: u64 = 1024 * 1024;

/// The digest of `items` in `domain`, however many there are: the items are
/// taken in groups of at most [`GROUP_BYTES`] encoded bytes, each group is
/// hashed, and then the list of those digests, so that no record is larger
/// than the shared encoding takes, whatever the size of a project.
fn hashed_list(domain: &'static str, items: &[Value]) -> Result<String, ReleaseFailure> {
    let mut groups = Vec::new();
    let mut group: Vec<Value> = Vec::new();
    let mut size = 0;
    for item in items {
        let length = encoded_length(item).map_err(encoding)?;
        if !group.is_empty() && size + length > GROUP_BYTES {
            groups.push(Value::String(hashed(domain, &Value::Array(group))?));
            group = Vec::new();
            size = 0;
        }
        group.push(item.clone());
        size += length;
    }
    if !group.is_empty() {
        groups.push(Value::String(hashed(domain, &Value::Array(group))?));
    }
    hashed(domain, &json!({ "groups": groups }))
}

/// `values` as JSON values.
fn values<T: Serialize>(values: &[T]) -> Result<Vec<Value>, ReleaseFailure> {
    values
        .iter()
        .map(|value| {
            serde_json::to_value(value).map_err(|_| encoding(EncodingFailure::Serialization))
        })
        .collect()
}

/// The `sha256:` digest of `bytes`.
#[must_use]
pub fn digest(bytes: &[u8]) -> String {
    presented(digest_bytes(bytes))
}

/// The digest of the identity registry of `config`, as its files are now,
/// with what `unread` gives for one that cannot be read in the place of the
/// file's digest.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] for a file that `unread` refuses.
pub fn registry_digest(
    config: &ProjectConfig,
    unread: impl Fn(Unreadable) -> Result<String, Unreadable>,
) -> Result<String, ReleaseFailure> {
    let mut files = Vec::new();
    files_below(&config.root, Path::new(STATE_DIR), &mut files);
    files.sort_by(|left, right| left.0.cmp(&right.0));
    let registry = files
        .into_iter()
        .map(|(path, read)| {
            let digest = read.or_else(|refusal| {
                unread(Unreadable {
                    path: path.clone(),
                    refusal,
                })
            })?;
            Ok(json!({ "path": path, "digest": digest }))
        })
        .collect::<Result<Vec<Value>, Unreadable>>()
        .map_err(ReleaseFailure::Unreadable)?;
    hashed_list("web-release-registry", &registry)
}

/// The basis of a build of `config` from `registry`, the digest of its
/// registry, `units`, the sources it captured, and `store`, the bytes of the
/// Store files the build reads its translations from.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] when a record cannot be digested.
pub fn basis_of(
    config: &ProjectConfig,
    registry: String,
    units: &[CapturedUnit],
    store: &[StoreFile],
) -> Result<Basis, ReleaseFailure> {
    // What may meet the requirements of each locale is taken as it resolved,
    // so that two ways to write the same policies give one digest.
    let coverage: Vec<Value> = config
        .requested()
        .into_iter()
        .map(|requested| match requested.coverage {
            Coverage::DirectRequired => json!({
                "locale": requested.locale,
                "mode": "direct-required",
            }),
            Coverage::FallbackAllowed(fallback) => json!({
                "locale": requested.locale,
                "mode": "fallback-allowed",
                "fallback": fallback,
            }),
        })
        .collect();
    // The patterns in any order exclude the same files.
    let mut exclude: Vec<&str> = config
        .exclude
        .patterns()
        .iter()
        .map(crate::exclude::Pattern::as_str)
        .collect();
    exclude.sort_unstable();
    let configuration = json!({
        "profile": config.profile,
        "projectId": config.owner.identity().as_str(),
        "selectionScope": config.scope.as_str(),
        "requestedLocales": config.requested_locales,
        "defaultRequestedLocale": config.default_requested_locale,
        "defaultSourceLocale": config.default_source_locale,
        "coverage": coverage,
        "sourcesExclude": exclude,
        "sourcesTextCheck": config.text_check,
    });
    let store: Vec<Value> = store
        .iter()
        .map(|file| {
            let digest = file.bytes.as_deref().map(digest);
            json!({ "locale": file.locale, "digest": digest })
        })
        .collect();
    let mut sources: Vec<(&str, String)> = units
        .iter()
        .map(|unit| (unit.path.as_str(), digest(&unit.bytes)))
        .collect();
    sources.sort_by(|left, right| left.0.cmp(right.0));
    let sources: Vec<Value> = sources
        .into_iter()
        .map(|(path, digest)| json!({ "path": path, "digest": digest }))
        .collect();
    Ok(Basis {
        configuration: hashed("web-release-configuration", &configuration)?,
        registry,
        store: hashed_list("web-release-store", &store)?,
        sources: hashed_list("web-release-sources", &sources)?,
    })
}

/// Each file below `dir`, a path below `root`, with its path below `root`
/// and its digest, or why it cannot be read. A missing directory has none.
fn files_below(root: &Path, dir: &Path, found: &mut Vec<(String, Result<String, Refusal>)>) {
    let entries = match fs::read_dir(root.join(dir)) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return,
        Err(error) => return found.push((slashed(dir), Err(Refusal::Io(error.kind())))),
    };
    for entry in entries {
        let path = match &entry {
            Ok(entry) => dir.join(entry.file_name()),
            Err(_) => dir.to_owned(),
        };
        let read = match entry.and_then(|entry| fs::symlink_metadata(entry.path())) {
            Ok(metadata) if metadata.is_dir() => {
                files_below(root, &path, found);
                continue;
            }
            Ok(metadata) => file_digest(&root.join(&path), &metadata),
            Err(error) => Err(Refusal::Io(error.kind())),
        };
        found.push((slashed(&path), read));
    }
}

/// The digest of the file at `path`, which `metadata` is of, read as the
/// registry's reader reads a file: a regular file, never through a link, of
/// at most the bytes it reads.
fn file_digest(path: &Path, metadata: &fs::Metadata) -> Result<String, Refusal> {
    let limit = STATE_LIMITS.file_bytes;
    if !metadata.is_file() {
        return Err(Refusal::NotAFile);
    }
    if metadata.len() > limit {
        return Err(Refusal::TooLarge);
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(limit + 1).read_to_end(&mut bytes))
        .map_err(|error| Refusal::Io(error.kind()))?;
    if bytes.len() as u64 > limit {
        return Err(Refusal::TooLarge);
    }
    Ok(digest(&bytes))
}

fn slashed(path: &Path) -> String {
    path.components()
        .map(|component| component.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// The digest of `definition`, a selected definition as the build parsed
/// it, so that a definition written differently with the same meaning has
/// the same digest.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] when the definition cannot be digested.
pub fn definition_digest(definition: &MessageProjection) -> Result<String, ReleaseFailure> {
    let value =
        serde_json::to_value(definition).map_err(|_| encoding(EncodingFailure::Serialization))?;
    hashed("web-release-definition", &value)
}

/// The link identity of a build that selected `selections` and generated
/// `modules`, each locale's module by locale, before they carry it.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] when a record cannot be digested.
pub fn link_identity(
    selections: &[Selection],
    modules: &BTreeMap<String, String>,
) -> Result<String, ReleaseFailure> {
    let modules: Vec<Value> = modules
        .iter()
        .map(|(locale, module)| json!({ "locale": locale, "digest": digest(module.as_bytes()) }))
        .collect();
    hashed(
        "web-release-link",
        &json!({
            "selections": hashed_list("web-release-selections", &values(selections)?)?,
            "modules": modules,
            "specification": Specification::current(),
        }),
    )
}

/// The manifest of `release`, the Release of a build of `config`, whose
/// outputs are `outputs`, ordered by file, with its identity.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] when a record cannot be digested.
pub fn manifest(
    config: &ProjectConfig,
    release: &Release,
    mut outputs: Vec<Output>,
) -> Result<Manifest, ReleaseFailure> {
    for output in &mut outputs {
        output.roles.sort();
        output.roles.dedup();
        output.locales.sort();
        output.locales.dedup();
    }
    outputs.sort_by(|left, right| left.file.cmp(&right.file));
    let mut manifest = Manifest {
        format: FORMAT.to_owned(),
        revision: REVISION.to_owned(),
        identity: String::new(),
        link: release.link.clone(),
        basis: release.basis.clone(),
        specification: Specification::current(),
        source_locale: config.default_source_locale.clone(),
        locales: config.requested_locales.clone(),
        selections: release.selections.clone(),
        outputs,
    };
    manifest.identity = identity_of(&manifest)?;
    Ok(manifest)
}

/// The text of `manifest` as a build writes it: indented JSON, its members
/// in a fixed order, with a final line break.
#[must_use]
pub fn manifest_text(manifest: &Manifest) -> String {
    let mut text = serde_json::to_string_pretty(manifest).expect("a manifest serializes");
    text.push('\n');
    text
}

/// The identity of `manifest`: the digest of every member of the manifest
/// but `identity`, with each of its two lists, the selections and the
/// outputs, as the digest of the list.
///
/// # Errors
///
/// Returns [`ReleaseFailure`] when a record cannot be digested.
pub fn identity_of(manifest: &Manifest) -> Result<String, ReleaseFailure> {
    let mut value =
        serde_json::to_value(manifest).map_err(|_| encoding(EncodingFailure::Serialization))?;
    let members = value
        .as_object_mut()
        .ok_or_else(|| encoding(EncodingFailure::RecordShape))?;
    members.remove("identity");
    for (member, domain) in [
        ("selections", "web-release-selections"),
        ("outputs", "web-release-outputs"),
    ] {
        let Some(Value::Array(items)) = members.remove(member) else {
            return Err(encoding(EncodingFailure::RecordShape));
        };
        members.insert(
            member.to_owned(),
            Value::String(hashed_list(domain, &items)?),
        );
    }
    hashed("web-release-identity", &value)
}

/// What [`verify`] found in a build's output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verification {
    /// The manifest, as it is written.
    pub manifest: Manifest,
    /// Each problem, the identity's first and then each file's in the
    /// manifest's order; none when the output is the Release it names.
    pub problems: Vec<Problem>,
}

/// One way the output differs from its manifest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// The manifest's identity is not the digest of its content, so the
    /// manifest was changed after the build wrote it.
    Identity {
        /// The identity the manifest holds.
        written: String,
        /// The digest of its content.
        computed: String,
    },
    /// The manifest names a file outside the output, by this path, or one
    /// that leads out of it through a link.
    Outside(String),
    /// A file the manifest names is not there.
    Missing(String),
    /// A file the manifest names is not a regular file, such as a
    /// directory or a pipe, and is not read.
    NotAFile(String),
    /// A file the manifest names cannot be read.
    Unreadable(String, io::ErrorKind),
    /// A file's bytes are not the bytes of its digest.
    Changed(String),
}

/// Why [`verify`] cannot check an output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unverifiable {
    /// No manifest is there.
    Missing,
    /// The manifest cannot be read.
    Unreadable(io::ErrorKind),
    /// The manifest is not a regular file, such as a directory or a pipe,
    /// and is not read.
    NotAFile,
    /// The manifest leads out of the directory through a link, and is not
    /// read.
    Outside,
    /// The manifest is larger than any build writes.
    TooLarge,
    /// The manifest is not one this version reads, for this reason.
    Invalid(String),
}

/// Check the build output in `dir` against its manifest: its identity, and
/// the bytes of each file it names. Nothing is written.
///
/// # Errors
///
/// Returns [`Unverifiable`] when the manifest is not there, cannot be read,
/// or is not one this version reads.
pub fn verify(dir: &Path) -> Result<Verification, Unverifiable> {
    verify_within(dir, MAX_MANIFEST_BYTES)
}

fn verify_within(dir: &Path, limit: u64) -> Result<Verification, Unverifiable> {
    // Every file is read where its path leads, and only below the directory
    // as its own path leads, so that a link cannot make another file count.
    let base = fs::canonicalize(dir).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Unverifiable::Missing,
        kind => Unverifiable::Unreadable(kind),
    })?;
    let path = match resolved(&base, &base.join(MANIFEST_FILE)) {
        Resolved::File(path) => path,
        Resolved::Missing => return Err(Unverifiable::Missing),
        Resolved::Outside => return Err(Unverifiable::Outside),
        Resolved::NotAFile => return Err(Unverifiable::NotAFile),
        Resolved::Unreadable(kind) => return Err(Unverifiable::Unreadable(kind)),
    };
    let manifest = read_manifest(&path, limit)?;
    let mut problems = Vec::new();
    let computed = identity_of(&manifest).map_err(|failure| match failure {
        ReleaseFailure::Encoding(why) => {
            Unverifiable::Invalid(format!("its content cannot be digested: {why}"))
        }
        ReleaseFailure::Unreadable(_) => Unverifiable::Invalid(failure.to_string()),
    })?;
    if computed != manifest.identity {
        problems.push(Problem::Identity {
            written: manifest.identity.clone(),
            computed,
        });
    }
    for output in &manifest.outputs {
        if let Some(problem) = checked(&base, output) {
            problems.push(problem);
        }
    }
    Ok(Verification { manifest, problems })
}

/// Where a path leads.
enum Resolved {
    /// A regular file below the directory, by its resolved path.
    File(std::path::PathBuf),
    /// Nothing.
    Missing,
    /// Something outside the directory.
    Outside,
    /// Something other than a regular file.
    NotAFile,
    /// What the file system does not say.
    Unreadable(io::ErrorKind),
}

/// Where `path` leads, as it resolves, from `base`, the resolved directory.
fn resolved(base: &Path, path: &Path) -> Resolved {
    match fs::canonicalize(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Resolved::Missing,
        Err(error) => Resolved::Unreadable(error.kind()),
        Ok(real) if !real.starts_with(base) => Resolved::Outside,
        Ok(real) => match fs::metadata(&real) {
            Ok(metadata) if metadata.is_file() => Resolved::File(real),
            Ok(_) => Resolved::NotAFile,
            Err(error) => Resolved::Unreadable(error.kind()),
        },
    }
}

/// The manifest at `path`, read whole when it is at most `limit` bytes.
fn read_manifest(path: &Path, limit: u64) -> Result<Manifest, Unverifiable> {
    let file = fs::File::open(path).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound => Unverifiable::Missing,
        kind => Unverifiable::Unreadable(kind),
    })?;
    let mut bytes = Vec::new();
    file.take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| Unverifiable::Unreadable(error.kind()))?;
    if bytes.len() as u64 > limit {
        return Err(Unverifiable::TooLarge);
    }
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| {
        Unverifiable::Invalid(if error.is_syntax() || error.is_eof() {
            "it is not JSON".to_owned()
        } else {
            error.to_string()
        })
    })?;
    if manifest.format != FORMAT {
        return Err(Unverifiable::Invalid(format!(
            "its format is {:?}, not {FORMAT:?}",
            manifest.format
        )));
    }
    if manifest.revision != REVISION {
        return Err(Unverifiable::Invalid(format!(
            "its revision is {:?}; this version reads revision {REVISION:?}",
            manifest.revision
        )));
    }
    Ok(manifest)
}

/// What is wrong with `output` below `base`, the resolved directory, if
/// anything.
fn checked(base: &Path, output: &Output) -> Option<Problem> {
    let file = output.file.clone();
    if !inside(&output.file) {
        return Some(Problem::Outside(file));
    }
    let path = match resolved(base, &base.join(&output.file)) {
        Resolved::File(path) => path,
        Resolved::Missing => return Some(Problem::Missing(file)),
        Resolved::Outside => return Some(Problem::Outside(file)),
        Resolved::NotAFile => return Some(Problem::NotAFile(file)),
        Resolved::Unreadable(kind) => return Some(Problem::Unreadable(file, kind)),
    };
    // A block at a time, so that a large file needs no more memory.
    match fs::File::open(path).and_then(digest_reader) {
        Ok(read) => (presented(read) != output.integrity).then_some(Problem::Changed(file)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Some(Problem::Missing(file)),
        Err(error) => Some(Problem::Unreadable(file, error.kind())),
    }
}

/// Whether `file`, a path a manifest names, stays below the output: each
/// of its parts, between `/`, is a name, and none is `.` or `..` or holds a
/// `\` or a `:`.
fn inside(file: &str) -> bool {
    !file.is_empty()
        && file.split('/').all(|part| {
            !part.is_empty() && part != "." && part != ".." && !part.contains(['\\', ':'])
        })
}

#[cfg(test)]
mod tests {
    use intlify_store::Store;

    use super::*;
    use crate::config::read_config;
    use crate::sync::{store_dir, STORE_DIR};
    use crate::test_support::CONFIG;

    /// The Store files of `config` as a build reads them.
    fn store_of(config: &ProjectConfig) -> Vec<StoreFile> {
        Store::read_files(&store_dir(&config.root), &config.requested_locales).unwrap()
    }

    /// The basis of `config` with no sources.
    fn basis(config: &ProjectConfig) -> Result<Basis, ReleaseFailure> {
        basis_of(
            config,
            registry_digest(config, Err)?,
            &[],
            &store_of(config),
        )
    }

    /// A project that also requests Japanese, with a registry of two files
    /// and no Store file yet.
    fn project() -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let config = CONFIG.replace(r#"["en"]"#, r#"["en", "ja"]"#);
        fs::write(root.join("intlify.config.json"), config).unwrap();
        fs::create_dir_all(root.join(STATE_DIR).join("sources")).unwrap();
        fs::write(root.join(STATE_DIR).join("current.json"), "{}").unwrap();
        fs::write(root.join(STATE_DIR).join("sources/src.app.ts"), "app").unwrap();
        let config = read_config(&root.join("intlify.config.json"), None).unwrap();
        assert_eq!(config.requested_locales, ["en", "ja"]);
        (dir, config)
    }

    fn selection(locale: &str, text: &str) -> Selection {
        Selection {
            intent_id: "id-1".to_owned(),
            revision: "rev-1".to_owned(),
            locale: locale.to_owned(),
            definition_locale: locale.to_owned(),
            definition: digest(text.as_bytes()),
        }
    }

    #[test]
    fn the_same_files_give_the_same_basis() {
        let (_root, config) = project();
        assert_eq!(basis(&config), basis(&config));
    }

    #[test]
    fn the_basis_names_no_place_on_disk() {
        let (_one, here) = project();
        let (_other, there) = project();
        assert_ne!(here.root, there.root);
        assert_eq!(basis(&here), basis(&there));
    }

    #[test]
    fn each_member_the_build_reads_is_in_the_configuration_digest() {
        let (dir, config) = project();
        let pinned = basis(&config).unwrap().configuration;
        let base = CONFIG.replace(r#"["en"]"#, r#"["en", "ja"]"#);
        let edits = [
            (r#""web-app""#, r#""web""#),
            (r#""storefront""#, r#""shop""#),
            (r#""storefront.web""#, r#""storefront.app""#),
            (r#"["en", "ja"]"#, r#"["en", "ja", "ru"]"#),
            (
                r#""defaultRequestedLocale": "en""#,
                r#""defaultRequestedLocale": "ja""#,
            ),
            (
                r#""defaultSourceLocale": "en""#,
                r#""defaultSourceLocale": "ja""#,
            ),
        ];
        for (from, to) in edits {
            assert_eq!(base.matches(from).count(), 1, "{from}");
            let path = dir.path().join("edited.config.json");
            fs::write(&path, base.replace(from, to)).unwrap();
            let edited = read_config(&path, None).unwrap();
            let digest = basis(&edited).unwrap().configuration;
            assert_ne!(digest, pinned, "{from} -> {to}");
        }
        // The patterns of the sources, in whichever order they are written.
        let excluding = |patterns: &str| {
            let path = dir.path().join("excluding.config.json");
            fs::write(
                &path,
                base.replace(
                    r#""defaultSourceLocale": "en""#,
                    &format!(
                        r#""defaultSourceLocale": "en", "sources": {{ "exclude": [{patterns}] }}"#
                    ),
                ),
            )
            .unwrap();
            basis(&read_config(&path, None).unwrap())
                .unwrap()
                .configuration
        };
        let one = excluding(r#""**/*.test.*", "**/__mocks__/**""#);
        assert_ne!(one, pinned);
        assert_eq!(one, excluding(r#""**/__mocks__/**", "**/*.test.*""#));
        assert_ne!(one, excluding(r#""**/*.test.*""#));
        assert_eq!(excluding(""), pinned);
        // Whether each string is asked about, which it is unless it is off.
        let checking = |mode: &str| {
            let path = dir.path().join("checking.config.json");
            fs::write(
                &path,
                base.replace(
                    r#""defaultSourceLocale": "en""#,
                    &format!(
                        r#""defaultSourceLocale": "en", "sources": {{ "textCheck": "{mode}" }}"#
                    ),
                ),
            )
            .unwrap();
            basis(&read_config(&path, None).unwrap())
                .unwrap()
                .configuration
        };
        assert_eq!(checking("warn"), pinned);
        assert_ne!(checking("off"), pinned);
    }

    #[test]
    #[cfg(unix)]
    fn a_registry_file_read_through_a_link_is_named() {
        let (dir, config) = project();
        let target = dir.path().join("elsewhere.json");
        fs::write(&target, "{}").unwrap();
        std::os::unix::fs::symlink(&target, dir.path().join(STATE_DIR).join("linked.json"))
            .unwrap();
        assert_eq!(
            basis(&config),
            Err(ReleaseFailure::Unreadable(Unreadable {
                path: ".intlify/registry/linked.json".to_owned(),
                refusal: Refusal::NotAFile,
            }))
        );
    }

    #[test]
    fn the_store_of_the_basis_is_the_bytes_the_build_read() {
        let (dir, config) = project();
        fs::create_dir_all(dir.path().join(STORE_DIR)).unwrap();
        let path = dir.path().join(STORE_DIR).join("ja.json");
        fs::write(&path, "A").unwrap();
        let read = store_of(&config);
        // The file changes after the build read it, and changes back.
        fs::write(&path, "B").unwrap();
        let changed = store_of(&config);
        fs::write(&path, "A").unwrap();
        let registry = registry_digest(&config, Err).unwrap();
        let from_read = basis_of(&config, registry.clone(), &[], &read).unwrap();
        let from_changed = basis_of(&config, registry, &[], &changed).unwrap();
        assert_ne!(from_read.store, from_changed.store);
        assert_eq!(from_read, basis(&config).unwrap());
    }

    #[test]
    fn a_list_larger_than_one_record_takes_is_digested_in_groups() {
        let item = |index: usize| json!(format!("{index}{}", "x".repeat(1024 * 1024)));
        let items: Vec<Value> = (0..40).map(item).collect();
        let digest = hashed_list("web-release-selections", &items).unwrap();
        assert_eq!(
            digest,
            hashed_list("web-release-selections", &items).unwrap()
        );
        let mut changed = items.clone();
        changed[39] = json!("changed");
        assert_ne!(
            digest,
            hashed_list("web-release-selections", &changed).unwrap()
        );
        assert!(hash(
            Domain::literal("web-release-selections"),
            &Value::Array(items)
        )
        .is_err());
    }

    #[test]
    fn each_part_of_the_basis_names_what_changed() {
        let (dir, config) = project();
        let root = dir.path();
        let pinned = basis(&config).unwrap();
        fs::create_dir_all(root.join(STORE_DIR)).unwrap();
        fs::write(root.join(STORE_DIR).join("ja.json"), "{}").unwrap();
        let after_store = basis(&config).unwrap();
        assert_eq!(after_store.changed_from(&pinned), Some("Store"));
        fs::write(root.join(STATE_DIR).join("sources/src.app.ts"), "changed").unwrap();
        let after_registry = basis(&config).unwrap();
        assert_eq!(
            after_registry.changed_from(&after_store),
            Some("identity registry")
        );
        assert_eq!(after_registry.changed_from(&after_registry), None);
    }

    fn modules(code: &str) -> BTreeMap<String, String> {
        BTreeMap::from([("ja".to_owned(), code.to_owned())])
    }

    #[test]
    fn the_link_identity_follows_each_selected_definition_and_module() {
        let one = link_identity(&[selection("ja", "こんにちは")], &modules("a")).unwrap();
        assert_eq!(
            one,
            link_identity(&[selection("ja", "こんにちは")], &modules("a")).unwrap()
        );
        assert_ne!(
            one,
            link_identity(&[selection("ja", "やあ")], &modules("a")).unwrap()
        );
        assert_ne!(
            one,
            link_identity(&[selection("ja", "こんにちは")], &modules("b")).unwrap()
        );
        assert!(one.starts_with("sha256:"), "{one}");
    }

    #[test]
    fn a_manifest_orders_its_outputs_and_its_identity_excludes_itself() {
        let (_root, config) = project();
        let basis = basis(&config).unwrap();
        let selections = vec![selection("ja", "こんにちは")];
        let release = Release {
            link: link_identity(&selections, &modules("a")).unwrap(),
            basis,
            selections,
        };
        let output = |file: &str| Output {
            file: file.to_owned(),
            roles: vec!["locale".to_owned()],
            locales: vec!["ja".to_owned()],
            integrity: digest(file.as_bytes()),
        };
        let made = manifest(&config, &release, vec![output("b.js"), output("a.js")]).unwrap();
        let files: Vec<&str> = made.outputs.iter().map(|o| o.file.as_str()).collect();
        assert_eq!(files, ["a.js", "b.js"]);
        assert_eq!(made.identity, identity_of(&made).unwrap());
        let mut tampered = made.clone();
        tampered.outputs[0].integrity = digest(b"other");
        assert_ne!(identity_of(&tampered).unwrap(), made.identity);
        let mut renamed = made.clone();
        renamed.identity = "sha256:00".to_owned();
        assert_eq!(identity_of(&renamed).unwrap(), made.identity);
    }

    /// A manifest of fixed members, with no identity yet.
    fn fixed_manifest() -> Manifest {
        let sha = |text: &str| digest(text.as_bytes());
        Manifest {
            format: FORMAT.to_owned(),
            revision: REVISION.to_owned(),
            identity: String::new(),
            link: sha("link"),
            basis: Basis {
                configuration: sha("configuration"),
                registry: sha("registry"),
                store: sha("store"),
                sources: sha("sources"),
            },
            specification: Specification {
                release: "0".to_owned(),
                target_web: "0".to_owned(),
                intlify: "0.0.0".to_owned(),
            },
            source_locale: "en".to_owned(),
            locales: vec!["en".to_owned(), "ja".to_owned()],
            selections: vec![selection("ja", "こんにちは")],
            outputs: vec![Output {
                file: "assets/ja.js".to_owned(),
                roles: vec!["locale".to_owned()],
                locales: vec!["ja".to_owned()],
                integrity: sha("ja"),
            }],
        }
    }

    #[test]
    fn the_identity_of_a_manifest_is_fixed_by_its_content() {
        // The identity is what `intlify release verify` recomputes, so the
        // way it is digested only changes on purpose.
        assert_eq!(
            identity_of(&fixed_manifest()).unwrap(),
            "sha256:2c5ed461a922ad62afd353ab51b877974ed322a17c5d4a4347eb3c2997537c3a"
        );
    }

    fn release_of(config: &ProjectConfig) -> Release {
        let basis = basis(config).unwrap();
        let selections = vec![selection("ja", "こんにちは")];
        Release {
            link: link_identity(&selections, &modules("a")).unwrap(),
            basis,
            selections,
        }
    }

    #[test]
    fn a_manifest_lists_each_role_and_locale_of_an_output_once_in_order() {
        let (_root, config) = project();
        let output = Output {
            file: "a.js".to_owned(),
            roles: vec!["unit".to_owned(), "catalog".to_owned(), "unit".to_owned()],
            locales: vec!["ru".to_owned(), "en".to_owned(), "ru".to_owned()],
            integrity: digest(b"a"),
        };
        let made = manifest(&config, &release_of(&config), vec![output]).unwrap();
        assert_eq!(made.outputs[0].roles, ["catalog", "unit"]);
        assert_eq!(made.outputs[0].locales, ["en", "ru"]);
    }

    #[test]
    fn a_manifest_text_reads_back_as_the_manifest() {
        let (_root, config) = project();
        let output = Output {
            file: "a.js".to_owned(),
            roles: vec!["services".to_owned()],
            locales: Vec::new(),
            integrity: digest(b"a"),
        };
        let made = manifest(&config, &release_of(&config), vec![output]).unwrap();
        let text = manifest_text(&made);
        assert!(text.ends_with("}\n"), "{text}");
        // An output without locales leaves the member out.
        assert!(!text.contains("\"locales\": []"), "{text}");
        let read: Manifest = serde_json::from_str(&text).unwrap();
        assert_eq!(read, made);
        assert_eq!(identity_of(&read).unwrap(), made.identity);
    }

    /// A build output in `dir` with two files and the manifest that names
    /// them, as a build writes it.
    fn output(dir: &Path, config: &ProjectConfig) -> Manifest {
        fs::create_dir_all(dir.join("assets")).unwrap();
        let files = [("assets/index.js", "index"), ("assets/ja.js", "ja")];
        let outputs = files
            .iter()
            .map(|(file, code)| {
                fs::write(dir.join(file), code).unwrap();
                Output {
                    file: (*file).to_owned(),
                    roles: vec!["unit".to_owned()],
                    locales: Vec::new(),
                    integrity: digest(code.as_bytes()),
                }
            })
            .collect();
        let made = manifest(config, &release_of(config), outputs).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        made
    }

    fn problems(dir: &Path) -> Vec<Problem> {
        verify(dir).unwrap().problems
    }

    #[test]
    fn an_output_as_its_manifest_names_it_verifies() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        let made = output(&dir, &config);
        let verification = verify(&dir).unwrap();
        assert_eq!(verification.manifest, made);
        assert_eq!(verification.problems, []);
    }

    #[test]
    fn a_changed_missing_or_unreadable_file_is_named() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        output(&dir, &config);
        fs::write(dir.join("assets/index.js"), "indey").unwrap();
        assert_eq!(
            problems(&dir),
            [Problem::Changed("assets/index.js".to_owned())]
        );
        fs::remove_file(dir.join("assets/ja.js")).unwrap();
        fs::create_dir(dir.join("assets/ja.js")).unwrap();
        assert_eq!(
            problems(&dir)[1],
            Problem::NotAFile("assets/ja.js".to_owned())
        );
        fs::remove_dir(dir.join("assets/ja.js")).unwrap();
        // A link that leads to itself leads nowhere the file system can say.
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("ja.js", dir.join("assets/ja.js")).unwrap();
            assert!(matches!(
                &problems(&dir)[1],
                Problem::Unreadable(file, _) if file == "assets/ja.js"
            ));
            fs::remove_file(dir.join("assets/ja.js")).unwrap();
        }
        assert_eq!(
            problems(&dir),
            [
                Problem::Changed("assets/index.js".to_owned()),
                Problem::Missing("assets/ja.js".to_owned()),
            ]
        );
    }

    #[test]
    fn a_manifest_changed_after_the_build_names_its_identity_first() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        let made = output(&dir, &config);
        // A digest written over, to admit a changed file.
        let changed = digest(b"indey");
        let text = manifest_text(&made).replace(&made.outputs[0].integrity, &changed);
        fs::write(dir.join(MANIFEST_FILE), text).unwrap();
        fs::write(dir.join("assets/index.js"), "indey").unwrap();
        let mut edited = made.clone();
        edited.outputs[0].integrity = changed;
        assert_eq!(
            problems(&dir),
            [Problem::Identity {
                written: made.identity.clone(),
                computed: identity_of(&edited).unwrap(),
            }]
        );
    }

    #[test]
    fn a_file_outside_the_output_is_named_and_not_read() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        fs::create_dir_all(&dir).unwrap();
        fs::write(project_dir.path().join("secret.js"), "secret").unwrap();
        let outside = [
            "../secret.js",
            "/secret.js",
            "a\\b.js",
            "c:secret.js",
            "./a.js",
            "a//b.js",
            "",
        ];
        let outputs = outside
            .iter()
            .map(|file| Output {
                file: (*file).to_owned(),
                roles: vec!["unit".to_owned()],
                locales: Vec::new(),
                integrity: digest(b"secret"),
            })
            .collect();
        let made = manifest(&config, &release_of(&config), outputs).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        let mut expected: Vec<Problem> = outside
            .iter()
            .map(|file| Problem::Outside((*file).to_owned()))
            .collect();
        expected.sort_by(|left, right| format!("{left:?}").cmp(&format!("{right:?}")));
        let mut found = problems(&dir);
        found.sort_by(|left, right| format!("{left:?}").cmp(&format!("{right:?}")));
        assert_eq!(found, expected);
    }

    #[test]
    fn an_output_without_a_readable_manifest_cannot_be_verified() {
        let (project_dir, _config) = project();
        let dir = project_dir.path().join("dist");
        assert_eq!(verify(&dir), Err(Unverifiable::Missing));
        // A directory without a manifest has none to verify against.
        fs::create_dir_all(&dir).unwrap();
        assert_eq!(verify(&dir), Err(Unverifiable::Missing));
        fs::create_dir_all(dir.join(MANIFEST_FILE)).unwrap();
        assert_eq!(verify(&dir), Err(Unverifiable::NotAFile));
        // Below a file named as the directory, Unix says nothing can be
        // read; Windows says nothing is there.
        #[cfg(unix)]
        {
            let file = project_dir.path().join("file");
            fs::write(&file, "").unwrap();
            assert!(matches!(verify(&file), Err(Unverifiable::Unreadable(_))));
        }
    }

    fn output_of(file: &str, bytes: &[u8]) -> Output {
        Output {
            file: file.to_owned(),
            roles: vec!["unit".to_owned()],
            locales: Vec::new(),
            integrity: digest(bytes),
        }
    }

    #[test]
    fn an_output_larger_than_a_block_is_digested_as_it_is_read() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        fs::create_dir_all(&dir).unwrap();
        let bytes: Vec<u8> = (0..200_000)
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect();
        fs::write(dir.join("a.js"), &bytes).unwrap();
        let made = manifest(
            &config,
            &release_of(&config),
            vec![output_of("a.js", &bytes)],
        )
        .unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        assert_eq!(problems(&dir), Vec::<Problem>::new());
        let mut changed = bytes;
        changed[150_000] ^= 1;
        fs::write(dir.join("a.js"), changed).unwrap();
        assert_eq!(problems(&dir), [Problem::Changed("a.js".to_owned())]);
    }

    #[test]
    fn an_output_that_is_not_a_regular_file_is_not_read() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        fs::create_dir_all(dir.join("a.js")).unwrap();
        let made = manifest(&config, &release_of(&config), vec![output_of("a.js", b"")]).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        assert_eq!(problems(&dir), [Problem::NotAFile("a.js".to_owned())]);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_is_followed_only_to_a_file_inside_the_output() {
        use std::os::unix::fs::symlink;
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        let outside = project_dir.path().join("outside");
        fs::create_dir_all(dir.join("inner")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("a.js"), "secret").unwrap();
        fs::write(dir.join("inner/b.js"), "inner").unwrap();
        // A file that leads out, a directory that leads out, and a file that
        // leads to another inside.
        symlink(outside.join("a.js"), dir.join("a.js")).unwrap();
        symlink(&outside, dir.join("assets")).unwrap();
        symlink(dir.join("inner/b.js"), dir.join("b.js")).unwrap();
        let outputs = vec![
            output_of("a.js", b"secret"),
            output_of("assets/a.js", b"secret"),
            output_of("b.js", b"inner"),
        ];
        let made = manifest(&config, &release_of(&config), outputs).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        let expected = [
            Problem::Outside("a.js".to_owned()),
            Problem::Outside("assets/a.js".to_owned()),
        ];
        assert_eq!(problems(&dir), expected);
        // The directory named may itself be a link.
        let linked = project_dir.path().join("linked");
        symlink(&dir, &linked).unwrap();
        assert_eq!(problems(&linked), expected);
        // A manifest that leads out is not read.
        fs::rename(dir.join(MANIFEST_FILE), outside.join(MANIFEST_FILE)).unwrap();
        symlink(outside.join(MANIFEST_FILE), dir.join(MANIFEST_FILE)).unwrap();
        assert_eq!(verify(&dir), Err(Unverifiable::Outside));
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_is_not_read_so_nothing_waits_for_its_writer() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        fs::create_dir_all(&dir).unwrap();
        let made = manifest(&config, &release_of(&config), vec![output_of("a.js", b"")]).unwrap();
        fs::write(dir.join(MANIFEST_FILE), manifest_text(&made)).unwrap();
        for path in [dir.join("a.js"), project_dir.path().join("pipe")] {
            let status = std::process::Command::new("mkfifo")
                .arg(&path)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let (send, receive) = std::sync::mpsc::channel();
        let (output, manifest_dir) = (dir.clone(), project_dir.path().join("piped"));
        fs::create_dir_all(&manifest_dir).unwrap();
        std::os::unix::fs::symlink(project_dir.path().join("pipe"), manifest_dir.join("x"))
            .unwrap();
        fs::rename(
            project_dir.path().join("pipe"),
            manifest_dir.join(MANIFEST_FILE),
        )
        .unwrap();
        std::thread::spawn(move || {
            let _ = send.send((verify(&output), verify(&manifest_dir)));
        });
        let (output, manifest) = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("verify waits on a pipe");
        assert_eq!(
            output.unwrap().problems,
            [Problem::NotAFile("a.js".to_owned())]
        );
        assert_eq!(manifest, Err(Unverifiable::NotAFile));
    }

    #[test]
    fn a_manifest_this_version_does_not_read_is_named_invalid() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        let made = output(&dir, &config);
        let text = manifest_text(&made);
        let invalid = |text: &str| {
            fs::write(dir.join(MANIFEST_FILE), text).unwrap();
            match verify(&dir) {
                Err(Unverifiable::Invalid(reason)) => reason,
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(invalid("not json"), "it is not JSON");
        assert_eq!(invalid(&text[..text.len() / 2]), "it is not JSON");
        assert!(invalid(&text.replacen('{', "{\n  \"extra\": \"x\",", 1)).contains("extra"));
        assert_eq!(
            invalid(&text.replace("\"intlify-web-release\"", "\"intlify-other\"")),
            "its format is \"intlify-other\", not \"intlify-web-release\""
        );
        assert_eq!(
            invalid(&text.replacen("\"revision\": \"0\"", "\"revision\": \"1\"", 1)),
            "its revision is \"1\"; this version reads revision \"0\""
        );
    }

    #[test]
    fn a_manifest_past_the_limit_is_not_read() {
        let (project_dir, config) = project();
        let dir = project_dir.path().join("dist");
        let made = output(&dir, &config);
        let size = manifest_text(&made).len() as u64;
        assert!(verify_within(&dir, size).is_ok());
        assert_eq!(verify_within(&dir, size - 1), Err(Unverifiable::TooLarge));
    }
}
