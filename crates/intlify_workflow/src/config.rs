// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The part of a project's `intlify.config.json` these operations read.
//!
//! The file has the project-profile shape: a root with `schemaVersion` and
//! `profiles`, and one declaration per Profile ID. Only the identity and
//! locale members of the selected profile, the two that say what may stand
//! in for a translation, and `sources`, which says which files under `src`
//! are no source units and whether each string nothing decides about is
//! asked about, are read, and their values are used as written, after a
//! shape check. The other members a project profile
//! declares are accepted and not read; any other member is refused. Nothing
//! resolves the rest of the profile, and nothing here searches parent
//! directories for the file.
//!
//! Every problem the file has is reported at once, each naming its member
//! and what to write there, so that it can be fixed in one edit.

use std::collections::BTreeSet;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use intlify_authoring::{OwnerIdentity, OwnerKind, Token};
use intlify_planning::{Coverage, RequestedLocale};
use serde_json::{Map, Value};

use crate::build::Mode;
use crate::coverage::{self, Unused};
use crate::exclude::{Exclude, Pattern};
use crate::fit::{fitted_in, FAILED};
use crate::identity::{options_from, Warning};
use crate::place::Place;
use crate::reason;
use crate::report::Next;
use crate::sources::SOURCE_DIR;
use crate::text;

/// The largest configuration file read.
const MAX_CONFIG_BYTES: u64 = 1024 * 1024;

/// The members of the selected profile these operations use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectConfig {
    /// The directory holding the configuration file, which every other path
    /// is relative to.
    pub root: PathBuf,
    /// The selected Profile ID.
    pub profile: String,
    /// The application owner.
    pub owner: OwnerIdentity,
    /// The scope the registry and the inventory belong to.
    pub scope: Token,
    /// The requested locales, as written.
    pub requested_locales: Vec<String>,
    /// The default requested locale, one of the requested ones.
    pub default_requested_locale: String,
    /// The locale message text is written in.
    pub default_source_locale: String,
    /// What may meet the requirements of each requested locale, in the order
    /// of `requested_locales`.
    pub coverage: Vec<Coverage>,
    /// The files under `src` that are no source units, such as tests.
    pub exclude: Exclude,
    /// The same of each other profile, which shares what the commands keep
    /// beside the configuration file.
    pub others_exclude: Vec<Exclude>,
    /// Whether each string of the sources that nothing decides about is
    /// asked about, with a warning at it.
    pub text_check: bool,
    /// What the file writes that changes nothing a build does, at the place
    /// it writes it.
    pub warnings: Vec<Warning>,
}

impl ProjectConfig {
    /// Each requested locale with what may meet its requirements.
    #[must_use]
    pub fn requested(&self) -> Vec<RequestedLocale> {
        self.requested_locales
            .iter()
            .zip(&self.coverage)
            .map(|(locale, coverage)| RequestedLocale {
                locale: locale.clone(),
                coverage: coverage.clone(),
            })
            .collect()
    }

    /// Whether this profile leaves out the file at `path`, a path from the
    /// root, and another one does not.
    pub(crate) fn only_others_read(&self, path: &str) -> bool {
        let leaves_out = |exclude: &Exclude| exclude.excluded_by(path).is_some();
        leaves_out(&self.exclude) && !self.others_exclude.iter().all(leaves_out)
    }
}

/// Why the configuration cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigFailure {
    /// The file could not be read.
    Read(PathBuf, io::ErrorKind),
    /// The path is not a regular file.
    NotAFile(PathBuf),
    /// The file is larger than the bound.
    TooLarge(PathBuf),
    /// The file is not JSON.
    NotJson(PathBuf),
    /// Members are missing or have the wrong shape: one problem each,
    /// naming its member and what to write there.
    Shape(Vec<Problem>),
    /// Several profiles are declared and none was selected.
    ProfileRequired(Vec<String>),
    /// The selected profile is not declared.
    UnknownProfile(String, Vec<String>),
}

/// One problem of the configuration's shape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// The member it is about, as the names from the root joined by `.`,
    /// such as `profiles.app.projectId`; empty for the root itself.
    pub field: String,
    /// A sentence naming the member and what to write there.
    pub message: String,
}

impl fmt::Display for ConfigFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(path, kind) => write!(f, "cannot read {}: {kind}", path.display()),
            Self::NotAFile(path) => write!(f, "{} is not a regular file", path.display()),
            Self::TooLarge(path) => write!(f, "{} is larger than 1 MiB", path.display()),
            Self::NotJson(path) => write!(f, "{} is not JSON", path.display()),
            Self::Shape(problems) => f.write_str(&misshapen(problems, FAILED)),
            Self::ProfileRequired(ids) => write!(
                f,
                "the configuration declares several profiles ({}); select one with --profile",
                text::names(ids)
            ),
            Self::UnknownProfile(id, ids) => write!(
                f,
                "the configuration declares no profile `{id}` (declared: {})",
                text::names(ids)
            ),
        }
    }
}

/// That the configuration has `problems`, in `room` bytes.
fn misshapen(problems: &[Problem], room: usize) -> String {
    if let [problem] = problems {
        return problem.message.clone();
    }
    let headline = format!("the configuration has {} problems:", problems.len());
    let lines = problems.iter().map(|problem| problem.message.clone());
    let lines: Vec<String> = lines.collect();
    fitted_in(room, 0, 0, |form| {
        text::below(&headline, &text::listed(&lines, form))
    })
}

impl ConfigFailure {
    /// The failure for the reader of a build of `mode`, where the options of
    /// the plugin name the file and the profile, not those of a command. The
    /// command that creates the file creates it where the build looks for it,
    /// when it is run in the directory `from`.
    #[must_use]
    pub fn in_a_build(&self, mode: Mode, from: &Path) -> String {
        match self {
            Self::Shape(problems) => misshapen(problems, mode.room()),
            Self::Read(path, io::ErrorKind::NotFound) => format!(
                "cannot find the configuration file {}, which belongs beside the `{SOURCE_DIR}` directory that holds the sources; create it with `{}`, or, when it is elsewhere, give the plugin its path from the root of Vite, such as `intlify({{ config: '../intlify.config.json' }})`",
                path.display(),
                Next::of("init", &options_from(from, path, None), "To create it")
                    .word("--target-locale")
                    .placeholder("<LOCALE>")
                    .line()
            ),
            Self::ProfileRequired(ids) => format!(
                "the configuration declares several profiles ({}); give the plugin one, such as {}",
                text::names(ids),
                plugin_with(ids.first())
            ),
            Self::UnknownProfile(id, ids) => format!(
                "{self}; give the plugin one it declares, such as {}, or declare `{id}` under `profiles`",
                plugin_with(ids.first())
            ),
            other => other.to_string(),
        }
    }
}

/// The call of the plugin that names `profile`, whatever signs its name has.
fn plugin_with(profile: Option<&String>) -> String {
    let profile = profile.map_or("app", String::as_str);
    format!("`intlify({{ profile: {} }})`", Value::from(profile))
}

