// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify init`: what a project needs before its first identity update,
//! written in one run and without questions.
//!
//! The configuration file declares one profile, `app`, with the five
//! members the other commands read; the registry starts empty; and the
//! project's `AGENTS.md` gets a short section, between markers, that
//! points coding agents at the guide the package ships. A project's
//! `CLAUDE.md` keeps Claude Code from reading `AGENTS.md`, so one that is
//! there gets a section too, with the line that has it read. Everything is
//! checked before anything is written, and a run that stops after that
//! removes what it wrote, as far as it can; a section that it cannot take
//! out of `AGENTS.md` again is named. The registry is made by the identity
//! init alone, which makes its directory or writes nothing, so a run never
//! removes a registry another run made; a configuration file written only in
//! part goes at once. A file with a section is replaced in one step, so a
//! write that fails leaves it as it was, and read again just before that, so
//! an edit saved up to then stays; one saved between the two is lost. One
//! that is not a regular file, such as a symbolic link, is not written, nor
//! is one that Git wrote in place of a link.
//!
//! The project's ID is the one named, or else the `name` of the
//! `package.json` beside the configuration file without its scope, or else
//! the directory's name, each made into an identity. The selection scope is
//! the project's ID followed by `.web`.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use intlify_authoring::Token;
use serde_json::Value;

use crate::config::{read_bounded, read_config, ConfigFailure, ProjectConfig};
use crate::identity::{self, IdentityFailure};
use crate::project::{state_dir, STATE_DIR};

/// The file coding agents read their instructions from.
pub const AGENTS_FILE: &str = "AGENTS.md";

/// The file Claude Code reads its instructions from. It reads
/// [`AGENTS_FILE`] beside it only when the file says so.
pub const CLAUDE_FILE: &str = "CLAUDE.md";

/// The line of [`CLAUDE_FILE`] that has Claude Code read [`AGENTS_FILE`].
pub const CLAUDE_IMPORT: &str = "@AGENTS.md";

/// The line that opens the section this command keeps in [`AGENTS_FILE`],
/// and in [`CLAUDE_FILE`].
const START: &str = "<!--INTLIFY START-->";

/// The line that closes it.
const END: &str = "<!--INTLIFY END-->";

/// A section this command keeps in a file.
struct Section {
    /// The section, markers included.
    text: &'static str,
    /// Whether a file says what the section does, for sure: in it, or in
    /// words of its own. `None` where the section is all that says it, and
    /// says it wherever in the file it is.
    said: Option<fn(&str) -> bool>,
    /// Where in a file without the section it goes.
    place: fn(&str) -> usize,
}

/// The section of [`AGENTS_FILE`].
const AGENTS: Section = Section {
    text: "<!--INTLIFY START-->

# Localizing with Intlify

This project localizes its UI text with Intlify. Write UI text directly in the source, in the source locale; there are no translation keys or catalogs to keep.

Before changing UI text, the Intlify configuration, or anything under `.intlify/`, read `node_modules/intlify/AGENTS.md`.

<!--INTLIFY END-->",
    said: None,
    place: str::len,
};

/// The section of [`CLAUDE_FILE`]. Its markers are comments, which Claude
/// Code leaves out of what it reads. It goes first, where no block of code
/// or of HTML that the file opens can hold it.
const CLAUDE: Section = Section {
    text: "<!--INTLIFY START-->

@AGENTS.md

<!--INTLIFY END-->",
    said: Some(imports_agents),
    place: after_front_matter,
};

/// The ID of the one profile the configuration declares. Nothing but the
/// configuration file keeps it, so it can be renamed there at any time.
const PROFILE: &str = "app";

/// What `intlify init` is asked to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The configuration file to create.
    pub config: PathBuf,
    /// The project's ID, or `None` to derive it.
    pub project: Option<String>,
    /// The locale the UI text is written in.
    pub source_locale: String,
    /// The locales UI text is translated into, as named.
    pub target_locales: Vec<String>,
    /// Whether to keep the sections in [`AGENTS_FILE`] and [`CLAUDE_FILE`].
    pub agents: bool,
    /// Whether the project's strings are asked about, each that nothing
    /// decides about; otherwise the configuration turns that off.
    pub text_check: bool,
}

/// What happened to a file that has a section of this command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SectionChange {
    /// The file did not exist and was created with the section.
    Created,
    /// The section was added to the file.
    Added,
    /// The section between the markers was replaced.
    Updated,
    /// The file already held the section, or what it says.
    Unchanged,
    /// The file is a symbolic link to another one, and was left as it is.
    Left,
    /// The file holds nothing but a path, as one that Git wrote in place of a
    /// symbolic link, and was left as it is.
    LeftPath,
}

/// What `intlify init` wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The configuration as the other commands read it.
    pub config: ProjectConfig,
    /// What happened to [`AGENTS_FILE`], unless it was to be left alone.
    pub agents: Option<SectionChange>,
    /// What happened to [`CLAUDE_FILE`], when there is one, unless it was to
    /// be left alone.
    pub claude: Option<SectionChange>,
}

/// Why `intlify init` wrote nothing, or stopped part way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaffoldFailure {
    /// The configuration file already exists.
    ConfigExists {
        /// The configuration file.
        config: PathBuf,
        /// Whether a registry is kept beside it.
        registry: bool,
    },
    /// A registry is already kept, without the configuration file.
    RegistryExists {
        /// The directory of the registry.
        registry: PathBuf,
        /// The configuration file that is not there.
        config: PathBuf,
    },
    /// The named project ID is not an identity.
    Project(String),
    /// No project ID could be derived.
    NoProject(PathBuf),
    /// A named locale is not a locale.
    Locale(String),
    /// A file with a section holds a marker without its pair, or more than
    /// one.
    Markers(PathBuf),
    /// A file to have a section is not a regular file; a symbolic link in
    /// place of the agents file is one.
    NotAFile(PathBuf),
    /// A file to have a section holds nothing but a path, as one that Git
    /// wrote in place of a symbolic link.
    HoldsPath(PathBuf),
    /// A file to have a section cannot be read; one whose text is not UTF-8
    /// is invalid data.
    Unread(PathBuf, io::ErrorKind),
    /// A file to have a section cannot be written.
    Unwritten(PathBuf, io::ErrorKind),
    /// The run stopped once it had written the section of [`AGENTS_FILE`],
    /// which may still be there.
    SectionLeft {
        /// Why it stopped.
        why: Box<ScaffoldFailure>,
        /// What it did to the file.
        agents: SectionChange,
    },
    /// The configuration file would be the agents file.
    SameFile(PathBuf),
    /// The configuration file could not be written.
    Io(PathBuf, io::ErrorKind),
    /// The written configuration could not be read back.
    Config(ConfigFailure),
    /// The registry could not be created.
    Identity(IdentityFailure),
}

impl fmt::Display for ScaffoldFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfigExists { config, .. } => write!(
                f,
                "{} already exists, so nothing was written; edit it, or remove it and the {STATE_DIR} directory beside it to start over",
                config.display()
            ),
            Self::RegistryExists { registry, config } => write!(
                f,
                "an identity registry is already kept in {} without {}, so nothing was written; put the configuration file back, or remove the registry to start over",
                registry.display(),
                config.display()
            ),
            Self::Project(id) => write!(
                f,
                "the project ID `{id}` is not an identity: write lowercase letters, digits, `.`, `_` and `-`, starting and ending with a letter or a digit"
            ),
            Self::NoProject(dir) => write!(
                f,
                "no project ID can be made from the package.json name or the name of {}; name one with --project <id>",
                dir.display()
            ),
            Self::Locale(locale) => write!(
                f,
                "`{locale}` is not a locale: write subtags of ASCII letters and digits joined by `-`, such as `en` or `pt-BR`"
            ),
            Self::Markers(path) => write!(
                f,
                "{} holds an Intlify marker without its pair, or more than one section, so nothing was written; fix the markers {START} and {END}, or pass --no-agents",
                path.display()
            ),
            Self::NotAFile(path) => write!(
                f,
                "{} is not a regular file, such as a symbolic link, so nothing was written; pass --no-agents, and point coding agents at node_modules/intlify/AGENTS.md yourself",
                path.display()
            ),
            Self::HoldsPath(path) => write!(
                f,
                "{} holds nothing but a path, as Git writes a symbolic link where links are off, so nothing was written; pass --no-agents, and point coding agents at node_modules/intlify/AGENTS.md yourself",
                path.display()
            ),
            Self::Unread(path, kind) => write!(
                f,
                "{} cannot be read, so nothing was written: {kind}; pass --no-agents to leave it alone",
                path.display()
            ),
            Self::Unwritten(path, kind) => write!(
                f,
                "{} cannot be written, so nothing was: {kind}; pass --no-agents to leave it alone",
                path.display()
            ),
            Self::SectionLeft { why, .. } => write!(
                f,
                "{why}; the section written to AGENTS.md before that may still be there"
            ),
            Self::SameFile(path) => write!(
                f,
                "the configuration cannot be written to {}, which coding agents read their instructions from, so nothing was written; name another file with --config, or pass --no-agents",
                path.display()
            ),
            Self::Io(path, kind) => write!(f, "cannot write {}: {kind}", path.display()),
            Self::Config(failure) => write!(f, "the written configuration cannot be read back: {failure}"),
            Self::Identity(failure) => write!(f, "{failure}"),
        }
    }
}

