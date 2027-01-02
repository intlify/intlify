// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! The N-API binding of the experimental Web build, for the `intlify/vite`
//! integration.
//!
//! Preparing a build reads and analyzes the whole project, so it is done once
//! for all the modules of a build, however many there are. `buildStart`
//! prepares a production build and says what it warns of, and each module is
//! made from it without reading a file: code the build tool supplies that
//! differs from the unit's file is refused as stale. The files are read again
//! where the build has made its modules, by `check`, and where it has written
//! its outputs, by `releaseManifest`, which makes the Release manifest of
//! them: a project that is no longer as the build read it fails there, naming
//! what changed.
//!
//! `serverStart` gives what a dev server serves from while it runs, which is
//! one build too. It is prepared for the first module, and again for the next
//! one once the project changed, as the server tells it by `changed`, or as
//! `lookAgain` finds.
//!
//! The build is prepared for the whole project, so a call about one unit
//! fails for a declaration in another. Such a failure carries the place of
//! the first declaration it names as `place`, for the build tool to show it
//! there. On a dev server it says only what stopped the build: the project's
//! warnings, which stop nothing there, are what `warnings` gives.
//!
//! What only the build tool finds, another page it serves and a module it
//! bundles that no analysis reads, `outsideWarnings` gives as the project's
//! own warnings are given. `warningsText` words the ones a reader is told of,
//! as what else stops a build is worded: at a length that a reader takes in,
//! with the command that lists the rest. Only `devUpdate` writes, and only the
//! registry, as an update in an explicitly enabled development session.

use std::path::{Path, PathBuf};

use intlify_workflow::build::{self, Build, BuildFailure, Mode, Unbegun};
use intlify_workflow::config::{read_config, ProjectConfig};
use intlify_workflow::deferred::Record;
use intlify_workflow::html::told_of;
use intlify_workflow::identity::{
    options_from, options_from_anywhere, update_in_development, About, UpdateReport, Warning,
};
use intlify_workflow::imports::named_files;
use intlify_workflow::kinds::{kinds, Kind, Means, Told};
use intlify_workflow::log;
use intlify_workflow::place::Place;
use intlify_workflow::release::{self, Output};
use intlify_workflow::serving::{Serving, Unserved};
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

/// The configuration file at `config` with `profile`, for a build of `mode`,
/// whose reader is told why when it cannot be read.
fn config_of(config: &str, profile: Option<&str>, mode: Mode) -> Result<ProjectConfig> {
    read_config(Path::new(config), profile)
        .map_err(|failure| Error::from_reason(failure.in_a_build(mode, &here())))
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

/// The error of a dev server that has nothing to serve a module from, with
/// the options that make a command read the same configuration file and
/// profile.
fn unserved(env: &Env, failure: &Unserved, config: &str, profile: Option<&str>) -> Error {
    match failure {
        Unserved::Configuration(failure) => {
            Error::from_reason(failure.in_a_build(Mode::Development, &here()))
        }
        Unserved::Build(failure) => {
            let options = options_here(config, profile);
            failed(env, failure, Mode::Development, &options)
        }
    }
}

/// The error of a failed build of `mode`, with the place of the first
/// declaration it names as `place`, when it names one. Each command it names
/// is given `options`.
fn failed(env: &Env, failure: &BuildFailure, mode: Mode, options: &[String]) -> Error {
    placed_at(env, &failure.report(mode, options), failure.place())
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
                line: number(place.line),
                column: number(place.column),
            },
        )?;
        Ok(Error::from(error.to_unknown()))
    };
    placed().unwrap_or_else(|_| Error::from_reason(said))
}

/// One kind of warning.
#[napi(object)]
pub struct WarningKind {
    /// Its code; or a sentence, for one that only the build reports.
    pub reason: String,
    /// What the code means; none for a sentence.
    pub meaning: Option<String>,
    /// How to fix it; none for a sentence.
    pub fix: Option<String>,
    /// Each place it is reported at.
    pub places: Vec<WarnedPlace>,
}