/// Read the configuration file at `path` and select a profile from it.
///
/// Without `profile`, the file has to declare exactly one.
pub fn read_config(path: &Path, profile: Option<&str>) -> Result<ProjectConfig, ConfigFailure> {
    let bytes = read_bounded(path)?;
    let root = path
        .parent()
        .map_or_else(|| PathBuf::from("."), Path::to_path_buf);
    let value: Value =
        serde_json::from_slice(&bytes).map_err(|_| ConfigFailure::NotJson(path.to_owned()))?;
    let (mut config, unused) = parse(&value, profile, root)?;
    let text = String::from_utf8_lossy(&bytes);
    config.warnings = unused
        .into_iter()
        .map(|unused| Warning {
            place: place_of(&unused.path, &text, &config.profile, path),
            reason: reason::FALLBACK_UNUSED.to_owned(),
            explained: Some(unused.explained),
        })
        .collect();
    Ok(config)
}

/// Where `text`, the file at `path`, writes the key that `names` lead to
/// from `profile`, or line 0 when the text does not say.
fn place_of(names: &[String], text: &str, profile: &str, path: &Path) -> Place {
    let mut from_root = vec!["profiles", profile];
    from_root.extend(names.iter().map(String::as_str));
    let (line, column) =
        key_offset(text, &from_root).map_or((0, 0), |at| line_and_column(text, at));
    Place {
        path: path
            .file_name()
            .map_or_else(String::new, |name| name.to_string_lossy().into_owned()),
        line,
        column,
        text: format!("\"{}\"", names.last().map_or("", String::as_str)),
    }
}

/// The byte offset at which `text`, a JSON document, writes the key of the
/// member at `path`, each name a member of an object in the one before it.
fn key_offset(text: &str, path: &[&str]) -> Option<usize> {
    KeyReader { text, at: 0 }.find(path)
}

/// A reader of JSON text that finds where an object writes a member's key,
/// reading each key with its escapes decoded.
struct KeyReader<'a> {
    text: &'a str,
    at: usize,
}

