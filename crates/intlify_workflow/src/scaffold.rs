// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! `intlify init`: what a project needs before its first identity update,
//! written in one run and without questions.
//!
//! The configuration file declares one profile with the five members the
//! other commands read; the registry starts empty; and the project's
//! `AGENTS.md` gets a short section, between markers, that points coding
//! agents at the guide the package ships. Everything is checked before
//! anything is written, and a run that stops after that removes what it
//! wrote, so the project is left as it was. Making the registry directory
//! is the last check and the first write, so a registry another run made,
//! before or since, stops this one and stays, and the run removes only
//! the one it made; a configuration file written only in part goes at
//! once. The agents file is read again just before it is written, so an
//! edit made in the meantime stays, and replaced in one step, so a write
//! that fails leaves it as it was; one that is not a regular file, such
//! as a symbolic link, is not written.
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

/// The line that opens the section this command keeps in [`AGENTS_FILE`].
const START: &str = "<!--INTLIFY START-->";

/// The line that closes it.
const END: &str = "<!--INTLIFY END-->";

/// The section, markers included.
const SECTION: &str = "<!--INTLIFY START-->

# Localizing with Intlify

This project localizes its UI text with Intlify. Write UI text directly in the source, in the source locale; there are no translation keys or catalogs to keep.

Before changing UI text, the Intlify configuration, or anything under `.intlify/`, read `node_modules/intlify/AGENTS.md`.

<!--INTLIFY END-->";

/// What `intlify init` is asked to write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    /// The configuration file to create.
    pub config: PathBuf,
    /// The ID of the one profile it declares.
    pub profile: String,
    /// The project's ID, or `None` to derive it.
    pub project: Option<String>,
    /// The locale the UI text is written in.
    pub source_locale: String,
    /// The locales UI text is translated into, as named.
    pub target_locales: Vec<String>,
    /// Whether to keep the section in [`AGENTS_FILE`].
    pub agents: bool,
}

/// What happened to [`AGENTS_FILE`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentsChange {
    /// The file did not exist and was created with the section.
    Created,
    /// The section was added at the end of the file.
    Added,
    /// The section between the markers was replaced.
    Updated,
    /// The file already held the same section.
    Unchanged,
}

/// What `intlify init` wrote.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// The configuration as the other commands read it.
    pub config: ProjectConfig,
    /// What happened to [`AGENTS_FILE`], unless it was left alone.
    pub agents: Option<AgentsChange>,
}

/// Why `intlify init` wrote nothing, or stopped part way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScaffoldFailure {
    /// The configuration file already exists.
    ConfigExists(PathBuf),
    /// A registry is already kept.
    RegistryExists(PathBuf),
    /// The named project ID is not an identity.
    Project(String),
    /// No project ID could be derived.
    NoProject(PathBuf),
    /// The profile ID is not an identity.
    Profile(String),
    /// A named locale is not a locale.
    Locale(String),
    /// The agents file holds a marker without its pair, or more than one.
    Markers(PathBuf),
    /// The agents file is not a regular file, such as a symbolic link.
    NotAFile(PathBuf),
    /// The configuration file would be the agents file.
    SameFile(PathBuf),
    /// A file could not be read or written.
    Io(PathBuf, io::ErrorKind),
    /// The written configuration could not be read back.
    Config(ConfigFailure),
    /// The registry could not be created.
    Identity(IdentityFailure),
}

impl fmt::Display for ScaffoldFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ConfigExists(path) => write!(
                f,
                "{} already exists, so nothing was written; edit it, or remove it and the {STATE_DIR} directory beside it to start over",
                path.display()
            ),
            Self::RegistryExists(dir) => write!(
                f,
                "an identity registry is already kept in {}, so nothing was written; remove it to start over",
                dir.display()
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
            Self::Profile(id) => write!(
                f,
                "the profile ID `{id}` is not an identity: write lowercase letters, digits, `.`, `_` and `-`, starting and ending with a letter or a digit"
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
            Self::SameFile(path) => write!(
                f,
                "the configuration cannot be written to {}, which coding agents read their instructions from, so nothing was written; name another file with --config, or pass --no-agents",
                path.display()
            ),
            Self::Io(path, kind) => write!(f, "cannot read or write {}: {kind}", path.display()),
            Self::Config(failure) => write!(f, "the written configuration cannot be read back: {failure}"),
            Self::Identity(failure) => write!(f, "{failure}"),
        }
    }
}