/// One place a warning is reported at.
#[napi(object)]
pub struct WarnedPlace {
    /// The path of its file below the project root, with `/` separators.
    pub path: String,
    /// The line, from 1, or 0 for the whole file.
    pub line: u32,
    /// The column in characters, from 1, or 0 for the whole file.
    pub column: u32,
    /// The text there; none for the whole file.
    pub text: String,
    /// What the warning is about besides its place, if anything.
    pub about: Option<String>,
    /// The place and all that is said of it without the line and the column,
    /// which an edit elsewhere in the file moves.
    pub subject: String,
}

/// Each kind of `warnings`, with its places.
fn warning_kinds<'a>(warnings: impl IntoIterator<Item = &'a Warning>) -> Vec<WarningKind> {
    kinds(warnings).into_iter().map(given).collect()
}

/// `kind` as the build tool is given it.
fn given(kind: Kind) -> WarningKind {
    let (meaning, fix) = kind.means.map(|means| (means.meaning, means.fix)).unzip();
    let places = kind.places.into_iter().map(|told| WarnedPlace {
        subject: told.subject(),
        about: told.about.as_ref().map(About::to_string),
        line: number(told.place.line),
        column: number(told.place.column),
        path: told.place.path,
        text: told.place.text,
    });
    WarningKind {
        reason: kind.reason,
        meaning,
        fix,
        places: places.collect(),
    }
}

/// The kind the build tool was [`given`], as it gives it back.
fn taken(kind: WarningKind) -> Kind {
    let means = kind.meaning.zip(kind.fix);
    let places = kind.places.into_iter().map(|told| Told {
        place: Place {
            path: told.path,
            line: told.line as usize,
            column: told.column as usize,
            text: told.text,
        },
        about: told.about.map(About::Name),
    });
    Kind {
        reason: kind.reason,
        means: means.map(|(meaning, fix)| Means { meaning, fix }),
        places: places.collect(),
    }
}

/// A line, or a column, as the build tool is given it.
fn number(from: usize) -> u32 {
    u32::try_from(from).unwrap_or(u32::MAX)
}

/// Some warnings of a project, to tell a reader of.
#[napi(object)]
pub struct Telling {
    /// Those of the project, of which `intlify status` lists each that has a
    /// code.
    pub listed: Vec<WarningKind>,
    /// Those of `outsideWarnings`, which no command lists.
    pub outside: Vec<WarningKind>,
    /// All the project has in the files of those `listed`, or none where they
    /// are all.
    pub beside: Vec<WarningKind>,
    /// Whether they stop a production build.
    pub stops: bool,
    /// How many of their places the reader was not told of before; none where
    /// they were told of no warning.
    pub news: Option<u32>,
    /// Whether a command stops too at what keeps the project from being built.
    pub stops_commands: bool,
}

/// What is said of some warnings.
#[napi(object)]
pub struct WordedWarnings {
    /// It, for one log entry, or for the error of a production build.
    pub text: String,
    /// Those it leaves out that no command lists: each kind with those of its
    /// places. The next text is to say them.
    pub unsaid: Vec<WarningKind>,
}

/// Word warnings for one log entry, or for the error of a production build
/// that stops at them: how many there are, then each kind, with what it
/// means, how to fix it, and its places. Where that is more than a reader
/// takes in, the first of its places, and how many there are. The command that
/// lists the rest of the project's own is run where the build tool runs, and
/// reads the configuration file at `config` and the profile.
#[napi]
pub fn warnings_text(telling: Telling, config: String, profile: Option<String>) -> WordedWarnings {
    let kinds = |given: Vec<WarningKind>| given.into_iter().map(taken).collect();
    let telling = log::Telling {
        listed: kinds(telling.listed),
        outside: kinds(telling.outside),
        beside: kinds(telling.beside),
        stops: telling.stops,
        news: telling.news.map(|news| news as usize),
        stops_commands: telling.stops_commands,
    };
    let options = options_here(&config, profile.as_deref());
    let worded = log::warnings(telling, &options);
    WordedWarnings {
        text: worded.text,
        unsaid: worded.unsaid.into_iter().map(given).collect(),
    }
}

