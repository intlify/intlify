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
//! there. On a dev server it says only what stopped the build: the project's
//! warnings, which stop nothing there, are what `projectWarnings` gives.
//!
//! A production build begins with `buildStart`, which says what the build
//! read and what it warns of, and passes that basis to each later call of
//! the same build: a call that reads another state of the project fails,
//! naming what changed. Its last call, `releaseManifest`, makes the Release
//! manifest of the outputs the build tool wrote. What only the build tool
//! finds, another page it serves and a module it bundles that no analysis
//! reads, `outsideWarnings` words as the project's own warnings are.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use intlify_workflow::build::{
    self, prepare_for, prepare_pinned, Build, BuildFailure, Mode, Unbegun,
};
use intlify_workflow::config::{read_config, ProjectConfig};
use intlify_workflow::html::warnings_in_page;
use intlify_workflow::identity::{
    intlify_line, kinds, options_from, options_from_anywhere, update_in_development, UpdateReport,
    Warning,
};
use intlify_workflow::imports::named_files;
use intlify_workflow::place::Place;
use intlify_workflow::release::{self, Basis, Output};
use intlify_workflow::sources::module_unread;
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
    read_config(Path::new(config), profile)
        .map_err(|failure| Error::from_reason(failure.in_a_build(&here())))
}

/// The directory the build tool runs in, where the reader of what it prints
/// runs a command it names.
fn here() -> PathBuf {
    std::env::current_dir().unwrap_or_default()
}

/// The options that make a command run [`here`] read the configuration file
/// at `config` and the profile.
fn options_here(config: &str, profile: Option<&str>) -> Vec<String> {
    options_from(&here(), Path::new(config), profile)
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
    let options = options_here(config, profile);
    let config = config_of(config, profile)?;
    match (mode_of(development), basis) {
        (Mode::Production, Some(basis)) => prepare_pinned(&config, &basis.into()),
        (Mode::Production, None) => prepare_for(&config, &BTreeMap::new(), Mode::Production),
        // The dev server logs the warnings, and each module it serves would
        // give them all again.
        (Mode::Development, _) => prepare_for(&config, &BTreeMap::new(), Mode::Development)
            .map_err(BuildFailure::without_warnings),
    }
    .map_err(|failure| failed(env, &failure, &options))
}

/// The error of a failed build, with the place of the first declaration it
/// names as `place`, when it names one. Each command it names is given
/// `options`.
fn failed(env: &Env, failure: &BuildFailure, options: &[String]) -> Error {
    placed_at(env, &failure.report(options), failure.place())
}

/// The error that says `said`, with `place`, when there is one.
fn placed_at(env: &Env, said: &str, place: Option<&Place>) -> Error {
    let Some(place) = place else {
        return Error::from_reason(said);
    };
    let placed = || -> Result<Error> {
        let mut error = env.create_error(Error::from_reason(said))?;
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
    placed().unwrap_or_else(|_| Error::from_reason(said))
}

/// One kind of warning.
#[napi(object)]
pub struct WarningKind {
    /// Its code, what it means and how to fix it, each on a line of its own;
    /// or a sentence, for one the build reports without a code.
    pub said: String,
    /// Each place it is reported at.
    pub places: Vec<WarnedPlace>,
}

/// One place a warning is reported at.
#[napi(object)]
pub struct WarnedPlace {
    /// The place, with the text there.
    pub shown: String,
    /// The same without the line and the column, which an edit elsewhere in
    /// the file moves.
    pub subject: String,
}

/// Each kind of `warnings`, with its places.
fn warning_kinds<'a>(warnings: impl IntoIterator<Item = &'a Warning>) -> Vec<WarningKind> {
    kinds(warnings)
        .into_iter()
        .map(|kind| WarningKind {
            said: kind.said,
            places: kind
                .places
                .into_iter()
                .map(|place| WarnedPlace {
                    shown: place.shown,
                    subject: place.subject,
                })
                .collect(),
        })
        .collect()
}

/// How a production build begins: what it read, and what it warns of.
#[napi(object)]
pub struct BuildStart {
    /// What the build read, for each later call of the build to pass back.
    pub basis: BuildBasis,
    /// The warnings a production build stops at: those that fail
    /// `intlify status --check`.
    pub stopping: Vec<WarningKind>,
    /// The warnings it goes on with.
    pub passing: Vec<WarningKind>,
}

/// Begin a production build: prepare it from the project's files, and say
/// what it read, for each later call of the build to pass back, and what it
/// warns of. A build that cannot begin says the project's warnings too.
#[napi]
pub fn build_start(env: Env, config: String, profile: Option<String>) -> Result<BuildStart> {
    let project = config_of(&config, profile.as_deref())?;
    let build = build::begin(&project).map_err(|unbegun: Box<Unbegun>| {
        let options = options_here(&config, profile.as_deref());
        placed_at(&env, &unbegun.report(&options), unbegun.failure.place())
    })?;
    let release = build
        .release()
        .ok_or_else(|| Error::from_reason("a production build has no Release"))?;
    Ok(BuildStart {
        basis: BuildBasis::from(&release.basis),
        stopping: warning_kinds(build.stopping()),
        passing: warning_kinds(build.passing()),
    })
}

/// What a dev server warns of.
#[napi(object)]
pub struct ProjectWarnings {
    /// The warnings.
    pub kinds: Vec<WarningKind>,
    /// Whether they are all of a development build. While something keeps
    /// one from being made, only those of the project are known, and none of
    /// how a translation formats a parameter.
    pub whole: bool,
}