/// Write what `request` asks for, after checking every part of it. A run
/// that stops once it has started writing removes what it wrote, as far as
/// it can.
pub fn scaffold(request: &Request) -> Result<Report, ScaffoldFailure> {
    let root = root_of(&request.config);
    let registry = state_dir(&root);
    let kept = fs::symlink_metadata(&registry).is_ok();
    if fs::symlink_metadata(&request.config).is_ok() {
        return Err(ScaffoldFailure::ConfigExists {
            config: request.config.clone(),
            registry: kept,
        });
    }
    if kept {
        return Err(ScaffoldFailure::RegistryExists {
            registry,
            config: request.config.clone(),
        });
    }
    let project = match &request.project {
        Some(id) if Token::new(id).is_ok() => id.clone(),
        Some(id) => return Err(ScaffoldFailure::Project(id.clone())),
        None => derived_project(&root)?,
    };
    let locales = requested(&request.source_locale, &request.target_locales)?;
    let agents = if request.agents {
        // Compared as a case-insensitive file system would.
        let name = request.config.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| name.eq_ignore_ascii_case(AGENTS_FILE)) {
            return Err(ScaffoldFailure::SameFile(request.config.clone()));
        }
        let agents = root.join(AGENTS_FILE);
        sectioned(&agents, &AGENTS)?;
        // Whether there is one is asked now: the configuration file may be
        // written under its name.
        let claude = Some(root.join(CLAUDE_FILE));
        let claude = claude.filter(|path| fs::symlink_metadata(path).is_ok());
        if let Some(path) = claude.as_deref().filter(|path| !is_link(path)) {
            sectioned(path, &CLAUDE)?;
        }
        Some((agents, claude))
    } else {
        None
    };
    // The directory that holds the registry stays if it was there before,
    // and otherwise goes with the registry once it is empty.
    let holder = registry.parent().map(Path::to_path_buf);
    let held = holder
        .as_deref()
        .is_some_and(|dir| fs::symlink_metadata(dir).is_ok());
    let text = config_text(
        &project,
        &locales,
        &request.source_locale,
        request.text_check,
    );
    write_new(&request.config, &text)?;
    // The identity init makes the registry or leaves none, so the registry is
    // this run's to remove only once it is made.
    let undo = |made: bool| {
        if made {
            let _ = fs::remove_dir_all(&registry);
        }
        if let Some(dir) = holder.as_deref().filter(|_| !held) {
            let _ = fs::remove_dir(dir);
        }
        remove_written(&request.config, &text);
    };
    let config = read_config(&request.config, None).map_err(|failure| {
        undo(false);
        ScaffoldFailure::Config(failure)
    })?;
    identity::init(&config).map_err(|failure| {
        undo(false);
        ScaffoldFailure::Identity(failure)
    })?;
    let changed = agents
        .map(|(agents, claude)| guide_agents(&agents, claude.as_deref()))
        .transpose()
        .inspect_err(|_| undo(true))?;
    let (agents, claude) = changed.unzip();
    Ok(Report {
        config,
        agents,
        claude: claude.flatten(),
    })
}

/// Keep the section in the agents file, `agents`, and the one that has
/// Claude Code read it in `claude`, the project's file for it, if it has
/// one.
fn guide_agents(
    agents: &Path,
    claude: Option<&Path>,
) -> Result<(SectionChange, Option<SectionChange>), ScaffoldFailure> {
    let Some(claude) = claude else {
        return Ok((keep_section(agents, &AGENTS)?.change, None));
    };
    if is_link(claude) {
        let change = keep_section(agents, &AGENTS)?.change;
        return Ok((change, Some(followed(claude, agents))));
    }
    // The second is written beside its file before the first is replaced: a
    // disk that has no room for it has none to put the first back either.
    let (first, second) = keep_both(agents, claude, staged(claude, &CLAUDE)?)?;
    Ok((first, Some(second)))
}

/// Keep the section in the agents file, `agents`, and then replace `claude`
/// with what was `staged` for it. When that fails, the first is put back, as
/// far as it can be.
fn keep_both(
    agents: &Path,
    claude: &Path,
    second: Staged<'_>,
) -> Result<(SectionChange, SectionChange), ScaffoldFailure> {
    let first = keep_section(agents, &AGENTS)?;
    let second =
        replace(claude, &CLAUDE, second).map_err(|why| stopped_after(agents, &first, why))?;
    Ok((first.change, second.change))
}

/// The failure of a run that wrote `first` to the agents file, `agents`, and
/// then stopped for `why`. The file is put back, and one that may still have
/// the section is named, whatever the run stopped for.
fn stopped_after(agents: &Path, first: &Sectioned, why: ScaffoldFailure) -> ScaffoldFailure {
    if put_back(agents, first) {
        ScaffoldFailure::SectionLeft {
            why: Box::new(why),
            agents: first.change,
        }
    } else {
        why
    }
}

/// Whether the file at `path` is a symbolic link, or stands for one.
fn is_link(path: &Path) -> bool {
    path.is_symlink()
        || matches!(read_regular(path), Ok(Some((text, _))) if holds_a_path(path, &text))
}

/// Whether `text`, which the file at `path` holds, is nothing but the path of
/// another, with no line end. Git writes a symbolic link as such a file where
/// links are off, as they may be on Windows, and takes what is written to it
/// for the path of the link.
fn holds_a_path(path: &Path, text: &str) -> bool {
    let target = Path::new(text);
    // The other file need not be there: this run may be what makes it.
    let named = target
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
        && !text.starts_with(['@', '\u{feff}'])
        && !text.contains(char::is_whitespace);
    // Asking for an absolute path may reach another host on Windows.
    let there =
        || target.is_relative() && path.parent().is_some_and(|dir| dir.join(target).is_file());
    named || there()
}

/// What there is to change for Claude Code, whose file is `link`, which is
/// not written: nothing where it is a symbolic link that leads to the agents
/// file, `agents`, or to a file beside that one that has it read. An import
/// is resolved from the file it is in, so one elsewhere names another file.
fn followed(link: &Path, agents: &Path) -> SectionChange {
    if !link.is_symlink() {
        return SectionChange::LeftPath;
    }
    let reads = || {
        let target = fs::canonicalize(link).ok()?;
        let agents = fs::canonicalize(agents).ok()?;
        if target == agents {
            return Some(true);
        }
        let text = String::from_utf8(read_bounded(&target).ok()?).ok()?;
        Some(target.parent() == agents.parent() && imports_agents(&text))
    };
    if reads().unwrap_or(false) {
        SectionChange::Unchanged
    } else {
        SectionChange::Left
    }
}

/// The directory the configuration file `config` is in; a bare file name
/// is in the current directory.
fn root_of(config: &Path) -> PathBuf {
    config
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// A file with a section of this command in it.
#[derive(PartialEq)]
struct Sectioned {
    /// The file as it was, and its permissions, when there was one.
    before: Option<(String, fs::Permissions)>,
    /// The file with the section.
    text: String,
    /// What the section changes.
    change: SectionChange,
}

/// The file at `path` with `section` in it. Refused when the file is not a
/// regular one of UTF-8 text, when its markers are not one pair, and when it
/// has to change but cannot be written.
fn sectioned(path: &Path, section: &Section) -> Result<Sectioned, ScaffoldFailure> {
    let before = read_regular(path)?;
    let current = before.as_ref().map(|(text, _)| text.as_str());
    if current.is_some_and(|text| holds_a_path(path, text)) {
        return Err(ScaffoldFailure::HoldsPath(path.to_owned()));
    }
    let (text, change) =
        with_section(current, section).ok_or_else(|| ScaffoldFailure::Markers(path.to_owned()))?;
    if before.is_some() && change != SectionChange::Unchanged {
        // Replacing the file would succeed where writing it is not allowed.
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(|error| unwritten(path, &error))?;
    }
    Ok(Sectioned {
        before,
        text,
        change,
    })
}

/// The text of the file at `path`, and its permissions, when there is one.
/// Refused when it is not a regular one of UTF-8 text. Its kind is asked for
/// first, so that a link is followed, or a pipe waited on, only when it takes
/// the place of the file right after that.
fn read_regular(path: &Path) -> Result<Option<(String, fs::Permissions)>, ScaffoldFailure> {
    let unread = |error: io::Error| ScaffoldFailure::Unread(path.to_owned(), error.kind());
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        metadata => metadata.map_err(unread)?,
    };
    if !metadata.is_file() {
        return Err(ScaffoldFailure::NotAFile(path.to_owned()));
    }
    let text = fs::read_to_string(path).map_err(unread)?;
    Ok(Some((text, metadata.permissions())))
}

/// A file with a section in it, and that text written beside the file, unless
/// the section changes nothing.
type Staged<'p> = (Sectioned, Option<Beside<'p>>);

/// The file at `path` with `section` in it, ready to be replaced.
fn staged<'p>(path: &'p Path, section: &Section) -> Result<Staged<'p>, ScaffoldFailure> {
    let kept = sectioned(path, section)?;
    if kept.change == SectionChange::Unchanged {
        return Ok((kept, None));
    }
    let permissions = kept
        .before
        .as_ref()
        .map(|(_, permissions)| permissions.clone());
    let beside =
        Beside::write(path, &kept.text, permissions).map_err(|error| unwritten(path, &error))?;
    Ok((kept, Some(beside)))
}

/// Replace the file at `path` with what was `staged` for `section`, in one
/// step, so that a write that fails leaves it as it was. One that is no
/// longer as it was then is started over from, so that an edit stays that was
/// saved before the file is read here; one saved between that and the
/// replacement is lost.
fn replace(
    path: &Path,
    section: &Section,
    (kept, beside): Staged<'_>,
) -> Result<Sectioned, ScaffoldFailure> {
    if sectioned(path, section)? != kept {
        drop(beside);
        return keep_section(path, section);
    }
    beside
        .map_or(Ok(()), Beside::place)
        .map_err(|error| unwritten(path, &error))?;
    Ok(kept)
}

/// Keep `section` in the file at `path`.
fn keep_section(path: &Path, section: &Section) -> Result<Sectioned, ScaffoldFailure> {
    replace(path, section, staged(path, section)?)
}

/// The failure of a file with a section that `error` kept from being written.
fn unwritten(path: &Path, error: &io::Error) -> ScaffoldFailure {
    ScaffoldFailure::Unwritten(path.to_owned(), error.kind())
}