/// Write what `request` asks for, after checking every part of it. A run
/// that stops once it has started writing removes what it wrote.
pub fn scaffold(request: &Request) -> Result<Report, ScaffoldFailure> {
    let root = root_of(&request.config);
    if fs::symlink_metadata(&request.config).is_ok() {
        return Err(ScaffoldFailure::ConfigExists(request.config.clone()));
    }
    let registry = state_dir(&root);
    if Token::new(&request.profile).is_err() {
        return Err(ScaffoldFailure::Profile(request.profile.clone()));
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
        let path = root.join(AGENTS_FILE);
        sectioned(&path)?;
        Some(path)
    } else {
        None
    };
    // The directory that holds the registry stays if it was there before,
    // and otherwise goes with the registry once it is empty.
    let holder = registry.parent().map(Path::to_path_buf);
    let held = holder
        .as_deref()
        .is_some_and(|dir| fs::symlink_metadata(dir).is_ok());
    // `claimed`: this run made the registry directory, so what is in it is
    // the run's own.
    let release = |claimed: bool| {
        if claimed {
            let _ = fs::remove_dir_all(&registry);
        }
        if let Some(dir) = holder.as_deref().filter(|_| !held) {
            let _ = fs::remove_dir(dir);
        }
    };
    // The last check and the first write: a registry that is there, made
    // by another run before or since the checks above, is that run's.
    claim(&registry).inspect_err(|_| release(false))?;
    let text = config_text(&request.profile, &project, &locales, &request.source_locale);
    write_new(&request.config, &text).inspect_err(|_| release(true))?;
    let undo = |claimed: bool| {
        release(claimed);
        let _ = fs::remove_file(&request.config);
    };
    let config = read_config(&request.config, None).map_err(|failure| {
        undo(true);
        ScaffoldFailure::Config(failure)
    })?;
    identity::init(&config).map_err(|failure| {
        // The directory holds a registry already only when someone else
        // wrote one in it; that one is theirs.
        undo(!matches!(failure, IdentityFailure::AlreadyInitialized(_)));
        ScaffoldFailure::Identity(failure)
    })?;
    let agents = agents
        .as_deref()
        .map(keep_section)
        .transpose()
        .inspect_err(|_| undo(true))?;
    Ok(Report { config, agents })
}

/// The directory the configuration file `config` is in; a bare file name
/// is in the current directory.
fn root_of(config: &Path) -> PathBuf {
    config
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

/// The agents file at `path` with the section in it, what that changes,
/// and the file's permissions when it exists. Refused when the file is not
/// a regular one, when its markers are not one pair, and when it has to
/// change but cannot be written.
fn sectioned(
    path: &Path,
) -> Result<(String, AgentsChange, Option<fs::Permissions>), ScaffoldFailure> {
    let failed = |error: io::Error| ScaffoldFailure::Io(path.to_owned(), error.kind());
    let (current, permissions) = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => (None, None),
        Err(error) => return Err(failed(error)),
        Ok(metadata) if !metadata.is_file() => {
            return Err(ScaffoldFailure::NotAFile(path.to_owned()))
        }
        Ok(metadata) => (
            Some(fs::read_to_string(path).map_err(failed)?),
            Some(metadata.permissions()),
        ),
    };
    let (text, change) = with_section(current.as_deref())
        .ok_or_else(|| ScaffoldFailure::Markers(path.to_owned()))?;
    if current.is_some() && change != AgentsChange::Unchanged {
        // Replacing the file would succeed where writing it is not allowed.
        fs::OpenOptions::new()
            .append(true)
            .open(path)
            .map_err(failed)?;
    }
    Ok((text, change, permissions))
}

/// Keep the section in the agents file at `path`. The file is read again,
/// so that an edit made since it was checked stays, and replaced in one
/// step, so that a write that fails leaves it as it was.
fn keep_section(path: &Path) -> Result<AgentsChange, ScaffoldFailure> {
    let (text, change, permissions) = sectioned(path)?;
    if change != AgentsChange::Unchanged {
        replace_file(path, &text, permissions)
            .map_err(|error| ScaffoldFailure::Io(path.to_owned(), error.kind()))?;
    }
    Ok(change)
}

/// Replace the file at `path` with `text`: written beside it, given
/// `permissions` when there are any, and renamed over it.
fn replace_file(path: &Path, text: &str, permissions: Option<fs::Permissions>) -> io::Result<()> {
    use std::io::Write as _;
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let temporary = path.with_file_name(format!(".{name}.{}.tmp", std::process::id()));
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temporary)?;
    let written = file.write_all(text.as_bytes());
    drop(file);
    let written = written
        .and_then(|()| match permissions {
            Some(permissions) => fs::set_permissions(&temporary, permissions),
            None => Ok(()),
        })
        .and_then(|()| fs::rename(&temporary, path));
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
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