/// Begin a production build: prepare it from the project's files. One that
/// cannot begin says the project's warnings too.
#[napi]
pub fn build_start(env: Env, config: String, profile: Option<String>) -> Result<ProductionBuild> {
    let project = config_of(&config, profile.as_deref(), Mode::Production)?;
    let build = build::begin(&project).map_err(|unbegun: Box<Unbegun>| {
        let options = options_here(&config, profile.as_deref());
        placed_at(&env, &unbegun.report(&options), unbegun.failure.place())
    })?;
    Ok(ProductionBuild {
        config,
        profile,
        build,
    })
}

/// A production build, from the project as it was where the build began.
#[napi]
pub struct ProductionBuild {
    config: String,
    profile: Option<String>,
    build: Build,
}

#[napi]
impl ProductionBuild {
    /// The warnings the build stops at: those that fail
    /// `intlify status --check`.
    #[napi]
    pub fn stopping(&self) -> Vec<WarningKind> {
        warning_kinds(self.build.stopping())
    }

    /// The warnings it goes on with.
    #[napi]
    pub fn passing(&self) -> Vec<WarningKind> {
        warning_kinds(self.build.passing())
    }

    /// What to say of what the author of the project put off, for one log
    /// entry: how much there is, which the build ships as it is written, and
    /// how much is gone from the sources. Empty where there is neither.
    #[napi]
    pub fn deferred(&self) -> String {
        let options = options_here(&self.config, self.profile.as_deref());
        log::deferred(self.build.deferral(), Mode::Production, &options)
    }

    /// The warnings of each of `pages`, and of each of `modules`. The build
    /// stops at each of them.
    #[napi]
    pub fn outside_warnings(
        &self,
        pages: Vec<ServedPage>,
        modules: Vec<UnreadModule>,
    ) -> Vec<WarningKind> {
        outside(&pages, modules, self.build.deferral().record())
    }

    /// The first pattern of the configuration that excludes `path`, a path
    /// below the project root, from the source units, as the build read it.
    #[napi]
    pub fn excluded_by(&self, path: String) -> Option<String> {
        let pattern = self.build.excluded_by(&path)?;
        Some(pattern.as_str().to_owned())
    }

    /// Lower one source unit of the project for the Web target.
    ///
    /// `path` is the unit's path below the project root with `/` separators,
    /// and `code` its code, which must be the unit's file as it was where the
    /// build began.
    #[napi]
    pub fn transform_unit(&self, env: Env, path: String, code: String) -> Result<TransformedUnit> {
        let lowered = self.build.transform(&path, &code);
        if matches!(lowered, Err(BuildFailure::Stale(_))) {
            // What changed is said as it is where the build ends.
            self.check(env)?;
        }
        let options = || options_here(&self.config, self.profile.as_deref());
        let unit = self.build.read(&path);
        transformed(&env, unit, lowered, Mode::Production, options)
    }

    /// The generated module that formats the project's messages in `locale`.
    #[napi]
    pub fn locale_module(&self, locale: String) -> Result<String> {
        module_of(&self.build, &locale)
    }

    /// The module that lists each requested locale's module, with what the
    /// build reports and does not stop at.
    #[napi]
    pub fn catalog_module(&self) -> CatalogModule {
        let options = options_here(&self.config, self.profile.as_deref());
        catalog_of(&self.build, &options)
    }

    /// Read the project's files again, and fail, naming what changed, when
    /// they are not as they were where the build began.
    #[napi]
    pub fn check(&self, env: Env) -> Result<()> {
        self.checked(&env).map(drop)
    }