/// Put the file at `path` back as it was before `kept` was written to it,
/// with the permissions it has by now, unless something else was written to
/// it since, or took its place. A change saved between the last look at it
/// and the replacement is lost, as when [`replace`] writes it. Returns whether
/// the section may still be in it: one that was edited counts while its first
/// marker is there, and so does whatever is there and cannot be read, or is no
/// regular file.
fn put_back(path: &Path, kept: &Sectioned) -> bool {
    if kept.change == SectionChange::Unchanged {
        return false;
    }
    let before = kept.before.as_ref().map(|(text, permissions)| {
        // Written before the file is read, so that an edit has the least time
        // to be lost, and with the permissions it had until those it has by
        // now are known.
        Beside::write(path, text, Some(permissions.clone()))
    });
    if let Some(permissions) = as_written(path, &kept.text) {
        let _ = match before {
            Some(before) => before.and_then(|before| {
                fs::set_permissions(&before.temporary, permissions)?;
                before.place()
            }),
            None => fs::remove_file(path),
        };
    }
    let was = kept.before.as_ref().map(|(text, _)| text);
    match read_regular(path) {
        Ok(now) => now.is_some_and(|(now, _)| now.contains(START) && Some(&now) != was),
        Err(_) => true,
    }
}

/// Remove the file at `path`, which held `text` once this run had made it,
/// unless something else was written to it since or took its place, or it
/// cannot be read. A change saved between the last look at it and the removal
/// is lost.
fn remove_written(path: &Path, text: &str) {
    if as_written(path, text).is_some() {
        let _ = fs::remove_file(path);
    }
}

/// The permissions of the file at `path`, while it is as this run wrote it: a
/// regular one that holds `text`, not a link to such a file.
fn as_written(path: &Path, text: &str) -> Option<fs::Permissions> {
    let (now, permissions) = read_regular(path).ok()??;
    (now == text).then_some(permissions)
}

/// A file written beside the one at `path`, to replace it in one step. One
/// that does not is removed.
pub(crate) struct Beside<'p> {
    path: &'p Path,
    temporary: PathBuf,
}

impl<'p> Beside<'p> {
    /// Write `text` beside the file at `path`, with `permissions` when there
    /// are any.
    pub(crate) fn write(
        path: &'p Path,
        text: &str,
        permissions: Option<fs::Permissions>,
    ) -> io::Result<Self> {
        use std::io::Write as _;
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        let temporary = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        let beside = Self { path, temporary };
        let written = file.write_all(text.as_bytes());
        drop(file);
        written?;
        if let Some(permissions) = permissions {
            fs::set_permissions(&beside.temporary, permissions)?;
        }
        Ok(beside)
    }

    /// Replace the file.
    pub(crate) fn place(self) -> io::Result<()> {
        fs::rename(&self.temporary, self.path)
    }
}

impl Drop for Beside<'_> {
    fn drop(&mut self) {
        // Nothing is there once it has replaced the file.
        let _ = fs::remove_file(&self.temporary);
    }
}