/// The configuration file, laid out as a formatter would leave it.
fn config_text(profile: &str, project: &str, locales: &[String], source: &str) -> String {
    let string = |text: &str| Value::String(text.to_owned()).to_string();
    let locales = locales
        .iter()
        .map(|locale| string(locale))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "{{\n  \"schemaVersion\": \"0\",\n  \"profiles\": {{\n    {profile}: {{\n      \"projectId\": {project},\n      \"selectionScope\": {scope},\n      \"requestedLocales\": [{locales}],\n      \"defaultRequestedLocale\": {source},\n      \"defaultSourceLocale\": {source}\n    }}\n  }}\n}}\n",
        profile = string(profile),
        project = string(project),
        scope = string(&format!("{project}.web")),
        source = string(source),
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

/// Make the registry directory, empty, as this run's own, and the
/// directory holding it when that is missing. A registry that is there
/// already is another run's. The directory of the configuration file is
/// not made.
fn claim(registry: &Path) -> Result<(), ScaffoldFailure> {
    if let Some(holder) = registry.parent() {
        match fs::create_dir(holder) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists && holder.is_dir() => {}
            Err(error) => return Err(ScaffoldFailure::Io(holder.to_owned(), error.kind())),
        }
    }
    fs::create_dir(registry).map_err(|error| match error.kind() {
        io::ErrorKind::AlreadyExists => ScaffoldFailure::RegistryExists(registry.to_owned()),
        kind => ScaffoldFailure::Io(registry.to_owned(), kind),
    })
}