    /// The Release manifest of the build, which wrote `outputs`, as the text
    /// to write beside them. It fails as `check` does.
    #[napi]
    pub fn release_manifest(&self, env: Env, outputs: Vec<ReleaseOutput>) -> Result<String> {
        let project = self.checked(&env)?;
        let release = self
            .build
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
}

impl ProductionBuild {
    /// The project's configuration, as its file is now, once the project is
    /// found to be as it was where the build began.
    fn checked(&self, env: &Env) -> Result<ProjectConfig> {
        let project = config_of(&self.config, self.profile.as_deref(), Mode::Production)?;
        self.build.unchanged(&project).map_err(|failure| {
            failed(
                env,
                &failure,
                Mode::Production,
                &options_here(&self.config, self.profile.as_deref()),
            )
        })?;
        Ok(project)
    }
}

/// What a dev server serves the modules of the project of the configuration
/// file at `config` from. Nothing is read before a module is asked for.
#[napi]
pub fn server_start(config: String, profile: Option<String>) -> DevelopmentBuild {
    DevelopmentBuild {
        serving: Serving::new(PathBuf::from(&config), profile.clone()),
        config,
        profile,
    }
}

/// What a dev server serves the modules of the project from: one build,
/// prepared again for the next module once the project changed.
#[napi]
pub struct DevelopmentBuild {
    serving: Serving,
    config: String,
    profile: Option<String>,
}

#[napi]
impl DevelopmentBuild {
    /// Have the next module made from a build prepared again, since a file of
    /// the project changed.
    #[napi]
    pub fn changed(&mut self) {
        self.serving.changed();
    }

    /// Look whether a file of the project changed, as a watcher may tell of
    /// it late or not at all, and do as `changed` does when one did. Returns
    /// whether one did: each module made before is out of date then.
    #[napi]
    pub fn look_again(&mut self) -> bool {
        self.serving.look_again()
    }

    /// Whether the build that serves the modules read the unit at `path` as
    /// `code`, or none serves them yet. Where it did not, `lookAgain` finds
    /// what changed.
    #[napi]
    pub fn holds(&self, path: String, code: String) -> bool {
        self.serving.holds(&path, &code)
    }

    /// Lower one source unit of the project for the Web target.
    ///
    /// `path` is the unit's path below the project root with `/` separators,
    /// and `code` its code, which must be the unit's file as it is.
    #[napi]
    pub fn transform_unit(
        &mut self,
        env: Env,
        path: String,
        code: String,
    ) -> Result<TransformedUnit> {
        let build = self.served(&env)?;
        let (unit, lowered) = (build.read(&path), build.transform(&path, &code));
        transformed(&env, unit, lowered, Mode::Development, || self.options())
    }

    /// Lower one source unit as `transformUnit` does, for a script that is no
    /// module, such as the worker a page starts without `type: 'module'`: it
    /// records nothing, since it can import nothing.
    #[napi]
    pub fn transform_script(
        &mut self,
        env: Env,
        path: String,
        code: String,
    ) -> Result<TransformedUnit> {
        let build = self.served(&env)?;
        let (unit, lowered) = (build.read(&path), build.transform_script(&path, &code));
        transformed(&env, unit, lowered, Mode::Development, || self.options())
    }

    /// The generated module that formats the project's messages in `locale`.
    /// An untranslated message formats its source text.
    #[napi]
    pub fn locale_module(&mut self, env: Env, locale: String) -> Result<String> {
        module_of(self.served(&env)?, &locale)
    }

    /// The module that lists each requested locale's module, with what the
    /// build reports and does not stop at.
    #[napi]
    pub fn catalog_module(&mut self, env: Env) -> Result<CatalogModule> {
        let options = self.options();
        self.served(&env).map(|build| catalog_of(build, &options))
    }

    /// The messages shown as source text, named by the place and the text of
    /// their declarations, worded for one log entry as `warningsText` words the
    /// warnings; empty when there is none.
    #[napi]
    pub fn untranslated(&mut self, env: Env) -> Result<String> {
        let options = self.options();
        Ok(log::untranslated(self.served(&env)?, &options))
    }

    /// What the server warns of, which stops at none of it: the warnings of
    /// the build, and of the project alone while something keeps one from
    /// being made.
    #[napi]
    pub fn warnings(&mut self, env: Env) -> Result<ProjectWarnings> {
        let warned = self
            .serving
            .warnings()
            .map_err(|failure| unserved(&env, &failure, &self.config, self.profile.as_deref()))?;
        Ok(ProjectWarnings {
            kinds: warning_kinds(&warned.warnings),
            whole: warned.whole,
            stops_commands: warned.stops_commands,
            deferred: log::deferred(&warned.deferral, Mode::Development, &self.options()),
        })
    }

