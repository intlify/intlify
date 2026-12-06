// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The N-API binding of the experimental Web build, for the `intlify/vite`
//! integration.
//!
//! Each call reads the project's configuration and kept registry again and
//! prepares the build from the files, with the code the build tool supplies
//! standing in for that one unit. Nothing is cached between calls, and
//! nothing is written.

use std::collections::BTreeMap;
use std::path::Path;

use intlify_workflow::build::{prepare, Build};
use intlify_workflow::config::read_config;
use napi::{Error, Result};
use napi_derive::napi;

fn prepared(
    config: &str,
    profile: Option<&str>,
    overrides: &BTreeMap<String, Vec<u8>>,
) -> Result<Build> {
    let config = read_config(Path::new(config), profile).map_err(|failure| reason(&failure))?;
    prepare(&config, overrides).map_err(|failure| reason(&failure))
}

fn reason(failure: &impl ToString) -> Error {
    Error::from_reason(failure.to_string())
}

/// Lower one source unit of the project for the Web target.
///
/// `path` is the unit's path below the project root with `/` separators, and
/// `code` its current code. Returns `null` when the unit uses no authoring
/// intrinsic or `path` is no unit.
#[napi]
pub fn transform_unit(
    config: String,
    profile: Option<String>,
    path: String,
    code: String,
) -> Result<Option<String>> {
    let overrides = BTreeMap::from([(path.clone(), code.clone().into_bytes())]);
    let build = prepared(&config, profile.as_deref(), &overrides)?;
    build
        .transform(&path, &code)
        .map_err(|failure| reason(&failure))
}

/// The generated module that formats the project's messages in `locale`.
#[napi]
pub fn locale_module(config: String, profile: Option<String>, locale: String) -> Result<String> {
    let build = prepared(&config, profile.as_deref(), &BTreeMap::new())?;
    build
        .locale_module(&locale)
        .map(str::to_owned)
        .ok_or_else(|| Error::from_reason(format!("the locale {locale} is not requested")))
}

/// The module that lists each requested locale's module.
#[napi]
pub fn catalog_module(config: String, profile: Option<String>) -> Result<String> {
    Ok(prepared(&config, profile.as_deref(), &BTreeMap::new())?.catalog_module())
}