/// `current`, the agents file's text if it exists, with the section in it:
/// between the markers it already has, or else at its end. `None` when the
/// markers are not one pair in order.
fn with_section(current: Option<&str>) -> Option<(String, AgentsChange)> {
    let Some(text) = current else {
        return Some((format!("{SECTION}\n"), AgentsChange::Created));
    };
    match (text.matches(START).count(), text.matches(END).count()) {
        (0, 0) => {
            let mut out = text.to_owned();
            if !out.is_empty() {
                if !out.ends_with('\n') {
                    out.push('\n');
                }
                out.push('\n');
            }
            out.push_str(SECTION);
            out.push('\n');
            Some((out, AgentsChange::Added))
        }
        (1, 1) => {
            let start = text.find(START)?;
            let end = text.find(END)? + END.len();
            if end < start + START.len() {
                return None;
            }
            if &text[start..end] == SECTION {
                return Some((text.to_owned(), AgentsChange::Unchanged));
            }
            Some((
                format!("{}{SECTION}{}", &text[..start], &text[end..]),
                AgentsChange::Updated,
            ))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A request, and what the failure it gives has to be.
    type Case = (Request, fn(&ScaffoldFailure) -> bool);

    fn request(dir: &Path) -> Request {
        Request {
            config: dir.join("intlify.config.json"),
            profile: "app".to_owned(),
            project: None,
            source_locale: "en".to_owned(),
            target_locales: vec!["ja".to_owned()],
            agents: true,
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
        assert_eq!(report.agents, Some(AgentsChange::Created));
        assert_eq!(
            fs::read_to_string(dir.path().join("intlify.config.json")).unwrap(),
            "{\n  \"schemaVersion\": \"0\",\n  \"profiles\": {\n    \"app\": {\n      \"projectId\": \"mail-app\",\n      \"selectionScope\": \"mail-app.web\",\n      \"requestedLocales\": [\"en\", \"ja\"],\n      \"defaultRequestedLocale\": \"en\",\n      \"defaultSourceLocale\": \"en\"\n    }\n  }\n}\n"
        );
        assert!(dir.path().join(STATE_DIR).is_dir());
        assert_eq!(
            fs::read_to_string(dir.path().join(AGENTS_FILE)).unwrap(),
            format!("{SECTION}\n")
        );
    }

    #[test]
    fn nothing_is_written_over_a_configuration_or_a_registry() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), "{}").unwrap();
        assert!(matches!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::ConfigExists(_))
        ));
        assert_eq!(
            fs::read_to_string(dir.path().join("intlify.config.json")).unwrap(),
            "{}"
        );
        // A registry that is there, with what is in it, is another run's.
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join(STATE_DIR)).unwrap();
        fs::write(dir.path().join(STATE_DIR).join("current.json"), "{}").unwrap();
        assert!(matches!(
            scaffold(&request(dir.path())),
            Err(ScaffoldFailure::RegistryExists(_))
        ));
        assert!(!dir.path().join("intlify.config.json").exists());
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
                    profile: "Web".to_owned(),
                    ..request(dir.path())
                },
                |failure| matches!(failure, ScaffoldFailure::Profile(id) if id == "Web"),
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
            matches!(&failure, ScaffoldFailure::Io(at, io::ErrorKind::PermissionDenied) if at == &path),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(!dir.path().join(".intlify").exists());
        // A file that already has the section needs no writing.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        fs::write(&path, format!("# Rules\n\n{SECTION}\n")).unwrap();
        permissions.set_readonly(true);
        fs::set_permissions(&path, permissions.clone()).unwrap();
        #[cfg(unix)]
        let before = std::os::unix::fs::MetadataExt::ino(&fs::metadata(&path).unwrap());
        let report = scaffold(&request(dir.path())).unwrap();
        assert_eq!(report.agents, Some(AgentsChange::Unchanged));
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
            matches!(&failure, ScaffoldFailure::Io(at, _) if at == &dir.path().join(AGENTS_FILE)),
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
        // A configuration that cannot be read back is removed.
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
        // A registry that cannot be made stops the run before the
        // configuration is written.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".intlify"), "").unwrap();
        let failure = scaffold(&request(dir.path())).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Io(at, _) if at == &dir.path().join(".intlify")),
            "{failure:?}"
        );
        assert!(!dir.path().join("intlify.config.json").exists());
        assert!(dir.path().join(".intlify").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn a_configuration_that_cannot_be_written_takes_the_registry_with_it() {
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("app");
        fs::create_dir_all(root.join(".intlify")).unwrap();
        // The registry can be made, the configuration beside it cannot.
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
    fn the_registry_directory_is_made_empty_for_this_run_alone() {
        let dir = tempfile::tempdir().unwrap();
        let registry = dir.path().join(STATE_DIR);
        claim(&registry).unwrap();
        assert_eq!(fs::read_dir(&registry).unwrap().count(), 0);
        fs::write(registry.join("current.json"), "{}").unwrap();
        let failure = claim(&registry).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::RegistryExists(at) if at == &registry),
            "{failure:?}"
        );
        assert!(registry.join("current.json").is_file());
        // A holder that is not a directory is the one named.
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".intlify"), "").unwrap();
        let failure = claim(&dir.path().join(STATE_DIR)).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Io(at, _) if at == &dir.path().join(".intlify")),
            "{failure:?}"
        );
        // The directory of the configuration file is not made.
        let missing = dir.path().join("conf");
        let failure = claim(&missing.join(STATE_DIR)).unwrap_err();
        assert!(
            matches!(&failure, ScaffoldFailure::Io(at, io::ErrorKind::NotFound) if at == &missing.join(".intlify")),
            "{failure:?}"
        );
        assert!(!missing.exists());
    }

    #[test]
    fn a_replacement_that_fails_leaves_nothing_beside_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let taken = dir.path().join("taken");
        fs::create_dir(&taken).unwrap();
        fs::write(taken.join("inside"), "").unwrap();
        assert!(replace_file(&taken, "text", None).is_err());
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
        sectioned(&path).unwrap();
        fs::write(&path, "# Rules\nAnd one more.\n").unwrap();
        assert_eq!(keep_section(&path).unwrap(), AgentsChange::Added);
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("# Rules\nAnd one more.\n\n{SECTION}\n")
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
        assert_eq!(keep_section(&created).unwrap(), AgentsChange::Created);
        assert_eq!(
            fs::read_to_string(&created).unwrap(),
            format!("{SECTION}\n")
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
        let (created, change) = with_section(None).unwrap();
        assert_eq!(
            (created.as_str(), change),
            (format!("{SECTION}\n").as_str(), AgentsChange::Created)
        );
        let (added, change) = with_section(Some("# Notes\nKeep it short.")).unwrap();
        assert_eq!(change, AgentsChange::Added);
        assert_eq!(added, format!("# Notes\nKeep it short.\n\n{SECTION}\n"));
        let (again, change) = with_section(Some(&added)).unwrap();
        assert_eq!(
            (again.as_str(), change),
            (added.as_str(), AgentsChange::Unchanged)
        );
        let old = format!("# Notes\n\n{START}\nold text\n{END}\n\nAfter.\n");
        let (updated, change) = with_section(Some(&old)).unwrap();
        assert_eq!(change, AgentsChange::Updated);
        assert_eq!(updated, format!("# Notes\n\n{SECTION}\n\nAfter.\n"));
        let (empty, change) = with_section(Some("")).unwrap();
        assert_eq!(
            (empty.as_str(), change),
            (format!("{SECTION}\n").as_str(), AgentsChange::Added)
        );
        for broken in [
            format!("{START}\n"),
            format!("{END}\n"),
            format!("{END}\n{START}\n"),
            format!("{SECTION}\n{SECTION}\n"),
        ] {
            assert_eq!(with_section(Some(&broken)), None, "{broken}");
        }
    }
}
