// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The N-API binding of the experimental Web build, for the `intlify/vite`
//! integration.
//!
//! Each call reads the project's configuration, kept registry and sources
//! again and prepares the build from the files, so a lowered unit and the
//! generated modules always come from the same sources: code the build tool
//! supplies that differs from the unit's file is refused as stale. Nothing
//! is cached between calls, and nothing is written.

use std::collections::BTreeMap;
use std::path::Path;

use intlify_workflow::build::{prepare, transform_unit as transform, Build};
use intlify_workflow::config::{read_config, ProjectConfig};
use napi::{Error, Result};
use napi_derive::napi;

fn config_of(config: &str, profile: Option<&str>) -> Result<ProjectConfig> {
    read_config(Path::new(config), profile).map_err(|failure| reason(&failure))
}

fn prepared(config: &str, profile: Option<&str>) -> Result<Build> {
    prepare(&config_of(config, profile)?, &BTreeMap::new()).map_err(|failure| reason(&failure))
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
) -> Result<Option<String>> {
    transform(&config_of(&config, profile.as_deref())?, &path, &code)
        .map_err(|failure| reason(&failure))
}

/// The generated module that formats the project's messages in `locale`.
#[napi]
pub fn locale_module(config: String, profile: Option<String>, locale: String) -> Result<String> {
    let build = prepared(&config, profile.as_deref())?;
    build
        .locale_module(&locale)
        .map(str::to_owned)
        .ok_or_else(|| Error::from_reason(format!("the locale {locale} is not requested")))
}

/// The module that lists each requested locale's module.
#[napi]
pub fn catalog_module(config: String, profile: Option<String>) -> Result<String> {
    Ok(prepared(&config, profile.as_deref())?.catalog_module())
}
