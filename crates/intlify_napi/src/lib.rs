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
//!
//! The build is prepared for the whole project, so a call about one unit
//! fails for a declaration in another. Such a failure carries the place of
//! the first declaration it names as `place`, for the build tool to show it
//! there.
//!
//! A production build begins with `buildBasis`, which says what the build
//! read, and passes that basis to each later call of the same build: a call
//! that reads another state of the project fails, naming what changed. Its
//! last call, `releaseManifest`, makes the Release manifest of the outputs
//! the build tool wrote.

use std::collections::BTreeMap;
use std::path::Path;

use intlify_workflow::build::{prepare_for, prepare_pinned, Build, BuildFailure, Mode};
use intlify_workflow::config::{read_config, ProjectConfig};
use intlify_workflow::identity::{
    grouped, options_from_anywhere, update_in_development, UpdateReport,
};
use intlify_workflow::release::{self, Basis, Output};
use napi::bindgen_prelude::Uint8Array;
use napi::{Env, Error, JsValue, Result};
use napi_derive::napi;

/// Where the first declaration a failed build names is.
#[napi(object)]
pub struct FailurePlace {
    /// The unit's path below the project root, with `/` separators.
    pub path: String,
    /// The line, from 1.
    pub line: u32,
    /// The column in characters, from 1.
    pub column: u32,
}

/// What a production build read, each part as a `sha256:` digest. Each
/// call of the build after `buildBasis` passes it back unchanged.
#[napi(object)]
pub struct BuildBasis {
    /// The members of the configuration the build read.
    pub configuration: String,
    /// The files of the identity registry.
    pub registry: String,
    /// The Store file of each requested locale.
    pub store: String,
    /// The bytes of each source unit.
    pub sources: String,
}

impl From<BuildBasis> for Basis {
    fn from(basis: BuildBasis) -> Self {
        Self {
            configuration: basis.configuration,
            registry: basis.registry,
            store: basis.store,
            sources: basis.sources,
        }
    }
}

impl From<&Basis> for BuildBasis {
    fn from(basis: &Basis) -> Self {
        Self {
            configuration: basis.configuration.clone(),
            registry: basis.registry.clone(),
            store: basis.store.clone(),
            sources: basis.sources.clone(),
        }
    }
}

/// One file a production build wrote that holds a generated module or a
/// lowered unit.
#[napi(object)]
pub struct ReleaseOutput {
    /// The file's path below the output directory, with `/` separators.
    pub file: String,
    /// What it holds: `catalog`, `locale`, `services`, or `unit`.
    pub roles: Vec<String>,
    /// The locales of the locale modules it holds.
    pub locales: Vec<String>,
    /// Its bytes, as the build wrote them.
    pub code: Uint8Array,
}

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

/// The build of `config` in the mode `development` says; a production build
/// with `basis` has to read that basis.
fn prepared(
    env: &Env,
    config: &str,
    profile: Option<&str>,
    development: Option<bool>,
    basis: Option<BuildBasis>,
) -> Result<Build> {
    let config = config_of(config, profile)?;
    match (mode_of(development), basis) {
        (Mode::Production, Some(basis)) => prepare_pinned(&config, &basis.into()),
        (mode, _) => prepare_for(&config, &BTreeMap::new(), mode),
    }
    .map_err(|failure| failed(env, &failure))
}

fn reason(failure: &impl ToString) -> Error {
    Error::from_reason(failure.to_string())
}

/// The error of a failed build, with the place of the first declaration it
/// names as `place`, when it names one.
fn failed(env: &Env, failure: &BuildFailure) -> Error {
    let Some(place) = failure.place() else {
        return reason(failure);
    };
    let placed = || -> Result<Error> {
        let mut error = env.create_error(reason(failure))?;
        error.set(
            "place",
            FailurePlace {
                path: place.path.clone(),
                line: u32::try_from(place.line).unwrap_or(u32::MAX),
                column: u32::try_from(place.column).unwrap_or(u32::MAX),
            },
        )?;
        Ok(Error::from(error.to_unknown()))
    };
    placed().unwrap_or_else(|_| reason(failure))
}

/// Begin a production build: prepare it from the project's files, and say
/// what it read, for each later call of the build to pass back.
#[napi]
pub fn build_basis(env: Env, config: String, profile: Option<String>) -> Result<BuildBasis> {
    let build = prepared(&env, &config, profile.as_deref(), Some(false), None)?;
    let release = build
        .release()
        .ok_or_else(|| Error::from_reason("a production build has no Release"))?;
    Ok(BuildBasis::from(&release.basis))
}