/// What a dev server warns of, which stops at none of it: the warnings of a
/// development build, and of the project alone while something keeps one
/// from being made.
#[napi]
pub fn project_warnings(
    env: Env,
    config: String,
    profile: Option<String>,
) -> Result<ProjectWarnings> {
    let project = config_of(&config, profile.as_deref())?;
    if let Ok(build) = prepare_for(&project, &BTreeMap::new(), Mode::Development) {
        return Ok(ProjectWarnings {
            kinds: warning_kinds(build.warnings()),
            whole: true,
        });
    }
    build::project_warnings(&project)
        .map(|warnings| ProjectWarnings {
            kinds: warning_kinds(&warnings),
            whole: false,
        })
        .map_err(|failure| failed(&env, &failure, &options_here(&config, profile.as_deref())))
}

/// A page the build tool serves besides the project's `index.html`.
#[napi(object)]
pub struct ServedPage {
    /// Its path below the project root, with `/` separators.
    pub path: String,
    /// Its HTML, as the build tool read it.
    pub html: String,
}

/// A module the build bundles that no analysis reads.
#[napi(object)]
pub struct UnreadModule {
    /// Its path below the project root, with `/` separators, as it is
    /// imported.
    pub path: String,
    /// The path of its file, when that is another, such as one in other
    /// letters' case.
    pub file: Option<String>,
    /// The pattern of the configuration that excludes it from the source
    /// units, when one does.
    pub pattern: Option<String>,
}

/// The warnings of each of `pages`, and of each of `modules`. A production
/// build stops at each of them.
#[napi]
pub fn outside_warnings(pages: Vec<ServedPage>, modules: Vec<UnreadModule>) -> Vec<WarningKind> {
    let mut warnings = Vec::new();
    for page in &pages {
        warnings.extend(warnings_in_page(&page.path, &page.html));
    }
    warnings.extend(modules.iter().map(|module| {
        module_unread(
            &module.path,
            module.file.as_deref(),
            module.pattern.as_deref(),
        )
    }));
    warning_kinds(&warnings)
}

/// What the build makes of one module.
#[napi(object)]
pub struct TransformedUnit {
    /// Whether the module is a source unit of the project, which the
    /// analysis read.
    pub unit: bool,
    /// Its lowered code; none for a unit that neither uses nor imports an
    /// authoring intrinsic, and for a module that is no unit.
    pub code: Option<String>,
}

/// Lower one source unit of the project for the Web target.
///
/// `path` is the unit's path below the project root with `/` separators, and
/// `code` its code, which must be the unit's file as it is.
#[napi]
pub fn transform_unit(
    env: Env,
    config: String,
    profile: Option<String>,
    path: String,
    code: String,
    development: Option<bool>,
    basis: Option<BuildBasis>,
) -> Result<TransformedUnit> {
    let build = prepared(&env, &config, profile.as_deref(), development, basis)?;
    transformed(&env, &build, &path, build.transform(&path, &code))
}

/// Lower one source unit as `transformUnit` does in development, for a
/// script that is no module, such as the worker a page starts without
/// `type: 'module'`: it records nothing, since it can import nothing.
#[napi]
pub fn transform_script(
    env: Env,
    config: String,
    profile: Option<String>,
    path: String,
    code: String,
) -> Result<TransformedUnit> {
    let build = prepared(&env, &config, profile.as_deref(), Some(true), None)?;
    transformed(&env, &build, &path, build.transform_script(&path, &code))
}

/// What `build` made of the module at `path`, which it lowered to `lowered`.
fn transformed(
    env: &Env,
    build: &Build,
    path: &str,
    lowered: std::result::Result<Option<String>, BuildFailure>,
) -> Result<TransformedUnit> {
    Ok(TransformedUnit {
        unit: build.read(path),
        // What stops a lowering is in the module, and no command settles it.
        code: lowered.map_err(|failure| failed(env, &failure, &[]))?,
    })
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
    /// The build's warnings.
    pub warnings: Vec<WarningKind>,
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
        warnings: warning_kinds(build.warnings()),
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
    let build = prepare_pinned(&project, &basis.into())
        .map_err(|failure| failed(&env, &failure, &options_here(&config, profile.as_deref())))?;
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
    let manifest = release::manifest(&project, release, outputs)
        .map_err(|failure| Error::from_reason(failure.to_string()))?;
    Ok(release::manifest_text(&manifest))
}

/// The first pattern of the configuration that excludes `path`, a path below
/// the project root, from the source units, as a test is.
#[napi]
pub fn excluded_by(
    config: String,
    profile: Option<String>,
    path: String,
) -> Result<Option<String>> {
    Ok(config_of(&config, profile.as_deref())?
        .exclude
        .excluded_by(&path)
        .map(|pattern| pattern.as_str().to_owned()))
}

/// The files a source unit names, each as it is written.
#[napi(object)]
pub struct FilesNamed {
    /// The specifiers of its imports and of its exports from other modules,
    /// but where only types are taken.
    pub imports: Vec<String>,
    /// The URLs it resolves against its own.
    pub urls: Vec<String>,
}

/// The files the module at `path`, below the project root, names, `code`
/// being what its file holds. One that is no source unit, or does not parse,
/// is said to name none.
#[napi]
pub fn files_named(path: String, code: String) -> FilesNamed {
    let named = named_files(&path, &code);
    FilesNamed {
        imports: named.imports.into_iter().collect(),
        urls: named.urls.into_iter().collect(),
    }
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

/// The command `words` of `intlify` as a line for a shell, with the options
/// that make it read the configuration file at `config` and the profile when
/// it is run where the build tool runs.
#[napi]
pub fn command_here(words: String, config: String, profile: Option<String>) -> String {
    intlify_line(&words, &options_here(&config, profile.as_deref()))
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