impl KeyReader<'_> {
    fn byte(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while matches!(self.byte(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.at += 1;
        }
    }

    /// The offset of the key at `path` in the value at the reader, which is
    /// read past when `path` is not in it.
    fn find(&mut self, path: &[&str]) -> Option<usize> {
        let (name, below) = path.split_first()?;
        self.skip_space();
        if self.byte()? != b'{' {
            self.skip_value()?;
            return None;
        }
        self.at += 1;
        loop {
            self.skip_space();
            match self.byte()? {
                b'}' => {
                    self.at += 1;
                    return None;
                }
                b',' => {
                    self.at += 1;
                    continue;
                }
                b'"' => {}
                _ => return None,
            }
            let key_at = self.at;
            let key = self.string()?;
            self.skip_space();
            if self.byte()? != b':' {
                return None;
            }
            self.at += 1;
            if key == *name {
                if below.is_empty() {
                    return Some(key_at);
                }
                if let Some(found) = self.find(below) {
                    return Some(found);
                }
            } else {
                self.skip_value()?;
            }
        }
    }

    /// Read past the value at the reader.
    fn skip_value(&mut self) -> Option<()> {
        self.skip_space();
        match self.byte()? {
            b'"' => {
                self.string()?;
            }
            open @ (b'{' | b'[') => {
                let close = if open == b'{' { b'}' } else { b']' };
                self.at += 1;
                loop {
                    self.skip_space();
                    match self.byte()? {
                        byte if byte == close => {
                            self.at += 1;
                            break;
                        }
                        b',' | b':' => self.at += 1,
                        _ => self.skip_value()?,
                    }
                }
            }
            _ => {
                let start = self.at;
                while !matches!(
                    self.byte(),
                    None | Some(b',' | b'}' | b']' | b' ' | b'\t' | b'\n' | b'\r')
                ) {
                    self.at += 1;
                }
                // What is not a value, such as a bracket that closes another,
                // ends the reading rather than holding it in place.
                if self.at == start {
                    return None;
                }
            }
        }
        Some(())
    }

    /// Read the string at the reader, and give its value.
    fn string(&mut self) -> Option<String> {
        self.at += 1;
        let mut value = String::new();
        loop {
            let rest = self.text.get(self.at..)?;
            let end = rest.find(['"', '\\'])?;
            value.push_str(&rest[..end]);
            self.at += end + 1;
            if rest.as_bytes()[end] == b'"' {
                return Some(value);
            }
            let escaped = self.byte()?;
            self.at += 1;
            match escaped {
                b'"' => value.push('"'),
                b'\\' => value.push('\\'),
                b'/' => value.push('/'),
                b'b' => value.push('\u{8}'),
                b'f' => value.push('\u{c}'),
                b'n' => value.push('\n'),
                b'r' => value.push('\r'),
                b't' => value.push('\t'),
                b'u' => {
                    let unit = self.hex4()?;
                    let code = if (0xD800..0xDC00).contains(&unit)
                        && self.text[self.at..].starts_with("\\u")
                    {
                        self.at += 2;
                        let low = self.hex4()?;
                        0x10000 + ((unit - 0xD800) << 10) + low.checked_sub(0xDC00)?
                    } else {
                        unit
                    };
                    value.push(char::from_u32(code).unwrap_or('\u{fffd}'));
                }
                _ => return None,
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = self.text.get(self.at..self.at + 4)?;
        let unit = u32::from_str_radix(digits, 16).ok()?;
        self.at += 4;
        Some(unit)
    }
}

/// The line and the column, both from 1, of the byte offset `at` of `text`,
/// the column counted in characters.
fn line_and_column(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(0, |last| last.chars().count())
        + 1;
    (line, column)
}

pub(crate) fn read_bounded(path: &Path) -> Result<Vec<u8>, ConfigFailure> {
    let metadata =
        fs::metadata(path).map_err(|error| ConfigFailure::Read(path.to_owned(), error.kind()))?;
    if !metadata.is_file() {
        return Err(ConfigFailure::NotAFile(path.to_owned()));
    }
    if metadata.len() > MAX_CONFIG_BYTES {
        return Err(ConfigFailure::TooLarge(path.to_owned()));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)
        .and_then(|file| file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|error| ConfigFailure::Read(path.to_owned(), error.kind()))?;
    if bytes.len() as u64 > MAX_CONFIG_BYTES {
        return Err(ConfigFailure::TooLarge(path.to_owned()));
    }
    Ok(bytes)
}

/// The members a profile may declare: the eight read here, then the ones a
/// project profile declares that nothing reads yet.
const PROFILE_MEMBERS: [&str; 13] = [
    "projectId",
    "selectionScope",
    "requestedLocales",
    "defaultRequestedLocale",
    "defaultSourceLocale",
    "messageFallback",
    "coverage",
    "sources",
    "policies",
    "targetProfiles",
    "deploymentGroups",
    "delivery",
    "localeNegotiation",
];

/// How many of [`PROFILE_MEMBERS`] are read.
const READ_MEMBERS: usize = 8;

/// The members `sources` may declare.
const SOURCES_MEMBERS: [&str; 2] = ["exclude", "textCheck"];

/// How an identity is spelled.
const IDENTITY: &str =
    "lowercase letters, digits, `.`, `_` and `-`, starting and ending with a letter or a digit";

/// How a locale is spelled.
const LOCALE: &str = "subtags of ASCII letters and digits joined by `-`";

/// The configuration `value` declares for the profile `selected`, and what
/// it writes that changes nothing, which the caller places in the file.
fn parse(
    value: &Value,
    selected: Option<&str>,
    root: PathBuf,
) -> Result<(ProjectConfig, Vec<Unused>), ConfigFailure> {
    let Some(object) = value.as_object() else {
        return Err(shape(vec![problem(
            String::new(),
            "the configuration is not a JSON object".to_owned(),
        )]));
    };
    let mut problems = Vec::new();
    for member in object
        .keys()
        .filter(|key| !matches!(key.as_str(), "$schema" | "schemaVersion" | "profiles"))
    {
        problems.push(problem(
            member.clone(),
            format!(
                "the configuration root has an unknown member `{member}`: it holds only `$schema`, `schemaVersion` and `profiles`"
            ),
        ));
    }
    match object.get("schemaVersion") {
        Some(Value::String(version)) if version == "0" => {}
        Some(_) => problems.push(problem(
            "schemaVersion".to_owned(),
            "`schemaVersion` is not \"0\": write the string \"0\"".to_owned(),
        )),
        None => problems.push(problem(
            "schemaVersion".to_owned(),
            "the configuration has no `schemaVersion`: write \"schemaVersion\": \"0\"".to_owned(),
        )),
    }
    let Some(profiles) = object
        .get("profiles")
        .and_then(Value::as_object)
        .filter(|profiles| !profiles.is_empty())
    else {
        problems.push(problem(
            "profiles".to_owned(),
            "`profiles` is not a non-empty object: declare each profile under its ID, such as \"app\""
                .to_owned(),
        ));
        return Err(shape(problems));
    };
    let mut ids: Vec<String> = profiles.keys().cloned().collect();
    ids.sort_unstable();
    let id = match (selected, ids.as_slice()) {
        (Some(id), _) if profiles.contains_key(id) => id.to_owned(),
        (None, [only]) => only.clone(),
        (Some(id), _) => {
            return Err(or_problems(
                problems,
                ConfigFailure::UnknownProfile(id.to_owned(), ids),
            ))
        }
        (None, _) => return Err(or_problems(problems, ConfigFailure::ProfileRequired(ids))),
    };
    let Some(declaration) = profiles[&id].as_object() else {
        problems.push(problem(
            format!("profiles.{id}"),
            format!("profile `{id}` is not a JSON object"),
        ));
        return Err(shape(problems));
    };
    let profile = Profile {
        id: &id,
        declaration,
    };
    for member in declaration
        .keys()
        .filter(|key| !PROFILE_MEMBERS.contains(&key.as_str()))
    {
        problems.push(problem(
            format!("profiles.{id}.{member}"),
            format!(
                "profile `{id}` has an unknown member `{member}`: the members read are {}",
                PROFILE_MEMBERS[..READ_MEMBERS]
                    .iter()
                    .map(|name| format!("`{name}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        ));
    }
    let owner = profile
        .text("projectId", &format!("an identity such as \"my-app\" ({IDENTITY})"), &mut problems)
        .and_then(|text| {
            OwnerIdentity::new(OwnerKind::Application, &text)
                .map_err(|_| {
                    problems.push(problem(
                        format!("profiles.{id}.projectId"),
                        format!(
                            "profile `{id}`: `projectId` is not an identity: write {IDENTITY}, such as \"my-app\""
                        ),
                    ));
                })
                .ok()
        });
    let scope = profile
        .text(
            "selectionScope",
            &format!("an identity such as \"my-app.web\" ({IDENTITY})"),
            &mut problems,
        )
        .and_then(|text| {
            Token::new(&text)
                .map_err(|_| {
                    problems.push(problem(
                        format!("profiles.{id}.selectionScope"),
                        format!(
                            "profile `{id}`: `selectionScope` is not an identity: write {IDENTITY}, such as \"my-app.web\""
                        ),
                    ));
                })
                .ok()
        });
    let requested_locales = profile.locales(&mut problems);
    let default_requested_locale = profile.locale(
        "defaultRequestedLocale",
        "the locale shown when none is chosen, one of `requestedLocales`, such as \"en\"",
        &mut problems,
    );
    if let (Some(locales), Some(locale)) = (&requested_locales, &default_requested_locale) {
        if !locales.contains(locale) {
            problems.push(problem(
                format!("profiles.{id}.defaultRequestedLocale"),
                format!(
                    "profile `{id}`: `defaultRequestedLocale` is not one of `requestedLocales`: write one of {}",
                    quoted(locales)
                ),
            ));
        }
    }
    let default_source_locale = profile.locale(
        "defaultSourceLocale",
        "the locale the UI text is written in, such as \"en\"",
        &mut problems,
    );
    let sources = profile.sources(&mut problems);
    let others = ids.iter().filter(|other| **other != id);
    let others = others.map(|other| excluded_by(other, &profiles[other]));
    let others_exclude = others.collect();
    // Both name locales, so they are read once the locales are known.
    let declared = match (&requested_locales, &default_source_locale) {
        (Some(requested), Some(source)) => Some(coverage::read(
            &id,
            declaration,
            requested,
            source,
            &mut problems,
        )),
        _ => None,
    };
    match (
        owner,
        scope,
        requested_locales,
        default_requested_locale,
        default_source_locale,
        declared,
    ) {
        (
            Some(owner),
            Some(scope),
            Some(requested_locales),
            Some(default_requested_locale),
            Some(default_source_locale),
            Some(declared),
        ) if problems.is_empty() => Ok((
            ProjectConfig {
                root,
                profile: id,
                owner,
                scope,
                requested_locales,
                default_requested_locale,
                default_source_locale,
                coverage: declared.coverage,
                exclude: sources.exclude,
                others_exclude,
                text_check: sources.text_check,
                warnings: Vec::new(),
            },
            declared.unused,
        )),
        _ => Err(shape(problems)),
    }
}

/// The files the profile `id` leaves out, as `declaration` says. What is wrong
/// with it is told where that profile is the one selected.
fn excluded_by(id: &str, declaration: &Value) -> Exclude {
    let Some(declaration) = declaration.as_object() else {
        return Exclude::default();
    };
    let profile = Profile { id, declaration };
    profile.sources(&mut Vec::new()).exclude
}

/// What `sources` says.
struct Sources {
    exclude: Exclude,
    text_check: bool,
}

impl Default for Sources {
    /// What a profile without `sources` says: nothing under `src` is left
    /// out, and each string is asked about.
    fn default() -> Self {
        Self {
            exclude: Exclude::default(),
            text_check: true,
        }
    }
}

/// The selected profile's declaration, read member by member.
struct Profile<'a> {
    id: &'a str,
    declaration: &'a Map<String, Value>,
}

impl Profile<'_> {
    /// The text of `member`, or `None` after the problem is added to
    /// `problems`, which says to write `what`.
    fn text(&self, member: &str, what: &str, problems: &mut Vec<Problem>) -> Option<String> {
        let id = self.id;
        let field = format!("profiles.{id}.{member}");
        match self.declaration.get(member) {
            Some(Value::String(text)) => Some(text.clone()),
            Some(_) => {
                problems.push(problem(
                    field,
                    format!("profile `{id}`: `{member}` is not a string: write {what}"),
                ));
                None
            }
            None => {
                problems.push(problem(
                    field,
                    format!("profile `{id}` has no `{member}`: write {what}"),
                ));
                None
            }
        }
    }

    /// What `sources` says, with what a member left out says, after its
    /// problems are added.
    fn sources(&self, problems: &mut Vec<Problem>) -> Sources {
        let id = self.id;
        let field = format!("profiles.{id}.sources");
        let Some(sources) = self.declaration.get("sources") else {
            return Sources::default();
        };
        let Some(sources) = sources.as_object() else {
            problems.push(problem(
                field,
                format!(
                    "profile `{id}`: `sources` is not an object: write the files under `src` that are no source units, such as {{ \"exclude\": [\"**/*.test.*\"] }}"
                ),
            ));
            return Sources::default();
        };
        for member in sources
            .keys()
            .filter(|key| !SOURCES_MEMBERS.contains(&key.as_str()))
        {
            problems.push(problem(
                format!("{field}.{member}"),
                format!(
                    "profile `{id}`: `sources` has an unknown member `{member}`: the members read are `exclude` and `textCheck`"
                ),
            ));
        }
        let text_check = match sources.get("textCheck") {
            None => true,
            Some(Value::String(mode)) if mode == "warn" => true,
            Some(Value::String(mode)) if mode == "off" => false,
            Some(other) => {
                problems.push(problem(
                    format!("{field}.textCheck"),
                    format!(
                        "profile `{id}`: `sources.textCheck` is {other}: write \"warn\" to be asked about each string nothing decides about, or \"off\" not to be"
                    ),
                ));
                true
            }
        };
        Sources {
            exclude: self.exclude(sources, problems),
            text_check,
        }
    }

    /// The patterns `sources.exclude` holds, none without them, after their
    /// problems are added.
    fn exclude(&self, sources: &Map<String, Value>, problems: &mut Vec<Problem>) -> Exclude {
        let id = self.id;
        let Some(exclude) = sources.get("exclude") else {
            return Exclude::default();
        };
        let field = format!("profiles.{id}.sources.exclude");
        let Some(items) = exclude.as_array() else {
            problems.push(problem(
                field,
                format!(
                    "profile `{id}`: `sources.exclude` is not an array: write patterns of paths from the project root, such as [\"**/*.test.*\"]"
                ),
            ));
            return Exclude::default();
        };
        let mut patterns = Vec::with_capacity(items.len());
        let mut seen = BTreeSet::new();
        for item in items {
            let Some(written) = item.as_str() else {
                problems.push(problem(
                    field.clone(),
                    format!(
                        "profile `{id}`: `sources.exclude` holds {item}, which is not a string: write each pattern as a string, such as \"**/*.test.*\""
                    ),
                ));
                continue;
            };
            if !seen.insert(written) {
                problems.push(problem(
                    field.clone(),
                    format!(
                        "profile `{id}`: `sources.exclude` holds \"{written}\" twice: write each pattern once"
                    ),
                ));
                continue;
            }
            match Pattern::parse(written) {
                Ok(pattern) => patterns.push(pattern),
                Err(why) => problems.push(problem(
                    field.clone(),
                    format!(
                        "profile `{id}`: `sources.exclude` holds \"{written}\", which is no pattern: {why}"
                    ),
                )),
            }
        }
        Exclude::new(patterns)
    }

    /// The locale `member` holds, or `None` after its problem is added.
    fn locale(&self, member: &str, what: &str, problems: &mut Vec<Problem>) -> Option<String> {
        let text = self.text(member, what, problems)?;
        if is_locale(&text) {
            return Some(text);
        }
        problems.push(problem(
            format!("profiles.{}.{member}", self.id),
            format!(
                "profile `{}`: `{member}` is not a locale: write {what}, as {LOCALE}",
                self.id
            ),
        ));
        None
    }

    /// The requested locales, as written, or `None` after their problem is
    /// added.
    fn locales(&self, problems: &mut Vec<Problem>) -> Option<Vec<String>> {
        let id = self.id;
        let field = format!("profiles.{id}.requestedLocales");
        let Some(Value::Array(items)) = self
            .declaration
            .get("requestedLocales")
            .filter(|value| value.as_array().is_some_and(|items| !items.is_empty()))
        else {
            problems.push(problem(
                field,
                format!(
                    "profile `{id}`: `requestedLocales` is not a non-empty array: write the locales the application is built for, such as [\"en\", \"ja\"]"
                ),
            ));
            return None;
        };
        let (locales, others): (Vec<&Value>, Vec<&Value>) = items
            .iter()
            .partition(|item| item.as_str().is_some_and(is_locale));
        if let Some(other) = others.first() {
            problems.push(problem(
                field,
                format!(
                    "profile `{id}`: `requestedLocales` holds {other}, which is not a locale: write each as {LOCALE}, such as \"en\" or \"pt-BR\""
                ),
            ));
            return None;
        }
        let locales: Vec<String> = locales
            .iter()
            .filter_map(|item| item.as_str().map(str::to_owned))
            .collect();
        let mut seen = BTreeSet::new();
        if let Some(twice) = locales.iter().find(|locale| !seen.insert(locale.as_str())) {
            problems.push(problem(
                field,
                format!(
                    "profile `{id}`: `requestedLocales` holds \"{twice}\" twice: name each locale once"
                ),
            ));
            return None;
        }
        Some(locales)
    }
}

/// `problems` when there are any, else `failure`: a problem of the file
/// comes before which profile to read.
fn or_problems(problems: Vec<Problem>, failure: ConfigFailure) -> ConfigFailure {
    if problems.is_empty() {
        failure
    } else {
        ConfigFailure::Shape(problems)
    }
}

/// `items` quoted as JSON strings and joined by commas.
pub(crate) fn quoted(items: &[String]) -> String {
    items
        .iter()
        .map(|item| format!("\"{item}\""))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether `text` has the shape of a locale identifier: subtags of ASCII
/// letters and digits joined by hyphens. It is not canonicalized.
fn is_locale(text: &str) -> bool {
    !text.is_empty()
        && text
            .split('-')
            .all(|subtag| !subtag.is_empty() && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn shape(problems: Vec<Problem>) -> ConfigFailure {
    ConfigFailure::Shape(problems)
}

/// A problem of `field` that `message` says.
fn problem(field: String, message: String) -> Problem {
    Problem { field, message }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn profile() -> Value {
        json!({
            "projectId": "storefront",
            "selectionScope": "storefront.web",
            "requestedLocales": ["en", "ja"],
            "defaultRequestedLocale": "en",
            "defaultSourceLocale": "en",
            "policies": {},
            "targetProfiles": {},
            "deploymentGroups": {}
        })
    }

    fn config(profiles: &Value) -> Value {
        json!({ "$schema": "./intlify.schema.json", "schemaVersion": "0", "profiles": profiles })
    }

    fn parsed(value: &Value, selected: Option<&str>) -> Result<ProjectConfig, ConfigFailure> {
        parse(value, selected, PathBuf::from("project")).map(|(config, _)| config)
    }

    #[test]
    fn the_only_profile_is_selected_and_its_locales_read_as_written() {
        let config = parsed(&config(&json!({ "web-app": profile() })), None).unwrap();
        assert_eq!(config.root, PathBuf::from("project"));
        assert_eq!(config.profile, "web-app");
        assert_eq!(config.owner.identity().as_str(), "storefront");
        assert_eq!(config.scope.as_str(), "storefront.web");
        assert_eq!(config.requested_locales, ["en", "ja"]);
        assert_eq!(config.default_requested_locale, "en");
        assert_eq!(config.default_source_locale, "en");
    }

    /// A configuration file whose profiles are `profiles`, one line each.
    fn file(profiles: &[&str]) -> String {
        format!(
            "{{\n  \"schemaVersion\": \"0\",\n  \"profiles\": {{\n{}\n  }}\n}}\n",
            profiles.join("\n")
        )
    }

    /// A profile `id` over several lines, with `member` on its last, at line
    /// 7 and column 7 of the profile's own lines.
    fn written(id: &str, member: &str) -> String {
        [
            &format!("    \"{id}\": {{"),
            "      \"projectId\": \"storefront\",",
            "      \"selectionScope\": \"storefront.web\",",
            "      \"requestedLocales\": [\"en\", \"ja\"],",
            "      \"defaultRequestedLocale\": \"en\",",
            "      \"defaultSourceLocale\": \"en\",",
            &format!("      {member}"),
            "    }",
        ]
        .join("\n")
    }

    /// The place, as `line:column  text`, and what it is about, of each
    /// warning of the profile `web-app` of the file `text`.
    fn warned(text: &str) -> Vec<(String, String)> {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, text).unwrap();
        read_config(&path, Some("web-app"))
            .unwrap()
            .warnings
            .into_iter()
            .map(|warning| {
                assert_eq!(warning.reason, "fallback_unused");
                assert_eq!(warning.place.path, "intlify.config.json");
                (
                    format!(
                        "{}:{}  {}",
                        warning.place.line, warning.place.column, warning.place.text
                    ),
                    warning.explained.unwrap().about.unwrap().whole(),
                )
            })
            .collect()
    }

    #[test]
    fn what_changes_nothing_is_reported_where_the_file_writes_it() {
        let unused = |place: &str, about: &str| vec![(place.to_owned(), about.to_owned())];
        let order = "\"messageFallback\": { \"ja\": [\"en\"] }";
        assert_eq!(
            warned(&file(&[&written("web-app", order)])),
            unused("10:28  \"ja\"", "messageFallback.ja")
        );
        // A name written with an escape is found too.
        assert_eq!(
            warned(&file(&[&written(
                "web-app",
                r#""message\u0046allback": { "\u006aa": ["en"] }"#
            )])),
            unused("10:33  \"ja\"", "messageFallback.ja")
        );
        assert_eq!(
            warned(&file(&[&written(
                "web-app",
                "\"coverage\": { \"rules\": [{ \"requestedLocales\": [\"ja\"], \"mode\": \"fallback-allowed\" }] }"
            )])),
            unused("10:21  \"rules\"", "coverage.rules")
        );
        assert_eq!(
            warned(&file(&[&written(
                "web-app",
                "\"coverage\": { \"defaultMode\": \"fallback-allowed\" }"
            )])),
            unused("10:21  \"defaultMode\"", "coverage.defaultMode")
        );
    }

    #[test]
    fn what_another_profile_writes_is_not_reported_as_this_ones() {
        let order = "\"messageFallback\": { \"ja\": [\"en\"] }";
        // The other profile writes the same member before this one, and this
        // profile's name as a value.
        let other = "    \"other\": { \"projectId\": \"web-app\", \"messageFallback\": { \"ja\": [\"en\"] } },";
        assert_eq!(
            warned(&file(&[other, &written("web-app", order)])),
            [("11:28  \"ja\"".to_owned(), "messageFallback.ja".to_owned())]
        );
        assert!(warned(&file(&[other, &written("web-app", "\"coverage\": {}")])).is_empty());
    }

    #[test]
    fn what_may_stand_in_is_read_for_each_requested_locale() {
        let mut value = profile();
        value["messageFallback"] = json!({ "ja": [{ "kind": "intent-source-locale" }] });
        value["coverage"] =
            json!({ "rules": [{ "requestedLocales": ["ja"], "mode": "fallback-allowed" }] });
        let read = parsed(&config(&json!({ "web-app": value })), None).unwrap();
        assert_eq!(
            read.requested(),
            [
                RequestedLocale {
                    locale: "en".to_owned(),
                    coverage: Coverage::DirectRequired,
                },
                RequestedLocale {
                    locale: "ja".to_owned(),
                    coverage: Coverage::FallbackAllowed(vec!["en".to_owned()]),
                },
            ]
        );
    }

    #[test]
    fn a_problem_of_what_may_stand_in_is_reported_with_the_others() {
        let mut value = profile();
        value["selectionScope"] = json!("Storefront Web");
        value["messageFallback"] = json!({ "fr": ["en"] });
        value["coverage"] = json!({ "defaultMode": "sometimes" });
        let fields = |value: &Value| -> Vec<String> {
            let failure = parsed(&config(&json!({ "web-app": value })), None).unwrap_err();
            let ConfigFailure::Shape(problems) = failure else {
                panic!("the configuration is not refused for its shape: {failure}");
            };
            problems.into_iter().map(|problem| problem.field).collect()
        };
        assert_eq!(
            fields(&value),
            [
                "profiles.web-app.selectionScope",
                "profiles.web-app.messageFallback.fr",
                "profiles.web-app.coverage.defaultMode",
            ]
        );
        // Which locales they may name is not known until the requested
        // locales are, so only those are reported.
        value["selectionScope"] = json!("storefront.web");
        value["requestedLocales"] = json!([]);
        assert_eq!(fields(&value), ["profiles.web-app.requestedLocales"]);
    }

    #[test]
    fn a_key_is_found_by_its_path_through_the_objects_of_a_document() {
        let text = r#"{ "a": ["{", {"b": 1}], "s": "\"}",
  "b": { "c": true, "x": null } }"#;
        // The first `b` at the top, past an array and a string that hold
        // braces and quotes.
        assert_eq!(
            key_offset(text, &["b"]),
            Some(text.find(r#""b": {"#).unwrap())
        );
        assert_eq!(
            key_offset(text, &["b", "x"]),
            Some(text.find(r#""x""#).unwrap())
        );
        assert_eq!(key_offset(text, &["a"]), Some(text.find(r#""a""#).unwrap()));
        // A name with an escape, and one past a surrogate pair, are read as
        // they decode.
        let escaped = r#"{ "\u0062": { "\ud83d\ude00": 2, "d": -1.5e3 } }"#;
        assert_eq!(
            key_offset(escaped, &["b", "d"]),
            Some(escaped.find(r#""d""#).unwrap())
        );
        assert_eq!(
            key_offset(escaped, &["b", "😀"]),
            Some(escaped.find(r#""\ud83d"#).unwrap())
        );
        // A name that holds an escaped quote or backslash.
        let quoted = r#"{ "a\"b\\c": { "d": 1 } }"#;
        assert_eq!(
            key_offset(quoted, &["a\"b\\c", "d"]),
            Some(quoted.find(r#""d""#).unwrap())
        );
        // A member that is not there, or one below a value that is no object.
        assert_eq!(key_offset(text, &["c"]), None);
        assert_eq!(key_offset(text, &["b", "d"]), None);
        assert_eq!(key_offset(text, &["a", "b"]), None);
        assert_eq!(key_offset(text, &["s", "b"]), None);
        assert_eq!(key_offset(text, &[]), None);
        assert_eq!(key_offset("[1, 2]", &["a"]), None);
        // A document that is not JSON ends the reading too.
        for broken in [
            r#"{"a": [}"#,
            r#"{"a": {]}"#,
            r#"{"a": ["#,
            r#"{"a" 1}"#,
            "{",
        ] {
            assert_eq!(key_offset(broken, &["b"]), None, "{broken}");
        }
    }

    #[test]
    fn a_profile_that_says_nothing_of_it_requires_every_translation() {
        let config = parsed(&config(&json!({ "web-app": profile() })), None).unwrap();
        assert_eq!(
            config.coverage,
            [Coverage::DirectRequired, Coverage::DirectRequired]
        );
        assert!(config.warnings.is_empty());
    }

    #[test]
    fn several_profiles_need_a_selection() {
        let value = config(&json!({ "web-app": profile(), "admin": profile() }));
        assert_eq!(
            parsed(&value, None),
            Err(ConfigFailure::ProfileRequired(vec![
                "admin".to_owned(),
                "web-app".to_owned()
            ]))
        );
        assert_eq!(parsed(&value, Some("admin")).unwrap().profile, "admin");
        assert!(matches!(
            parsed(&value, Some("other")),
            Err(ConfigFailure::UnknownProfile(id, _)) if id == "other"
        ));
    }

    #[test]
    fn a_configuration_of_another_shape_is_refused() {
        let mut cases: Vec<(&str, Value)> = vec![
            ("not an object", json!([])),
            (
                "an old command section",
                json!({ "schemaVersion": "0", "profiles": { "web-app": profile() }, "fmt": {} }),
            ),
            (
                "no version",
                json!({ "profiles": { "web-app": profile() } }),
            ),
            (
                "another version",
                json!({ "schemaVersion": "1", "profiles": { "web-app": profile() } }),
            ),
            (
                "no profiles",
                json!({ "schemaVersion": "0", "profiles": {} }),
            ),
        ];
        for (member, value) in [
            ("projectId", json!("Store Front")),
            ("selectionScope", json!(7)),
            ("requestedLocales", json!([])),
            ("requestedLocales", json!(["en", "ja_JP"])),
            ("defaultRequestedLocale", json!("fr")),
            ("defaultSourceLocale", json!("")),
        ] {
            let mut declaration = profile();
            declaration[member] = value;
            cases.push((member, config(&json!({ "web-app": declaration }))));
        }
        let mut declaration = profile();
        declaration
            .as_object_mut()
            .unwrap()
            .remove("defaultSourceLocale");
        cases.push((
            "no source locale",
            config(&json!({ "web-app": declaration })),
        ));
        for (label, value) in cases {
            assert!(
                matches!(parsed(&value, None), Err(ConfigFailure::Shape(_))),
                "{label}"
            );
        }
    }

    #[test]
    fn the_file_is_read_from_its_exact_path_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("intlify.config.json");
        assert!(matches!(
            read_config(&path, None),
            Err(ConfigFailure::Read(_, io::ErrorKind::NotFound))
        ));
        fs::write(&path, b"{").unwrap();
        assert_eq!(
            read_config(&path, None),
            Err(ConfigFailure::NotJson(path.clone()))
        );
        fs::write(&path, config(&json!({ "web-app": profile() })).to_string()).unwrap();
        assert_eq!(read_config(&path, None).unwrap().root, dir.path());
        assert_eq!(
            read_config(dir.path(), None),
            Err(ConfigFailure::NotAFile(dir.path().to_owned()))
        );
    }

    /// The problems `value` has, read without a selected profile.
    fn problems(value: &Value) -> Vec<String> {
        match parsed(value, None) {
            Err(ConfigFailure::Shape(problems)) => problems
                .into_iter()
                .map(|problem| problem.message)
                .collect(),
            other => panic!("not a shape failure: {other:?}"),
        }
    }

    #[test]
    fn what_only_another_profile_reads_is_told_by_what_each_leaves_out() {
        let excluding = |exclude: Value| {
            let mut declaration = profile();
            declaration["sources"] = json!({ "exclude": exclude });
            declaration
        };
        let small = || excluding(json!(["src/admin/**", "**/*.test.*"]));
        let read = |others: &[Value]| {
            let mut profiles = json!({ "small": small() });
            for (at, other) in others.iter().enumerate() {
                profiles[format!("other-{at}")] = other.clone();
            }
            let config = parsed(&config(&profiles), Some("small")).unwrap();
            ["src/admin/b.ts", "src/b.test.ts", "src/b.ts"]
                .map(|path| config.only_others_read(path))
        };
        // None is where there is no other, or where each leaves out the same.
        assert_eq!(read(&[]), [false; 3]);
        assert_eq!(read(&[small(), small()]), [false; 3]);
        let tests_out = || excluding(json!(["**/*.test.*"]));
        assert_eq!(read(&[tests_out()]), [true, false, false]);
        // One that reads it is enough.
        assert_eq!(read(&[small(), tests_out()]), [true, false, false]);
        assert_eq!(read(&[profile()]), [true, true, false]);
        // What is wrong in another is not told here: what of it can be read
        // leaves files out.
        let other = excluding(json!(["/src", "src/admin/**", 7]));
        assert_eq!(read(&[other]), [false, true, false]);
        assert_eq!(read(&[json!("small")]), [true, true, false]);
    }

    #[test]
    fn the_patterns_of_sources_are_read_in_order_and_none_without_them() {
        let mut declaration = profile();
        declaration["sources"] = json!({ "exclude": ["**/*.test.*", "**/__mocks__/**"] });
        let config = parsed(&config(&json!({ "web-app": declaration })), None).unwrap();
        let written: Vec<&str> = config
            .exclude
            .patterns()
            .iter()
            .map(Pattern::as_str)
            .collect();
        assert_eq!(written, ["**/*.test.*", "**/__mocks__/**"]);
        assert!(config.exclude.excluded_by("src/app.test.ts").is_some());
        let config = parsed(&config_of_profile(&profile()), None).unwrap();
        assert_eq!(config.exclude, Exclude::default());
        // An empty `sources`, and an empty list, exclude nothing either.
        for sources in [json!({}), json!({ "exclude": [] })] {
            let mut declaration = profile();
            declaration["sources"] = sources;
            let config = parsed(&config_of_profile(&declaration), None).unwrap();
            assert_eq!(config.exclude, Exclude::default());
        }
    }

    #[test]
    fn each_string_is_asked_about_unless_the_profile_says_off() {
        for (sources, asks) in [
            (None, true),
            (Some(json!({})), true),
            (Some(json!({ "exclude": [] })), true),
            (Some(json!({ "textCheck": "warn" })), true),
            (Some(json!({ "textCheck": "off" })), false),
        ] {
            let mut declaration = profile();
            if let Some(sources) = &sources {
                declaration["sources"] = sources.clone();
            }
            let config = parsed(&config_of_profile(&declaration), None).unwrap();
            assert_eq!(config.text_check, asks, "{sources:?}");
        }
    }

    fn config_of_profile(declaration: &Value) -> Value {
        config(&json!({ "web-app": declaration }))
    }

    #[test]
    fn each_problem_of_sources_is_named_with_the_others() {
        for (sources, problem) in [
            (
                json!(["**/*.test.*"]),
                "profile `web-app`: `sources` is not an object: write the files under `src` that are no source units, such as { \"exclude\": [\"**/*.test.*\"] }",
            ),
            (
                json!({ "exclude": "**/*.test.*" }),
                "profile `web-app`: `sources.exclude` is not an array: write patterns of paths from the project root, such as [\"**/*.test.*\"]",
            ),
            (
                json!({ "exclude": [7] }),
                "profile `web-app`: `sources.exclude` holds 7, which is not a string: write each pattern as a string, such as \"**/*.test.*\"",
            ),
            (
                json!({ "exclude": ["**/*.test.*", "**/*.test.*"] }),
                "profile `web-app`: `sources.exclude` holds \"**/*.test.*\" twice: write each pattern once",
            ),
            (
                json!({ "exclude": [""] }),
                "profile `web-app`: `sources.exclude` holds \"\", which is no pattern: it is empty",
            ),
            (
                json!({ "exclude": ["**/*.{test,spec}.*"] }),
                "profile `web-app`: `sources.exclude` holds \"**/*.{test,spec}.*\", which is no pattern: it holds `{`, which is no part of a pattern here: only `*` and `**` match more than themselves",
            ),
            (
                json!({ "include": ["src/**"] }),
                "profile `web-app`: `sources` has an unknown member `include`: the members read are `exclude` and `textCheck`",
            ),
            (
                json!({ "textCheck": "error" }),
                "profile `web-app`: `sources.textCheck` is \"error\": write \"warn\" to be asked about each string nothing decides about, or \"off\" not to be",
            ),
            (
                json!({ "textCheck": false }),
                "profile `web-app`: `sources.textCheck` is false: write \"warn\" to be asked about each string nothing decides about, or \"off\" not to be",
            ),
        ] {
            let mut declaration = profile();
            declaration["sources"] = sources;
            // Named with the problems of the other members.
            declaration.as_object_mut().unwrap().remove("projectId");
            let found = problems(&config_of_profile(&declaration));
            assert_eq!(found.len(), 2, "{found:?}");
            assert!(found.contains(&problem.to_owned()), "{found:?}");
        }
        // Each pattern is read, so each that cannot be is named.
        let mut declaration = profile();
        declaration["sources"] = json!({ "exclude": ["/src/*.ts", "src/?.ts", "**/*.test.*"] });
        assert_eq!(problems(&config_of_profile(&declaration)).len(), 2);
    }

    #[test]
    fn every_problem_is_reported_at_once() {
        let mut declaration = profile();
        let object = declaration.as_object_mut().unwrap();
        object.remove("projectId");
        object.insert("selectionScope".to_owned(), json!("My Scope"));
        object.insert("requestedLocales".to_owned(), json!(["en", "ja_JP"]));
        object.insert("locales".to_owned(), json!(["fr"]));
        let value = json!({ "fmt": {}, "profiles": { "web-app": declaration } });
        assert_eq!(
            problems(&value),
            [
                "the configuration root has an unknown member `fmt`: it holds only `$schema`, `schemaVersion` and `profiles`".to_owned(),
                "the configuration has no `schemaVersion`: write \"schemaVersion\": \"0\"".to_owned(),
                "profile `web-app` has an unknown member `locales`: the members read are `projectId`, `selectionScope`, `requestedLocales`, `defaultRequestedLocale`, `defaultSourceLocale`, `messageFallback`, `coverage`, `sources`".to_owned(),
                format!("profile `web-app` has no `projectId`: write an identity such as \"my-app\" ({IDENTITY})"),
                format!("profile `web-app`: `selectionScope` is not an identity: write {IDENTITY}, such as \"my-app.web\""),
                format!("profile `web-app`: `requestedLocales` holds \"ja_JP\", which is not a locale: write each as {LOCALE}, such as \"en\" or \"pt-BR\""),
            ]
        );
    }

    #[test]
    fn the_first_of_very_many_problems_are_said_and_the_rest_counted() {
        let problem = |n: usize| Problem {
            field: format!("m{n}"),
            message: format!("the configuration root has an unknown member `m{n}`"),
        };
        let said = |count: usize| {
            let problems = (0..count).map(problem).collect();
            ConfigFailure::Shape(problems).in_a_build(Mode::Production, Path::new(""))
        };
        assert_eq!(said(1), problem(0).message);
        let lines = |count: usize| -> String {
            let lines = (0..count).map(|n| format!("\n  {}", problem(n).message));
            lines.collect()
        };
        assert_eq!(
            said(100),
            format!("the configuration has 100 problems:{}", lines(100))
        );
        assert_eq!(
            said(2_000),
            format!(
                "the configuration has 2000 problems:{}\n  and 1995 more",
                lines(5)
            )
        );
    }

    #[test]
    fn a_command_says_as_many_problems_as_a_failure_has_room_for() {
        let problem = |n: usize| Problem {
            field: format!("m{n}"),
            message: format!("the configuration root has an unknown member `m{n}`"),
        };
        let said =
            |count: usize| ConfigFailure::Shape((0..count).map(problem).collect()).to_string();
        let whole = |count: &usize| !said(*count).ends_with(" more");
        let most = (2..1_000).take_while(whole).last().unwrap();
        let len = said(most).len();
        assert!((FAILED - 100..=FAILED).contains(&len), "{len}");
    }

    #[test]
    fn each_member_says_what_to_write_there() {
        for (member, value, problem) in [
            ("projectId", json!(7), format!("profile `web-app`: `projectId` is not a string: write an identity such as \"my-app\" ({IDENTITY})")),
            ("projectId", json!("Store Front"), format!("profile `web-app`: `projectId` is not an identity: write {IDENTITY}, such as \"my-app\"")),
            ("selectionScope", json!(null), format!("profile `web-app`: `selectionScope` is not a string: write an identity such as \"my-app.web\" ({IDENTITY})")),
            ("requestedLocales", json!([]), "profile `web-app`: `requestedLocales` is not a non-empty array: write the locales the application is built for, such as [\"en\", \"ja\"]".to_owned()),
            ("requestedLocales", json!("en"), "profile `web-app`: `requestedLocales` is not a non-empty array: write the locales the application is built for, such as [\"en\", \"ja\"]".to_owned()),
            ("requestedLocales", json!(["en", 7]), format!("profile `web-app`: `requestedLocales` holds 7, which is not a locale: write each as {LOCALE}, such as \"en\" or \"pt-BR\"")),
            ("requestedLocales", json!(["e n", "en", "ja_JP"]), format!("profile `web-app`: `requestedLocales` holds \"e n\", which is not a locale: write each as {LOCALE}, such as \"en\" or \"pt-BR\"")),
            ("requestedLocales", json!(["en", "ja", "en", "ja"]), "profile `web-app`: `requestedLocales` holds \"en\" twice: name each locale once".to_owned()),
            ("defaultRequestedLocale", json!("fr"), "profile `web-app`: `defaultRequestedLocale` is not one of `requestedLocales`: write one of \"en\", \"ja\"".to_owned()),
            ("defaultRequestedLocale", json!("e n"), format!("profile `web-app`: `defaultRequestedLocale` is not a locale: write the locale shown when none is chosen, one of `requestedLocales`, such as \"en\", as {LOCALE}")),
            ("defaultSourceLocale", json!(["en"]), "profile `web-app`: `defaultSourceLocale` is not a string: write the locale the UI text is written in, such as \"en\"".to_owned()),
            ("defaultSourceLocale", json!("e n"), format!("profile `web-app`: `defaultSourceLocale` is not a locale: write the locale the UI text is written in, such as \"en\", as {LOCALE}")),
        ] {
            let mut declaration = profile();
            declaration[member] = value;
            assert_eq!(problems(&config(&json!({ "web-app": declaration }))), [problem], "{member}");
        }
        let mut declaration = profile();
        declaration
            .as_object_mut()
            .unwrap()
            .remove("defaultRequestedLocale");
        assert_eq!(
            problems(&config(&json!({ "web-app": declaration }))),
            ["profile `web-app` has no `defaultRequestedLocale`: write the locale shown when none is chosen, one of `requestedLocales`, such as \"en\"".to_owned()]
        );
        assert_eq!(
            problems(&json!({ "schemaVersion": 0, "profiles": [] })),
            [
                "`schemaVersion` is not \"0\": write the string \"0\"".to_owned(),
                "`profiles` is not a non-empty object: declare each profile under its ID, such as \"app\"".to_owned(),
            ]
        );
        assert_eq!(
            problems(&config(&json!({ "web-app": [] }))),
            ["profile `web-app` is not a JSON object".to_owned()]
        );
    }

    #[test]
    fn a_profile_holds_only_the_members_a_project_profile_declares() {
        let mut declaration = profile();
        for member in [
            "coverage",
            "delivery",
            "localeNegotiation",
            "messageFallback",
        ] {
            declaration[member] = json!({});
        }
        assert!(parsed(&config(&json!({ "web-app": declaration.clone() })), None).is_ok());
        declaration["requestedLocale"] = json!(["en"]);
        let found = problems(&config(&json!({ "web-app": declaration })));
        assert_eq!(found.len(), 1);
        assert!(
            found[0].starts_with("profile `web-app` has an unknown member `requestedLocale`: the members read are `projectId`"),
            "{}",
            found[0]
        );
    }

    #[test]
    fn a_problem_of_the_file_comes_before_which_profile_to_read() {
        let value = json!({ "schemaVersion": "1", "profiles": { "a": profile(), "b": profile() } });
        assert_eq!(
            problems(&value),
            ["`schemaVersion` is not \"0\": write the string \"0\"".to_owned()]
        );
        assert!(matches!(
            parsed(&value, Some("c")),
            Err(ConfigFailure::Shape(found)) if found.len() == 1
        ));
    }

    #[test]
    fn each_problem_names_its_member() {
        let fields = |value: &Value| -> Vec<String> {
            match parsed(value, None) {
                Err(ConfigFailure::Shape(problems)) => {
                    problems.into_iter().map(|problem| problem.field).collect()
                }
                other => panic!("not a shape failure: {other:?}"),
            }
        };
        assert_eq!(fields(&json!([])), [""]);
        let mut extra = config(&json!({ "app": profile() }));
        extra["extra"] = json!(1);
        extra["schemaVersion"] = json!(1);
        assert_eq!(fields(&extra), ["extra", "schemaVersion"]);
        assert_eq!(fields(&json!({ "schemaVersion": "0" })), ["profiles"]);
        assert_eq!(fields(&config(&json!({ "app": 1 }))), ["profiles.app"]);
        let mut broken = profile();
        broken["unknown"] = json!(1);
        broken["projectId"] = json!("Not An ID!");
        broken["selectionScope"] = json!(1);
        broken["requestedLocales"] = json!(["en", "x_y"]);
        broken["defaultSourceLocale"] = json!("x_y");
        assert_eq!(
            fields(&config(&json!({ "app": broken }))),
            [
                "profiles.app.unknown",
                "profiles.app.projectId",
                "profiles.app.selectionScope",
                "profiles.app.requestedLocales",
                "profiles.app.defaultSourceLocale",
            ]
        );
        let mut outside = profile();
        outside["defaultRequestedLocale"] = json!("fr");
        assert_eq!(
            fields(&config(&json!({ "app": outside }))),
            ["profiles.app.defaultRequestedLocale"]
        );
        let mut missing = profile();
        missing.as_object_mut().unwrap().remove("requestedLocales");
        assert_eq!(
            fields(&config(&json!({ "app": missing }))),
            ["profiles.app.requestedLocales"]
        );
    }

    #[test]
    fn a_dev_server_says_fewer_problems_at_once() {
        let problem = |n: usize| Problem {
            field: format!("m{n}"),
            message: format!("the configuration root has an unknown member `m{n}`"),
        };
        let failure = ConfigFailure::Shape((0..100).map(problem).collect());
        let said = |mode| failure.in_a_build(mode, Path::new(""));
        let headline = "the configuration has 100 problems:\n";
        assert_eq!(said(Mode::Production).lines().count(), 101);
        let served = said(Mode::Development);
        assert!(served.starts_with(headline), "{served}");
        assert!(served.ends_with("`m4`\n  and 95 more"), "{served}");
        // Those that fit in what it says at once are all there.
        let few = ConfigFailure::Shape((0..30).map(problem).collect());
        assert_eq!(
            few.in_a_build(Mode::Development, Path::new("")),
            few.to_string()
        );
    }

    #[test]
    fn a_build_says_what_to_give_its_plugin() {
        let path = PathBuf::from("web/intlify.config.json");
        let missing = |from: &str| {
            ConfigFailure::Read(path.clone(), io::ErrorKind::NotFound)
                .in_a_build(Mode::Production, Path::new(from))
        };
        let said = missing("web");
        assert!(
            said.starts_with("cannot find the configuration file ")
                && said.contains(", which belongs beside the `src` directory that holds the sources; create it with `intlify init --target-locale <LOCALE>`, or,")
                && said.ends_with("such as `intlify({ config: '../intlify.config.json' })`"),
            "{said}"
        );
        // The file is created where the build looks for it.
        let elsewhere = "; create it with `intlify init --config web/intlify.config.json --target-locale <LOCALE>`, or,";
        assert!(missing("").contains(elsewhere), "{}", missing(""));
        assert_eq!(
            ConfigFailure::ProfileRequired(vec!["app".to_owned(), "admin".to_owned()])
                .in_a_build(Mode::Production, Path::new("")),
            "the configuration declares several profiles (app, admin); give the plugin one, such as `intlify({ profile: \"app\" })`"
        );
        assert_eq!(
            ConfigFailure::UnknownProfile("web".to_owned(), vec!["app".to_owned(), "admin".to_owned()])
                .in_a_build(Mode::Production, Path::new("")),
            "the configuration declares no profile `web` (declared: app, admin); give the plugin one it declares, such as `intlify({ profile: \"app\" })`, or declare `web` under `profiles`"
        );
        // The example is code, whatever signs the name of the profile has.
        for (name, written) in [("admin's", "\"admin's\""), ("team\\web", "\"team\\\\web\"")] {
            for failure in [
                ConfigFailure::ProfileRequired(vec![name.to_owned()]),
                ConfigFailure::UnknownProfile("web".to_owned(), vec![name.to_owned()]),
            ] {
                let said = failure.in_a_build(Mode::Production, Path::new(""));
                let example = format!("such as `intlify({{ profile: {written} }})`");
                assert!(said.contains(&example), "{said}");
            }
        }
        // Any other failure is said as a command says it.
        for other in [
            ConfigFailure::Read(path.clone(), io::ErrorKind::PermissionDenied),
            ConfigFailure::NotJson(path),
        ] {
            assert_eq!(
                other.in_a_build(Mode::Production, Path::new("")),
                other.to_string()
            );
        }
    }

    #[test]
    fn one_problem_reads_as_itself_and_several_as_a_list() {
        let problem = |message: &str| Problem {
            field: String::new(),
            message: message.to_owned(),
        };
        assert_eq!(ConfigFailure::Shape(vec![problem("a")]).to_string(), "a");
        assert_eq!(
            ConfigFailure::Shape(vec![problem("a"), problem("b")]).to_string(),
            "the configuration has 2 problems:\n  a\n  b"
        );
    }
}