    /// The texts of what the project's author put off, as far as its files
    /// spell them, each with a U+0000 for what they do not, such as a value, for
    /// the check of a page not to tell of them again. While no build can be
    /// prepared, those of the source units are of the last one.
    #[napi]
    pub fn deferred_texts(&mut self) -> Vec<String> {
        self.serving.deferred_texts()
    }

    /// The warnings of each of `pages`, and of each of `modules`. A production
    /// build stops at each of them.
    #[napi]
    pub fn outside_warnings(
        &self,
        pages: Vec<ServedPage>,
        modules: Vec<UnreadModule>,
    ) -> Vec<WarningKind> {
        outside(&pages, modules, &self.serving.record())
    }
}

impl DevelopmentBuild {
    /// The options that make a command a reader runs where the server runs
    /// read the same project.
    fn options(&self) -> Vec<String> {
        options_here(&self.config, self.profile.as_deref())
    }

    /// The build that serves every module.
    fn served(&mut self, env: &Env) -> Result<&Build> {
        self.serving
            .build()
            .map_err(|failure| unserved(env, &failure, &self.config, self.profile.as_deref()))
    }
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
    /// Whether a command stops too at what keeps one from being made.
    pub stops_commands: bool,
    /// What to say of what the author of the project put off, for one log
    /// entry: how much there is, and how much is gone from the sources. Empty
    /// where there is neither.
    pub deferred: String,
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

/// The warnings of each of `pages`, but for what `record` has as put off, and
/// of each of `modules`.
fn outside(
    pages: &[ServedPage],
    mut modules: Vec<UnreadModule>,
    record: &Record,
) -> Vec<WarningKind> {
    // The build tool reads them in another order each time.
    modules.sort_by(|one, other| one.path.cmp(&other.path));
    let mut warnings = Vec::new();
    for page in pages {
        warnings.extend(told_of(&page.path, &page.html, record).warnings);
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

/// What a build of `mode` made of a module, which is a `unit` of the project
/// or none: what it `lowered` it to. A command that a failure names is given
/// `options`.
fn transformed(
    env: &Env,
    unit: bool,
    lowered: std::result::Result<Option<String>, BuildFailure>,
    mode: Mode,
    options: impl FnOnce() -> Vec<String>,
) -> Result<TransformedUnit> {
    Ok(TransformedUnit {
        unit,
        code: lowered.map_err(|failure| failed(env, &failure, mode, &options()))?,
    })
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
    /// configuration allows, for one log entry; empty where nothing is.
    pub fallbacks: String,
}

/// The module of `locale` that `build` generated.
fn module_of(build: &Build, locale: &str) -> Result<String> {
    build
        .locale_module(locale)
        .map(str::to_owned)
        .ok_or_else(|| Error::from_reason(format!("the locale {locale} is not requested")))
}

/// The module that lists each requested locale's module, and what `build`
/// reports; a command that names is given `options`.
fn catalog_of(build: &Build, options: &[String]) -> CatalogModule {
    CatalogModule {
        code: build.catalog_module(),
        warnings: warning_kinds(build.warnings()),
        fallbacks: log::fallbacks(build, options),
    }
}

/// The first pattern of the configuration that excludes `path`, a path below
/// the project root, from the source units, as a test is, in the
/// configuration as its file is now.
#[napi]
pub fn excluded_by(
    config: String,
    profile: Option<String>,
    path: String,
) -> Result<Option<String>> {
    Ok(config_of(&config, profile.as_deref(), Mode::Development)?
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

/// Update the registry in a development session, and describe what changed,
/// with each message that is gone. An edit that needs an explicit decision
/// fails with the reason and the `intlify registry confirm` command that
/// settles it, and nothing is written. The command names this configuration
/// file by its absolute path and the profile, so it reads them from any
/// directory.
#[napi]
pub fn dev_update(config: String, profile: Option<String>) -> Result<String> {
    let options = options_from_anywhere(Path::new(&config), profile.as_deref());
    let config = config_of(&config, profile.as_deref(), Mode::Development)?;
    match update_in_development(&config)
        .map_err(|failure| Error::from_reason(failure.report_in(Mode::Development, &options)))?
        .report
    {
        UpdateReport::Unchanged => Ok(String::new()),
        UpdateReport::Updated(changes) => Ok(changes.in_short()),
    }
}
