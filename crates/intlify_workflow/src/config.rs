// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The part of a project's `intlify.config.json` these operations read.
//!
//! The file has the project-profile shape: a root with `schemaVersion` and
//! `profiles`, and one declaration per Profile ID. Only the identity and
//! locale members of the selected profile are read, and their values are used
//! as written, after a shape check. Nothing resolves the rest of the profile,
//! and nothing here searches parent directories for the file.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use intlify_authoring::{OwnerIdentity, OwnerKind, Token};
use serde_json::{Map, Value};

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
    /// A member is missing or has the wrong shape.
    Shape(String),
    /// Several profiles are declared and none was selected.
    ProfileRequired(Vec<String>),
    /// The selected profile is not declared.
    UnknownProfile(String, Vec<String>),
}

impl fmt::Display for ConfigFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read(path, kind) => write!(f, "cannot read {}: {kind}", path.display()),
            Self::NotAFile(path) => write!(f, "{} is not a regular file", path.display()),
            Self::TooLarge(path) => write!(f, "{} is larger than 1 MiB", path.display()),
            Self::NotJson(path) => write!(f, "{} is not JSON", path.display()),
            Self::Shape(message) => f.write_str(message),
            Self::ProfileRequired(ids) => write!(
                f,
                "the configuration declares several profiles ({}); select one with --profile",
                ids.join(", ")
            ),
            Self::UnknownProfile(id, ids) => write!(
                f,
                "the configuration declares no profile `{id}` (declared: {})",
                ids.join(", ")
            ),
        }
    }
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
    parse(&value, profile, root)
}

fn read_bounded(path: &Path) -> Result<Vec<u8>, ConfigFailure> {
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

fn parse(
    value: &Value,
    selected: Option<&str>,
    root: PathBuf,
) -> Result<ProjectConfig, ConfigFailure> {
    let object = value
        .as_object()
        .ok_or_else(|| shape("the configuration is not a JSON object"))?;
    if let Some(member) = object
        .keys()
        .find(|key| !matches!(key.as_str(), "$schema" | "schemaVersion" | "profiles"))
    {
        return Err(shape(&format!(
            "the configuration root has an unknown member `{member}`"
        )));
    }
    match object.get("schemaVersion") {
        Some(Value::String(version)) if version == "0" => {}
        Some(_) => return Err(shape("`schemaVersion` is not \"0\"")),
        None => return Err(shape("the configuration has no `schemaVersion`")),
    }
    let profiles = object
        .get("profiles")
        .and_then(Value::as_object)
        .filter(|profiles| !profiles.is_empty())
        .ok_or_else(|| shape("`profiles` is not a non-empty object"))?;
    let mut ids: Vec<String> = profiles.keys().cloned().collect();
    ids.sort_unstable();
    let id = match selected {
        Some(id) if profiles.contains_key(id) => id.to_owned(),
        Some(id) => return Err(ConfigFailure::UnknownProfile(id.to_owned(), ids)),
        None if ids.len() == 1 => ids[0].clone(),
        None => return Err(ConfigFailure::ProfileRequired(ids)),
    };
    let declaration = profiles[&id]
        .as_object()
        .ok_or_else(|| shape(&format!("profile `{id}` is not a JSON object")))?;
    let text = |member: &str| string_member(declaration, &id, member);
    let project_id = text("projectId")?;
    let owner = OwnerIdentity::new(OwnerKind::Application, &project_id)
        .map_err(|_| shape(&format!("profile `{id}`: `projectId` is not an identity")))?;
    let scope = Token::new(&text("selectionScope")?).map_err(|_| {
        shape(&format!(
            "profile `{id}`: `selectionScope` is not an identity"
        ))
    })?;
    let requested_locales = match declaration.get("requestedLocales") {
        Some(Value::Array(items)) if !items.is_empty() => items
            .iter()
            .map(|item| {
                item.as_str()
                    .filter(|locale| is_locale(locale))
                    .map(str::to_owned)
                    .ok_or_else(|| {
                        shape(&format!(
                            "profile `{id}`: `requestedLocales` holds a non-locale"
                        ))
                    })
            })
            .collect::<Result<Vec<_>, _>>()?,
        _ => {
            return Err(shape(&format!(
                "profile `{id}`: `requestedLocales` is not a non-empty array"
            )))
        }
    };
    let default_requested_locale = text("defaultRequestedLocale")?;
    if !requested_locales.contains(&default_requested_locale) {
        return Err(shape(&format!(
            "profile `{id}`: `defaultRequestedLocale` is not one of `requestedLocales`"
        )));
    }
    let default_source_locale = text("defaultSourceLocale")?;
    for (member, locale) in [
        ("defaultRequestedLocale", &default_requested_locale),
        ("defaultSourceLocale", &default_source_locale),
    ] {
        if !is_locale(locale) {
            return Err(shape(&format!(
                "profile `{id}`: `{member}` is not a locale"
            )));
        }
    }
    Ok(ProjectConfig {
        root,
        profile: id,
        owner,
        scope,
        requested_locales,
        default_requested_locale,
        default_source_locale,
    })
}

fn string_member(
    object: &Map<String, Value>,
    id: &str,
    member: &str,
) -> Result<String, ConfigFailure> {
    match object.get(member) {
        Some(Value::String(text)) => Ok(text.clone()),
        Some(_) => Err(shape(&format!(
            "profile `{id}`: `{member}` is not a string"
        ))),
        None => Err(shape(&format!("profile `{id}` has no `{member}`"))),
    }
}

/// Whether `text` has the shape of a locale identifier: subtags of ASCII
/// letters and digits joined by hyphens. It is not canonicalized.
fn is_locale(text: &str) -> bool {
    !text.is_empty()
        && text
            .split('-')
            .all(|subtag| !subtag.is_empty() && subtag.bytes().all(|b| b.is_ascii_alphanumeric()))
}

fn shape(message: &str) -> ConfigFailure {
    ConfigFailure::Shape(message.to_owned())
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
        parse(value, selected, PathBuf::from("project"))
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
}
