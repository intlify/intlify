// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The N-API binding of the experimental Web build, for the `intlify/vite`
//! integration.
//!
//! Each call reads the project's configuration, kept registry and sources
//! again and prepares the build from the files, so a lowered unit and the
//! generated modules always come from the same sources: code the build tool
//! supplies that differs from the unit's file is refused as stale. Nothing
//! is cached between calls. Only `devUpdate` writes, and only the registry,
//! as an update in an explicitly enabled development session.

use std::collections::BTreeMap;
use std::path::Path;

use intlify_workflow::build::{prepare_for, transform_unit as transform, Build, Mode};
use intlify_workflow::config::{read_config, ProjectConfig};
use intlify_workflow::identity::{options_from_anywhere, update_in_development, UpdateReport};
use napi::{Error, Result};
use napi_derive::napi;

fn config_of(config: &str, profile: Option<&str>) -> Result<ProjectConfig> {
    read_config(Path::new(config), profile).map_err(|failure| reason(&failure))
}

fn mode_of(development: Option<bool>) -> Mode {
    if development.unwrap_or(false) {
        Mode::Development
    } else {
        Mode::Production
    }
}

fn prepared(config: &str, profile: Option<&str>, development: Option<bool>) -> Result<Build> {
    prepare_for(
        &config_of(config, profile)?,
        &BTreeMap::new(),
        mode_of(development),
    )
    .map_err(|failure| reason(&failure))
}

fn reason(failure: &impl ToString) -> Error {
    Error::from_reason(failure.to_string())
}

/// Lower one source unit of the project for the Web target.
///
/// `path` is the unit's path below the project root with `/` separators, and
/// `code` its code, which must be the unit's file as it is. Returns `null`
/// when the unit neither uses nor imports an authoring intrinsic, or `path`
/// is no unit.
#[napi]
pub fn transform_unit(
    config: String,
    profile: Option<String>,
    path: String,
    code: String,
    development: Option<bool>,
) -> Result<Option<String>> {
    transform(
        &config_of(&config, profile.as_deref())?,
        &path,
        &code,
        mode_of(development),
    )
    .map_err(|failure| reason(&failure))
}

/// The generated module that formats the project's messages in `locale`.
/// In development, an untranslated message formats its source text.
#[napi]
pub fn locale_module(
    config: String,
    profile: Option<String>,
    locale: String,
    development: Option<bool>,
) -> Result<String> {
    let build = prepared(&config, profile.as_deref(), development)?;
    build
        .locale_module(&locale)
        .map(str::to_owned)
        .ok_or_else(|| Error::from_reason(format!("the locale {locale} is not requested")))
}

/// The module that lists each requested locale's module.
#[napi]
pub fn catalog_module(
    config: String,
    profile: Option<String>,
    development: Option<bool>,
) -> Result<String> {
    Ok(prepared(&config, profile.as_deref(), development)?.catalog_module())
}

/// The messages a development build shows as source text, one line each,
/// named by the place and text of their declaration.
#[napi]
pub fn untranslated(config: String, profile: Option<String>) -> Result<Vec<String>> {
    let build = prepared(&config, profile.as_deref(), Some(true))?;
    Ok(build
        .untranslated()
        .iter()
        .map(|requirement| match build.place_of(&requirement.intent_id) {
            Some(place) => format!("{place}  in {}", requirement.locale),
            None => format!("{} in {}", requirement.intent_id, requirement.locale),
        })
        .collect())
}

/// Update the registry in a development session, and describe what changed.
/// An edit that needs an explicit decision fails with the reason and the
/// `intlify identity confirm` command that settles it, and nothing is
/// written. The command names this configuration file by its absolute path
/// and the profile, so it reads them from any directory.
#[napi]
pub fn dev_update(config: String, profile: Option<String>) -> Result<String> {
    let options = options_from_anywhere(Path::new(&config), profile.as_deref());
    let config = config_of(&config, profile.as_deref())?;
    match update_in_development(&config)
        .map_err(|failure| Error::from_reason(failure.report(&options)))?
    {
        UpdateReport::Unchanged => Ok(String::new()),
        UpdateReport::Updated(changes) => Ok(format!(
            "{} continued, {} allocated, {} retired",
            changes.continued.len(),
            changes.allocated.len(),
            changes.retired.len()
        )),
    }
}