/// The project ID made from the `name` of the `package.json` in `root`,
/// without its scope, or else from the name of `root`.
fn derived_project(root: &Path) -> Result<String, ScaffoldFailure> {
    // A manifest that is missing or unreadable names nothing; the
    // directory does.
    let from_manifest = read_bounded(&root.join("package.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .and_then(|value| value.get("name").and_then(Value::as_str).map(str::to_owned));
    let directory = fs::canonicalize(root).ok().and_then(|path| {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
    });
    from_manifest
        .as_deref()
        .and_then(identity_from)
        .or_else(|| directory.as_deref().and_then(identity_from))
        .ok_or_else(|| ScaffoldFailure::NoProject(root.to_owned()))
}

/// `name`, without an npm scope, made into an identity: lowercased, each run
/// of characters other than letters, digits, `.` and `_` made one `-`, and
/// trimmed to start and end with a letter or a digit. `None` when nothing of
/// it is left.
fn identity_from(name: &str) -> Option<String> {
    let base = name.rsplit('/').next().unwrap_or(name);
    let mut made = String::with_capacity(base.len());
    for ch in base.chars().map(|ch| ch.to_ascii_lowercase()) {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || matches!(ch, '.' | '_') {
            made.push(ch);
        } else if !made.ends_with('-') {
            made.push('-');
        }
    }
    let trimmed = made.trim_matches(|ch: char| !(ch.is_ascii_lowercase() || ch.is_ascii_digit()));
    Token::new(trimmed).is_ok().then(|| trimmed.to_owned())
}

/// The requested locales: the source locale first, then each target
/// locale, once.
fn requested(source: &str, targets: &[String]) -> Result<Vec<String>, ScaffoldFailure> {
    let mut locales = vec![source.to_owned()];
    for locale in std::iter::once(source).chain(targets.iter().map(String::as_str)) {
        if !is_locale(locale) {
            return Err(ScaffoldFailure::Locale(locale.to_owned()));
        }
        if !locales.iter().any(|known| known == locale) {
            locales.push(locale.to_owned());
        }
    }
    Ok(locales)
}

/// Whether `text` has the shape of a locale identifier, as the
/// configuration reader checks it.
fn is_locale(text: &str) -> bool {
    !text.is_empty()
        && text
            .split('-')
            .all(|subtag| !subtag.is_empty() && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

/// The patterns of the files under `src` that a new configuration says are
/// no source units: the tests and the mocks most projects keep beside their
/// code.
pub const EXCLUDED: [&str; 4] = [
    "**/*.test.*",
    "**/*.spec.*",
    "**/__tests__/**",
    "**/__mocks__/**",
];

/// The configuration file, laid out as a formatter would leave it. It says
/// nothing of `text_check` unless it is off.
fn config_text(project: &str, locales: &[String], source: &str, text_check: bool) -> String {
    let string = |text: &str| Value::String(text.to_owned()).to_string();
    let locales = locales
        .iter()
        .map(|locale| string(locale))
        .collect::<Vec<_>>()
        .join(", ");
    let excluded = EXCLUDED
        .iter()
        .map(|pattern| string(pattern))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{{\n  \"schemaVersion\": \"0\",\n  \"profiles\": {{\n    {profile}: {{\n      \"projectId\": {project},\n      \"selectionScope\": {scope},\n      \"requestedLocales\": [{locales}],\n      \"defaultRequestedLocale\": {source},\n      \"defaultSourceLocale\": {source},\n      \"sources\": {{\n        \"exclude\": [{excluded}]{text_check}\n      }}\n    }}\n  }}\n}}\n",
        profile = string(PROFILE),
        project = string(project),
        scope = string(&format!("{project}.web")),
        source = string(source),
        text_check = if text_check {
            ""
        } else {
            ",\n        \"textCheck\": \"off\""
        },
    )
}

/// Create the file at `path` with `text`; an existing one is not replaced,
/// and one written only in part is removed.
fn write_new(path: &Path, text: &str) -> Result<(), ScaffoldFailure> {
    use std::io::Write as _;
    let failed = |error: io::Error| ScaffoldFailure::Io(path.to_owned(), error.kind());
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(failed)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    written.map_err(|error| {
        let _ = fs::remove_file(path);
        failed(error)
    })
}

/// `current`, the text of a file if it exists, with `section` in it:
/// between the markers it already has, or else in the section's place,
/// unless it says the same already. A section whose markers are where it may
/// not be read moves to its place. `None` when the markers are not one pair
/// in order.
fn with_section(current: Option<&str>, section: &Section) -> Option<(String, SectionChange)> {
    let Some(text) = current else {
        return Some((format!("{}\n", section.text), SectionChange::Created));
    };
    match (text.matches(START).count(), text.matches(END).count()) {
        (0, 0) if section.said.is_some_and(|said| said(text)) => {
            Some((text.to_owned(), SectionChange::Unchanged))
        }
        (0, 0) => {
            // A blank line sets it apart from what is above and below.
            let (above, below) = text.split_at((section.place)(text));
            let before = match above.trim_start_matches('\u{feff}').chars().next_back() {
                None => "",
                Some('\n') => "\n",
                Some(_) => "\n\n",
            };
            let after = if below.is_empty() || below.starts_with(['\n', '\r']) {
                "\n"
            } else {
                "\n\n"
            };
            Some((
                format!("{above}{before}{}{after}{below}", section.text),
                SectionChange::Added,
            ))
        }
        (1, 1) => {
            let start = text.find(START)?;
            let end = text.find(END)? + END.len();
            if end < start + START.len() {
                return None;
            }
            let (above, below) = (&text[..start], &text[end..]);
            let kept = format!("{above}{}{below}", section.text);
            if section.said.is_none_or(|said| said(&kept)) {
                let change = if kept == text {
                    SectionChange::Unchanged
                } else {
                    SectionChange::Updated
                };
                return Some((kept, change));
            }
            let (moved, _) = with_section(Some(&format!("{above}{below}")), section)?;
            Some((moved, SectionChange::Updated))
        }
        _ => None,
    }
}

/// Where `text`, which is Markdown, goes on after what is read only at the
/// top of a file: a byte order mark, and front matter, the lines from one of
/// three dashes to the next. A line between them that may open a block makes
/// them no front matter, as the block may hold the second.
fn after_front_matter(text: &str) -> usize {
    let start = text.len() - text.trim_start_matches('\u{feff}').len();
    let dashes = |line: &str| line.trim_ascii_end() == "---";
    let opens = |line: &str| {
        let line = line.trim_ascii_start();
        ["<", "```", "~~~"]
            .iter()
            .any(|mark| line.starts_with(mark))
    };
    let mut lines = text[start..].split_inclusive('\n');
    let Some(first) = lines.next().filter(|line| dashes(line)) else {
        return start;
    };
    let mut at = start + first.len();
    for line in lines {
        at += line.len();
        if dashes(line) {
            return at;
        }
        if line.split('\r').any(opens) {
            break;
        }
    }
    start
}

/// Whether `text`, of [`CLAUDE_FILE`], has [`AGENTS_FILE`] beside it read
/// already, for sure: by a word of its own, above the first line that may
/// leave code or HTML open. One below that may be in a block of these, where
/// Claude Code follows none, and is not counted: a second does no harm, and
/// without one the file is not read.
fn imports_agents(text: &str) -> bool {
    let text = &text[after_front_matter(text)..];
    let opens = ["``", "~~~", "<", "]:", "\\`"];
    // One comment and nothing after it, such as one for a linter, holds
    // nothing below its line.
    let comment = |line: &str| {
        line.strip_prefix("<!--")
            .and_then(|line| line.split_once("-->"))
            .is_some_and(|(_, after)| after.trim_ascii().is_empty())
    };
    // Dashes that open a file may open front matter that no line of its own
    // ends.
    !text.starts_with("---")
        && text
            .split(['\n', '\r'])
            .filter(|line| !comment(line))
            .take_while(|line| {
                line.matches('`').count().is_multiple_of(2)
                    && !opens.iter().any(|mark| line.contains(mark))
            })
            // Four columns of space may make what is after them code.
            .filter(|line| !line.contains("    ") && !line.contains('\t'))
            // Every second part of a line is code.
            .flat_map(|line| line.split('`').step_by(2))
            .flat_map(str::split_whitespace)
            .any(|word| word == CLAUDE_IMPORT || word == "@./AGENTS.md")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request, and what the failure it gives has to be.
    type Case = (Request, fn(&ScaffoldFailure) -> bool);

    fn request(dir: &Path) -> Request {
        Request {
            config: dir.join("intlify.config.json"),
            project: None,
            source_locale: "en".to_owned(),
            target_locales: vec!["ja".to_owned()],
            agents: true,
            text_check: true,
        }
    }

    #[test]
    fn a_project_gets_a_configuration_a_registry_and_the_agents_section() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(
            dir.path().join("package.json"),
            r#"{ "name": "@acme/Mail App" }"#,
        )
        .unwrap();
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(report.config.profile, "app");
        assert_eq!(report.config.owner.identity().as_str(), "mail-app");
        assert_eq!(report.config.scope.as_str(), "mail-app.web");
        assert_eq!(report.config.requested_locales, ["en", "ja"]);
        assert_eq!(report.config.default_requested_locale, "en");
        assert_eq!(report.config.default_source_locale, "en");
        // The tests and the mocks a project keeps beside its code are no
        // source units.
        let excluded: Vec<&str> = report
            .config
            .exclude
            .patterns()
            .iter()
            .map(crate::exclude::Pattern::as_str)
            .collect();
        assert_eq!(excluded, EXCLUDED);
        assert_eq!(report.agents, Some(SectionChange::Created));
        assert_eq!(
            fs::read_to_string(dir.path().join("intlify.config.json")).unwrap(),
            "{\n  \"schemaVersion\": \"0\",\n  \"profiles\": {\n    \"app\": {\n      \"projectId\": \"mail-app\",\n      \"selectionScope\": \"mail-app.web\",\n      \"requestedLocales\": [\"en\", \"ja\"],\n      \"defaultRequestedLocale\": \"en\",\n      \"defaultSourceLocale\": \"en\",\n      \"sources\": {\n        \"exclude\": [\"**/*.test.*\", \"**/*.spec.*\", \"**/__tests__/**\", \"**/__mocks__/**\"]\n      }\n    }\n  }\n}\n"
        );
        assert!(dir.path().join(STATE_DIR).is_dir());
        assert_eq!(
            fs::read_to_string(dir.path().join(AGENTS_FILE)).unwrap(),
            format!("{}\n", AGENTS.text)
        );
    }

    #[test]
    fn nothing_is_written_over_a_configuration_or_a_registry() {
        let dir = tempfile::tempdir().unwrap();
        let config = dir.path().join("intlify.config.json");
        fs::write(&config, "{}").unwrap();
        // Whether a registry is beside it says what is left to do.
        for registry in [false, true] {
            if registry {
                fs::create_dir_all(dir.path().join(STATE_DIR)).unwrap();
            }
            let failure = ScaffoldFailure::ConfigExists {
                config: config.clone(),
                registry,
            };
            assert_eq!(scaffold(&request(dir.path())), Err(failure));
            assert_eq!(fs::read_to_string(&config).unwrap(), "{}");
        }
        // A registry that is there, with what is in it, is another run's.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(STATE_DIR)).unwrap();
        fs::write(dir.path().join(STATE_DIR).join("current.json"), "{}").unwrap();
        let config = dir.path().join("intlify.config.json");
        assert_eq!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::RegistryExists {
                registry: dir.path().join(STATE_DIR),
                config: config.clone(),
            })
        );
        assert!(!config.exists());
        assert!(!dir.path().join(AGENTS_FILE).exists());
        assert_eq!(
            fs::read_to_string(dir.path().join(STATE_DIR).join("current.json")).unwrap(),
            "{}"
        );
    }

    #[test]
    fn a_bad_part_of_the_request_stops_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let cases: Vec<Case> = vec![
            (
                Request {
                    project: Some("Mail App".to_owned()),
                    ..request(dir.path())
                },
                |failure| matches!(failure, ScaffoldFailure::Project(id) if id == "Mail App"),
            ),
            (
                Request {
                    target_locales: vec!["ja_JP".to_owned()],
                    ..request(dir.path())
                },
                |failure| matches!(failure, ScaffoldFailure::Locale(locale) if locale == "ja_JP"),
            ),
            (
                Request {
                    source_locale: String::new(),
                    ..request(dir.path())
                },
                |failure| matches!(failure, ScaffoldFailure::Locale(locale) if locale.is_empty()),
            ),
        ];
        for (request, expected) in cases {
            let failure = scaffold(&request).unwrap_err();
            assert!(expected(&failure), "{failure:?}");
        }
        fs::write(dir.path().join(AGENTS_FILE), format!("{START}\n")).unwrap();
        // The agents file is checked before anything is written, so a
        // registry that could not be made is never reached.
        fs::write(dir.path().join(".intlify"), "").unwrap();
        assert!(matches!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::Markers(_))
        ));
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(STATE_DIR).exists());
    }

    #[test]
    fn a_bare_file_name_is_in_the_current_directory() {
        assert_eq!(root_of(Path::new("intlify.config.json")), Path::new("."));
        assert_eq!(
            root_of(Path::new("web/intlify.config.json")),
            Path::new("web")
        );
        assert_eq!(root_of(Path::new("/intlify.config.json")), Path::new("/"));
    }

    #[test]
    fn the_configuration_is_not_written_to_the_agents_file() {
        let dir = tempfile::tempdir().unwrap();
        for name in [AGENTS_FILE, "agents.md"] {
            let failure = scaffold(&Request {
                config: dir.path().join(name),
                ..request(dir.path())
            })
            .unwrap_err();
            assert!(
                matches!(failure, ScaffoldFailure::SameFile(_)),
                "{failure:?}"
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        let report = scaffold(&Request {
            config: dir.path().join(AGENTS_FILE),
            agents: false,
            ..request(dir.path())
        })
        .unwrap();
        assert_eq!(report.agents, None);
        assert!(fs::read_to_string(dir.path().join(AGENTS_FILE))
            .unwrap()
            .starts_with("{\n  \"schemaVersion\""));
    }

    #[test]
    fn an_agents_file_that_is_not_a_regular_file_is_not_written() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join(AGENTS_FILE)).unwrap();
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(failure, ScaffoldFailure::NotAFile(_)),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(".intlify").exists());
        #[cfg(unix)]
        {
            let dir = tempfile::tempdir().unwrap();
            let elsewhere = dir.path().join("elsewhere.md");
            fs::write(&elsewhere, "# Rules\n").unwrap();
            std::os::unix::fs::symlink(&elsewhere, dir.path().join(AGENTS_FILE)).unwrap();
            let failure = scaffold(&request(dir.path())).unwrap_err();
            assert!(
                matches!(failure, ScaffoldFailure::NotAFile(_)),
                "{failure:?}"
            );
            assert_eq!(fs::read_to_string(&elsewhere).unwrap(), "# Rules\n");
            assert!(!dir.path().join("intlify.config.json").exists());
        }
    }

    #[test]
    fn an_agents_file_that_cannot_be_written_stops_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, "# Rules\n").unwrap();
        let mut permissions = fs::metadata(&path).unwrap().permissions();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Unwritten(at, io::ErrorKind::PermissionDenied) if at == &path),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(".intlify").exists());
        // A file that already has the section needs no writing.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        fs::write(&path, format!("# Rules\n\n{}\n", AGENTS.text)).unwrap();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        #[cfg(unix)]
        let before = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(report.agents, Some(SectionChange::Unchanged));
        #[cfg(unix)]
        assert_eq!(
            std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap()),
            before
        );
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions).unwrap();
    }

    #[test]
    fn a_run_that_stops_after_writing_removes_what_it_wrote() {
        // The agents file cannot be replaced: its replacement's name is taken.
        let blocked = |root: &Path| {
            fs::write(root.join(AGENTS_FILE), "# Rules\n").unwrap();
            let taken = root.join(format!(".{AGENTS_FILE}.{}.tmp", std::process::id()));
            fs::create_dir(&taken).unwrap();
            taken
        };
        let dir = tempfile::tempdir().unwrap();
        let taken = blocked(dir.path());
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Unwritten(at, _) if at == &dir.path().join(AGENTS_FILE)),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(".intlify").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join(AGENTS_FILE)).unwrap(),
            "# Rules\n"
        );
        assert!(taken.is_dir());
        // What held the registry before the run stays.
        let dir = tempfile::tempdir().unwrap();
        blocked(dir.path());
        fs::create_dir(dir.path().join(".intlify")).unwrap();
        scaffold(&request(dir.path())).unwrap_err();
        assert!(!dir.path().join(STATE_DIR).exists());
        assert!(dir.path().join(".intlify").is_dir());
        assert!(!dir.path().join("intlify.config.json").exists());
        // A configuration that is refused when it is read back is removed.
        let dir = tempfile::tempdir().unwrap();
        let failure = scaffold(&Request {
            target_locales: vec![format!("x-{}", "a".repeat(1 << 20))],
            ..request(dir.path())
        })
        .unwrap_err();
        assert!(
            matches!(failure, ScaffoldFailure::Config(ConfigFailure::TooLarge(_))),
            "{failure:?}"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        // A registry that cannot be made takes the configuration with it.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".intlify"), "").unwrap();
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(
                &failure,
                ScaffoldFailure::Identity(IdentityFailure::Unsaved(_))
            ),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(dir.path().join(".intlify").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_configuration_that_cannot_be_written_makes_no_registry() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join(".intlify")).unwrap();
        // The directory that would hold the registry can be written, the
        // one that would hold the configuration cannot.
        fs::set_permissions(&root, fs::Permissions::from_mode(0o555)).unwrap();
        let failure = scaffold(&Request {
            agents: false,
            ..request(&root)
        })
        .unwrap_err();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(
            matches!(&failure, ScaffoldFailure::Io(at, io::ErrorKind::PermissionDenied) if at == &root.join("intlify.config.json")),
            "{failure:?}"
        );
        assert!(!root.join(STATE_DIR).exists());
        assert!(root.join(".intlify").is_dir());
    }

    #[test]
    fn a_replacement_that_fails_leaves_nothing_beside_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let taken = dir.path().join("taken");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("inside"), "").unwrap();
        let beside = Beside::write(&taken, "text", None).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        assert!(beside.place().is_err());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_agents_file_is_read_again_when_the_section_is_kept() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, "# Rules\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let section = AGENTS.text;
        sectioned(&path, &AGENTS).unwrap();
        fs::write(&path, "# Rules\nAnd one more.\n").unwrap();
        assert_eq!(
            keep_section(&path, &AGENTS).unwrap().change,
            SectionChange::Added
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("# Rules\nAnd one more.\n\n{section}\n")
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                0o640
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        let created = dir.path().join("new").join(AGENTS_FILE);
        fs::create_dir(dir.path().join("new")).unwrap();
        assert_eq!(
            keep_section(&created, &AGENTS).unwrap().change,
            SectionChange::Created
        );
        assert_eq!(
            fs::read_to_string(&created).unwrap(),
            format!("{section}\n")
        );
    }

    #[test]
    fn a_named_project_and_no_agents_section_are_honored() {
        let dir = tempfile::tempdir().unwrap();
        let report = scaffold(&Request {
            project: Some("storefront".to_owned()),
            agents: false,
            ..request(dir.path())
        })
        .unwrap();
        assert_eq!(report.config.owner.identity().as_str(), "storefront");
        assert_eq!(report.agents, None);
        assert!(!dir.path().join(AGENTS_FILE).exists());
    }

    #[test]
    fn claude_code_is_told_to_read_the_agents_file_where_it_has_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::write(&path, "# Rules\n").unwrap();
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(
            (report.agents, report.claude),
            (Some(SectionChange::Created), Some(SectionChange::Added))
        );
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            "<!--INTLIFY START-->\n\n@AGENTS.md\n\n<!--INTLIFY END-->\n\n# Rules\n"
        );
        assert_eq!(CLAUDE.text.lines().nth(2), Some(CLAUDE_IMPORT));
    }

    #[test]
    fn no_file_is_made_for_claude_code() {
        let dir = tempfile::tempdir().unwrap();
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(report.claude, None);
        assert!(!dir.path().join(CLAUDE_FILE).exists());
    }

    #[test]
    fn a_configuration_named_as_that_file_is_not_given_a_section() {
        // The second is the same file where a file system takes no case.
        for name in [CLAUDE_FILE, "claude.md"] {
            let dir = tempfile::tempdir().unwrap();
            let config = dir.path().join(name);
            let report = scaffold(&Request {
                config: config.clone(),
                ..request(dir.path())
            })
            .unwrap();
            assert_eq!(report.claude, None, "{name}");
            assert!(read_config(&config, None).is_ok(), "{name}");
        }
    }

    #[test]
    fn a_file_of_another_encoding_stops_before_anything_is_written() {
        for name in [AGENTS_FILE, CLAUDE_FILE] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            // As some shells write one, in UTF-16.
            let rules = b"\xff\xfe#\0 \0R\0";
            fs::write(&path, rules).unwrap();
            assert_eq!(
                scaffold(&request(dir.path())),
                Err(ScaffoldFailure::Unread(
                    path.clone(),
                    io::ErrorKind::InvalidData
                ))
            );
            assert_eq!(fs::read(&path).unwrap(), rules);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
            // Left alone, it stops nothing.
            let left = Request {
                agents: false,
                ..request(dir.path())
            };
            assert!(scaffold(&left).is_ok(), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_may_not_be_read_stops_before_anything_is_written() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::write(&path, "# Rules\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read(&path).is_ok() {
            // A user who reads everything.
            return;
        }
        assert_eq!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::Unread(
                path,
                io::ErrorKind::PermissionDenied
            ))
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn what_claude_code_cannot_read_stops_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::create_dir(&path).unwrap();
        assert_eq!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::NotAFile(path))
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn the_file_of_claude_code_is_left_alone_with_the_agents_file() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CLAUDE_FILE), "# Rules\n").unwrap();
        let report = scaffold(&Request {
            agents: false,
            ..request(dir.path())
        })
        .unwrap();
        assert_eq!((report.agents, report.claude), (None, None));
        assert_eq!(
            fs::read_to_string(dir.path().join(CLAUDE_FILE)).unwrap(),
            "# Rules\n"
        );
    }

    #[test]
    fn a_file_that_has_the_agents_file_read_already_gets_no_section() {
        for text in [
            "@AGENTS.md",
            "# Rules\n\nFollow @AGENTS.md too.\n",
            "   @./AGENTS.md\n",
            "- @AGENTS.md\n",
            "> @AGENTS.md\r\n",
            "---\nname: a\n---\n@AGENTS.md\n",
            "\u{feff}---\nname: a\n---\n@AGENTS.md\n",
            // Below code and a comment that end on their line.
            "    ls\n@AGENTS.md\n",
            "Run `ls` and `pwd`, then read @AGENTS.md there.\n",
            "<!-- a <b> --> \n@AGENTS.md\n",
            "<!-- a <!-- b -->\n@AGENTS.md\n",
            // A block below it holds nothing above.
            "@AGENTS.md\n\n```\ncode\n",
        ] {
            assert!(imports_agents(text), "{text}");
            let (written, change) = with_section(Some(text), &CLAUDE).unwrap();
            assert_eq!((written.as_str(), change), (text, SectionChange::Unchanged));
        }
        // The section is what an earlier run wrote, and says nothing twice.
        let (_, change) = with_section(Some(CLAUDE.text), &CLAUDE).unwrap();
        assert_eq!(change, SectionChange::Unchanged);
    }

    #[test]
    fn a_file_that_does_not_name_the_agents_file_beside_it_has_it_unread() {
        for text in [
            "Read AGENTS.md.\n",
            "@docs/AGENTS.md\n",
            "@AGENTS.md.\n",
            "---\nagents: @AGENTS.md\n---\n",
        ] {
            assert!(!imports_agents(text), "{text}");
        }
    }

    #[test]
    fn an_agents_file_named_in_code_or_in_a_comment_is_unread() {
        for text in [
            "Written as `@AGENTS.md` here.\n",
            "Run `cat @AGENTS.md | less` first.\n",
            "Run `` @AGENTS.md `` first.\n",
            "    @AGENTS.md\n",
            "-     @AGENTS.md\n",
            "-\t\t@AGENTS.md\n",
            "<!-- @AGENTS.md -->\n",
        ] {
            assert!(!imports_agents(text), "{text}");
        }
    }

    #[test]
    fn an_agents_file_named_where_a_block_may_hold_it_is_taken_for_unread() {
        for text in [
            "```\n@AGENTS.md\n```\n",
            "- ~~~\n  @AGENTS.md\n  ~~~\n",
            "<example>\n@AGENTS.md\n</example>\n",
            "<!-- a\n@AGENTS.md\n-->\n",
            "a <!-- b --> <!-- c\n@AGENTS.md\n-->\n",
            "<!-- a --> <!-- b\n@AGENTS.md\n-->\n",
            "<!-->\n@AGENTS.md\n-->\n",
            "<!-- a --> <!--->\n@AGENTS.md\n-->\n",
            "<!-- a --> ~~~ -->\n@AGENTS.md\n",
            "[a]:\n@AGENTS.md\n",
            // The code within a line may end below it, or not be where its
            // marks say.
            "It's 5` long.\n@AGENTS.md\n",
            "\\` or ` @AGENTS.md ` or `\n",
            "# `a\r` @AGENTS.md ` `b\n",
            "---\n@AGENTS.md\na --- b\n",
            // The block may be over.
            "```\ncode\n```\n@AGENTS.md\n",
        ] {
            assert!(!imports_agents(text), "{text}");
        }
    }

    #[test]
    fn the_section_for_claude_code_goes_where_no_block_can_hold_it() {
        let section = CLAUDE.text;
        for (text, above, below) in [
            ("", "", "\n"),
            ("# Rules", "", "\n\n# Rules"),
            ("```\ncode\n", "", "\n\n```\ncode\n"),
            ("\n# Rules\n", "", "\n\n# Rules\n"),
            ("\r\n# Rules\r\n", "", "\n\r\n# Rules\r\n"),
            // A byte order mark stays the first of the file.
            ("\u{feff}# Rules\n", "\u{feff}", "\n\n# Rules\n"),
            ("\u{feff}---\na: b\n", "\u{feff}", "\n\n---\na: b\n"),
        ] {
            assert_eq!(
                with_section(Some(text), &CLAUDE),
                Some((format!("{above}{section}{below}"), SectionChange::Added)),
                "{text}"
            );
        }
    }

    #[test]
    fn the_section_for_claude_code_goes_below_front_matter() {
        let section = CLAUDE.text;
        for (matter, below) in [
            ("---\nname: a\n---\n", "# Rules\n"),
            ("---  \r\nname: a\r\n--- \r\n", "# Rules\r\n"),
            ("\u{feff}---\n---\n", "---\n"),
            // What it says is not read as Markdown.
            ("---\nname: |\n  a `b\n  - <c>\n---\n", "# Rules\n"),
        ] {
            assert_eq!(
                with_section(Some(&format!("{matter}{below}")), &CLAUDE),
                Some((
                    format!("{matter}\n{section}\n\n{below}"),
                    SectionChange::Added
                )),
                "{matter}"
            );
        }
        // Nothing is below it.
        assert_eq!(
            with_section(Some("---\nname: a\n---"), &CLAUDE),
            Some((
                format!("---\nname: a\n---\n\n{section}\n"),
                SectionChange::Added
            ))
        );
    }

    #[test]
    fn a_section_for_claude_code_that_a_block_may_hold_moves_to_its_place() {
        let section = CLAUDE.text;
        for (above, below) in [
            ("# Rules\n\n```\nls\n\n", "\n"),
            ("```\r\nls\r\n\r\n", "\r\n\r\nMore.\r\n"),
            ("- `a ", " b`\n"),
        ] {
            // The rest of the file is as it was.
            let moved = format!("{section}\n\n{above}{below}");
            assert_eq!(
                with_section(Some(&format!("{above}{section}{below}")), &CLAUDE),
                Some((moved.clone(), SectionChange::Updated)),
                "{above}"
            );
            // There it stays.
            assert_eq!(
                with_section(Some(&moved), &CLAUDE),
                Some((moved.clone(), SectionChange::Unchanged)),
                "{above}"
            );
        }
    }

    #[test]
    fn an_older_section_for_claude_code_is_updated_where_it_is_read() {
        let old = format!("{START}\n\n@docs/AGENTS.md\n\n{END}");
        let text = format!("# Rules\n\n{}\n\n```\n", CLAUDE.text);
        assert_eq!(
            with_section(Some(&text.replace(CLAUDE.text, &old)), &CLAUDE),
            Some((text.clone(), SectionChange::Updated))
        );
        // One that a block may hold is moved.
        assert_eq!(
            with_section(Some(&format!("```\n\n{old}\n")), &CLAUDE),
            Some((
                format!("{}\n\n```\n\n\n", CLAUDE.text),
                SectionChange::Updated
            ))
        );
    }

    #[test]
    fn a_section_of_the_agents_file_stays_in_a_block() {
        let text = format!("```\n{}\n", AGENTS.text);
        assert_eq!(
            with_section(Some(&text), &AGENTS),
            Some((text.clone(), SectionChange::Unchanged))
        );
    }

    #[test]
    fn dashes_that_a_block_may_hold_end_no_front_matter() {
        for text in [
            // Nothing closes it.
            "---\nname: a\n",
            "---\nname: a\n ---\n",
            "--- a\n---\n",
            "# Rules\n---\n",
            // The dashes below may be in a block.
            "---\n```\n---\n```\n",
            "---\n~~~\n---\n~~~\n",
            "---\na: b\r~~~\rc\n---\n~~~\n",
            "---\n  <!--\n---\n-->\n",
        ] {
            assert_eq!(after_front_matter(text), 0, "{text}");
        }
    }

    #[test]
    fn the_section_of_the_agents_file_goes_last() {
        let section = AGENTS.text;
        for (text, above) in [
            ("", ""),
            ("# Rules", "# Rules\n\n"),
            ("# Rules\n", "# Rules\n\n"),
            ("---\nname: a\n---\n", "---\nname: a\n---\n\n"),
            ("\u{feff}", "\u{feff}"),
            ("# Rules\n\u{feff}", "# Rules\n\u{feff}\n\n"),
        ] {
            assert_eq!(
                with_section(Some(text), &AGENTS),
                Some((format!("{above}{section}\n"), SectionChange::Added)),
                "{text}"
            );
        }
    }

    #[test]
    fn an_agents_file_that_names_itself_still_gets_its_section() {
        let (written, change) = with_section(Some("@AGENTS.md\n"), &AGENTS).unwrap();
        assert_eq!(change, SectionChange::Added);
        assert_eq!(written, format!("@AGENTS.md\n\n{}\n", AGENTS.text));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_claude_code_follows_is_never_written() {
        use std::os::unix::fs::symlink;
        // Made before the agents file is, it leads to that file afterwards.
        let dir = tempfile::tempdir().unwrap();
        symlink(AGENTS_FILE, dir.path().join(CLAUDE_FILE)).unwrap();
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(
            (report.agents, report.claude),
            (Some(SectionChange::Created), Some(SectionChange::Unchanged))
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(CLAUDE_FILE)).unwrap(),
            format!("{}\n", AGENTS.text)
        );
        // One that leads elsewhere, or nowhere, is left as it is.
        for target in ["elsewhere.md", "nowhere.md"] {
            let dir = tempfile::tempdir().unwrap();
            fs::write(dir.path().join("elsewhere.md"), "# Rules\n").unwrap();
            symlink(target, dir.path().join(CLAUDE_FILE)).unwrap();
            let report = scaffold(&request(dir.path())).unwrap();
            assert_eq!(report.claude, Some(SectionChange::Left), "{target}");
            assert_eq!(
                fs::read_link(dir.path().join(CLAUDE_FILE)).unwrap(),
                Path::new(target)
            );
            assert_eq!(
                fs::read_to_string(dir.path().join("elsewhere.md")).unwrap(),
                "# Rules\n"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_a_file_that_has_the_agents_file_read_needs_nothing() {
        use std::os::unix::fs::symlink;
        for (target, text, change) in [
            (
                "rules.md",
                "# Rules\n\n@AGENTS.md\n",
                SectionChange::Unchanged,
            ),
            (
                "rules.md",
                "# Rules for `@AGENTS.md`\n",
                SectionChange::Left,
            ),
            // The one beside it is another file.
            (
                "docs/rules.md",
                "# Rules\n\n@AGENTS.md\n",
                SectionChange::Left,
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            fs::create_dir(dir.path().join("docs")).unwrap();
            fs::write(dir.path().join(target), text).unwrap();
            symlink(target, dir.path().join(CLAUDE_FILE)).unwrap();
            let report = scaffold(&request(dir.path())).unwrap();
            assert_eq!(report.claude, Some(change), "{target}: {text}");
            assert_eq!(fs::read_to_string(dir.path().join(target)).unwrap(), text);
        }
    }

    #[test]
    fn a_link_that_git_wrote_as_a_file_is_never_written() {
        // It may lead to the file that this run makes, or to none.
        for target in [AGENTS_FILE, "../shared/rules.md"] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(CLAUDE_FILE);
            fs::write(&path, target).unwrap();
            let report = scaffold(&request(dir.path())).unwrap();
            assert_eq!(
                (report.agents, report.claude),
                (Some(SectionChange::Created), Some(SectionChange::LeftPath)),
                "{target}"
            );
            assert_eq!(fs::read_to_string(&path).unwrap(), target);
        }
        // In place of the agents file it stops the run, as a link does.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, CLAUDE_FILE).unwrap();
        assert_eq!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::HoldsPath(path.clone()))
        );
        assert_eq!(fs::read_to_string(&path).unwrap(), CLAUDE_FILE);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_that_holds_nothing_but_a_path_is_told_by_its_text() {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("docs")).unwrap();
        let rules = dir.path().join(".rules");
        fs::write(&rules, "").unwrap();
        fs::write(dir.path().join("docs/my rules.md"), "").unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        for (text, holds) in [
            ("AGENTS.md", true),
            ("AGENTS.MD", true),
            ("../shared/rules.md", true),
            ("/home/a/rules.md", true),
            ("node_modules/@acme/rules/CLAUDE.md", true),
            // One of any other name has to be there.
            (".rules", true),
            ("docs/my rules.md", true),
            ("Rules", false),
            ("Node.js", false),
            ("docs", false),
            ("", false),
            (rules.to_str().unwrap(), false),
            ("See AGENTS.md", false),
            ("参照\u{3000}AGENTS.md", false),
            ("Rules\nAGENTS.md", false),
            ("@AGENTS.md", false),
            ("\u{feff}@AGENTS.md", false),
            // No link holds a line end.
            ("AGENTS.md\n", false),
            (".rules\n", false),
        ] {
            assert_eq!(holds_a_path(&path, text), holds, "{text:?}");
        }
    }

    #[test]
    fn broken_markers_for_claude_code_stop_before_anything_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::write(&path, format!("{START}\n")).unwrap();
        assert_eq!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::Markers(path))
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn broken_markers_for_claude_code_are_named_before_a_file_is_tried() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::write(&path, format!("{START}\n")).unwrap();
        // No file system takes a name this long, so writing the
        // configuration would fail first.
        let request = Request {
            config: dir.path().join(format!("{}.json", "a".repeat(300))),
            ..request(dir.path())
        };
        assert_eq!(scaffold(&request), Err(ScaffoldFailure::Markers(path)));
    }

    /// The file a replacement of `name` in `dir` is written to first, taken,
    /// so that the replacement fails.
    fn no_replacement(dir: &Path, name: &str) -> PathBuf {
        let taken = dir.join(format!(".{name}.{}.tmp", std::process::id()));
        fs::write(&taken, "").unwrap();
        taken
    }

    #[test]
    fn a_run_that_stops_at_the_second_file_leaves_the_first_as_it_was() {
        // No agents file is made.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CLAUDE_FILE), "# Rules\n").unwrap();
        no_replacement(dir.path(), CLAUDE_FILE);
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Unwritten(at, _) if at.ends_with(CLAUDE_FILE)),
            "{failure:?}"
        );
        assert!(!dir.path().join(AGENTS_FILE).exists());
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(".intlify").exists());
        assert_eq!(
            fs::read_to_string(dir.path().join(CLAUDE_FILE)).unwrap(),
            "# Rules\n"
        );
        // One that was there is not even replaced.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CLAUDE_FILE), "# Rules\n").unwrap();
        let agents = dir.path().join(AGENTS_FILE);
        fs::write(&agents, "# Theirs\n").unwrap();
        #[cfg(unix)]
        let file = || std::os::unix::fs::MetadataExt::ino(&fs::metadata(&agents).unwrap());
        #[cfg(unix)]
        let before = file();
        no_replacement(dir.path(), CLAUDE_FILE);
        scaffold(&request(dir.path())).unwrap_err();
        assert_eq!(fs::read_to_string(&agents).unwrap(), "# Theirs\n");
        #[cfg(unix)]
        assert_eq!(file(), before);
    }

    #[test]
    fn a_run_that_stops_at_the_first_file_leaves_nothing_beside_the_second() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(CLAUDE_FILE), "# Rules\n").unwrap();
        let taken = no_replacement(dir.path(), AGENTS_FILE);
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Unwritten(at, _) if at.ends_with(AGENTS_FILE)),
            "{failure:?}"
        );
        assert_eq!(
            fs::read_to_string(dir.path().join(CLAUDE_FILE)).unwrap(),
            "# Rules\n"
        );
        fs::remove_file(taken).unwrap();
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// What `scaffold` gives where `file`, which is there, can be written but
    /// not replaced, as a flag of macOS has it.
    #[cfg(target_os = "macos")]
    fn scaffold_keeping(file: &Path) -> Result<Report, ScaffoldFailure> {
        let flag = |flag: &str| {
            let mut chflags = std::process::Command::new("/usr/bin/chflags");
            assert!(chflags.arg(flag).arg(file).status().unwrap().success());
        };
        flag("uappnd");
        let result = scaffold(&request(file.parent().unwrap()));
        flag("nouappnd");
        result
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_first_file_that_cannot_be_replaced_stops_the_run() {
        let dir = tempfile::tempdir().unwrap();
        let agents = dir.path().join(AGENTS_FILE);
        fs::write(&agents, "# Theirs\n").unwrap();
        assert_eq!(
            scaffold_keeping(&agents),
            Err(ScaffoldFailure::Unwritten(
                agents.clone(),
                io::ErrorKind::PermissionDenied
            ))
        );
        assert_eq!(fs::read_to_string(&agents).unwrap(), "# Theirs\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_second_file_that_cannot_be_replaced_puts_the_first_back() {
        for theirs in [None, Some("# Theirs\n")] {
            let dir = tempfile::tempdir().unwrap();
            let [agents, claude] = [AGENTS_FILE, CLAUDE_FILE].map(|name| dir.path().join(name));
            fs::write(&claude, "# Rules\n").unwrap();
            if let Some(text) = theirs {
                fs::write(&agents, text).unwrap();
            }
            assert_eq!(
                scaffold_keeping(&claude),
                Err(ScaffoldFailure::Unwritten(
                    claude.clone(),
                    io::ErrorKind::PermissionDenied
                ))
            );
            assert_eq!(fs::read_to_string(&agents).ok().as_deref(), theirs);
            let files = 1 + usize::from(theirs.is_some());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), files);
        }
    }

    #[test]
    fn a_file_is_put_back_as_it_was() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        // One that was not there goes.
        let kept = keep_section(&path, &AGENTS).unwrap();
        assert!(!put_back(&path, &kept));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        // One that was is what it was.
        fs::write(&path, "# Theirs\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o4640)).unwrap();
        }
        let kept = keep_section(&path, &AGENTS).unwrap();
        assert!(!put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Theirs\n");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            assert_eq!(
                fs::metadata(&path).unwrap().permissions().mode() & 0o7777,
                0o4640
            );
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_file_this_run_made_is_removed_only_while_it_is_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, "{}\n").unwrap();
        remove_written(&path, "{}\n");
        assert!(!path.exists());
        // One that is gone already is no matter.
        remove_written(&path, "{}\n");
        fs::write(&path, "{ \"theirs\": true }\n").unwrap();
        remove_written(&path, "{}\n");
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ \"theirs\": true }\n");
    }

    /// What `run` gives, once a named pipe is at `path`. Reading a pipe waits
    /// for its writer, and there is none.
    #[cfg(unix)]
    fn beside_a_pipe<T: Send + 'static>(
        path: &Path,
        run: impl FnOnce() -> T + Send + 'static,
    ) -> T {
        use std::os::unix::fs::FileTypeExt as _;
        let made = std::process::Command::new("mkfifo")
            .arg(path)
            .status()
            .unwrap();
        assert!(made.success());
        let (send, receive) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = send.send(run());
        });
        let given = receive
            .recv_timeout(std::time::Duration::from_secs(20))
            .expect("it waits on the pipe");
        assert!(fs::symlink_metadata(path).unwrap().file_type().is_fifo());
        given
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_that_took_the_place_of_a_file_is_not_waited_on_to_put_it_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, "# Theirs\n").unwrap();
        let kept = keep_section(&path, &AGENTS).unwrap();
        fs::remove_file(&path).unwrap();
        let at = path.clone();
        assert!(beside_a_pipe(&path, move || put_back(&at, &kept)));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn a_pipe_that_took_the_place_of_a_file_this_run_made_is_not_waited_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        let at = path.clone();
        beside_a_pipe(&path, move || remove_written(&at, "{}\n"));
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_took_the_place_of_a_file_this_run_made_is_not_removed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        fs::write(dir.path().join("shared.json"), "{}\n").unwrap();
        std::os::unix::fs::symlink("shared.json", &path).unwrap();
        remove_written(&path, "{}\n");
        assert!(path.is_symlink());
    }

    #[cfg(unix)]
    #[test]
    fn a_file_put_back_keeps_the_permissions_it_was_given_since() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, "# Theirs\n").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        let kept = keep_section(&path, &AGENTS).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), "# Theirs\n");
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o7777, 0o600);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_took_the_place_of_a_file_is_not_put_back() {
        for before in [None, Some("# Theirs\n")] {
            let dir = tempfile::tempdir().unwrap();
            let [path, moved] = [AGENTS_FILE, "shared.md"].map(|name| dir.path().join(name));
            if let Some(text) = before {
                fs::write(&path, text).unwrap();
            }
            let kept = keep_section(&path, &AGENTS).unwrap();
            fs::rename(&path, &moved).unwrap();
            std::os::unix::fs::symlink("shared.md", &path).unwrap();
            // What it leads to still has the section.
            assert!(put_back(&path, &kept), "{before:?}");
            assert!(path.is_symlink(), "{before:?}");
            assert_eq!(fs::read_to_string(&moved).unwrap(), kept.text);
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }

    #[test]
    fn a_file_put_back_with_its_older_section_has_none_left() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let older = format!("# Theirs\n\n{START}\nOlder.\n{END}\n");
        fs::write(&path, &older).unwrap();
        let kept = keep_section(&path, &AGENTS).unwrap();
        assert_eq!(kept.change, SectionChange::Updated);
        assert!(!put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), older);
    }

    #[test]
    fn a_file_is_put_back_only_while_it_is_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let kept = keep_section(&path, &AGENTS).unwrap();
        fs::write(&path, "An edit since.\n").unwrap();
        assert!(!put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), "An edit since.\n");
        // One that had the section was not written, and is not replaced.
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt as _;
            fs::write(&path, AGENTS.text).unwrap();
            let file = fs::metadata(&path).unwrap().ino();
            let kept = keep_section(&path, &AGENTS).unwrap();
            assert!(!put_back(&path, &kept));
            assert_eq!(fs::metadata(&path).unwrap().ino(), file);
        }
    }

    #[test]
    fn a_file_that_is_not_put_back_still_has_its_section() {
        // Something was added to it since.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let kept = keep_section(&path, &AGENTS).unwrap();
        let edited = format!("{}\nAn edit since.\n", kept.text);
        fs::write(&path, &edited).unwrap();
        assert!(put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
        // Its old text cannot be written.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        fs::write(&path, "# Theirs\n").unwrap();
        let kept = keep_section(&path, &AGENTS).unwrap();
        no_replacement(dir.path(), AGENTS_FILE);
        assert!(put_back(&path, &kept));
    }

    #[test]
    fn a_section_that_was_edited_since_is_still_there() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let kept = keep_section(&path, &AGENTS).unwrap();
        let edited = kept.text.replace("# Localizing", "## Localizing");
        assert_ne!(edited, kept.text);
        fs::write(&path, &edited).unwrap();
        assert!(put_back(&path, &kept));
        assert_eq!(fs::read_to_string(&path).unwrap(), edited);
    }

    #[test]
    fn a_file_that_cannot_be_read_again_may_still_have_its_section() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let kept = keep_section(&path, &AGENTS).unwrap();
        fs::write(&path, b"\xff\xfe#\0").unwrap();
        assert!(put_back(&path, &kept));
        // One that is gone has not.
        fs::remove_file(&path).unwrap();
        assert!(!put_back(&path, &kept));
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_looked_up_may_still_have_its_section() {
        let dir = tempfile::tempdir().unwrap();
        let [root, moved] = ["root", "moved"].map(|name| dir.path().join(name));
        fs::create_dir(&root).unwrap();
        let path = root.join(AGENTS_FILE);
        let kept = keep_section(&path, &AGENTS).unwrap();
        // Something other than a directory is in the way to it.
        fs::rename(&root, &moved).unwrap();
        fs::write(&root, "").unwrap();
        assert!(put_back(&path, &kept));
        assert_eq!(
            fs::read_to_string(moved.join(AGENTS_FILE)).unwrap(),
            kept.text
        );
    }

    #[test]
    fn an_edit_made_before_a_file_is_replaced_stays() {
        // With other text, with the section, and not there yet.
        for before in [Some("# Rules\n"), Some(CLAUDE.text), None] {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join(CLAUDE_FILE);
            if let Some(before) = before {
                fs::write(&path, before).unwrap();
            }
            let second = staged(&path, &CLAUDE).unwrap();
            fs::write(&path, "# Edited\n").unwrap();
            let kept = replace(&path, &CLAUDE, second).unwrap();
            assert_eq!(kept.change, SectionChange::Added, "{before:?}");
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                format!("{}\n\n# Edited\n", CLAUDE.text),
                "{before:?}"
            );
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_permission_changed_before_a_file_is_replaced_stays() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(CLAUDE_FILE);
        fs::write(&path, "# Rules\n").unwrap();
        let second = staged(&path, &CLAUDE).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        replace(&path, &CLAUDE, second).unwrap();
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    #[test]
    fn a_second_file_edited_while_the_first_is_replaced_keeps_the_edit() {
        let dir = tempfile::tempdir().unwrap();
        let [agents, claude] = [AGENTS_FILE, CLAUDE_FILE].map(|name| dir.path().join(name));
        fs::write(&claude, "# Rules\n").unwrap();
        let second = staged(&claude, &CLAUDE).unwrap();
        fs::write(&claude, "# Edited\n").unwrap();
        assert_eq!(
            keep_both(&agents, &claude, second),
            Ok((SectionChange::Created, SectionChange::Added))
        );
        assert_eq!(
            fs::read_to_string(&claude).unwrap(),
            format!("{}\n\n# Edited\n", CLAUDE.text)
        );
    }

    #[test]
    fn a_second_file_that_cannot_be_read_by_then_puts_the_first_back() {
        let dir = tempfile::tempdir().unwrap();
        let [agents, claude] = [AGENTS_FILE, CLAUDE_FILE].map(|name| dir.path().join(name));
        fs::write(&agents, "# Theirs\n").unwrap();
        fs::write(&claude, "# Rules\n").unwrap();
        let second = staged(&claude, &CLAUDE).unwrap();
        fs::write(&claude, b"\xff\xfe#\0").unwrap();
        assert_eq!(
            keep_both(&agents, &claude, second),
            Err(ScaffoldFailure::Unread(
                claude.clone(),
                io::ErrorKind::InvalidData
            ))
        );
        assert_eq!(fs::read_to_string(&agents).unwrap(), "# Theirs\n");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    /// Each reason that the second file may stop a run for.
    fn second_file_failures() -> [ScaffoldFailure; 5] {
        let path = || PathBuf::from(CLAUDE_FILE);
        [
            ScaffoldFailure::Markers(path()),
            ScaffoldFailure::NotAFile(path()),
            ScaffoldFailure::HoldsPath(path()),
            ScaffoldFailure::Unread(path(), io::ErrorKind::InvalidData),
            ScaffoldFailure::Unwritten(path(), io::ErrorKind::StorageFull),
        ]
    }

    #[test]
    fn a_failure_names_the_section_that_is_left_whatever_it_is() {
        let older = format!("{START}\nOlder.\n{END}\n");
        for (before, change) in [
            ("# Theirs\n", SectionChange::Added),
            (older.as_str(), SectionChange::Updated),
        ] {
            for why in second_file_failures() {
                let dir = tempfile::tempdir().unwrap();
                let agents = dir.path().join(AGENTS_FILE);
                fs::write(&agents, before).unwrap();
                let first = keep_section(&agents, &AGENTS).unwrap();
                fs::write(&agents, format!("{}An edit since.\n", first.text)).unwrap();
                assert_eq!(
                    stopped_after(&agents, &first, why.clone()),
                    ScaffoldFailure::SectionLeft {
                        why: Box::new(why),
                        agents: change,
                    }
                );
            }
        }
    }

    #[test]
    fn a_failure_that_leaves_no_section_is_told_as_it_is() {
        for why in second_file_failures() {
            let dir = tempfile::tempdir().unwrap();
            let agents = dir.path().join(AGENTS_FILE);
            let first = keep_section(&agents, &AGENTS).unwrap();
            assert_eq!(stopped_after(&agents, &first, why.clone()), why);
            assert!(!agents.exists());
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_by_then_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(AGENTS_FILE);
        let first = staged(&path, &AGENTS).unwrap();
        fs::write(&path, b"\xff\xfe#\0").unwrap();
        assert!(matches!(
            replace(&path, &AGENTS, first),
            Err(ScaffoldFailure::Unread(..))
        ));
        assert_eq!(fs::read(&path).unwrap(), b"\xff\xfe#\0");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_failure_says_that_the_section_of_the_agents_file_is_left() {
        let why = ScaffoldFailure::Unwritten(CLAUDE_FILE.into(), io::ErrorKind::StorageFull);
        let said = "CLAUDE.md cannot be written, so nothing was: no storage space; pass --no-agents to leave it alone";
        assert_eq!(why.to_string(), said);
        let left = ScaffoldFailure::SectionLeft {
            why: Box::new(why),
            agents: SectionChange::Added,
        };
        assert_eq!(
            left.to_string(),
            format!("{said}; the section written to AGENTS.md before that may still be there")
        );
    }

    #[test]
    fn the_configuration_turns_the_check_off_only_when_it_is_asked_to() {
        for (text_check, sources) in [
            (
                true,
                "\"exclude\": [\"**/*.test.*\", \"**/*.spec.*\", \"**/__tests__/**\", \"**/__mocks__/**\"]\n      }",
            ),
            (
                false,
                "\"**/__mocks__/**\"],\n        \"textCheck\": \"off\"\n      }",
            ),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let report = scaffold(&Request {
                text_check,
                ..request(dir.path())
            })
            .unwrap();
            assert_eq!(report.config.text_check, text_check);
            let written = fs::read_to_string(dir.path().join("intlify.config.json")).unwrap();
            assert!(written.contains(sources), "{written}");
        }
    }

    #[test]
    fn the_project_id_comes_from_the_manifest_then_the_directory() {
        assert_eq!(identity_from("@acme/mail-app").as_deref(), Some("mail-app"));
        assert_eq!(identity_from("Mail App!").as_deref(), Some("mail-app"));
        assert_eq!(identity_from("Mail  /  App").as_deref(), Some("app"));
        assert_eq!(identity_from("Mail - - App").as_deref(), Some("mail-app"));
        assert_eq!(identity_from("Mail ~~ App").as_deref(), Some("mail-app"));
        assert_eq!(identity_from("my_app.v2").as_deref(), Some("my_app.v2"));
        assert_eq!(identity_from("--x--").as_deref(), Some("x"));
        assert_eq!(identity_from("日本語"), None);
        assert_eq!(identity_from(""), None);
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("Agent Trial");
        fs::create_dir(&root).unwrap();
        assert_eq!(derived_project(&root).unwrap(), "agent-trial");
        fs::write(root.join("package.json"), r#"{ "name": "storefront" }"#).unwrap();
        assert_eq!(derived_project(&root).unwrap(), "storefront");
        fs::write(root.join("package.json"), r#"{ "name": "日本語" }"#).unwrap();
        assert_eq!(derived_project(&root).unwrap(), "agent-trial");
        let unnamed = dir.path().join("日本語");
        fs::create_dir(&unnamed).unwrap();
        assert!(matches!(
            derived_project(&unnamed),
            Err(ScaffoldFailure::NoProject(_))
        ));
    }

    #[test]
    fn the_source_locale_comes_first_and_each_locale_once() {
        assert_eq!(
            requested("en", &["ja".to_owned(), "en".to_owned(), "ja".to_owned()]).unwrap(),
            ["en", "ja"]
        );
        assert_eq!(requested("ja", &[]).unwrap(), ["ja"]);
    }

    #[test]
    fn the_section_is_kept_once_between_its_markers() {
        let section = AGENTS.text;
        let with_section = |current: Option<&str>| with_section(current, &AGENTS);
        let (created, change) = with_section(None).unwrap();
        assert_eq!(
            (created.as_str(), change),
            (format!("{section}\n").as_str(), SectionChange::Created)
        );
        let (added, change) = with_section(Some("# Notes\nKeep it short.")).unwrap();
        assert_eq!(change, SectionChange::Added);
        assert_eq!(added, format!("# Notes\nKeep it short.\n\n{section}\n"));
        let (again, change) = with_section(Some(&added)).unwrap();
        assert_eq!(
            (again.as_str(), change),
            (added.as_str(), SectionChange::Unchanged)
        );
        let old = format!("# Notes\n\n{START}\nold text\n{END}\n\nAfter.\n");
        let (updated, change) = with_section(Some(&old)).unwrap();
        assert_eq!(change, SectionChange::Updated);
        assert_eq!(updated, format!("# Notes\n\n{section}\n\nAfter.\n"));
        let (empty, change) = with_section(Some("")).unwrap();
        assert_eq!(
            (empty.as_str(), change),
            (format!("{section}\n").as_str(), SectionChange::Added)
        );
        for broken in [
            format!("{START}\n"),
            format!("{END}\n"),
            format!("{END}\n{START}\n"),
            format!("{section}\n{section}\n"),
        ] {
            assert_eq!(with_section(Some(&broken)), None, "{broken}");
        }
    }
}