/// Lower one source unit of the project for the Web target.
///
/// `path` is the unit's path below the project root with `/` separators, and
/// `code` its code, which must be the unit's file as it is. Returns `null`
/// when the unit neither uses nor imports an authoring intrinsic, or `path`
/// is no unit.
#[napi]
pub fn transform_unit(
    env: Env,
    config: String,
    profile: Option<String>,
    path: String,
    code: String,
    development: Option<bool>,
    basis: Option<BuildBasis>,
) -> Result<Option<String>> {
    prepared(&env, &config, profile.as_deref(), development, basis)?
        .transform(&path, &code)
        .map_err(|failure| failed(&env, &failure))
}

/// The generated module that formats the project's messages in `locale`.
/// In development, an untranslated message formats its source text.
#[napi]
pub fn locale_module(
    env: Env,
    config: String,
    profile: Option<String>,
    locale: String,
    development: Option<bool>,
    basis: Option<BuildBasis>,
) -> Result<String> {
    let build = prepared(&env, &config, profile.as_deref(), development, basis)?;
    build
        .locale_module(&locale)
        .map(str::to_owned)
        .ok_or_else(|| Error::from_reason(format!("the locale {locale} is not requested")))
}

/// The module of the locale services the locale modules share. It is the
/// same for every project.
#[napi]
pub fn services_module() -> String {
    intlify_workflow::build::services_module()
}

/// The module that lists each requested locale's module, with what the same
/// build reports and does not stop at.
#[napi(object)]
pub struct CatalogModule {
    /// The module's code.
    pub code: String,
    /// The diagnostics of the build that stop nothing, one entry for each
    /// kind: its code, what it means and how to fix it, each on a line of
    /// its own, then each place it is reported at, with the text there,
    /// indented by two spaces; or a sentence and its places, for a
    /// diagnostic the build reports without a code.
    pub warnings: Vec<String>,
    /// How many diagnostics `warnings` holds.
    pub warned: u32,
    /// What the build shows in another locale than the one requested, as the
    /// configuration allows: one line for each requested locale that shows
    /// any.
    pub fallbacks: Vec<String>,
}

/// The module that lists each requested locale's module, and the warnings
/// and fallbacks of the build that made it, from one preparation of the
/// project.
#[napi]
pub fn catalog_module(
    env: Env,
    config: String,
    profile: Option<String>,
    development: Option<bool>,
    basis: Option<BuildBasis>,
) -> Result<CatalogModule> {
    let build = prepared(&env, &config, profile.as_deref(), development, basis)?;
    Ok(CatalogModule {
        code: build.catalog_module(),
        warnings: grouped(build.warnings()),
        warned: u32::try_from(build.warnings().len()).unwrap_or(u32::MAX),
        fallbacks: build.fallbacks().to_vec(),
    })
}

/// The Release manifest of the production build that began from `basis`
/// and wrote `outputs`, as the text to write beside them.
#[napi]
pub fn release_manifest(
    env: Env,
    config: String,
    profile: Option<String>,
    basis: BuildBasis,
    outputs: Vec<ReleaseOutput>,
) -> Result<String> {
    let project = config_of(&config, profile.as_deref())?;
    let build =
        prepare_pinned(&project, &basis.into()).map_err(|failure| failed(&env, &failure))?;
    let release = build
        .release()
        .ok_or_else(|| Error::from_reason("a production build has no Release"))?;
    let outputs = outputs
        .into_iter()
        .map(|output| Output {
            integrity: release::digest(&output.code),
            file: output.file,
            roles: output.roles,
            locales: output.locales,
        })
        .collect();
    let manifest =
        release::manifest(&project, release, outputs).map_err(|failure| reason(&failure))?;
    Ok(release::manifest_text(&manifest))
}

/// The messages a development build shows as source text, one line each,
/// named by the place and text of their declaration.
#[napi]
pub fn untranslated(env: Env, config: String, profile: Option<String>) -> Result<Vec<String>> {
    let build = prepared(&env, &config, profile.as_deref(), Some(true), None)?;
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
/// `intlify registry confirm` command that settles it, and nothing is
/// written. The command names this configuration file by its absolute path
/// and the profile, so it reads them from any directory.
#[napi]
pub fn dev_update(config: String, profile: Option<String>) -> Result<String> {
    let options = options_from_anywhere(Path::new(&config), profile.as_deref());
    let config = config_of(&config, profile.as_deref())?;
    match update_in_development(&config)
        .map_err(|failure| Error::from_reason(failure.report(&options)))?
        .report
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
