// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What a Web build of the project needs, prepared without writing anything.
//!
//! Preparing reads the kept registry, captures and analyzes the sources
//! (tests may replace a unit's bytes), derives the edits since the kept
//! sources, and compiles the inventory
//! against the registry, which reads identities and never makes one. Each
//! compiled Intent gets a handle in Intent ID order, and each use a number
//! in source order. Every message is linked for every requested locale and
//! checked against the first execution profile before any module is
//! generated. A declaration the registry does not establish stops the build
//! with what an identity update has to settle.
//!
//! What is prepared holds all that the modules are made from, so making one
//! reads no file, and one preparation serves every module of a build.
//! [`Build::unchanged`] reads the files again, to say whether the project is
//! still as the build read it.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};

use intlify_authoring::{
    markup_names, AuthoringArtifact, AuthoringInventory, ByteRange, DeclarationFacts, Detail,
    Diagnostic, IntegrityDigest, Occurrence, OccurrenceRole, ReferenceOutput,
};
use intlify_authoring_identity::{
    compile, Compilation, CompileEvidence, CompileFailure, CompiledScope, ContinuityFailure,
    IdentityWorkspace, MessageIntentBody, PreviousUpdate, RetainedSources,
};
use intlify_execution::{
    compare_translation, prepare as prepare_message, source_kinds, Kind, Unsupported,
};
use intlify_local_host::host::{state_digest, RestoreFailure};
use intlify_planning::{link, Linked, Message, Outputs, Requirement, StandIn, Unmet};
use intlify_store::{Store, StoreFailure};
use intlify_sync::SourceMessage;
use intlify_target_web::{
    emit_locale_module, emit_services_module, imports_values_from, lower_module,
    lower_module_for_release, lower_module_recording, Admission, Export, ImportBinding, Links,
    LocaleMessage, LoweringFailure, Site, UnitMap,
};

use crate::analysis::{self, Analysis, DOM_INTRINSICS_MODULE, INTRINSICS_MODULE};
use crate::config::ProjectConfig;
use crate::describe;
use crate::exclude::{Exclude, Pattern};
use crate::html::{read_page, PageRead};
use crate::identity::{also_warned, intlify_line, IdentityFailure, Warning};
use crate::imports::resolve_unit;
use crate::kept::{self, Kept};
use crate::limits::{identity_limits, CAPTURE_LIMITS, STATE_LIMITS};
use crate::names::composed;
use crate::place::{place_in, Place, Places};
use crate::project::{
    capture_and_analyze, edits_from_kept, fits, read_kept, restored, state_dir, warned,
    warned_and_noted,
};
use crate::release::{self, Basis, Release, ReleaseFailure, Selection};
use crate::sources::{capture_sources, CapturedUnit, UnitKind};
use crate::sync::store_dir;
use crate::translations::{
    fallback_line, translation_mends, tried_clause, usable, Judged, TranslationProblem,
};

/// The prefix of the virtual module of one locale.
pub const LOCALE_MODULE: &str = "virtual:intlify/locale/";

/// The virtual module of the locale services the locale modules share.
pub const SERVICES_MODULE: &str = "virtual:intlify/services";

/// The virtual module a development build records with what passed through
/// Intlify: the text of each message, and each value `noIntent()` keeps as
/// written. A production build names it nowhere.
pub const PASSED_MODULE: &str = "virtual:intlify/passed";

/// The module of the locale services, which a locale module that formats a
/// number or finds a plural category imports as [`SERVICES_MODULE`]. It is
/// the same for every project.
pub fn services_module() -> String {
    emit_services_module()
}

/// A prepared build.
#[derive(Debug, Clone)]
pub struct Build {
    mode: Mode,
    units: BTreeMap<String, UnitBuild>,
    locales: Vec<String>,
    modules: BTreeMap<String, String>,
    untranslated: Vec<Requirement>,
    fallbacks: Vec<String>,
    places: BTreeMap<String, Place>,
    warnings: Vec<Warning>,
    /// How many of `warnings`, from the first, `intlify status` lists: the
    /// rest say how a translation the build links formats a parameter.
    listed: usize,
    /// What the build read.
    basis: Basis,
    /// The patterns of the files under `src` it did not read as source units.
    exclude: Exclude,
    /// The page, whose text `warnings` names.
    page: PageRead,
    /// What a production build's outputs carry; a development build has
    /// none.
    release: Option<Release>,
}

#[derive(Debug, Clone)]
struct UnitBuild {
    /// The path of its file, for a reader.
    path: String,
    kind: UnitKind,
    bytes: Vec<u8>,
    sites: Vec<Site>,
    /// What lowering needs to know of the units it imports from.
    links: Links,
    /// Whether the unit has a site, or imports or exports from a unit with
    /// names that need a Localizer, so that lowering rewrites it.
    lowered: bool,
}

/// Why a build cannot be prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildFailure {
    /// The registry or the sources cannot be read or analyzed.
    Identity(IdentityFailure),
    /// The registry does not establish some declarations, each with its
    /// place and why; an identity update has to settle them first.
    Unresolved(Vec<Uncovered>),
    /// Compilation could not run on the inputs.
    Compilation(CompileFailure),
    /// The compiled result breaks what the build relies on.
    Compile(String),
    /// The Store cannot be read.
    Store(StoreFailure),
    /// A production build cannot use the translation of some message into
    /// some requested locale: it is missing, stale, or not valid. Each is
    /// named, in the order of the places of the messages.
    Translations(Vec<UnusableTranslation>),
    /// A message formats numbers, dates, or times, or selects plural forms,
    /// for a locale the engine's `Intl` does not accept.
    Locale(Box<UnusableLocale>),
    /// A message is outside the execution profile.
    Unsupported(Box<UnsupportedMessage>),
    /// A use chooses among messages that take one of its parameters as
    /// different kinds, so a value one of them takes may fail in another.
    MixedKinds(Box<MixedKinds>),
    /// A module could not be lowered.
    Lowering(Box<Refused>),
    /// The code to transform is not the code the build was prepared from.
    Stale(String),
    /// The Release cannot be assembled: a file of the identity registry
    /// cannot be read for the build's basis, or a record cannot be
    /// digested.
    Release(ReleaseFailure),
    /// What the build reads changed since the build began, or while it read
    /// it: the configuration, the identity registry, the Store, or the
    /// sources.
    Changed(&'static str),
}

/// One translation a production build cannot use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableTranslation {
    /// The message's Intent ID.
    pub intent_id: String,
    /// Its revision.
    pub revision: String,
    /// The requested locale.
    pub locale: String,
    /// Where the message is declared.
    pub place: Option<Place>,
    /// Why the build cannot use the translation.
    pub problem: TranslationProblem,
    /// Each locale whose definition might have stood in, in the order they
    /// were tried, and why the build cannot use that either.
    pub tried: Vec<(String, TranslationProblem)>,
}

/// A module lowering refused, and where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// Why lowering refused it.
    pub failure: LoweringFailure,
    /// Where, from the place the failure names to the end of its line.
    pub place: Place,
}

/// The failure of lowering the unit at `path`, whose code is `code`, placed
/// where `failure` names.
fn refused(path: &str, code: &str, failure: LoweringFailure) -> BuildFailure {
    let start = failure.at.min(code.len());
    let end = code[start..]
        .find('\n')
        .map_or(code.len(), |line| start + line);
    let range = ByteRange::new(start as u64, end as u64).expect("an ordered range");
    BuildFailure::Lowering(Box::new(Refused {
        place: place_in(path, code.as_bytes(), range),
        failure,
    }))
}

/// A message that formats numbers or selects plural forms for a locale the
/// engine's `Intl` does not accept, so its module would throw when it loads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnusableLocale {
    /// Its Intent ID.
    pub intent_id: String,
    /// Where it is declared, when the build knows.
    pub place: Option<Place>,
    /// The requested locale whose module it is in.
    pub locale: String,
    /// The locale its definition is written in.
    pub definition_locale: String,
}

/// A message outside the execution profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsupportedMessage {
    /// Its Intent ID.
    pub intent_id: String,
    /// Where it is declared, when the build knows.
    pub place: Option<Place>,
    /// The requested locale whose definition is outside it.
    pub locale: String,
    /// Why.
    pub reason: Unsupported,
}

/// A use whose messages take one parameter as different kinds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixedKinds {
    /// Where the use is.
    pub place: Place,
    /// The parameter.
    pub parameter: String,
    /// The kinds two of the messages take it as.
    pub kinds: [Kind; 2],
}

/// A declaration the registry does not establish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Uncovered {
    /// Where it is.
    pub place: Place,
    /// Why the registry does not establish it.
    pub reason: String,
}

impl BuildFailure {
    /// The place of the first declaration the failure names, when it names
    /// one in a source unit: a diagnostic that blocks the analysis, a
    /// declaration the registry does not establish, a message without a
    /// definition, a message that formats numbers for a locale `Intl` does
    /// not accept, a message outside the execution profile, or a use whose
    /// messages take a parameter as different kinds. A unit that cannot be
    /// lowered, or is stale, is the unit being lowered, and the other
    /// failures name no declaration.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        // A place at line 0 names only a unit.
        let in_unit = |place: &&Place| place.line > 0;
        match self {
            Self::Identity(IdentityFailure::Blocked(items, _)) => {
                items.iter().map(|item| &item.place).find(in_unit)
            }
            Self::Unresolved(items) => items.iter().map(|item| &item.place).find(in_unit),
            Self::Translations(unusable) => unusable
                .iter()
                .filter_map(|translation| translation.place.as_ref())
                .find(in_unit),
            Self::Locale(message) => message.place.as_ref().filter(in_unit),
            Self::Unsupported(message) => message.place.as_ref().filter(in_unit),
            Self::MixedKinds(mixed) => Some(&mixed.place).filter(in_unit),
            Self::Lowering(refused) => Some(&refused.place).filter(in_unit),
            _ => None,
        }
    }
}

impl fmt::Display for BuildFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(failure) => write!(f, "{failure}"),
            Self::Unresolved(items) => f.write_str(&uncovered(items, &[])),
            Self::Compilation(failure) => write!(
                f,
                "the sources cannot be compiled: {}",
                describe::compile(failure)
            ),
            Self::Compile(reason) => write!(f, "the sources cannot be compiled: {reason}"),
            Self::Store(failure) => f.write_str(&describe::store(failure)),
            Self::Translations(unusable) => f.write_str(&untranslated(unusable, &[])),
            Self::Locale(message) => {
                let at = message
                    .place
                    .as_ref()
                    .map_or_else(|| message.intent_id.clone(), ToString::to_string);
                write!(
                    f,
                    "a message cannot be built:\n  {at}  in {}: it may format numbers, dates, or times, or select plural forms, for {}, which Intl does not accept as a locale",
                    message.locale, message.definition_locale
                )
            }
            Self::Unsupported(message) => match &message.place {
                Some(place) => write!(
                    f,
                    "a message cannot be built:\n  {place}  in {}: {}",
                    message.locale, message.reason
                ),
                None => write!(
                    f,
                    "a message cannot be built:\n  {}  in {}: {}",
                    message.intent_id, message.locale, message.reason
                ),
            },
            Self::MixedKinds(mixed) => write!(
                f,
                "a use cannot be built:\n  {}: ${} takes {} in one message it may show and {} in another; annotate it alike in each",
                mixed.place,
                mixed.parameter,
                mixed.kinds[0].noun(),
                mixed.kinds[1].noun()
            ),
            Self::Lowering(refused) => {
                write!(f, "{}: {}", refused.place.location(), refused.failure.reason)
            }
            Self::Stale(path) => write!(f, "{path} changed since the build was prepared"),
            Self::Release(failure) => write!(f, "{failure}"),
            Self::Changed(part) => write!(
                f,
                "the {part} changed during the build; build again from one state of the project"
            ),
        }
    }
}

/// That the registry does not establish `items`, each with its place and
/// why. The update that settles them is given `options`.
fn uncovered(items: &[Uncovered], options: &[String]) -> String {
    let mut out = format!(
        "the identity registry does not cover {} declaration(s); run `{}`:",
        items.len(),
        intlify_line("registry update", options)
    );
    for item in items {
        let _ = write!(out, "\n  {}\n    {}", item.place, item.reason);
    }
    out
}

/// That a production build cannot use the translations `unusable`, each with
/// its place and why, and the commands to translate with, given `options`.
fn untranslated(unusable: &[UnusableTranslation], options: &[String]) -> String {
    let mut out = translations_headline(unusable);
    for translation in unusable {
        let at = translation.place.as_ref().map_or_else(
            || format!("{} ({})", translation.intent_id, translation.revision),
            ToString::to_string,
        );
        let _ = write!(
            out,
            "\n  {at}  in {}: {}{}",
            translation.locale,
            translation.problem.clause(&translation.locale),
            tried_clause(&translation.tried)
        );
    }
    let _ = write!(
        out,
        "\n\nTo list them in .intlify/work-set.json, each with a candidate to fill in, run:\n    {}\nTo import the work set once each candidate is filled in MF2, run:\n    {}",
        intlify_line("sync", options),
        intlify_line("import", options)
    );
    out
}

impl BuildFailure {
    /// The failure for its reader, with `options` given to each command that
    /// settles it, so that the command reads the project the build reads.
    #[must_use]
    pub fn report(&self, options: &[String]) -> String {
        match self {
            Self::Identity(failure) => failure.report(options),
            Self::Unresolved(items) => uncovered(items, options),
            Self::Translations(unusable) => untranslated(unusable, options),
            other => other.to_string(),
        }
    }

    /// The failure without the warnings it carries besides what stopped the
    /// build, for a reader who is told of them elsewhere.
    #[must_use]
    pub fn without_warnings(self) -> Self {
        match self {
            Self::Identity(failure) => Self::Identity(failure.without_warnings()),
            other => other,
        }
    }
}

/// Why a production build cannot begin, and what else the project is to
/// settle before one is made.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unbegun {
    /// Why it cannot begin, without the warnings it carries besides.
    pub failure: BuildFailure,
    /// The project's warnings, or those of its configuration alone when its
    /// sources cannot be read.
    pub warnings: Vec<Warning>,
}

impl fmt::Display for Unbegun {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.failure)?;
        also_warned(f, &self.warnings)
    }
}

impl Unbegun {
    /// Why it cannot begin, as [`BuildFailure::report`] says it, and the
    /// warnings.
    #[must_use]
    pub fn report(&self, options: &[String]) -> String {
        let mut out = self.failure.report(options);
        let _ = also_warned(&mut out, &self.warnings);
        out
    }
}

/// One declaration the registry does not establish, by its place and why.
fn unresolved(places: &Places<'_>, diagnostic: &Diagnostic) -> Uncovered {
    let location = diagnostic.location();
    let reason = match diagnostic.detail().map(Detail::as_str) {
        Some("identity-association-missing") => "the registry holds no identity for it yet",
        Some(detail) => detail,
        None => diagnostic.origin().code(),
    };
    Uncovered {
        place: places.at(location.source(), location.range()),
        reason: reason.to_owned(),
    }
}

/// The project compiled against its kept registry.
pub(crate) struct Compiled {
    /// The digest of the kept registry.
    registry: IntegrityDigest,
    units: Vec<CapturedUnit>,
    analysis: Analysis,
    scope: Box<CompiledScope>,
}

/// Compile the project against its kept registry. Nothing is written.
pub(crate) fn compile_project(config: &ProjectConfig) -> Result<Compiled, BuildFailure> {
    let kept = read_kept(&state_dir(&config.root)).map_err(BuildFailure::Identity)?;
    let context = analysis::context_for(config)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Analysis(failure)))?;
    let generation = restored(&context, &kept).map_err(BuildFailure::Identity)?;
    fits(config, &generation).map_err(BuildFailure::Identity)?;
    let (units, analysis) =
        capture_and_analyze(config, &context).map_err(BuildFailure::Identity)?;
    let (edits, retained) = edits_from_kept(&kept, &units).map_err(BuildFailure::Identity)?;
    let retained = RetainedSources::new(retained)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::RetainedSources(failure)))?;
    let previous = generation
        .step
        .as_ref()
        .map(|(update, inventory)| PreviousUpdate { update, inventory });
    let compilation = compile(
        &generation.registry,
        &analysis.inventory,
        &CompileEvidence {
            sources: &retained,
            edits: &edits,
            previous,
        },
        &identity_limits(),
        &mut IdentityWorkspace::new(),
    )
    .map_err(uncompiled)?;
    let scope = match compilation {
        Compilation::Compiled(scope) => scope,
        Compilation::Unresolved(diagnostics) => {
            let places = Places::new(&units);
            return Err(BuildFailure::Unresolved(
                diagnostics
                    .iter()
                    .map(|diagnostic| unresolved(&places, diagnostic))
                    .collect(),
            ));
        }
    };
    Ok(Compiled {
        registry: kept.digest(),
        units,
        analysis,
        scope,
    })
}

/// Why the sources do not compile against the kept registry: some files of it
/// are not of the update the others are of, as after a merge, which an update
/// says in the same words, or what else the compilation says.
fn uncompiled(failure: CompileFailure) -> BuildFailure {
    match failure {
        CompileFailure::Evidence(
            ContinuityFailure::Transition(_)
            | ContinuityFailure::PreviousMismatch
            | ContinuityFailure::EditSet(_),
        ) => BuildFailure::Identity(IdentityFailure::Restore(RestoreFailure::Step)),
        other => BuildFailure::Compilation(other),
    }
}

/// What synchronization needs of each compiled message, in Intent ID order.
pub fn source_messages(config: &ProjectConfig) -> Result<Vec<SourceMessage>, BuildFailure> {
    messages_of(config, &compile_project(config)?)
}

/// What `intlify status` shows of a project.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing<M> {
    /// Each message the sources declare.
    pub messages: Vec<M>,
    /// The warnings of the configuration, the sources and the page.
    pub warnings: Vec<Warning>,
    /// The text the sources and the page keep as written on purpose.
    pub kept: Vec<Kept>,
    /// Each string of the sources that nothing decides about and that is not
    /// asked about, as it reads as a name; `None` where the configuration has
    /// no string asked about.
    pub unasked: Option<Vec<Place>>,
}

/// Every message the sources declare, as [`source_messages`] gives them,
/// the warnings their analysis gave, what they keep as written, and what is
/// not asked about, from one compilation: what `intlify status` shows. Nothing
/// is written.
pub fn listed(config: &ProjectConfig) -> Result<Listing<SourceMessage>, BuildFailure> {
    let compiled = compile_project(config)?;
    let mut found = config.warnings.clone();
    found.extend(warned_and_noted(
        config,
        &compiled.units,
        &compiled.analysis,
    ));
    let mut kept = kept::of_units(&compiled.units, &compiled.analysis);
    kept.extend(crate::html::page_kept(&config.root));
    let unasked = config.text_check.then(|| {
        let places = Places::new(&compiled.units);
        let units = compiled.analysis.unasked.iter();
        let strings = units.flat_map(|unit| {
            let strings = unit.strings().iter();
            strings.map(|range| places.at(unit.source(), Some(*range)))
        });
        strings.collect()
    });
    Ok(Listing {
        messages: messages_of(config, &compiled)?,
        warnings: found,
        kept,
        unasked,
    })
}

/// The project's warnings, as `intlify status` lists them but for its notes,
/// whatever keeps a build of it from being made: a diagnostic that stops the
/// analysis, a message without an ID, or one without a translation.
pub fn project_warnings(config: &ProjectConfig) -> Result<Vec<Warning>, BuildFailure> {
    let context = analysis::context_for(config)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Analysis(failure)))?;
    match capture_and_analyze(config, &context) {
        Ok((units, analysis)) => Ok(warnings_of(config, &units, &analysis)),
        Err(IdentityFailure::Blocked(_, found)) => {
            Ok(config.warnings.iter().cloned().chain(found).collect())
        }
        Err(failure) => Err(BuildFailure::Identity(failure)),
    }
}

/// The warnings of the configuration, of the analysis of `units`, and of
/// the page.
fn warnings_of(
    config: &ProjectConfig,
    units: &[CapturedUnit],
    analysis: &Analysis,
) -> Vec<Warning> {
    let mut found = config.warnings.clone();
    found.extend(warned(config, units, analysis));
    found
}

/// The messages `compiled` declares, in Intent ID order.
fn messages_of(
    config: &ProjectConfig,
    compiled: &Compiled,
) -> Result<Vec<SourceMessage>, BuildFailure> {
    let Compiled {
        units,
        analysis,
        scope,
        ..
    } = compiled;
    let places = Places::new(units);
    let inventory = analysis.inventory.inventory();
    let outputs = outputs_by_declaration(inventory);
    let intents = intents_in_id_order(scope, inventory)?;
    intents
        .iter()
        .map(|(intent, declaration)| {
            let place = places.of(declaration.occurrence());
            let intent_id = intent.intent_id().value().as_str().to_owned();
            let projection = declaration.projection();
            let kinds =
                source_kinds(&projection.message, &projection.parameters).map_err(|reason| {
                    BuildFailure::Unsupported(Box::new(UnsupportedMessage {
                        intent_id: intent_id.clone(),
                        place: Some(place.clone()),
                        locale: config.default_source_locale.clone(),
                        reason,
                    }))
                })?;
            Ok(SourceMessage {
                intent_id,
                revision: intent.intent_revision().as_str().to_owned(),
                definition: projection.message.clone(),
                mf2_source: declaration.mf2_source().to_owned(),
                parameters: projection.parameters.to_vec(),
                kinds,
                description: projection
                    .description
                    .as_ref()
                    .map(|description| description.as_str().to_owned()),
                usage: projection
                    .usage
                    .as_ref()
                    .map(|usage| usage.value.as_str().to_owned()),
                place: place.location(),
                text: place.text,
                assembled: outputs
                    .get(declaration.occurrence())
                    .is_some_and(|outputs| outputs.parts),
            })
        })
        .collect()
}

/// Each compiled Intent with the declaration it was compiled from, in Intent
/// ID order.
fn intents_in_id_order<'s>(
    scope: &'s CompiledScope,
    inventory: &'s AuthoringInventory,
) -> Result<Vec<(&'s MessageIntentBody, &'s DeclarationFacts)>, BuildFailure> {
    let declarations: BTreeMap<&Occurrence, &DeclarationFacts> = inventory
        .declarations()
        .iter()
        .map(|facts| (facts.occurrence(), facts))
        .collect();
    let mut intents = scope
        .intents()
        .iter()
        .map(AuthoringArtifact::body)
        .map(|intent| {
            declarations
                .get(intent.declaration())
                .map(|declaration| (intent, *declaration))
                .ok_or_else(|| {
                    BuildFailure::Compile("an Intent without its declaration".to_owned())
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    intents.sort_by(|(left, _), (right, _)| {
        left.intent_id()
            .value()
            .as_str()
            .cmp(right.intent_id().value().as_str())
    });
    Ok(intents)
}

/// Which kind of build to prepare.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Every requested locale has to be translated.
    Production,
    /// A development preview: an untranslated or stale message renders its
    /// source text and is reported.
    Development,
}

/// Prepare a production build of the project.
pub fn prepare(config: &ProjectConfig) -> Result<Build, BuildFailure> {
    prepare_for(config, Mode::Production)
}

/// Begin a production build of the project: prepare it, or say why it cannot
/// be, with the project's warnings, so that all there is to settle is said
/// at once.
pub fn begin(config: &ProjectConfig) -> Result<Build, Box<Unbegun>> {
    prepare(config).map_err(|failure| {
        Box::new(Unbegun {
            // Those of its own are among the project's.
            failure: failure.without_warnings(),
            warnings: project_warnings(config).unwrap_or_else(|_| config.warnings.clone()),
        })
    })
}

/// Prepare a build of the project in `mode`.
pub fn prepare_for(config: &ProjectConfig, mode: Mode) -> Result<Build, BuildFailure> {
    // Before the warnings are found in it, so that a change since is seen.
    let page = read_page(&config.root);
    let Compiled {
        registry,
        units,
        analysis,
        scope,
    } = compile_project(config)?;
    let inventory = analysis.inventory.inventory();
    let mut warnings = warnings_of(config, &units, &analysis);
    // These are the warnings `intlify status` lists, but for its notes; the
    // build's own about the translations it links, added below, stop nothing.
    let listed = warnings.len();

    // Handles in Intent ID order.
    let intents = intents_in_id_order(&scope, inventory)?;
    let handles: BTreeMap<&Occurrence, usize> = intents
        .iter()
        .enumerate()
        .map(|(handle, (intent, _))| (intent.declaration(), handle))
        .collect();
    let outputs = outputs_by_declaration(inventory);
    let messages: Vec<Message> = intents
        .iter()
        .map(|(intent, declaration)| Message {
            intent_id: intent.intent_id().value().as_str().to_owned(),
            revision: intent.intent_revision().as_str().to_owned(),
            parameters: declaration.projection().parameters.to_vec(),
            source: declaration.projection().message.clone(),
            outputs: outputs
                .get(intent.declaration())
                .copied()
                .unwrap_or_default(),
        })
        .collect();
    // Each Store file is read once, and both the Store and the basis are made
    // from the same bytes.
    let files = Store::read_files(&store_dir(&config.root), &config.requested_locales)
        .map_err(BuildFailure::Store)?;
    let store = Store::from_files(&config.owner, &files).map_err(BuildFailure::Store)?;
    let basis =
        release::basis_of(config, &registry, &units, &files).map_err(BuildFailure::Release)?;
    // Where each message is declared, to name it for a reader.
    let located = Places::new(&units);
    let places: BTreeMap<String, Place> = intents
        .iter()
        .map(|(intent, _)| {
            (
                intent.intent_id().value().as_str().to_owned(),
                located.of(intent.declaration()),
            )
        })
        .collect();
    // What the sources say is settled before what the Store lacks.
    let kinds = message_kinds(&messages, &config.default_source_locale, &places)?;
    alternatives_agree(inventory, &handles, &messages, &kinds, &located)?;
    let link = link(
        &messages,
        &config.requested(),
        &config.default_source_locale,
        |index, locale| {
            let message = &messages[index];
            let judged = Judged {
                intent_id: &message.intent_id,
                revision: &message.revision,
                definition: &message.source,
                mf2_source: intents[index].1.mf2_source(),
                parameters: &message.parameters,
                kinds: &kinds[index],
                assembled: message.outputs.parts,
            };
            usable(&store, &judged, &config.default_source_locale, locale)
        },
    );
    // A production build needs every requirement met; a development build
    // shows what is not as source text.
    let link = match mode {
        Mode::Production => link
            .complete()
            .map_err(|unmet| unmet_failure(unmet, &places))?,
        Mode::Development => link,
    };
    let fallbacks = fallback_lines(&config.requested_locales, &link.stand_ins);
    let untranslated = requirements_of(link.unmet);
    let linked = link.linked;
    let mut modules = locale_modules(&linked, &messages, &kinds, &places)?;
    warnings.extend(number_function_warnings(&linked, &messages, &places));
    let release = match mode {
        Mode::Production => Some(released(basis.clone(), &linked, &messages, &mut modules)?),
        Mode::Development => None,
    };
    let mut units = sites_by_unit(&units, inventory, &handles)?;
    link_units(&mut units)?;
    Ok(Build {
        mode,
        units,
        locales: linked.locales,
        modules,
        untranslated,
        fallbacks,
        places,
        warnings,
        listed,
        basis,
        exclude: config.exclude.clone(),
        page,
        release,
    })
}

/// The Release of a production build from `basis`: the definition each
/// requirement selected and the link identity, which each locale module
/// then exports as `release`. The link identity follows what the modules
/// and the lowered units agree on, the selected definitions and the
/// generated modules, so a build that changes neither keeps it.
fn released(
    basis: Basis,
    linked: &Linked,
    messages: &[Message],
    modules: &mut BTreeMap<String, String>,
) -> Result<Release, BuildFailure> {
    let selections: Vec<Selection> = linked
        .locales
        .iter()
        .zip(&linked.definitions)
        .flat_map(|(locale, definitions)| {
            messages
                .iter()
                .zip(definitions)
                .map(move |(message, definition)| {
                    Ok(Selection {
                        intent_id: message.intent_id.clone(),
                        revision: message.revision.clone(),
                        locale: locale.clone(),
                        definition_locale: definition.locale.clone(),
                        definition: release::definition_digest(&definition.message)?,
                    })
                })
        })
        .collect::<Result<_, ReleaseFailure>>()
        .map_err(BuildFailure::Release)?;
    let link = release::link_identity(&selections, modules).map_err(BuildFailure::Release)?;
    let exported = serde_json::to_string(&link).expect("a string serializes");
    for module in modules.values_mut() {
        let _ = writeln!(module, "export const release = {exported}");
    }
    Ok(Release {
        basis,
        selections,
        link,
    })
}

/// Decide across units which exports need a Localizer, and give each unit
/// what lowering needs to know of the units it imports from.
///
/// Each unit's top level is mapped and its relative specifiers resolved to
/// units. A unit's exports that need a Localizer are those of its own
/// statements that need one, given the names it imports that need one, and
/// those it exports from another unit; this is repeated over every unit
/// until nothing changes, so a need follows the imports whatever their
/// order, cycles included.
fn link_units(units: &mut BTreeMap<String, UnitBuild>) -> Result<(), BuildFailure> {
    let names: BTreeSet<String> = units.keys().cloned().collect();
    let mut mapped: Mapped = BTreeMap::new();
    for (name, unit) in units.iter() {
        let source = std::str::from_utf8(&unit.bytes)
            .map_err(|_| BuildFailure::Compile(format!("{} is not UTF-8", unit.path)))?;
        let map = UnitMap::of(source, unit.kind.grammar().source_type(), &unit.sites)
            .map_err(|failure| refused(&unit.path, source, failure))?;
        let specifiers = map.imports.iter().map(|import| &import.specifier).chain(
            map.exports.iter().filter_map(|export| match export {
                Export::Named { specifier, .. }
                | Export::All { specifier }
                | Export::Namespace { specifier, .. } => Some(specifier),
                Export::Local { .. } => None,
            }),
        );
        let resolved = specifiers
            .filter_map(|specifier| {
                resolve_unit(name, specifier, &names).map(|unit| (specifier.clone(), unit))
            })
            .collect();
        mapped.insert(name.clone(), (map, resolved));
    }
    let mut needing: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    loop {
        let mut changed = false;
        for (name, (map, resolved)) in &mapped {
            let exported = links_of(resolved, &needing).exported(map);
            if needing.get(name) != Some(&exported) {
                needing.insert(name.clone(), exported);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    // What a unit declares does not depend on what it imports, so each
    // export of a declaration is resolved once.
    let declared: BTreeMap<String, BTreeMap<String, usize>> = mapped
        .keys()
        .map(|name| (name.clone(), exported_declarations(&mapped, name)))
        .collect();
    for (name, unit) in units.iter_mut() {
        let (map, resolved) = &mapped[name];
        unit.links = links_of(resolved, &needing);
        unit.links.declarations = imported_declarations(map, resolved, &declared);
        unit.lowered = !unit.sites.is_empty() || unit.links.touches(map);
    }
    Ok(())
}

/// Each unit's map and the units its specifiers resolve to, by its name.
type Mapped = BTreeMap<String, (UnitMap, BTreeMap<String, String>)>;

/// The handle of each `mf2` declaration the unit at `path` exports, by
/// exported name: its own, and those it passes on from another unit. Each
/// export is resolved as ES resolves one, to the binding that declares it,
/// so a name the unit exports itself, whatever it holds, comes before
/// `export *`, and a name `export *` passes on from two different
/// bindings is passed on by neither.
fn exported_declarations(mapped: &Mapped, path: &str) -> BTreeMap<String, usize> {
    exported_names(mapped, path, &mut BTreeSet::new())
        .into_iter()
        .filter_map(|name| {
            let Resolution::Found(unit, binding) =
                resolve_export(mapped, path, &name, &mut BTreeSet::new())
            else {
                return None;
            };
            let handle = mapped.get(&unit)?.0.declarations.get(&binding)?;
            Some((name, *handle))
        })
        .collect()
}

/// What resolving one exported name of a unit gives.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolution {
    /// The binding it names: the unit's path and the binding's name there.
    Found(String, String),
    /// No binding: the unit does not export the name, the name names a
    /// namespace or a module outside the project, or it resolves through a
    /// cycle.
    Missing,
    /// `export *` passes the name on from two different bindings.
    Ambiguous,
}

/// Resolve the export `name` of the unit at `path` to the binding it
/// names, as ES resolves an export; `seen` holds the exports already asked
/// for, so a cycle resolves to nothing.
fn resolve_export(
    mapped: &Mapped,
    path: &str,
    name: &str,
    seen: &mut BTreeSet<(String, String)>,
) -> Resolution {
    let Some((map, resolved)) = mapped.get(path) else {
        return Resolution::Missing;
    };
    if !seen.insert((path.to_owned(), name.to_owned())) {
        return Resolution::Missing;
    }
    let follow = |specifier: &str, imported: &str, seen: &mut BTreeSet<(String, String)>| {
        resolved.get(specifier).map_or(Resolution::Missing, |unit| {
            resolve_export(mapped, unit, imported, seen)
        })
    };
    for export in &map.exports {
        match export {
            Export::Local { exported, local } if exported == name => {
                return match imported_by(map, local) {
                    Some((specifier, imported)) => follow(specifier, imported, seen),
                    None => Resolution::Found(path.to_owned(), local.clone()),
                };
            }
            Export::Named {
                exported,
                specifier,
                imported,
            } if exported == name => return follow(specifier, imported, seen),
            Export::Namespace { exported, .. } if exported == name => return Resolution::Missing,
            _ => {}
        }
    }
    if name == "default" {
        return Resolution::Missing;
    }
    let mut star = None;
    for export in &map.exports {
        let Export::All { specifier } = export else {
            continue;
        };
        match follow(specifier, name, seen) {
            Resolution::Found(unit, binding) => match &star {
                None => star = Some((unit, binding)),
                Some(first) if *first == (unit.clone(), binding.clone()) => {}
                Some(_) => return Resolution::Ambiguous,
            },
            Resolution::Ambiguous => return Resolution::Ambiguous,
            Resolution::Missing => {}
        }
    }
    star.map_or(Resolution::Missing, |(unit, binding)| {
        Resolution::Found(unit, binding)
    })
}

/// The specifier and the exported name a named or default import of `map`
/// binds `local` from; nothing for a binding of the unit's own, or a
/// namespace, which is the unit's binding.
fn imported_by<'m>(map: &'m UnitMap, local: &str) -> Option<(&'m str, &'m str)> {
    map.imports.iter().find_map(|import| {
        import.bindings.iter().find_map(|binding| match binding {
            ImportBinding::Named {
                imported,
                local: bound,
            } if bound == local => Some((import.specifier.as_str(), imported.as_str())),
            ImportBinding::Default { local: bound } if bound == local => {
                Some((import.specifier.as_str(), "default"))
            }
            _ => None,
        })
    })
}

/// Every name the unit at `path` exports, its own and those `export *`
/// passes on, but the default; `visited` holds the units already read, so
/// a cycle of `export *` ends.
fn exported_names(mapped: &Mapped, path: &str, visited: &mut BTreeSet<String>) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some((map, resolved)) = mapped.get(path) else {
        return names;
    };
    if !visited.insert(path.to_owned()) {
        return names;
    }
    for export in &map.exports {
        match export {
            Export::Local { exported, .. }
            | Export::Named { exported, .. }
            | Export::Namespace { exported, .. } => {
                names.insert(exported.clone());
            }
            Export::All { specifier } => {
                if let Some(unit) = resolved.get(specifier) {
                    names.extend(
                        exported_names(mapped, unit, visited)
                            .into_iter()
                            .filter(|name| name != "default"),
                    );
                }
            }
        }
    }
    names
}

/// The handle of each `mf2` declaration of another unit that an import of
/// `map` names, by the import's local name, as `declared` says that unit
/// exports it.
fn imported_declarations(
    map: &UnitMap,
    resolved: &BTreeMap<String, String>,
    declared: &BTreeMap<String, BTreeMap<String, usize>>,
) -> BTreeMap<String, usize> {
    map.imports
        .iter()
        .flat_map(|import| {
            let names = resolved
                .get(&import.specifier)
                .and_then(|unit| declared.get(unit));
            import.bindings.iter().filter_map(move |binding| {
                let (name, local) = match binding {
                    ImportBinding::Named { imported, local } => (imported.as_str(), local),
                    ImportBinding::Default { local } => ("default", local),
                    ImportBinding::Namespace { .. } => return None,
                };
                names?.get(name).map(|handle| (local.clone(), *handle))
            })
        })
        .collect()
}

/// The links of a unit whose specifiers name the units `resolved` gives, as
/// far as `needing` says which names of each unit need a Localizer.
fn links_of(
    resolved: &BTreeMap<String, String>,
    needing: &BTreeMap<String, BTreeSet<String>>,
) -> Links {
    Links {
        needing: resolved
            .iter()
            .map(|(specifier, unit)| {
                (
                    specifier.clone(),
                    needing.get(unit).cloned().unwrap_or_default(),
                )
            })
            .collect(),
        declarations: BTreeMap::new(),
    }
}

/// The forms the uses of each declaration ask for: text where some use
/// formats it to text, and parts where some use assembles it into DOM
/// nodes. A use choosing among declarations asks each of them for its form,
/// and a declaration no use reads asks for neither.
fn outputs_by_declaration(inventory: &AuthoringInventory) -> BTreeMap<&Occurrence, Outputs> {
    let mut outputs: BTreeMap<&Occurrence, Outputs> = BTreeMap::new();
    for reference in inventory.references() {
        for declaration in reference.declarations() {
            let output = outputs.entry(declaration).or_default();
            match reference.output() {
                ReferenceOutput::Text => output.text = true,
                ReferenceOutput::Parts => output.parts = true,
            }
        }
    }
    outputs
}

/// The line of each of the `requested` locales that `stand_ins` meet
/// requirements of, in their order.
fn fallback_lines(requested: &[String], stand_ins: &[StandIn<TranslationProblem>]) -> Vec<String> {
    requested
        .iter()
        .filter_map(|locale| {
            let shown: Vec<(&str, &TranslationProblem)> = stand_ins
                .iter()
                .filter(|stand_in| stand_in.requirement.locale == *locale)
                .map(|stand_in| (stand_in.definition_locale.as_str(), &stand_in.direct))
                .collect();
            fallback_line(locale, &shown)
        })
        .collect()
}

/// The requirements of `unmet`, in the order of their identities.
fn requirements_of(unmet: Vec<Unmet<TranslationProblem>>) -> Vec<Requirement> {
    let mut requirements: Vec<Requirement> =
        unmet.into_iter().map(|unmet| unmet.requirement).collect();
    requirements.sort();
    requirements
}

/// The failure of a production build that leaves `unmet` requirements: each
/// translation it cannot use, in the order of the places of the messages and
/// then of the requested locales. One that no translation mends, as `Intl`
/// accepts neither its locale nor any that might have stood in, is named
/// alone, once no other is left.
fn unmet_failure(
    unmet: Vec<Unmet<TranslationProblem>>,
    places: &BTreeMap<String, Place>,
) -> BuildFailure {
    let (unusable, refused): (Vec<_>, Vec<_>) = unmet
        .into_iter()
        .partition(|unmet| translation_mends(&unmet.direct, &unmet.tried));
    if let (Some(first), true) = (refused.into_iter().next(), unusable.is_empty()) {
        return BuildFailure::Locale(Box::new(UnusableLocale {
            place: places.get(&first.requirement.intent_id).cloned(),
            intent_id: first.requirement.intent_id,
            definition_locale: first.requirement.locale.clone(),
            locale: first.requirement.locale,
        }));
    }
    let mut unusable: Vec<UnusableTranslation> = unusable
        .into_iter()
        .map(|unmet| UnusableTranslation {
            place: places.get(&unmet.requirement.intent_id).cloned(),
            intent_id: unmet.requirement.intent_id,
            revision: unmet.requirement.revision,
            locale: unmet.requirement.locale,
            problem: unmet.direct,
            tried: unmet.tried,
        })
        .collect();
    // They come in the order of the requested locales, which the sort, being
    // stable, keeps among those of one message.
    unusable.sort_by_key(|translation| {
        let at = translation
            .place
            .as_ref()
            .map(|place| (place.path.clone(), place.line, place.column));
        (at.is_none(), at)
    });
    BuildFailure::Translations(unusable)
}

/// The headline of the translations a build cannot use: how many are
/// missing, stale, and not valid, as one sentence.
fn translations_headline(unusable: &[UnusableTranslation]) -> String {
    let counts = [
        ("missing", "missing"),
        ("stale", "stale"),
        ("invalid", "not valid"),
    ]
    .map(|(state, what)| {
        let count = unusable
            .iter()
            .filter(|translation| translation.problem.as_str() == state)
            .count();
        (count, what)
    });
    let mut parts: Vec<String> = Vec::new();
    for (count, what) in counts.into_iter().filter(|(count, _)| *count > 0) {
        let verb = if count == 1 { "is" } else { "are" };
        if parts.is_empty() {
            parts.push(format!(
                "{} {verb} {what}",
                crate::text::count(count, "translation", "translations")
            ));
        } else {
            parts.push(format!("{count} {verb} {what}"));
        }
    }
    match parts.as_slice() {
        [one] => format!("{one}."),
        [one, two] => format!("{one} and {two}."),
        [one, two, three] => format!("{one}, {two}, and {three}."),
        _ => "No translation is missing.".to_owned(),
    }
}

/// A message outside the execution profile, placed where it is declared.
fn outside(
    places: &BTreeMap<String, Place>,
    message: &Message,
    locale: &str,
    reason: Unsupported,
) -> BuildFailure {
    BuildFailure::Unsupported(Box::new(UnsupportedMessage {
        intent_id: message.intent_id.clone(),
        place: places.get(&message.intent_id).cloned(),
        locale: locale.to_owned(),
        reason,
    }))
}

/// The kinds of each message's parameters, which its source fixes, in the
/// order of its parameters.
fn message_kinds(
    messages: &[Message],
    source_locale: &str,
    places: &BTreeMap<String, Place>,
) -> Result<Vec<Vec<Kind>>, BuildFailure> {
    messages
        .iter()
        .map(|message| {
            source_kinds(&message.source, &message.parameters)
                .map_err(|reason| outside(places, message, source_locale, reason))
        })
        .collect()
}

/// Check that every use choosing among messages can pass the same values
/// to each of them. A use already supplies the names each one requires;
/// a parameter the messages take as different kinds would take a value in
/// one of them that fails in another, whichever the condition picks.
fn alternatives_agree(
    inventory: &AuthoringInventory,
    handles: &BTreeMap<&Occurrence, usize>,
    messages: &[Message],
    kinds: &[Vec<Kind>],
    places: &Places<'_>,
) -> Result<(), BuildFailure> {
    let kinds_of = |declaration: &Occurrence| -> Option<BTreeMap<&str, Kind>> {
        let handle = *handles.get(declaration)?;
        Some(
            messages[handle]
                .parameters
                .iter()
                .map(String::as_str)
                .zip(kinds[handle].iter().copied())
                .collect(),
        )
    };
    for facts in inventory.references() {
        let [first, rest @ ..] = facts.declarations() else {
            continue;
        };
        let Some(expected) = kinds_of(first) else {
            continue;
        };
        for alternative in rest {
            let Some(found) = kinds_of(alternative) else {
                continue;
            };
            let differs = expected.iter().find_map(|(name, kind)| {
                let other = *found.get(name)?;
                (other != *kind).then_some((*name, *kind, other))
            });
            if let Some((name, kind, other)) = differs {
                return Err(BuildFailure::MixedKinds(Box::new(MixedKinds {
                    place: places.of(facts.occurrence()),
                    parameter: name.to_owned(),
                    kinds: [kind, other],
                })));
            }
        }
    }
    Ok(())
}

/// The generated module of each locale. Every definition, the source's and
/// each selected translation, is checked under the execution profile with
/// the kinds its message's source fixes.
fn locale_modules(
    linked: &Linked,
    messages: &[Message],
    kinds: &[Vec<Kind>],
    places: &BTreeMap<String, Place>,
) -> Result<BTreeMap<String, String>, BuildFailure> {
    let mut modules = BTreeMap::new();
    for (locale, definitions) in linked.locales.iter().zip(&linked.definitions) {
        let mut entries = Vec::with_capacity(definitions.len());
        for ((message, definition), kinds) in messages.iter().zip(definitions).zip(kinds) {
            let prepared = prepare_message(&definition.message, &message.parameters, kinds)
                .map_err(|reason| outside(places, message, locale, reason))?;
            entries.push(LocaleMessage {
                prepared,
                parameters: message.parameters.clone(),
                locale: definition.locale.clone(),
                text: message.outputs.text,
                markup: message.outputs.parts.then(|| {
                    markup_names(&message.source)
                        .into_iter()
                        .map(str::to_owned)
                        .collect()
                }),
            });
        }
        let module = emit_locale_module(locale, &entries, SERVICES_MODULE).map_err(|refused| {
            let message = &messages[refused.message];
            BuildFailure::Locale(Box::new(UnusableLocale {
                intent_id: message.intent_id.clone(),
                place: places.get(&message.intent_id).cloned(),
                locale: locale.clone(),
                definition_locale: refused.locale,
            }))
        })?;
        modules.insert(locale.clone(), module);
    }
    Ok(modules)
}

/// A warning for each parameter a selected translation formats with a
/// numeric function while the source leaves it unannotated, since a call may
/// give the parameter text. A definition that stands in for another locale
/// is warned of where it is selected.
fn number_function_warnings(
    linked: &Linked,
    messages: &[Message],
    places: &BTreeMap<String, Place>,
) -> Vec<Warning> {
    let mut warnings = Vec::new();
    for (locale, definitions) in linked.locales.iter().zip(&linked.definitions) {
        for (message, definition) in messages.iter().zip(definitions) {
            if definition.locale != *locale {
                continue;
            }
            // Every linked translation passed this comparison when it was
            // judged; what is left of it is what a call may find.
            let numeric =
                compare_translation(&message.source, &definition.message, &message.parameters)
                    .unwrap_or_default();
            let Some(place) = places.get(&message.intent_id) else {
                continue;
            };
            warnings.extend(numeric.into_iter().map(|name| Warning {
                place: place.clone(),
                reason: format!(
                    "the {locale} translation formats ${name} with a numeric function, which the source leaves unannotated, so a call that gives it text fails in {locale} alone"
                ),
                explained: None,
            }));
        }
    }
    warnings
}

/// Each unit's build by its name: its bytes and the sites its lowering
/// rewrites. A use is numbered in unit and source order.
fn sites_by_unit(
    units: &[CapturedUnit],
    inventory: &AuthoringInventory,
    handles: &BTreeMap<&Occurrence, usize>,
) -> Result<BTreeMap<String, UnitBuild>, BuildFailure> {
    let mut by_unit: BTreeMap<&str, UnitBuild> = units
        .iter()
        .map(|unit| {
            (
                unit.snapshot.unit().as_str(),
                UnitBuild {
                    path: unit.path.clone(),
                    kind: unit.kind,
                    bytes: unit.bytes.clone(),
                    sites: Vec::new(),
                    links: Links::default(),
                    lowered: false,
                },
            )
        })
        .collect();
    let mut push = |occurrence: &Occurrence, site: Site| {
        if let Some(unit) = by_unit.get_mut(occurrence.source().unit().as_str()) {
            unit.sites.push(site);
        }
    };
    let range = |occurrence: &Occurrence| {
        occurrence.range().start() as usize..occurrence.range().end() as usize
    };
    for facts in inventory.declarations() {
        if facts.occurrence().role() == OccurrenceRole::Mf2Declaration {
            let handle = handles[facts.occurrence()];
            push(
                facts.occurrence(),
                Site::Mf2Declaration {
                    range: range(facts.occurrence()),
                    handle,
                },
            );
        }
    }
    let mut references: Vec<_> = inventory.references().iter().collect();
    references.sort_by_key(|facts| {
        (
            facts.occurrence().source().unit().as_str().to_owned(),
            facts.occurrence().range().start(),
        )
    });
    for (use_index, facts) in references.into_iter().enumerate() {
        let assembles = facts.output() == ReferenceOutput::Parts;
        let declaration = match facts.declarations() {
            [declaration] => declaration,
            [] => {
                return Err(BuildFailure::Compile(
                    "a use without a declaration".to_owned(),
                ))
            }
            alternatives => {
                // A use choosing among declarations reads local `mf2`
                // declarations, and its call keeps the choice.
                if !alternatives.iter().all(|alternative| {
                    alternative.role() == OccurrenceRole::Mf2Declaration
                        && handles.contains_key(alternative)
                }) {
                    return Err(BuildFailure::Compile(
                        "a use choosing among other than known mf2 declarations".to_owned(),
                    ));
                }
                push(
                    facts.occurrence(),
                    Site::DeclarationUse {
                        call: range(facts.occurrence()),
                        use_index,
                        assembles,
                    },
                );
                continue;
            }
        };
        let handle = *handles
            .get(declaration)
            .ok_or_else(|| BuildFailure::Compile("a use of an unknown declaration".to_owned()))?;
        let site = match declaration.role() {
            OccurrenceRole::UiLiteral => Site::UiLiteral {
                range: range(declaration),
                handle,
                use_index,
            },
            OccurrenceRole::IntentLiteral => Site::InlineIntent {
                call: range(facts.occurrence()),
                handle,
                use_index,
                assembles,
            },
            _ => Site::DeclarationUse {
                call: range(facts.occurrence()),
                use_index,
                assembles,
            },
        };
        push(facts.occurrence(), site);
    }
    for exclusion in inventory.exclusions() {
        push(
            exclusion.occurrence(),
            Site::Exclusion {
                call: range(exclusion.occurrence()),
            },
        );
    }
    Ok(by_unit
        .into_iter()
        .map(|(name, build)| (name.to_owned(), build))
        .collect())
}

impl Build {
    /// The requested locales, in the configuration's order.
    pub fn locales(&self) -> &[String] {
        &self.locales
    }

    /// The requirements a development build renders as source text, because
    /// no translation is selected for them; always empty in production.
    pub fn untranslated(&self) -> &[Requirement] {
        &self.untranslated
    }

    /// What the build shows in another locale than the one requested, as the
    /// configuration allows: one line for each requested locale that shows
    /// any, in the configuration's order.
    pub fn fallbacks(&self) -> &[String] {
        &self.fallbacks
    }

    /// Where the message of `intent_id` is declared, for a reader.
    pub fn place_of(&self, intent_id: &str) -> Option<&Place> {
        self.places.get(intent_id)
    }

    /// The diagnostics of the analysis that stopped nothing, in reporting
    /// order.
    pub fn warnings(&self) -> &[Warning] {
        &self.warnings
    }

    /// The warnings that fail `intlify status --check`, so a production
    /// build stops at them: those of the configuration, the analysis and the
    /// page that `intlify status` lists, but `fallback_unused`.
    pub fn stopping(&self) -> impl Iterator<Item = &Warning> {
        self.warnings[..self.listed]
            .iter()
            .filter(|warning| warning.stops_a_check())
    }

    /// The warnings a production build goes on with: the others, among them
    /// each one of how a translation formats a parameter.
    pub fn passing(&self) -> impl Iterator<Item = &Warning> {
        let (listed, own) = self.warnings.split_at(self.listed);
        listed
            .iter()
            .filter(|warning| !warning.stops_a_check())
            .chain(own)
    }

    /// Whether the file at `path`, below the project root, is a source unit,
    /// so that the analysis read it.
    pub fn read(&self, path: &str) -> bool {
        self.unit(path).is_some()
    }

    /// Whether the build read the source unit at `path` as `code`.
    pub fn holds(&self, path: &str, code: &str) -> bool {
        self.unit(path)
            .is_some_and(|(_, unit)| unit.bytes == code.as_bytes())
    }

    /// The unit whose file is at `path`, however that is spelled, with its
    /// name.
    fn unit(&self, path: &str) -> Option<(&str, &UnitBuild)> {
        self.units
            .get_key_value(&*composed(path))
            .map(|(name, unit)| (name.as_str(), unit))
    }

    /// The pattern that excludes the file at `path`, below the project root,
    /// from the source units, in the configuration as the build read it.
    pub fn excluded_by(&self, path: &str) -> Option<&Pattern> {
        self.exclude.excluded_by(path)
    }

    /// Whether the project is still as the build read it, as
    /// [`Self::unchanged`] checks, and so is the page.
    pub fn is_current(&self, config: &ProjectConfig) -> bool {
        self.page == read_page(&config.root) && self.unchanged(config).is_ok()
    }

    /// Check that the project is still as the build read it, `config` being
    /// its configuration as it is now. The files are read again, and nothing
    /// is analyzed.
    ///
    /// # Errors
    ///
    /// Returns [`BuildFailure::Changed`], naming the first part that is no
    /// longer what the build read, and the failure to read a part that
    /// cannot be read any more.
    pub fn unchanged(&self, config: &ProjectConfig) -> Result<(), BuildFailure> {
        let units = capture_sources(
            &config.root,
            &config.owner,
            &CAPTURE_LIMITS,
            &config.exclude,
        )
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Capture(failure)))?;
        let store = Store::read_files(&store_dir(&config.root), &config.requested_locales)
            .map_err(BuildFailure::Store)?;
        let dir = state_dir(&config.root);
        let registry = state_digest(&dir, &STATE_LIMITS)
            .map_err(IdentityFailure::State)
            .and_then(|digest| digest.ok_or(IdentityFailure::Uninitialized(dir)))
            .map_err(BuildFailure::Identity)?;
        release::basis_of(config, &registry, &units, &store)
            .map_err(BuildFailure::Release)?
            .changed_from(&self.basis)
            .map_or(Ok(()), |part| Err(BuildFailure::Changed(part)))
    }

    /// What the outputs of a production build carry and its manifest
    /// records; `None` for a development build.
    pub fn release(&self) -> Option<&Release> {
        self.release.as_ref()
    }

    /// The lowered code of the unit at `path`, when it uses the intrinsics
    /// or imports them; `None` for a unit that does neither, or a path that
    /// is no unit. In a development build, a unit records each value that
    /// `noIntent()` keeps. `code` is the build tool's code of the unit; the build
    /// was prepared from the unit's file, so code that differs from it is
    /// refused as stale rather than lowered against messages it does not
    /// have.
    pub fn transform(&self, path: &str, code: &str) -> Result<Option<String>, BuildFailure> {
        self.lowered(path, code, Some(PASSED_MODULE))
    }

    /// The lowered code of the unit at `path`, as [`Self::transform`] gives
    /// it, for a script that is no module, such as the worker a page starts
    /// without `type: 'module'`: it records nothing in a development build,
    /// since it cannot import what records.
    pub fn transform_script(&self, path: &str, code: &str) -> Result<Option<String>, BuildFailure> {
        self.lowered(path, code, None)
    }

    /// The lowered code of the unit at `path`, recording through the module
    /// `record` in a development build.
    fn lowered(
        &self,
        path: &str,
        code: &str,
        record: Option<&str>,
    ) -> Result<Option<String>, BuildFailure> {
        let Some((name, unit)) = self.unit(path) else {
            return Ok(None);
        };
        if unit.bytes != code.as_bytes() {
            return Err(BuildFailure::Stale(path.to_owned()));
        }
        let source_type = unit.kind.grammar().source_type();
        let modules = [INTRINSICS_MODULE, DOM_INTRINSICS_MODULE];
        if !unit.lowered
            && !modules
                .iter()
                .any(|module| imports_values_from(code, source_type, module))
        {
            return Ok(None);
        }
        match (&self.release, record) {
            (Some(release), _) => lower_module_for_release(
                code,
                source_type,
                &modules,
                &unit.sites,
                &unit.links,
                Admission {
                    release: &release.link,
                    unit: name,
                },
            ),
            (None, Some(record)) => lower_module_recording(
                code,
                source_type,
                &modules,
                &unit.sites,
                &unit.links,
                record,
            ),
            (None, None) => lower_module(code, source_type, &modules, &unit.sites, &unit.links),
        }
        .map(Some)
        .map_err(|failure| refused(&unit.path, code, failure))
    }

    /// The generated module of `locale`.
    pub fn locale_module(&self, locale: &str) -> Option<&str> {
        self.modules.get(locale).map(String::as_str)
    }

    /// The module listing each locale's module, for the runtime to load,
    /// what a Localizer does with a value failure unless the application
    /// says: a development build throws it, and a production build reports
    /// it and shows the fallback value, and the link identity every module
    /// of a production build carries, `null` in a development build, whose
    /// modules carry none. A development build records the text of each
    /// message as a locale's module gives it.
    pub fn catalog_module(&self) -> String {
        let (errors, import, loaded) = match self.mode {
            Mode::Development => (
                "throw",
                format!("import {{ recorded }} from \"{PASSED_MODULE}\"\n"),
                ".then(recorded)",
            ),
            Mode::Production => ("report", String::new(), ""),
        };
        let release = self.release.as_ref().map_or_else(
            || "null".to_owned(),
            |release| serde_json::to_string(&release.link).expect("a string serializes"),
        );
        let mut out = format!(
            "// Generated by intlify. Do not edit.\n{import}export const errors = \"{errors}\"\nexport const release = {release}\nexport const locales = {{\n"
        );
        for locale in &self.locales {
            let name = serde_json::to_string(locale).expect("a string serializes");
            let module = serde_json::to_string(&format!("{LOCALE_MODULE}{locale}"))
                .expect("a string serializes");
            let _ = writeln!(out, "  {name}: () => import({module}){loaded},");
        }
        out.push_str("}\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use crate::test_support::CONFIG;
    use std::fs;

    use intlify_execution::Kind;
    use intlify_local_host::host::StateFailure;

    use super::*;
    use crate::config::read_config;
    use crate::identity::{init, update};
    use crate::kept::KeptBy;

    const APP: &str = concat!(
        "import { intent, mf2, noIntent } from 'intlify'\n",
        "\n",
        "const greeting = mf2`Hello {$name}!`\n",
        "\n",
        "export function render(name: string): void {\n",
        "  const save = document.querySelector('#save')!\n",
        "  const heading = document.querySelector('#heading')!\n",
        "  const first = document.querySelector('#first')!\n",
        "  const brand = document.querySelector('#brand')!\n",
        "  save.textContent = 'Save'\n",
        "  heading.textContent = intent('Welcome')\n",
        "  first.textContent = intent(greeting, { name })\n",
        "  brand.textContent = noIntent('Intlify', 'Product name')\n",
        "}\n",
    );

    const MAIN: &str =
        "import { createLocalizer } from 'intlify/runtime'\nexport const ready = createLocalizer\n";

    /// A TypeScript unit of `source`, whose sites are found by the text
    /// each spells: an `mf2` tag, or an `intent()` call naming a
    /// declaration.
    fn script(source: &str, tags: &[&str], uses: &[&str]) -> UnitBuild {
        let at = |needle: &str| {
            let start = source.find(needle).expect("the needle is in the source");
            start..start + needle.len()
        };
        let mut sites: Vec<Site> = tags
            .iter()
            .enumerate()
            .map(|(handle, tag)| Site::Mf2Declaration {
                range: at(tag),
                handle,
            })
            .collect();
        sites.extend(
            uses.iter()
                .enumerate()
                .map(|(use_index, call)| Site::DeclarationUse {
                    call: at(call),
                    use_index,
                    assembles: false,
                }),
        );
        UnitBuild {
            path: "src/unit.ts".to_owned(),
            kind: UnitKind::Script(intlify_authoring_js::Grammar::TsModule),
            bytes: source.as_bytes().to_vec(),
            sites,
            links: Links::default(),
            lowered: false,
        }
    }

    fn linked(units: &[(&str, UnitBuild)]) -> BTreeMap<String, UnitBuild> {
        let mut units: BTreeMap<String, UnitBuild> = units
            .iter()
            .map(|(path, unit)| ((*path).to_owned(), unit.clone()))
            .collect();
        link_units(&mut units).unwrap();
        units
    }

    fn needing(units: &BTreeMap<String, UnitBuild>, path: &str, specifier: &str) -> Vec<String> {
        units[path].links.needing[specifier]
            .iter()
            .cloned()
            .collect()
    }

    const INBOX: &str = "const unread = mf2`{$n} unread`\n\
                         export function unreadLabel(n: number) { return intent(unread, { n }) }\n\
                         export const LIMIT = 99\n";

    #[test]
    fn a_helper_that_formats_in_another_unit_may_write_a_proven_sink() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/labels.ts"),
            "import { intent } from 'intlify'\nexport function title(): string {\n  return intent('Title')\n}\nexport const labels = { save: intent('Save') }\n",
        )
        .unwrap();
        let page = "import { title, labels } from './labels'\n\
                    export function show(): void {\n  \
                    const heading = document.querySelector('#heading')!\n  \
                    heading.textContent = title()\n  \
                    heading.title = labels.save\n}\n";
        fs::write(dir.path().join("src/page.ts"), page).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let lowered = build.transform("src/page.ts", page).unwrap().unwrap();
        assert!(
            lowered.contains("heading.textContent = (0, binding.instanceOf(unit).title)()"),
            "{lowered}"
        );
        assert!(lowered.contains("heading.title = (0, binding.instanceOf(unit).labels).save"));
        // A value the build cannot trace still stops it.
        let other = page.replace("title()", "String(title)");
        fs::write(dir.path().join("src/page.ts"), &other).unwrap();
        let failure = update(&config).unwrap_err().to_string();
        assert!(failure.contains("sink-value-dynamic"), "{failure}");
    }

    #[test]
    fn a_unit_may_use_a_declaration_another_unit_exports() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/messages.ts"),
            "import { mf2 } from 'intlify'\nexport const welcome = mf2`Welcome, {$name}!`\n",
        )
        .unwrap();
        let page = "import { intent } from 'intlify'\n\
                    import { welcome } from './messages'\n\
                    export function show(name: string): void {\n  \
                    const heading = document.querySelector('#heading')!\n  \
                    heading.textContent = intent(welcome, { name })\n  \
                    heading.title = intent(welcome, { name: 'Ada' })\n}\n";
        fs::write(dir.path().join("src/page.ts"), page).unwrap();
        update(&config).unwrap();
        // The two uses name the one declaration.
        let messages = source_messages(&config).unwrap();
        let welcome: Vec<_> = messages
            .iter()
            .filter(|message| message.mf2_source == "Welcome, {$name}!")
            .collect();
        assert_eq!(welcome.len(), 1);
        // A unit that passes the declaration on names the same one.
        fs::write(
            dir.path().join("src/index.ts"),
            "export { welcome as hi } from './messages'\n",
        )
        .unwrap();
        let passing = "import { intent } from 'intlify'\n\
                       import { hi } from './index'\n\
                       export function greet(name: string): string {\n  \
                       return intent(hi, { name })\n}\n";
        fs::write(dir.path().join("src/passing.ts"), passing).unwrap();
        update(&config).unwrap();
        let build = prepare_for(&config, Mode::Development).unwrap();
        let lowered = build.transform("src/page.ts", page).unwrap().unwrap();
        // The importing factory binds the declaration to its handle.
        assert!(lowered.starts_with("import './messages'\n"), "{lowered}");
        let bound = lowered
            .lines()
            .find(|line| line.starts_with("  const welcome = handles["))
            .unwrap_or_else(|| panic!("{lowered}"))
            .to_owned();
        assert!(
            lowered.contains("heading.textContent = format(welcome, "),
            "{lowered}"
        );
        let passed = build.transform("src/passing.ts", passing).unwrap().unwrap();
        assert!(
            passed.contains(&bound.replace("const welcome", "const hi")),
            "{passed}"
        );
        // A parameter the declaration does not take stops the update at the
        // use.
        let other = page.replace(
            "intent(welcome, { name })",
            "intent(welcome, { nom: name })",
        );
        fs::write(dir.path().join("src/page.ts"), &other).unwrap();
        let failure = update(&config).unwrap_err().to_string();
        assert!(failure.contains("src/page.ts:5:"), "{failure}");
    }

    #[test]
    fn an_assembling_use_may_take_a_mapping_another_unit_exports() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/elements.ts"),
            "export const elements = {\n  link: () => document.createElement('a'),\n}\n",
        )
        .unwrap();
        let help = "import { mf2 } from 'intlify'\n\
                    import { intentNodes } from 'intlify/dom'\n\
                    import { elements } from './elements'\n\
                    const guide = mf2`Read the {#link}guide{/link}.`\n\
                    export function show(): void {\n  \
                    document.body.append(intentNodes(guide, elements))\n}\n";
        fs::write(dir.path().join("src/help.ts"), help).unwrap();
        update(&config).unwrap();
        let build = prepare_for(&config, Mode::Development).unwrap();
        let lowered = build.transform("src/help.ts", help).unwrap().unwrap();
        // The object needs no Localizer, so the import stays as written.
        assert!(
            lowered.starts_with("import { elements } from './elements'\n"),
            "{lowered}"
        );
        assert!(
            lowered.contains("document.body.append(nodes(guide, "),
            "{lowered}"
        );
        // A write in a unit that only imports the object stops the update
        // there.
        fs::write(
            dir.path().join("src/other.ts"),
            "import { elements } from './elements'\nexport function reset(): void {\n  delete elements.link\n}\n",
        )
        .unwrap();
        let failure = update(&config).unwrap_err().to_string();
        assert!(failure.contains("src/other.ts:3:"), "{failure}");
        assert!(failure.contains("elements-written"), "{failure}");
    }

    #[test]
    fn a_table_imported_from_another_unit_may_not_be_written() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/labels.ts"),
            "import { intent } from 'intlify'\nexport const labels = { save: intent('Save') }\n",
        )
        .unwrap();
        let page = "import { labels } from './labels'\n\
                    export function show(): void {\n  \
                    const heading = document.querySelector('#heading')!\n  \
                    heading.title = labels.save\n}\n";
        fs::write(dir.path().join("src/page.ts"), page).unwrap();
        update(&config).unwrap();
        // The build checked the values the table holds, which a write of one
        // of its properties would replace.
        for write in [
            "labels.save = 'Saved'",
            "delete labels.save",
            "Object.assign(labels, { save: 'Saved' })",
        ] {
            let written = page.replace("}\n", &format!("  {write}\n}}\n"));
            fs::write(dir.path().join("src/page.ts"), &written).unwrap();
            let failure = update(&config).unwrap_err().to_string();
            assert!(failure.contains("table-written"), "{write}: {failure}");
        }
    }

    #[test]
    fn a_table_put_in_an_object_of_another_unit_stops_where_it_is_put() {
        let (dir, config) = project(APP);
        let write = |name: &str, text: &str| {
            fs::write(dir.path().join("src").join(name), text).unwrap();
        };
        write(
            "labels.ts",
            "import { intent } from 'intlify'\nexport const labels = { save: intent('Save') }\n",
        );
        write(
            "cache.ts",
            "export const cache: Record<string, any> = {}\nexport function rename(value: string): void {\n  \
             cache.labels.save = value\n}\n",
        );
        let fill = "import { cache } from './cache'\nimport { labels } from './labels'\n\
                    export function fill(): void {\n  cache.labels ??= labels\n}\n";
        write("fill.ts", fill);
        let failure = update(&config).unwrap_err().to_string();
        assert!(failure.contains("table-stored"), "{failure}");
        assert!(failure.contains("src/fill.ts:4:20"), "{failure}");
        // No code can change the text through a copy.
        write(
            "fill.ts",
            &fill.replace("??= labels", "??= structuredClone(labels)"),
        );
        update(&config).unwrap();
    }

    /// A unit of `source` whose `mf2` tags are declarations at the handles
    /// they are listed with.
    fn declaring(source: &str, tags: &[(&str, usize)]) -> UnitBuild {
        let mut unit = script(source, &[], &[]);
        unit.sites = tags
            .iter()
            .map(|(tag, handle)| {
                let start = source.find(tag).expect("the tag is in the source");
                Site::Mf2Declaration {
                    range: start..start + tag.len(),
                    handle: *handle,
                }
            })
            .collect();
        unit
    }

    /// The handle each import of the unit at `path` binds, by local name.
    fn bound(units: &BTreeMap<String, UnitBuild>, path: &str) -> Vec<(String, usize)> {
        units[path]
            .links
            .declarations
            .iter()
            .map(|(local, handle)| (local.clone(), *handle))
            .collect()
    }

    const DECLARED: &str = "export const greeting = mf2`Hello {$name}!`\n\
                            export const farewell = mf2`Bye`\n\
                            const thanks = mf2`Thanks`\n\
                            export default thanks\n";

    fn declared() -> UnitBuild {
        declaring(
            DECLARED,
            &[
                ("mf2`Hello {$name}!`", 3),
                ("mf2`Bye`", 4),
                ("mf2`Thanks`", 5),
            ],
        )
    }

    #[test]
    fn an_import_binds_the_handle_of_the_declaration_it_names() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/page.ts",
                script(
                    "import thanks, { greeting as hi } from './messages'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            bound(&units, "src/page.ts"),
            [("hi".to_owned(), 3), ("thanks".to_owned(), 5)]
        );
    }

    #[test]
    fn a_declaration_passed_on_by_another_unit_keeps_its_handle() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "import { greeting } from './messages'\nexport { greeting as hello }\nexport * from './messages'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { hello, farewell } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            bound(&units, "src/page.ts"),
            [("farewell".to_owned(), 4), ("hello".to_owned(), 3)]
        );
    }

    #[test]
    fn export_all_passes_on_neither_the_default_nor_a_declaration_the_unit_makes_itself() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                // The unit's own export comes first, as an export list does.
                declaring(
                    "const farewell = mf2`Later`\nexport { farewell }\nexport * from './messages'\n",
                    &[("mf2`Later`", 6)],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { farewell, default as other } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("farewell".to_owned(), 6)]);
    }

    #[test]
    fn a_name_a_unit_exports_itself_shadows_export_all_whatever_it_holds() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "export const greeting = 'plain'\nexport * as farewell from './messages'\nexport * from './messages'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script(
                    "import { greeting, farewell } from './index'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        // Neither the plain greeting nor the namespace is a declaration.
        assert!(bound(&units, "src/page.ts").is_empty());
    }

    /// A unit that declares one `mf2` message, `text`, as `msg`, with
    /// `handle`.
    fn message(text: &str, handle: usize) -> UnitBuild {
        let source = format!("export const msg = mf2`{text}`\n");
        let tag = format!("mf2`{text}`");
        declaring(&source, &[(tag.as_str(), handle)])
    }

    #[test]
    fn export_all_that_passes_on_two_declarations_by_one_name_binds_neither() {
        let units = linked(&[
            ("src/x.ts", message("X", 1)),
            ("src/y.ts", message("Y", 2)),
            (
                "src/index.ts",
                script("export * from './x'\nexport * from './y'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script(
                    "import { msg } from './index'\nimport { msg as fromX } from './x'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("fromX".to_owned(), 1)]);
    }

    #[test]
    fn export_all_that_reaches_one_declaration_two_ways_binds_it() {
        let units = linked(&[
            ("src/x.ts", message("X", 1)),
            ("src/y.ts", script("export * from './x'\n", &[], &[])),
            (
                "src/index.ts",
                script("export * from './x'\nexport * from './y'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script("import { msg } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("msg".to_owned(), 1)]);
    }

    #[test]
    fn export_all_that_reaches_one_declaration_by_two_names_binds_it() {
        let x = declaring(
            "export const msg = mf2`X`\nexport { msg as other }\n",
            &[("mf2`X`", 1)],
        );
        let units = linked(&[
            ("src/x.ts", x),
            (
                "src/y.ts",
                script("export { other as msg } from './x'\n", &[], &[]),
            ),
            ("src/z.ts", script("export * from './x'\n", &[], &[])),
            (
                "src/index.ts",
                script("export * from './y'\nexport * from './z'\n", &[], &[]),
            ),
            (
                "src/page.ts",
                script("import { msg } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("msg".to_owned(), 1)]);
    }

    #[test]
    fn a_default_import_passed_on_by_an_export_list_keeps_its_handle() {
        let units = linked(&[
            ("src/messages.ts", declared()),
            (
                "src/index.ts",
                script(
                    "import thanks from './messages'\nexport { thanks }\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/page.ts",
                script("import { thanks } from './index'\n", &[], &[]),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("thanks".to_owned(), 5)]);
    }

    #[test]
    fn units_whose_export_all_forms_a_cycle_over_one_name_link() {
        let units = linked(&[
            (
                "src/a.ts",
                script(
                    "export * from './b'\nexport * from './d'\nexport const ok = 1\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/b.ts",
                script("export * from './c'\nexport * from './e'\n", &[], &[]),
            ),
            (
                "src/c.ts",
                script("export * from './a'\nexport * from './f'\n", &[], &[]),
            ),
            ("src/d.ts", message("D", 1)),
            ("src/e.ts", message("E", 2)),
            ("src/f.ts", message("F", 3)),
            (
                "src/page.ts",
                script(
                    "import { ok, msg } from './a'\nimport { msg as own } from './d'\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(bound(&units, "src/page.ts"), [("own".to_owned(), 1)]);
    }

    #[test]
    fn a_need_for_a_localizer_follows_the_imports_between_units() {
        let units = linked(&[
            (
                "src/inbox.ts",
                script(INBOX, &["mf2`{$n} unread`"], &["intent(unread, { n })"]),
            ),
            (
                "src/app.ts",
                script(
                    "import { unreadLabel, LIMIT } from './inbox'\n\
                     export class App { render() { return unreadLabel(LIMIT) } }\n\
                     export const size = LIMIT\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/main.ts",
                script("import * as app from './app'\nconsole.log(app)\n", &[], &[]),
            ),
            (
                "src/clamp.ts",
                script("export function clamp(n: number) { return n }\n", &[], &[]),
            ),
        ]);
        assert_eq!(needing(&units, "src/app.ts", "./inbox"), ["unreadLabel"]);
        assert_eq!(needing(&units, "src/main.ts", "./app"), ["App"]);
        // Each unit that has a site, or imports from one with such names, is
        // rewritten; one that does neither is left as it is.
        assert!(units["src/inbox.ts"].lowered);
        assert!(units["src/app.ts"].lowered);
        assert!(units["src/main.ts"].lowered);
        assert!(!units["src/clamp.ts"].lowered);
    }

    #[test]
    fn a_need_settles_across_imports_that_form_a_cycle() {
        let units = linked(&[
            (
                "src/a.ts",
                script(
                    "import { f } from './b'\n\
                     const message = mf2`Hi`\n\
                     export function g() { return intent(message) }\n\
                     export function h() { return f() }\n",
                    &["mf2`Hi`"],
                    &["intent(message)"],
                ),
            ),
            (
                "src/b.ts",
                script(
                    "import { g } from './a'\nexport function f() { return g() }\nexport function k() { return 1 }\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(needing(&units, "src/b.ts", "./a"), ["g", "h"]);
        assert_eq!(needing(&units, "src/a.ts", "./b"), ["f"]);
    }

    #[test]
    fn re_exports_pass_a_need_on() {
        let units = linked(&[
            ("src/inbox.ts", script(INBOX, &["mf2`{$n} unread`"], &["intent(unread, { n })"])),
            (
                "src/index.ts",
                script(
                    "export { unreadLabel as label, LIMIT } from './inbox'\nexport * from './inbox'\n",
                    &[],
                    &[],
                ),
            ),
            (
                "src/app.ts",
                script(
                    "import { label, unreadLabel, LIMIT } from './index'\nexport function show() { return [label, unreadLabel, LIMIT] }\n",
                    &[],
                    &[],
                ),
            ),
        ]);
        assert_eq!(
            needing(&units, "src/app.ts", "./index"),
            ["label", "unreadLabel"]
        );
        assert!(units["src/index.ts"].lowered);
        assert!(units["src/app.ts"].lowered);
    }

    #[test]
    fn a_specifier_that_names_no_unit_gives_no_need() {
        let units = linked(&[(
            "src/app.ts",
            script(
                "import { debounce } from 'lodash'\nimport { tool } from './missing'\nexport function run() { return debounce(tool) }\n",
                &[],
                &[],
            ),
        )]);
        assert!(units["src/app.ts"].links.needing.is_empty());
        assert!(!units["src/app.ts"].lowered);
    }

    #[test]
    fn a_unit_without_a_declaration_changed_beyond_one_edit_stops_no_build() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/main.ts"),
            format!("{}{MAIN}", "// filler\n".repeat(5000)),
        )
        .unwrap();
        let build = prepare_for(&config, Mode::Production).unwrap();
        assert!(build.locale_module("en").is_some());
    }

    #[test]
    fn a_registry_merged_file_by_file_stops_a_build_as_it_stops_an_update() {
        let (dir, config) = project(APP);
        let artifacts = dir.path().join(".intlify/registry/artifacts");
        for file in ["registry.json", "update.json"] {
            // One file as another branch has it, the others as this one does.
            let before = fs::read(artifacts.join(file)).unwrap();
            let app = fs::read_to_string(dir.path().join("src/app.ts")).unwrap();
            fs::write(
                dir.path().join("src/app.ts"),
                app.replace("'Save'", "'Save it'"),
            )
            .unwrap();
            update(&config).unwrap();
            let after = fs::read(artifacts.join(file)).unwrap();
            fs::write(artifacts.join(file), &before).unwrap();
            let merged = IdentityFailure::State(StateFailure::Unreadable(
                artifacts.join(file),
                "not what current.json names",
            ));
            assert_eq!(update(&config).unwrap_err(), merged);
            assert_eq!(
                prepare_for(&config, Mode::Development).unwrap_err(),
                BuildFailure::Identity(merged)
            );
            fs::write(artifacts.join(file), &after).unwrap();
            fs::write(dir.path().join("src/app.ts"), app).unwrap();
            update(&config).unwrap();
        }
    }

    #[test]
    fn only_a_registry_of_several_updates_is_told_as_a_merged_one() {
        use intlify_authoring_identity::{EditSetFailure, IdentityLimitKind, TransitionFailure};
        for evidence in [
            ContinuityFailure::Transition(TransitionFailure::BaseMismatch),
            ContinuityFailure::PreviousMismatch,
            ContinuityFailure::EditSet(EditSetFailure::UnitNotNew),
        ] {
            assert_eq!(
                uncompiled(CompileFailure::Evidence(evidence)),
                BuildFailure::Identity(IdentityFailure::Restore(RestoreFailure::Step))
            );
        }
        let bound =
            CompileFailure::Evidence(ContinuityFailure::Limit(IdentityLimitKind::Replacements));
        assert_eq!(uncompiled(bound.clone()), BuildFailure::Compilation(bound));
    }

    #[test]
    fn a_build_keeps_the_warnings_of_its_analysis() {
        let app = APP.replace(
            "  save.textContent = 'Save'\n",
            "  save.textContent = 'Save'\n  save.title = intent('Read the {#b}docs{/b}')\n",
        );
        let (_dir, config) = project(&app);
        let build = prepare_for(&config, Mode::Production).unwrap();
        let warnings: Vec<(String, &str)> = build
            .warnings()
            .iter()
            .map(|warning| (warning.place.to_string(), warning.reason.as_str()))
            .collect();
        assert_eq!(
            warnings,
            [(
                "src/app.ts:11:23  'Read the {#b}docs{/b}'".to_owned(),
                "markup-not-assembled"
            )]
        );
        // As it fails a check, it stops a production build.
        assert!(build.stopping().eq(build.warnings()));
        assert_eq!(build.passing().count(), 0);
        assert!(build.transform("src/app.ts", &app).unwrap().is_some());
    }

    fn project(app: &str) -> (tempfile::TempDir, ProjectConfig) {
        project_in(CONFIG, app)
    }

    /// A project of `config` whose application unit is `app`, with its
    /// identity registry up to date.
    fn project_in(config: &str, app: &str) -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), config).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/app.ts"), app).unwrap();
        fs::write(dir.path().join("src/main.ts"), MAIN).unwrap();
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        init(&config).unwrap();
        update(&config).unwrap();
        (dir, config)
    }

    fn handle_of(module: &str, text: &str) -> usize {
        let line = module
            .lines()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text} in {module}"));
        // `function messageN(slots, context) {` is the line before.
        let header = module.lines().nth(line - 1).unwrap();
        header["function message".len()..header.find('(').unwrap()]
            .parse()
            .unwrap()
    }

    #[test]
    fn a_build_lowers_the_application_and_generates_each_locale() {
        let (dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        assert_eq!(build.locales(), ["en"]);
        let module = build.locale_module("en").unwrap();
        assert!(module.contains("export const locale = \"en\""));
        assert!(module.contains(
            "return \"Hello \" + \"\\u2068\" + shown(number0, input(slots, 0, context), 0, \"{$name}\", context) + \"\\u2069\" + \"!\""
        ));
        let save = handle_of(module, "return \"Save\"");
        let welcome = handle_of(module, "return \"Welcome\"");
        let greeting = handle_of(module, "return \"Hello \"");

        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(!lowered.contains("from 'intlify'"));
        assert!(lowered.starts_with("export function createApplication(binding) {"));
        assert!(lowered.contains(&format!("const greeting = handles[{greeting}]")));
        assert!(lowered.contains(&format!("save.textContent = format(handles[{save}], 0)")));
        assert!(lowered.contains(&format!(
            "heading.textContent = format(handles[{welcome}], 1)"
        )));
        assert!(lowered.contains("first.textContent = format(greeting, 2, { name })"));
        assert!(lowered.contains("brand.textContent = ('Intlify')"));
        assert!(lowered.trim_end().ends_with("return { render }\n}"));
        // A unit without intrinsics is left as it is.
        assert_eq!(build.transform("src/main.ts", MAIN).unwrap(), None);
        assert_eq!(build.transform("vite.config.ts", "").unwrap(), None);
        assert!(build
            .catalog_module()
            .contains("\"en\": () => import(\"virtual:intlify/locale/en\")"));

        // Nothing was written.
        assert!(dir.path().join(".intlify/registry/current.json").exists());
    }

    #[test]
    fn a_message_in_markup_is_lowered_in_its_place() {
        let app = APP.replace(
            "  save.textContent = 'Save'\n",
            concat!(
                "  save.innerHTML = `<b title=\"${intent('Keep it')}\">${intent('Save')}</b>`\n",
                "  save.innerHTML += noIntent(`<i>${intent('Hi {$name}', { name })}</i> ${name}`, 'A name')\n",
            ),
        );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let handle = |text: &str| handle_of(module, &format!("return \"{text}"));
        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        for expected in [
            format!(
                "save.innerHTML = `<b title=\"${{format(handles[{}], 0)}}\">${{format(handles[{}], 1)}}</b>`",
                handle("Keep it"),
                handle("Save"),
            ),
            format!(
                "save.innerHTML += (`<i>${{format(handles[{}], 2, {{ name }})}}</i> ${{name}}`)",
                handle("Hi "),
            ),
        ] {
            assert!(lowered.contains(&expected), "{expected}\n{lowered}");
        }
    }

    #[test]
    fn a_text_an_element_of_markup_keeps_is_listed_with_what_else_is_kept() {
        let app = APP.replace(
            "  save.textContent = 'Save'\n",
            "  save.innerHTML = '<b translate=\"no\">Acme</b>'\n",
        );
        let (dir, config) = project(&app);
        fs::write(
            dir.path().join(crate::html::PAGE),
            "<title translate=\"no\">Mail</title>\n",
        )
        .unwrap();
        let kept: Vec<(KeptBy, String)> = listed(&config)
            .unwrap()
            .kept
            .iter()
            .map(|kept| (kept.by, kept.place.to_string()))
            .collect();
        assert_eq!(
            kept,
            [
                (
                    KeptBy::NoIntent,
                    "src/app.ts:13:23  noIntent('Intlify', 'Product name')".to_owned()
                ),
                (KeptBy::Translate, "src/app.ts:10:39  Acme".to_owned()),
                (KeptBy::Translate, "index.html:1:23  'Mail'".to_owned()),
            ]
        );
    }

    #[test]
    fn a_choice_by_state_is_lowered_with_its_condition_kept() {
        let app = APP
            .replace(
                "const greeting = mf2`Hello {$name}!`\n",
                "const greeting = mf2`Hello {$name}!`\nconst farewell = mf2`Bye {$name}!`\n",
            )
            .replace(
                "export function render(name: string): void {\n",
                "export function render(name: string, pending = false): void {\n",
            )
            .replace(
                "  save.textContent = 'Save'\n",
                "  save.textContent = pending ? 'Saving' : 'Save'\n",
            )
            .replace(
                "intent(greeting, { name })",
                "intent(pending ? greeting : farewell, { name })",
            );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let saving = handle_of(module, "return \"Saving\"");
        let save = handle_of(module, "return \"Save\"");
        let farewell = handle_of(module, "return \"Bye \"");

        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        // Each literal branch is replaced where it is written.
        assert!(lowered.contains(&format!(
            "save.textContent = pending ? format(handles[{saving}], 0) : format(handles[{save}], 1)"
        )));
        assert!(lowered.contains(&format!("const farewell = handles[{farewell}]")));
        // The choice stays application code, read when the call runs.
        assert!(lowered
            .contains("first.textContent = format(pending ? greeting : farewell, 3, { name })"));
    }

    #[test]
    fn a_problem_in_the_sources_is_reported_before_missing_translations() {
        let with_ja = |app: &str| {
            let (dir, _config) = project(app);
            let path = dir.path().join("intlify.config.json");
            fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
            let config = read_config(&path, None).unwrap();
            (dir, config)
        };
        // Nothing is translated into ja.
        let (_dir, config) = with_ja(APP);
        assert!(matches!(
            prepare(&config),
            Err(BuildFailure::Translations(..))
        ));
        // When the greeting is outside the profile as well, that comes first:
        // translating it now would only have to be done again.
        let (_dir, config) =
            with_ja(&APP.replace("Hello {$name}!", "Hello {$name :unit unit=meter}!"));
        assert!(matches!(
            prepare(&config),
            Err(BuildFailure::Unsupported(message)) if message.locale == "en"
        ));
    }

    #[test]
    fn attribute_literals_are_lowered_where_they_are_written() {
        let app = APP.replace(
            "  save.textContent = 'Save'\n",
            "  save.textContent = 'Save'\n  save.title = 'Save the draft'\n  \
             save.setAttribute('aria-label', 'Save now')\n",
        );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let title = handle_of(module, "return \"Save the draft\"");
        let label = handle_of(module, "return \"Save now\"");

        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        assert!(lowered.contains(&format!("save.title = format(handles[{title}], 1)")));
        assert!(lowered.contains(&format!(
            "save.setAttribute('aria-label', format(handles[{label}], 2))"
        )));
    }

    #[test]
    fn a_choice_among_messages_that_take_a_parameter_differently_stops_the_build() {
        let app = APP
            .replace(
                "const greeting = mf2`Hello {$name}!`\n",
                "const greeting = mf2`Hello {$name}!`\nconst count = mf2`{$name :number} left`\n",
            )
            .replace(
                "intent(greeting, { name })",
                "intent(name ? greeting : count, { name })",
            );
        let (_dir, config) = project(&app);
        let failure = prepare(&config).unwrap_err();
        let place = failure.place().expect("the failure is placed");
        assert_eq!((place.path.as_str(), place.line), ("src/app.ts", 13));
        assert_eq!(
            failure.to_string(),
            "a use cannot be built:\n  src/app.ts:13:23  intent(name ? greeting : count, { name }): \
             $name takes text or a number in one message it may show and a number in another; \
             annotate it alike in each"
        );
    }

    #[test]
    fn a_choice_between_an_amount_and_a_percent_names_the_kinds_they_take() {
        let app = APP
            .replace(
                "const greeting = mf2`Hello {$name}!`\n",
                "const greeting = mf2`Hello {$name :currency}!`\nconst share = mf2`{$name :percent} off`\n",
            )
            .replace(
                "intent(greeting, { name })",
                "intent(name ? greeting : share, { name })",
            );
        let (_dir, config) = project(&app);
        let failure = prepare(&config).unwrap_err();
        assert!(
            failure.to_string().ends_with(
                "$name takes an amount in one message it may show and a number in another; \
                 annotate it alike in each"
            ),
            "{failure}"
        );
    }

    #[test]
    fn a_choice_between_a_parameter_left_unannotated_and_one_formatted_as_text_stops_the_build() {
        let app = APP
            .replace(
                "const greeting = mf2`Hello {$name}!`\n",
                "const greeting = mf2`Hello {$name}!`\nconst label = mf2`{$name :string} here`\n",
            )
            .replace(
                "intent(greeting, { name })",
                "intent(name ? label : greeting, { name })",
            );
        let (_dir, config) = project(&app);
        let failure = prepare(&config).unwrap_err();
        assert!(
            failure.to_string().ends_with(
                "$name takes text or a number in one message it may show and text in another; \
                 annotate it alike in each"
            ),
            "{failure}"
        );
    }

    #[test]
    fn a_choice_among_messages_that_take_a_parameter_alike_builds() {
        // `:number` and `:integer` both take a number.
        let app = APP
            .replace(
                "const greeting = mf2`Hello {$name}!`\n",
                "const greeting = mf2`Hello {$name :number}!`\nconst count = mf2`{$name :integer} left`\n",
            )
            .replace(
                "intent(greeting, { name })",
                "intent(name ? greeting : count, { name })",
            );
        let (_dir, config) = project(&app);
        assert!(prepare(&config).is_ok());
    }

    #[test]
    fn handles_follow_the_intent_id_order() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let messages = source_messages(&config).unwrap();
        assert!(messages
            .windows(2)
            .all(|pair| pair[0].intent_id < pair[1].intent_id));
        // Each message's first word, out of a quoted pattern's braces, is
        // what its generated function returns first.
        let handles: Vec<usize> = messages
            .iter()
            .map(|message| {
                let word = message
                    .mf2_source
                    .trim_matches(|c| c == '{' || c == '}')
                    .split(' ')
                    .next()
                    .unwrap();
                handle_of(module, &format!("return \"{word}"))
            })
            .collect();
        assert_eq!(handles, [0, 1, 2]);
    }

    #[test]
    fn uses_are_numbered_in_unit_order_and_then_in_source_order() {
        // The second unit's use is written nearer the start of its file than
        // any use in the first, so only the unit order numbers it last.
        const ASIDE: &str = concat!(
            "import { intent } from 'intlify'\n",
            "\n",
            "export function render(note: Element): void {\n",
            "  note.textContent = intent('Note')\n",
            "}\n",
        );
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        fs::write(dir.path().join("src/aside.ts"), ASIDE).unwrap();
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        init(&config).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let note = handle_of(build.locale_module("en").unwrap(), "return \"Note\"");
        let app = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(app.contains("first.textContent = format(greeting, 2, { name })"));
        let aside = build.transform("src/aside.ts", ASIDE).unwrap().unwrap();
        assert!(
            aside.contains(&format!("note.textContent = format(handles[{note}], 3)")),
            "{aside}"
        );
    }

    #[test]
    fn a_unit_that_only_mentions_the_module_is_left_as_it_is() {
        let (dir, config) = project(APP);
        let log = "console.log('intlify') // from 'intlify'\n";
        fs::write(dir.path().join("src/log.ts"), log).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        assert_eq!(build.transform("src/log.ts", log).unwrap(), None);
        // A unit that imports the intrinsics without using one is lowered,
        // so the import is removed.
        let unused = "import { intent } from 'intlify'\nexport function render() {}\n";
        fs::write(dir.path().join("src/unused.ts"), unused).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let lowered = build.transform("src/unused.ts", unused).unwrap().unwrap();
        assert!(!lowered.contains("from 'intlify'"));
        // One that names only types is left to the TypeScript compiler,
        // though lowering would refuse its exported type.
        let types = "import { type MessageParameters } from 'intlify'\n\
                     export type Params = MessageParameters\n";
        fs::write(dir.path().join("src/types.ts"), types).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        assert_eq!(build.transform("src/types.ts", types).unwrap(), None);
    }

    #[test]
    fn a_unit_lowers_only_from_the_code_of_its_file() {
        let (_dir, config) = project(APP);
        let production = prepare(&config).unwrap();
        assert!(production.transform("src/app.ts", APP).unwrap().is_some());
        let edited = APP.replace("'Save'", "'Save changes'");
        let development = prepare_for(&config, Mode::Development).unwrap();
        assert_eq!(
            development.transform("src/app.ts", &edited),
            Err(BuildFailure::Stale("src/app.ts".to_owned()))
        );
    }

    #[test]
    fn a_build_from_edited_code_resolves_through_the_derived_edit() {
        let (_dir, config) = project(APP);
        let edited = APP.replace("'Save'", "'Save changes'");
        std::fs::write(config.root.join("src/app.ts"), &edited).unwrap();
        let build = prepare(&config).unwrap();
        assert!(build
            .locale_module("en")
            .unwrap()
            .contains("\"Save changes\""));
        assert!(build.transform("src/app.ts", &edited).unwrap().is_some());
        assert_eq!(
            build.transform("src/app.ts", APP),
            Err(BuildFailure::Stale("src/app.ts".to_owned()))
        );
    }

    #[test]
    fn a_declaration_the_registry_does_not_cover_stops_the_build() {
        let (_dir, config) = project(APP);
        let edited = APP.replace(
            "  brand.textContent",
            "  save.title = intent('Save the draft')\n  brand.textContent",
        );
        std::fs::write(config.root.join("src/app.ts"), edited).unwrap();
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Unresolved(items) = &failure else {
            panic!("the build is not refused for the new declaration");
        };
        assert_eq!(
            items,
            &[Uncovered {
                place: Place {
                    path: "src/app.ts".to_owned(),
                    line: 13,
                    column: 23,
                    text: "'Save the draft'".to_owned(),
                },
                reason: "the registry holds no identity for it yet".to_owned(),
            }]
        );
        // The text names it by its place, and says why on the next line.
        assert!(failure.to_string().ends_with(
            ":\n  src/app.ts:13:23  'Save the draft'\n    the registry holds no identity for it yet"
        ));
    }

    #[test]
    fn a_failure_is_placed_at_the_first_declaration_the_registry_does_not_cover() {
        let (_dir, config) = project(APP);
        let edited = APP.replace(
            "  brand.textContent",
            "  save.title = intent('Save the draft')\n  heading.title = intent('Welcome back')\n  brand.textContent",
        );
        std::fs::write(config.root.join("src/app.ts"), edited).unwrap();
        let failure = prepare(&config).unwrap_err();
        assert!(matches!(&failure, BuildFailure::Unresolved(items) if items.len() == 2));
        assert_eq!(
            failure.place().map(Place::location),
            Some("src/app.ts:13:23".to_owned())
        );
    }

    #[test]
    fn a_diagnostic_that_blocks_the_analysis_places_the_failure() {
        let (_dir, config) = project(APP);
        let edited = APP.replace(
            "  brand.textContent",
            "  save.title = intent('Hello {$name')\n  brand.textContent",
        );
        std::fs::write(config.root.join("src/app.ts"), edited).unwrap();
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Identity(IdentityFailure::Blocked(items, _)) = &failure else {
            panic!("a blocked analysis: {failure}");
        };
        assert_eq!(items.len(), 1);
        assert_eq!(
            failure.place().map(Place::location),
            Some("src/app.ts:13:23".to_owned())
        );
        // Its kind first, then where it is.
        let text = failure.to_string();
        assert!(
            text.starts_with("the sources have 1 blocking diagnostic(s):\n  unclosed-expression: "),
            "{text}"
        );
        assert!(text.contains("\n    src/app.ts:13:23  "), "{text}");
    }

    #[test]
    fn a_place_that_names_only_a_unit_does_not_place_a_failure() {
        let uncovered = |path: &str, line, column| Uncovered {
            place: Place {
                path: path.to_owned(),
                line,
                column,
                text: String::new(),
            },
            reason: "the evidence does not establish it".to_owned(),
        };
        let unit = uncovered("src.app.ts", 0, 0);
        let declaration = uncovered("src/app.ts", 10, 22);
        assert_eq!(
            BuildFailure::Unresolved(vec![unit.clone(), declaration.clone()]).place(),
            Some(&declaration.place)
        );
        assert_eq!(BuildFailure::Unresolved(vec![unit]).place(), None);
    }

    #[test]
    fn a_module_lowering_refuses_is_named_as_its_file_is() {
        let (dir, config) = project(APP);
        let path = "src/cafe\u{301}.ts";
        let unit = "import { intent } from 'intlify'\nlet label = intent('Hi')\nexport function show() { return label }\n";
        fs::write(dir.path().join(path), unit).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        // However the build tool names it.
        for named in [path, "src/caf\u{e9}.ts"] {
            let failure = build.transform(named, unit).unwrap_err();
            let place = failure.place().expect("a lowering failure is placed");
            assert_eq!((place.path.as_str(), place.line), (path, 2));
        }
    }

    #[test]
    fn a_module_lowering_refuses_is_placed_where_the_reason_points() {
        let (dir, config) = project(APP);
        let page = "import { intent } from 'intlify'\nconst limit = 3\nlet label = intent('Hi')\nexport function show() { return label }\n";
        fs::write(dir.path().join("src/page.ts"), page).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let failure = build.transform("src/page.ts", page).unwrap_err();
        let place = failure.place().expect("a lowering failure is placed");
        assert_eq!(
            (place.path.as_str(), place.line, place.column),
            ("src/page.ts", 3, 1)
        );
        assert_eq!(place.text, "let label = intent('Hi')");
        assert!(
            failure.to_string().starts_with(
                "src/page.ts:3:1: a `let` or `var` declaration that needs a Localizer"
            ),
            "{failure}"
        );
        // On a last line without a line break, the place runs to the end.
        let last = "import { intent } from 'intlify'\nlet title = intent('Title')";
        fs::write(dir.path().join("src/last.ts"), last).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let failure = build.transform("src/last.ts", last).unwrap_err();
        let place = failure.place().expect("a lowering failure is placed");
        assert_eq!(place.text, "let title = intent('Title')");
    }

    #[test]
    fn a_failure_without_a_declaration_has_no_place() {
        // Staleness is about the unit being lowered.
        let failures = [
            BuildFailure::Stale("src/app.ts".to_owned()),
            BuildFailure::Compile("an Intent without its declaration".to_owned()),
        ];
        for failure in failures {
            assert_eq!(failure.place(), None, "{failure}");
        }
    }

    #[test]
    fn a_source_message_carries_where_it_is_declared() {
        let (_dir, config) = project(APP);
        let messages = source_messages(&config).unwrap();
        let save = messages
            .iter()
            .find(|message| message.text == "'Save'")
            .unwrap();
        assert_eq!(save.place, "src/app.ts:10:22");
    }

    #[test]
    fn a_date_for_a_locale_intl_refuses_stops_the_build() {
        let app = APP.replace("Hello {$name}!", "Hello {$name :date}!");
        let (_dir, config) = project_in(&CONFIG.replace("\"en\"", "\"x-demo\""), &app);
        let failure = prepare(&config).unwrap_err();
        assert!(
            failure.to_string().ends_with(
                "it may format numbers, dates, or times, or select plural forms, for x-demo, which Intl does not accept as a locale"
            ),
            "{failure}"
        );
    }

    #[test]
    fn a_number_for_a_locale_intl_refuses_stops_the_build() {
        // The greeting formats no number, so only the new message stops.
        let app = APP
            .replace("intent('Welcome')", "intent('{$n :number} new', { n: 2 })")
            .replace("Hello {$name}!", "Hello {$name :string}!");
        let (_dir, config) = project_in(&CONFIG.replace("\"en\"", "\"x-demo\""), &app);
        let failure = prepare(&config).unwrap_err();
        let place = failure.place().expect("the failure is placed");
        assert_eq!((place.path.as_str(), place.line), ("src/app.ts", 11));
        let text = failure.to_string();
        assert!(
            text.starts_with(
                "a message cannot be built:\n  src/app.ts:11:32  '{$n :number} new'  in x-demo: "
            ),
            "{text}"
        );
        assert!(
            text.ends_with("it may format numbers, dates, or times, or select plural forms, for x-demo, which Intl does not accept as a locale"),
            "{text}"
        );
        // A tag the engine has no data for is still one it accepts, and a
        // message that formats no number needs no locale service. A
        // placeholder without an annotation may format a number.
        let (_dir, config) = project_in(&CONFIG.replace("\"en\"", "\"en-x-demo\""), &app);
        assert!(prepare(&config).is_ok());
        let text = APP.replace("Hello {$name}!", "Hello {$name :string}!");
        let (_dir, config) = project_in(&CONFIG.replace("\"en\"", "\"x-demo\""), &text);
        assert!(prepare(&config).is_ok());
        let (_dir, config) = project_in(&CONFIG.replace("\"en\"", "\"x-demo\""), APP);
        assert!(matches!(prepare(&config), Err(BuildFailure::Locale(_))));
    }

    #[test]
    fn a_source_message_carries_the_usage_of_its_sink() {
        let app = APP.replace(
            "  save.textContent = 'Save'\n",
            "  save.textContent = 'Save'\n  save.title = 'Save the draft'\n",
        );
        let (_dir, config) = project(&app);
        let messages = source_messages(&config).unwrap();
        let usage = |text: &str| {
            messages
                .iter()
                .find(|message| message.text == text)
                .unwrap()
                .usage
                .clone()
        };
        assert_eq!(usage("'Save'").as_deref(), Some("text-content"));
        assert_eq!(usage("'Save the draft'").as_deref(), Some("title"));
        // Explicit authoring takes no usage from where it is written.
        assert_eq!(usage("'Welcome'"), None);
        assert_eq!(usage("mf2`Hello {$name}!`"), None);
    }

    #[test]
    fn a_source_message_carries_the_kinds_of_its_parameters() {
        let app = APP
            .replace("Hello {$name}!", "{$count :number} for {$name}")
            .replace(
                "first.textContent = intent(greeting, { name })",
                "first.textContent = intent(greeting, { count: 2, name })",
            );
        let (_dir, config) = project(&app);
        let messages = source_messages(&config).unwrap();
        let counted = messages
            .iter()
            .find(|message| message.parameters.len() == 2)
            .unwrap();
        assert_eq!(counted.parameters, ["count", "name"]);
        assert_eq!(counted.kinds, [Kind::Number, Kind::TextOrNumber]);
    }

    #[test]
    fn a_source_message_outside_the_profile_is_placed_where_it_is_declared() {
        let app = APP.replace("Hello {$name}!", "Hello {$name :unit unit=meter}!");
        let (_dir, config) = project(&app);
        let failure = source_messages(&config).unwrap_err();
        assert_eq!(failure.place().map(|place| place.line), Some(3));
        assert!(
            failure
                .to_string()
                .ends_with("in en: the function :unit is not supported yet"),
            "{failure}"
        );
    }

    #[test]
    fn a_message_outside_the_profile_stops_the_build() {
        let app = APP.replace("Hello {$name}!", "Hello {$name :unit unit=meter}!");
        let (_dir, config) = project(&app);
        assert!(matches!(
            prepare(&config),
            Err(BuildFailure::Unsupported(message)) if message.reason == Unsupported::Function("unit".to_owned())
        ));
    }

    #[test]
    fn a_message_outside_the_profile_is_placed_and_named() {
        let app = APP.replace("Hello {$name}!", "Hello {$name :unit unit=meter}!");
        let (_dir, config) = project(&app);
        let failure = prepare(&config).unwrap_err();
        let place = failure.place().expect("the failure is placed");
        assert_eq!((place.path.as_str(), place.line), ("src/app.ts", 3));
        let text = failure.to_string();
        assert!(
            text.starts_with("a message cannot be built:\n  src/app.ts:3:18  mf2`Hello {$name :unit unit=meter}!`  in en: "),
            "{text}"
        );
        assert!(
            text.ends_with("in en: the function :unit is not supported yet"),
            "{text}"
        );
    }

    #[test]
    fn a_translation_is_checked_under_the_kinds_its_source_fixes() {
        let (dir, _config) = project(&APP.replace("Hello {$name}!", "Hello {$name :string}!"));
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let translations: Vec<serde_json::Value> = source_messages(&config)
            .unwrap()
            .into_iter()
            .map(|message| {
                // The greeting's name is text in the source; the translation
                // formats it as a number.
                let mf2 = if message.parameters.is_empty() {
                    "訳".to_owned()
                } else {
                    "{$name :number} さん".to_owned()
                };
                serde_json::json!({
                    "intentId": message.intent_id,
                    "intentRevision": message.revision,
                    "definitionLocale": "ja",
                    "mf2Source": mf2,
                })
            })
            .collect();
        fs::create_dir_all(dir.path().join(".intlify/store")).unwrap();
        fs::write(
            dir.path().join(".intlify/store/ja.json"),
            serde_json::to_vec(&serde_json::json!({
                "format": "intlify-local-store",
                "revision": "0",
                "locale": "ja",
                "translations": translations,
            }))
            .unwrap(),
        )
        .unwrap();
        let failure = prepare(&config).unwrap_err();
        let (translation, why) = invalid(&failure);
        assert_eq!(translation.locale, "ja");
        assert_eq!(
            why,
            Unsupported::TextParameter("name".to_owned()).to_string()
        );
    }

    /// Write the Japanese Store of the project in `dir` with each of its
    /// messages translated by `translate`, and request Japanese too.
    fn translated_into_ja(
        dir: &tempfile::TempDir,
        translate: impl Fn(&SourceMessage) -> String,
    ) -> ProjectConfig {
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let translations: Vec<serde_json::Value> = source_messages(&config)
            .unwrap()
            .iter()
            .map(|message| {
                serde_json::json!({
                    "intentId": message.intent_id,
                    "intentRevision": message.revision,
                    "definitionLocale": "ja",
                    "mf2Source": translate(message),
                })
            })
            .collect();
        fs::create_dir_all(dir.path().join(".intlify/store")).unwrap();
        fs::write(
            dir.path().join(".intlify/store/ja.json"),
            serde_json::to_vec(&serde_json::json!({
                "format": "intlify-local-store",
                "revision": "0",
                "locale": "ja",
                "translations": translations,
            }))
            .unwrap(),
        )
        .unwrap();
        config
    }

    /// Write the Store's file of `locale` of the project in `dir`, with each
    /// message translated as the MF2 beside it.
    fn store_in(dir: &tempfile::TempDir, locale: &str, translations: &[(&SourceMessage, &str)]) {
        let translations: Vec<serde_json::Value> = translations
            .iter()
            .map(|(message, mf2)| {
                serde_json::json!({
                    "intentId": message.intent_id,
                    "intentRevision": message.revision,
                    "definitionLocale": locale,
                    "mf2Source": mf2,
                })
            })
            .collect();
        let store = dir.path().join(".intlify/store");
        fs::create_dir_all(&store).unwrap();
        fs::write(
            store.join(format!("{locale}.json")),
            serde_json::to_vec(&serde_json::json!({
                "format": "intlify-local-store",
                "revision": "0",
                "locale": locale,
                "translations": translations,
            }))
            .unwrap(),
        )
        .unwrap();
    }

    /// The message of `messages` whose declaration's text holds `text`.
    fn of<'a>(messages: &'a [SourceMessage], text: &str) -> &'a SourceMessage {
        messages
            .iter()
            .find(|message| message.text.contains(text))
            .unwrap_or_else(|| panic!("no message holds {text}"))
    }

    #[test]
    fn a_translation_for_a_locale_intl_refuses_is_named_once_no_other_is_left() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"x-demo\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let messages = source_messages(&config).unwrap();
        // The greeting leaves its name unannotated, so it may format a
        // number; Save constructs no locale service.
        let greeting = (of(&messages, "Hello"), "Demo {$name}");
        let save = (of(&messages, "Save"), "Demo save");
        store_in(&dir, "x-demo", &[greeting, save]);
        let failure = prepare(&config).unwrap_err();
        assert!(
            matches!(&failure, BuildFailure::Translations(unusable) if unusable.len() == 1
                && unusable[0].problem == TranslationProblem::Missing),
            "{failure}"
        );
        store_in(
            &dir,
            "x-demo",
            &[greeting, save, (of(&messages, "Welcome"), "Demo welcome")],
        );
        let failure = prepare(&config).unwrap_err();
        let place = failure.place().expect("the failure is placed");
        assert_eq!((place.path.as_str(), place.line), ("src/app.ts", 3));
        assert_eq!(
            failure.to_string(),
            "a message cannot be built:\n  src/app.ts:3:18  mf2`Hello {$name}!`  in x-demo: it may format numbers, dates, or times, or select plural forms, for x-demo, which Intl does not accept as a locale"
        );
    }

    #[test]
    fn a_development_build_shows_the_source_of_a_message_whose_translation_a_build_refuses() {
        let (dir, _config) = project(&APP.replace("Hello {$name}!", "Hello {$name :string}!"));
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let messages = source_messages(&config).unwrap();
        store_in(
            &dir,
            "ja",
            &[
                (of(&messages, "Save"), "保存"),
                (of(&messages, "Welcome"), "ようこそ"),
                // The source takes the name as text, and this as a number.
                (of(&messages, "Hello"), "{$name :number} さん"),
            ],
        );
        assert!(prepare(&config).is_err());
        let build = prepare_for(&config, Mode::Development).unwrap();
        let module = build.locale_module("ja").unwrap();
        assert!(module.contains("return \"保存\""), "{module}");
        assert!(module.contains("return \"Hello \""), "{module}");
        let untranslated: Vec<&str> = build
            .untranslated()
            .iter()
            .map(|requirement| requirement.intent_id.as_str())
            .collect();
        assert_eq!(untranslated, [of(&messages, "Hello").intent_id.as_str()]);
    }

    #[test]
    fn a_translation_edited_to_change_an_ordinal_stops_the_build() {
        let app = APP
            .replace("Hello {$name}!", "{$count :number} items")
            .replace(
                "intent(greeting, { name })",
                "intent(greeting, { count: name.length })",
            );
        let (dir, _config) = project(&app);
        // The Store is edited by hand to select by ordinal categories, which
        // `intlify import` refuses.
        let config = translated_into_ja(&dir, |message| {
            if message.parameters.is_empty() {
                "訳".to_owned()
            } else {
                ".input {$count :number select=ordinal}\n.match $count\none {{{$count} 件目}}\n* {{{$count} 件目}}"
                    .to_owned()
            }
        });
        let failure = prepare(&config).unwrap_err();
        let (translation, why) = invalid(&failure);
        assert_eq!(translation.locale, "ja");
        assert_eq!(why, Unsupported::Ordinal("count".to_owned()).to_string());
        assert!(translation.place.is_some());
    }

    #[test]
    fn a_numeric_function_on_a_parameter_the_source_leaves_unannotated_warns() {
        let (dir, _config) = project(APP);
        let config = translated_into_ja(&dir, |message| {
            if message.parameters.is_empty() {
                "訳".to_owned()
            } else {
                "{$name :number} さん".to_owned()
            }
        });
        let build = prepare(&config).unwrap();
        let warnings: Vec<(String, &str)> = build
            .warnings()
            .iter()
            .map(|warning| (warning.place.location(), warning.reason.as_str()))
            .collect();
        assert_eq!(
            warnings,
            [(
                "src/app.ts:3:18".to_owned(),
                "the ja translation formats $name with a numeric function, which the source leaves unannotated, so a call that gives it text fails in ja alone"
            )]
        );
        // `intlify status` lists no such warning, so a build does not stop
        // at it either.
        assert_eq!(build.stopping().count(), 0);
        assert!(build.passing().eq(build.warnings()));
    }

    #[test]
    fn a_number_message_is_formatted_in_the_locale_its_definition_is_written_in() {
        let app = APP
            .replace(
                "export function render(name: string): void {",
                "export function render(name: string, count: number): void {",
            )
            .replace(
                "  save.textContent = 'Save'\n",
                "  save.textContent = 'Save'\n  save.title = intent('{$count :number} saved', { count })\n",
            );
        let (dir, _config) = project(&app);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let build = prepare_for(&config, Mode::Development).unwrap();
        // Untranslated, the Japanese module formats the English source with
        // English rules, which the services module shares with the English
        // module. The greeting leaves its name unannotated, so a number
        // given for it takes a format of its own that does not group. The
        // messages are ordered by their IDs, which each run allocates anew,
        // so each format is found by its arguments.
        let ja = build.locale_module("ja").unwrap();
        assert!(
            ja.contains("import { numberFormat } from \"virtual:intlify/services\"\n"),
            "{ja}"
        );
        let service = |arguments: &str| {
            let declared = format!(" = numberFormat({arguments})");
            ja.lines()
                .find_map(|line| line.strip_prefix("const ")?.strip_suffix(declared.as_str()))
                .unwrap_or_else(|| panic!("no format for {arguments} in {ja}"))
        };
        let ungrouped = service("\"en\", {\"useGrouping\": false}");
        let grouped = service("\"en\"");
        assert_ne!(ungrouped, grouped);
        assert!(ja.contains(&format!("shown({ungrouped}, ")), "{ja}");
        assert!(ja.contains(&format!("number({grouped}, ")), "{ja}");
        assert!(ja.contains("export const kinds = "), "{ja}");
        assert!(ja.contains("[\"number\"]"), "{ja}");
        let en = build.locale_module("en").unwrap();
        assert!(en.contains("numberFormat(\"en\")"), "{en}");
        assert!(
            en.contains("numberFormat(\"en\", {\"useGrouping\": false})"),
            "{en}"
        );
    }

    #[test]
    fn a_requested_locale_without_translations_stops_the_build() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let failure = prepare(&config).unwrap_err();
        assert!(matches!(
            &failure,
            BuildFailure::Translations(unusable) if unusable.len() == 3
                && unusable.iter().all(|translation| translation.problem == TranslationProblem::Missing)
        ));
        // Each message is named by its declaration's place and text, in the
        // order of the places, with what to run.
        assert_eq!(
            failure.to_string(),
            concat!(
                "3 translations are missing.\n",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in ja: missing\n",
                "  src/app.ts:10:22  'Save'  in ja: missing\n",
                "  src/app.ts:11:32  'Welcome'  in ja: missing\n",
                "\n",
                "To list them in .intlify/work-set.json, each with a candidate to fill in, run:\n",
                "    intlify sync\n",
                "To import the work set once each candidate is filled in MF2, run:\n",
                "    intlify import",
            )
        );
    }

    #[test]
    fn a_build_names_each_translation_it_cannot_use_by_what_is_wrong() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let messages = source_messages(&config).unwrap();
        let of = |text: &str| {
            messages
                .iter()
                .find(|message| message.text.contains(text))
                .unwrap()
        };
        // Save has no translation, Welcome only one of an earlier revision,
        // and the greeting one that names another parameter.
        let translation = |message: &SourceMessage, revision: &str, mf2: &str| {
            serde_json::json!({
                "intentId": message.intent_id,
                "intentRevision": revision,
                "definitionLocale": "ja",
                "mf2Source": mf2,
            })
        };
        let earlier = format!("sha256:{}", "0".repeat(64));
        let translations = vec![
            translation(of("Welcome"), &earlier, "ようこそ"),
            translation(of("Hello"), &of("Hello").revision, "こんにちは {$nom}"),
        ];
        fs::create_dir_all(dir.path().join(".intlify/store")).unwrap();
        fs::write(
            dir.path().join(".intlify/store/ja.json"),
            serde_json::to_vec(&serde_json::json!({
                "format": "intlify-local-store",
                "revision": "0",
                "locale": "ja",
                "translations": translations,
            }))
            .unwrap(),
        )
        .unwrap();
        let failure = prepare(&config).unwrap_err();
        assert_eq!(
            failure.to_string(),
            concat!(
                "1 translation is missing, 1 is stale, and 1 is not valid.\n",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in ja: not valid, as its parameters ($nom) are not the message's ($name)\n",
                "  src/app.ts:10:22  'Save'  in ja: missing\n",
                "  src/app.ts:11:32  'Welcome'  in ja: stale, as the message changed since it was translated\n",
                "\n",
                "To list them in .intlify/work-set.json, each with a candidate to fill in, run:\n",
                "    intlify sync\n",
                "To import the work set once each candidate is filled in MF2, run:\n",
                "    intlify import",
            )
        );
        // A development build shows each as its source text.
        assert!(prepare_for(&config, Mode::Development).is_ok());
    }

    #[test]
    fn a_build_says_why_each_translation_is_not_valid_in_the_order_of_place_and_locale() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(
            &path,
            CONFIG.replace("[\"en\"]", "[\"en\", \"ja\", \"fr\"]"),
        )
        .unwrap();
        let config = read_config(&path, None).unwrap();
        let messages = source_messages(&config).unwrap();
        let of = |text: &str| {
            messages
                .iter()
                .find(|message| message.text.contains(text))
                .unwrap()
        };
        // In ja, Save is empty, Welcome is not MF2, and the greeting is
        // translated; nothing is translated into fr.
        let translation = |message: &SourceMessage, mf2: &str| {
            serde_json::json!({
                "intentId": message.intent_id,
                "intentRevision": message.revision,
                "definitionLocale": "ja",
                "mf2Source": mf2,
            })
        };
        let translations = vec![
            translation(of("Save"), ""),
            translation(of("Welcome"), "{$"),
            translation(of("Hello"), "こんにちは {$name}!"),
        ];
        fs::create_dir_all(dir.path().join(".intlify/store")).unwrap();
        fs::write(
            dir.path().join(".intlify/store/ja.json"),
            serde_json::to_vec(&serde_json::json!({
                "format": "intlify-local-store",
                "revision": "0",
                "locale": "ja",
                "translations": translations,
            }))
            .unwrap(),
        )
        .unwrap();
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Translations(unusable) = &failure else {
            panic!("the translations are not refused: {failure}");
        };
        let found: Vec<(usize, &str, String)> = unusable
            .iter()
            .map(|translation| {
                (
                    translation.place.as_ref().unwrap().line,
                    translation.locale.as_str(),
                    match &translation.problem {
                        TranslationProblem::Missing => "missing".to_owned(),
                        TranslationProblem::Stale => "stale".to_owned(),
                        TranslationProblem::Invalid(why) => why.clone(),
                        TranslationProblem::LocaleRefused => "refused".to_owned(),
                    },
                )
            })
            .collect();
        assert_eq!(found.len(), 5, "{failure}");
        assert_eq!(found[0], (3, "fr", "missing".to_owned()));
        assert_eq!(found[1], (10, "ja", "it is empty".to_owned()));
        assert_eq!(found[2], (10, "fr", "missing".to_owned()));
        assert_eq!((found[3].0, found[3].1), (11, "ja"));
        assert!(found[3].2.starts_with("it is not valid MF2 ("), "{failure}");
        assert_eq!(found[4], (11, "fr", "missing".to_owned()));
        assert!(
            failure
                .to_string()
                .starts_with("3 translations are missing and 2 are not valid.\n"),
            "{failure}"
        );
    }

    #[test]
    fn the_headline_counts_each_kind_of_translation_in_its_own_number() {
        let unusable = |missing: usize, stale: usize, invalid: usize| {
            let item = |problem: TranslationProblem| UnusableTranslation {
                intent_id: "id".to_owned(),
                revision: "rev".to_owned(),
                locale: "ja".to_owned(),
                place: None,
                problem,
                tried: Vec::new(),
            };
            let mut items = Vec::new();
            items.extend((0..missing).map(|_| item(TranslationProblem::Missing)));
            items.extend((0..stale).map(|_| item(TranslationProblem::Stale)));
            items.extend((0..invalid).map(|_| item(TranslationProblem::Invalid("why".to_owned()))));
            translations_headline(&items)
        };
        assert_eq!(unusable(2, 0, 0), "2 translations are missing.");
        assert_eq!(
            unusable(1, 2, 0),
            "1 translation is missing and 2 are stale."
        );
        assert_eq!(unusable(0, 0, 1), "1 translation is not valid.");
        assert_eq!(
            unusable(0, 1, 2),
            "1 translation is stale and 2 are not valid."
        );
        assert_eq!(
            unusable(2, 1, 3),
            "2 translations are missing, 1 is stale, and 3 are not valid."
        );
    }

    #[test]
    fn a_build_warns_of_a_fallback_the_configuration_writes_to_no_effect() {
        let config = CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]").replace(
            "\"deploymentGroups\": {}",
            "\"deploymentGroups\": {},\n      \"messageFallback\": { \"ja\": [\"en\"] }",
        );
        let (dir, _config) = project_in(&config, APP);
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        let messages = source_messages(&config).unwrap();
        let translated: Vec<(&SourceMessage, &str)> = messages
            .iter()
            .map(|message| {
                let mf2 = if message.parameters.is_empty() {
                    "訳"
                } else {
                    "こんにちは {$name}"
                };
                (message, mf2)
            })
            .collect();
        store_in(&dir, "ja", &translated);
        for mode in [Mode::Production, Mode::Development] {
            let build = prepare_for(&config, mode).unwrap();
            let unused: Vec<&Warning> = build
                .warnings()
                .iter()
                .filter(|warning| warning.reason == "fallback_unused")
                .collect();
            assert_eq!(unused.len(), 1, "{mode:?}");
            // It fails no check, so it stops no build.
            assert_eq!(build.stopping().count(), 0, "{mode:?}");
            assert!(build.passing().eq(build.warnings()), "{mode:?}");
            assert_eq!(unused[0].place.path, "intlify.config.json");
            assert_eq!(unused[0].place.text, "\"ja\"");
        }
    }

    /// A project of [`APP`] with French, which requires each translation,
    /// and Canadian French, which falls back to French and then to the
    /// source.
    fn regional() -> (tempfile::TempDir, ProjectConfig, Vec<SourceMessage>) {
        let config = CONFIG
            .replace("[\"en\"]", "[\"en\", \"fr\", \"fr-CA\"]")
            .replace(
                "\"deploymentGroups\": {}",
                concat!(
                    "\"deploymentGroups\": {},\n",
                    "      \"messageFallback\": { \"fr-CA\": [\"fr\", { \"kind\": \"intent-source-locale\" }] },\n",
                    "      \"coverage\": { \"rules\": [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }] }",
                ),
            );
        let (dir, config) = project_in(&config, APP);
        let messages = source_messages(&config).unwrap();
        (dir, config, messages)
    }

    /// The French of each message of [`APP`].
    const IN_FRENCH: [(&str, &str); 3] = [
        ("Save", "Enregistrer"),
        ("Welcome", "Bienvenue"),
        ("Hello", "Bonjour {$name}"),
    ];

    fn in_french(messages: &[SourceMessage]) -> Vec<(&SourceMessage, &'static str)> {
        IN_FRENCH
            .iter()
            .map(|(text, mf2)| (of(messages, text), *mf2))
            .collect()
    }

    /// The definition locale each message of `messages` is shown for
    /// `locale` in, by its text, as the Release of `build` records it.
    fn shown_in(build: &Build, messages: &[SourceMessage], locale: &str) -> Vec<(String, String)> {
        let mut shown: Vec<(String, String)> = build
            .release()
            .unwrap()
            .selections
            .iter()
            .filter(|selection| selection.locale == locale)
            .map(|selection| {
                let message = messages
                    .iter()
                    .find(|message| message.intent_id == selection.intent_id)
                    .unwrap();
                (message.text.clone(), selection.definition_locale.clone())
            })
            .collect();
        shown.sort();
        shown
    }

    #[test]
    fn a_locale_that_may_fall_back_shows_the_first_definition_in_its_order() {
        let (dir, config, messages) = regional();
        store_in(&dir, "fr", &in_french(&messages));
        store_in(&dir, "fr-CA", &[(of(&messages, "Save"), "Sauvegarder")]);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("fr-CA").unwrap();
        // Its own translation comes first, and French stands in for the rest.
        assert!(module.contains("return \"Sauvegarder\""), "{module}");
        assert!(module.contains("return \"Bienvenue\""), "{module}");
        assert!(!module.contains("Enregistrer"), "{module}");
        let shown = |definitions: [&str; 3]| -> Vec<(String, String)> {
            ["'Save'", "'Welcome'", "mf2`Hello {$name}!`"]
                .into_iter()
                .zip(definitions)
                .map(|(text, locale)| (text.to_owned(), locale.to_owned()))
                .collect()
        };
        assert_eq!(
            shown_in(&build, &messages, "fr-CA"),
            shown(["fr-CA", "fr", "fr"])
        );
        assert_eq!(shown_in(&build, &messages, "fr"), shown(["fr", "fr", "fr"]));
        assert_eq!(build.fallbacks(), ["fr-CA falls back to fr for 2 messages"]);
        // The definition that stands in formats in its own locale: the
        // greeting may hold a number, which Canadian French shows as French
        // does.
        assert!(
            module.contains("numberFormat(\"fr\", {\"useGrouping\": false})"),
            "{module}"
        );
        assert!(!module.contains("numberFormat(\"fr-CA\""), "{module}");
    }

    #[test]
    fn an_earlier_translation_never_stands_in_and_the_source_may() {
        let (dir, config, messages) = regional();
        store_in(&dir, "fr", &in_french(&messages));
        // Canadian French has a translation of an earlier greeting only.
        let mut earlier = of(&messages, "Hello").clone();
        earlier.revision = format!("sha256:{}", "0".repeat(64));
        store_in(&dir, "fr-CA", &[(&earlier, "Allô {$name}")]);
        let build = prepare(&config).unwrap();
        assert!(!build.locale_module("fr-CA").unwrap().contains("Allô"));
        assert_eq!(
            shown_in(&build, &messages, "fr-CA")[2],
            ("mf2`Hello {$name}!`".to_owned(), "fr".to_owned())
        );
        // French requires its own, so an earlier French greeting stops the
        // build, though Canadian French shows the source.
        store_in(
            &dir,
            "fr",
            &[
                (of(&messages, "Save"), "Enregistrer"),
                (of(&messages, "Welcome"), "Bienvenue"),
                (&earlier, "Bonjour {$name}"),
            ],
        );
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Translations(unusable) = &failure else {
            panic!("the translations are not refused: {failure}");
        };
        assert_eq!(unusable.len(), 1, "{failure}");
        assert_eq!(
            (unusable[0].locale.as_str(), &unusable[0].problem),
            ("fr", &TranslationProblem::Stale)
        );
        // A development build shows the source for both, by its policy in one
        // and for want of a translation in the other.
        let build = prepare_for(&config, Mode::Development).unwrap();
        for locale in ["fr", "fr-CA"] {
            let module = build.locale_module(locale).unwrap();
            assert!(module.contains("return \"Hello \""), "{module}");
        }
        assert_eq!(
            build.fallbacks(),
            ["fr-CA falls back for 3 messages: 2 to fr, 1 to en (1 with a stale translation)"]
        );
        let untranslated: Vec<&str> = build
            .untranslated()
            .iter()
            .map(|requirement| requirement.locale.as_str())
            .collect();
        assert_eq!(untranslated, ["fr"]);
    }

    #[test]
    fn a_message_with_no_definition_in_any_locale_of_the_order_stops_the_build() {
        let (dir, config, _) = regional();
        let path = dir.path().join("intlify.config.json");
        let text = fs::read_to_string(&path).unwrap();
        let without_source = text.replace(", { \"kind\": \"intent-source-locale\" }", "");
        assert_ne!(without_source, text);
        fs::write(&path, without_source).unwrap();
        let config = read_config(&path, Some(&config.profile)).unwrap();
        let failure = prepare(&config).unwrap_err();
        assert_eq!(
            failure.to_string().lines().take(3).collect::<Vec<_>>(),
            [
                "6 translations are missing.",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in fr: missing",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in fr-CA: missing; no fallback can be used (fr: missing)",
            ]
        );
        // One message lacks both: only it is named, once in each.
        let messages = source_messages(&config).unwrap();
        store_in(&dir, "fr", &in_french(&messages)[1..]);
        store_in(&dir, "fr-CA", &[(of(&messages, "Save"), "{$")]);
        let failure = prepare(&config).unwrap_err();
        let lines: Vec<String> = failure.to_string().lines().map(str::to_owned).collect();
        assert_eq!(lines[0], "1 translation is missing and 1 is not valid.");
        assert_eq!(lines[1], "  src/app.ts:10:22  'Save'  in fr: missing");
        assert!(
            lines[2].starts_with(
                "  src/app.ts:10:22  'Save'  in fr-CA: not valid, as it is not valid MF2 ("
            ) && lines[2].ends_with("; no fallback can be used (fr: missing)"),
            "{failure}"
        );
    }

    #[test]
    fn a_translation_a_build_refuses_is_passed_over_for_the_next_in_order() {
        let (dir, config, messages) = regional();
        store_in(&dir, "fr", &in_french(&messages));
        // Canadian French names another parameter, which the import refuses.
        store_in(&dir, "fr-CA", &[(of(&messages, "Hello"), "Allô {$nom}")]);
        let build = prepare(&config).unwrap();
        assert_eq!(
            shown_in(&build, &messages, "fr-CA")[2],
            ("mf2`Hello {$name}!`".to_owned(), "fr".to_owned())
        );
    }

    #[test]
    fn a_locale_intl_refuses_falls_back_only_where_it_would_need_a_service() {
        let config = CONFIG.replace("[\"en\"]", "[\"en\", \"x-demo\"]").replace(
            "\"deploymentGroups\": {}",
            concat!(
                "\"deploymentGroups\": {},\n",
                "      \"messageFallback\": { \"x-demo\": [\"en\"] },\n",
                "      \"coverage\": { \"defaultMode\": \"fallback-allowed\" }",
            ),
        );
        let (dir, config) = project_in(&config, APP);
        let messages = source_messages(&config).unwrap();
        store_in(
            &dir,
            "x-demo",
            &[
                (of(&messages, "Hello"), "Demo {$name}"),
                (of(&messages, "Save"), "Demo save"),
                (of(&messages, "Welcome"), "Demo welcome"),
            ],
        );
        let build = prepare(&config).unwrap();
        assert_eq!(
            shown_in(&build, &messages, "x-demo"),
            [
                ("'Save'".to_owned(), "x-demo".to_owned()),
                ("'Welcome'".to_owned(), "x-demo".to_owned()),
                ("mf2`Hello {$name}!`".to_owned(), "en".to_owned()),
            ]
        );
    }

    #[test]
    fn a_source_intl_refuses_is_passed_over_for_the_next_in_order() {
        let config = CONFIG
            .replace("[\"en\"]", "[\"en\", \"fr\"]")
            .replace(
                "\"defaultSourceLocale\": \"en\"",
                "\"defaultSourceLocale\": \"x-demo\"",
            )
            .replace(
                "\"deploymentGroups\": {}",
                concat!(
                    "\"deploymentGroups\": {},\n",
                    "      \"messageFallback\": { \"fr\": [{ \"kind\": \"intent-source-locale\" }, \"en\"] },\n",
                    "      \"coverage\": { \"rules\": [{ \"requestedLocales\": [\"fr\"], \"mode\": \"fallback-allowed\" }] }",
                ),
            );
        let (dir, config) = project_in(&config, APP);
        let messages = source_messages(&config).unwrap();
        store_in(
            &dir,
            "en",
            &[
                (of(&messages, "Hello"), "Hi {$name}"),
                (of(&messages, "Save"), "Save it"),
                (of(&messages, "Welcome"), "Hi"),
            ],
        );
        let build = prepare(&config).unwrap();
        assert_eq!(
            shown_in(&build, &messages, "fr"),
            [
                ("'Save'".to_owned(), "x-demo".to_owned()),
                ("'Welcome'".to_owned(), "x-demo".to_owned()),
                ("mf2`Hello {$name}!`".to_owned(), "en".to_owned()),
            ]
        );
    }

    #[test]
    fn a_locale_intl_refuses_is_named_alone_when_its_order_leads_to_another_it_refuses() {
        let config = CONFIG
            .replace("[\"en\"]", "[\"en\", \"x-demo\", \"x-other\"]")
            .replace(
                "\"deploymentGroups\": {}",
                concat!(
                    "\"deploymentGroups\": {},\n",
                    "      \"messageFallback\": { \"x-demo\": [\"x-other\"] },\n",
                    "      \"coverage\": { \"rules\": [{ \"requestedLocales\": [\"x-demo\"], \"mode\": \"fallback-allowed\" }] }",
                ),
            );
        let (dir, config) = project_in(&config, APP);
        let messages = source_messages(&config).unwrap();
        for locale in ["x-demo", "x-other"] {
            store_in(
                &dir,
                locale,
                &[
                    (of(&messages, "Hello"), "Demo {$name}"),
                    (of(&messages, "Save"), "Demo save"),
                    (of(&messages, "Welcome"), "Demo welcome"),
                ],
            );
        }
        // No translation mends it, so none is asked for.
        assert_eq!(
            prepare(&config).unwrap_err().to_string(),
            "a message cannot be built:\n  src/app.ts:3:18  mf2`Hello {$name}!`  in x-demo: it may format numbers, dates, or times, or select plural forms, for x-demo, which Intl does not accept as a locale"
        );
    }

    #[test]
    fn a_locale_intl_refuses_is_named_with_the_others_when_its_order_leads_to_nothing() {
        let config = CONFIG
            .replace("[\"en\"]", "[\"en\", \"ja\", \"x-demo\"]")
            .replace(
                "\"deploymentGroups\": {}",
                concat!(
                    "\"deploymentGroups\": {},\n",
                    "      \"messageFallback\": { \"x-demo\": [\"ja\"] },\n",
                    "      \"coverage\": { \"rules\": [{ \"requestedLocales\": [\"x-demo\"], \"mode\": \"fallback-allowed\" }] }",
                ),
            );
        let (dir, config) = project_in(&config, APP);
        let messages = source_messages(&config).unwrap();
        store_in(
            &dir,
            "x-demo",
            &[
                (of(&messages, "Hello"), "Demo {$name}"),
                (of(&messages, "Save"), "Demo save"),
                (of(&messages, "Welcome"), "Demo welcome"),
            ],
        );
        store_in(
            &dir,
            "ja",
            &[
                (of(&messages, "Save"), "保存"),
                (of(&messages, "Welcome"), "ようこそ"),
            ],
        );
        // A translation into Japanese mends both, so both are named.
        assert_eq!(
            prepare(&config)
                .unwrap_err()
                .to_string()
                .lines()
                .take(3)
                .collect::<Vec<_>>(),
            [
                "1 translation is missing and 1 is not valid.",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in ja: missing",
                "  src/app.ts:3:18  mf2`Hello {$name}!`  in x-demo: not valid, as Intl does not accept x-demo as a locale; no fallback can be used (ja: missing)",
            ]
        );
    }

    #[test]
    fn a_translation_that_stands_in_is_warned_of_once() {
        let (dir, config, messages) = regional();
        let mut french = in_french(&messages);
        french[2].1 = "Bonjour {$name :number}";
        store_in(&dir, "fr", &french);
        let build = prepare(&config).unwrap();
        let warned: Vec<&str> = build
            .warnings()
            .iter()
            .map(|warning| warning.reason.as_str())
            .collect();
        assert_eq!(warned.len(), 1, "{warned:?}");
        assert!(warned[0].starts_with("the fr translation formats $name with a numeric function"));
    }

    #[test]
    fn the_basis_and_the_link_follow_what_may_stand_in() {
        let (dir, config, messages) = regional();
        store_in(&dir, "fr", &in_french(&messages));
        let built = |config: &ProjectConfig| prepare(config).unwrap().release().unwrap().clone();
        let first = built(&config);
        assert_eq!(built(&config), first);
        let path = dir.path().join("intlify.config.json");
        let text = fs::read_to_string(&path).unwrap();
        let rewritten = |old: &str, new: &str| {
            assert!(text.contains(old), "{old}");
            fs::write(&path, text.replace(old, new)).unwrap();
            let config = read_config(&path, None).unwrap();
            fs::write(&path, &text).unwrap();
            config
        };
        // The same policies written in another way are the same basis.
        let same = rewritten(
            "{ \"rules\": [{ \"requestedLocales\": [\"fr-CA\"], \"mode\": \"fallback-allowed\" }] }",
            "{ \"defaultMode\": \"direct-required\", \"rules\": [{ \"mode\": \"fallback-allowed\", \"requestedLocales\": [\"fr-CA\"] }] }",
        );
        assert_eq!(built(&same), first);
        // Another order selects other definitions.
        let source_first = rewritten(
            "[\"fr\", { \"kind\": \"intent-source-locale\" }]",
            "[{ \"kind\": \"intent-source-locale\" }, \"fr\"]",
        );
        let other = built(&source_first);
        assert_ne!(other.basis.configuration, first.basis.configuration);
        assert_ne!(other.link, first.link);
        // An order that selects the same ones changes the basis alone.
        let french_only = built(&rewritten(
            "[\"fr\", { \"kind\": \"intent-source-locale\" }]",
            "[\"fr\"]",
        ));
        assert_ne!(french_only.basis.configuration, first.basis.configuration);
        assert_eq!(french_only.link, first.link);
        // A build that began under other policies names them.
        assert_eq!(
            prepare(&config).unwrap().unchanged(&source_first),
            Err(BuildFailure::Changed("configuration"))
        );
    }

    #[test]
    fn a_build_warns_of_text_in_the_page_it_does_not_read() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join(crate::html::PAGE),
            "<title>Inbox</title>\n<p translate=\"no\">Acme</p>\n",
        )
        .unwrap();
        for mode in [Mode::Production, Mode::Development] {
            let build = prepare_for(&config, mode).unwrap();
            let page: Vec<String> = build
                .warnings()
                .iter()
                .filter(|warning| warning.reason == "page-text")
                .map(|warning| warning.place.to_string())
                .collect();
            assert_eq!(page, ["index.html:1:8  'Inbox'"], "{mode:?}");
        }
    }

    /// A project whose page holds text, with `app` as its unit, and what
    /// each of its warnings says and where.
    fn project_with_a_page(app: &str) -> (tempfile::TempDir, ProjectConfig) {
        let (dir, config) = project(APP);
        fs::write(dir.path().join("src/app.ts"), app).unwrap();
        fs::write(dir.path().join(crate::html::PAGE), "<title>Inbox</title>\n").unwrap();
        (dir, config)
    }

    fn warned(warnings: &[Warning]) -> Vec<String> {
        warnings
            .iter()
            .map(|warning| format!("{} {}", warning.reason, warning.place))
            .collect()
    }

    #[test]
    fn the_project_warnings_are_the_same_whatever_keeps_a_build_from_being_made() {
        let markup = "  save.textContent = 'Save'\n  save.title = intent('Read {#b}it{/b}')\n";
        let app = APP.replace("  save.textContent = 'Save'\n", markup);
        let expected = [
            "markup-not-assembled src/app.ts:11:23  'Read {#b}it{/b}'",
            "page-text index.html:1:8  'Inbox'",
        ];
        // A message has no ID yet.
        let (dir, config) = project_with_a_page(&app);
        assert!(matches!(prepare(&config), Err(BuildFailure::Unresolved(_))));
        assert_eq!(warned(&project_warnings(&config).unwrap()), expected);
        // Nothing keeps it.
        update(&config).unwrap();
        assert_eq!(warned(&project_warnings(&config).unwrap()), expected);
        assert_eq!(warned(&listed(&config).unwrap().warnings), expected);
        // A diagnostic stops the analysis.
        let stopped = app.replace("intent('Welcome')", "String(1)");
        fs::write(dir.path().join("src/app.ts"), stopped).unwrap();
        assert!(matches!(
            prepare(&config),
            Err(BuildFailure::Identity(IdentityFailure::Blocked(..)))
        ));
        assert_eq!(warned(&project_warnings(&config).unwrap()), expected);
        // The sources cannot be read.
        fs::remove_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src"), "").unwrap();
        assert!(project_warnings(&config).is_err());
    }

    #[test]
    fn the_project_warnings_hold_those_of_the_configuration_beside_a_stop() {
        let (dir, _) = project_with_a_page(&APP.replace("intent('Welcome')", "String(1)"));
        let path = dir.path().join("intlify.config.json");
        let falling = CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]").replace(
            "\"deploymentGroups\": {}",
            "\"deploymentGroups\": {},\n      \"messageFallback\": { \"ja\": [\"en\"] }",
        );
        fs::write(&path, falling).unwrap();
        let config = read_config(&path, None).unwrap();
        assert_eq!(config.warnings.len(), 1);
        let reasons: Vec<String> = project_warnings(&config)
            .unwrap()
            .into_iter()
            .map(|warning| warning.reason)
            .collect();
        assert_eq!(reasons, [crate::reason::FALLBACK_UNUSED, "page-text"]);
    }

    /// Why no build of a project can begin, whose configuration, page and
    /// unit `app` are each warned of, once `before` changed its directory.
    fn unbegun_of(app: &str, before: impl FnOnce(&std::path::Path)) -> Unbegun {
        let (dir, config) = project_with_a_page(APP);
        update(&config).unwrap();
        fs::write(dir.path().join("src/app.ts"), app).unwrap();
        let path = dir.path().join("intlify.config.json");
        let falling = CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]").replace(
            "\"deploymentGroups\": {}",
            "\"deploymentGroups\": {},\n      \"messageFallback\": { \"ja\": [\"en\"] }",
        );
        fs::write(&path, falling).unwrap();
        before(dir.path());
        *begin(&read_config(&path, None).unwrap()).unwrap_err()
    }

    /// Each warning of such a project, told of once beside what stops it.
    fn also_warns_of_both(unbegun: &Unbegun) {
        let said = unbegun.to_string();
        let warnings = "\nwarning: the project also has 2 warning(s):";
        assert_eq!(said.matches(warnings).count(), 1, "{said}");
        for reason in [crate::reason::FALLBACK_UNUSED, "page-text"] {
            assert_eq!(
                said.matches(&format!("\n  {reason}: ")).count(),
                1,
                "{said}"
            );
        }
    }

    #[test]
    fn a_build_stopped_by_a_message_without_an_id_says_the_warnings_too() {
        let more = "  save.textContent = 'Save'\n  save.title = 'Save it'\n";
        let app = APP.replace("  save.textContent = 'Save'\n", more);
        let unbegun = unbegun_of(&app, |_| ());
        assert!(matches!(unbegun.failure, BuildFailure::Unresolved(_)));
        also_warns_of_both(&unbegun);
    }

    #[test]
    fn a_build_stopped_by_a_message_without_a_translation_says_the_warnings_too() {
        let unbegun = unbegun_of(APP, |_| ());
        assert!(matches!(unbegun.failure, BuildFailure::Translations(_)));
        also_warns_of_both(&unbegun);
    }

    /// What `unbegun` says of each command it names, with options.
    fn given_options(unbegun: &Unbegun) -> String {
        let options = ["--config", "web.json", "--profile", "web"].map(str::to_owned);
        let said = unbegun.report(&options);
        // But for the options, it is what a reader is told without them.
        assert_eq!(
            said.replace(" --config web.json --profile web", ""),
            unbegun
                .to_string()
                .replace(" for the same configuration and profile", "")
        );
        said
    }

    #[test]
    fn a_stopped_build_names_the_update_with_the_options_it_was_given() {
        let more = "  save.textContent = 'Save'\n  save.title = 'Save it'\n";
        let app = APP.replace("  save.textContent = 'Save'\n", more);
        let said = given_options(&unbegun_of(&app, |_| ()));
        assert!(
            said.starts_with(
                "the identity registry does not cover 1 declaration(s); run `intlify registry update --config web.json --profile web`:\n"
            ),
            "{said}"
        );
    }

    #[test]
    fn a_stopped_build_names_the_translation_with_the_options_it_was_given() {
        let said = given_options(&unbegun_of(APP, |_| ()));
        for command in ["sync", "import"] {
            let line = format!("\n    intlify {command} --config web.json --profile web\n");
            assert_eq!(said.matches(&line).count(), 1, "{said}");
        }
    }

    #[test]
    fn a_stopped_build_names_a_new_registry_with_the_options_it_was_given() {
        let said = given_options(&unbegun_of(APP, |root| {
            fs::write(root.join(".intlify/registry/artifacts/registry.json"), "{}").unwrap();
        }));
        for command in ["init", "update"] {
            let line = format!("`intlify registry {command} --config web.json --profile web`");
            assert!(said.contains(&line), "{said}");
        }
    }

    #[test]
    fn a_build_without_a_registry_says_the_warnings_too() {
        let unbegun = unbegun_of(APP, |root| {
            fs::remove_dir_all(root.join(".intlify")).unwrap();
        });
        assert!(
            unbegun
                .to_string()
                .starts_with("no identity registry is kept in "),
            "{unbegun}"
        );
        also_warns_of_both(&unbegun);
    }

    #[test]
    fn a_build_stopped_by_a_diagnostic_says_the_warnings_once() {
        let unbegun = unbegun_of(&APP.replace("intent('Welcome')", "String(1)"), |_| ());
        assert!(unbegun.failure.place().is_some());
        also_warns_of_both(&unbegun);
    }

    #[test]
    fn a_build_whose_sources_cannot_be_read_says_the_warnings_of_the_configuration() {
        let unbegun = unbegun_of(APP, |root| {
            fs::remove_dir_all(root.join("src")).unwrap();
            fs::write(root.join("src"), "").unwrap();
        });
        let reasons: Vec<&str> = unbegun
            .warnings
            .iter()
            .map(|warning| warning.reason.as_str())
            .collect();
        assert_eq!(reasons, [crate::reason::FALLBACK_UNUSED]);
    }

    #[test]
    fn a_failure_without_its_warnings_keeps_what_stopped_the_build() {
        let (_dir, config) = project_with_a_page(&APP.replace("intent('Welcome')", "String(1)"));
        let failure = prepare(&config).unwrap_err();
        assert!(failure.to_string().contains("page-text"), "{failure}");
        // The dev server, which logs them, is not told of them there.
        let bare = failure.clone().without_warnings();
        assert_eq!(bare.place(), failure.place());
        assert!(bare.place().is_some());
        assert!(!bare.to_string().contains("warning"), "{bare}");
        // Nothing else is dropped.
        let changed = BuildFailure::Changed("Store");
        assert_eq!(changed.clone().without_warnings(), changed);
    }

    #[test]
    fn a_build_that_begins_says_what_stops_it() {
        let (_dir, config) = project_with_a_page(APP);
        update(&config).unwrap();
        assert_eq!(begin(&config).unwrap().stopping().count(), 1);
    }

    #[test]
    fn a_build_says_which_files_it_read() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        assert!(build.read("src/app.ts"));
        // A module of the unit's name in another case, one of no file, and
        // one that is no unit are none of the build's.
        for path in ["src/App.ts", "src/made.ts", "lib/app.ts", "src.app.ts"] {
            assert!(!build.read(path), "{path}");
        }
    }

    #[test]
    fn a_build_leaves_out_the_notes_a_command_lists() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join(crate::html::PAGE),
            "<h1 translate=\"no\">Save</h1>\n",
        )
        .unwrap();
        fs::write(
            dir.path().join("src/again.ts"),
            "import { intent } from 'intlify'\nexport const again = () => intent('Welcome')\n",
        )
        .unwrap();
        update(&config).unwrap();
        let reasons = |warnings: &[Warning]| {
            warnings
                .iter()
                .map(|warning| warning.reason.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            reasons(&listed(&config).unwrap().warnings),
            ["text-kept-elsewhere", "message-repeated"]
        );
        for mode in [Mode::Production, Mode::Development] {
            let build = prepare_for(&config, mode).unwrap();
            assert_eq!(reasons(build.warnings()), [""; 0], "{mode:?}");
        }
    }

    #[test]
    fn what_is_not_asked_about_is_listed_only_where_strings_are_asked_about() {
        let (dir, config) = project(APP);
        fs::write(
            dir.path().join("src/modes.ts"),
            "export const MODES = ['dark', 'light']\n",
        )
        .unwrap();
        update(&config).unwrap();
        let unasked = |text_check: bool| {
            let config = ProjectConfig {
                text_check,
                ..config.clone()
            };
            let places = listed(&config).unwrap().unasked?;
            Some(places.iter().map(ToString::to_string).collect::<Vec<_>>())
        };
        let places = ["src/modes.ts:1:23  'dark'", "src/modes.ts:1:31  'light'"];
        assert_eq!(unasked(true), Some(places.map(str::to_owned).to_vec()));
        assert_eq!(unasked(false), None);
    }

    #[test]
    fn a_failure_is_placed_at_the_first_message_without_a_definition() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Translations(unusable) = &failure else {
            panic!("the build is not refused for the missing translations");
        };
        // The messages are declared in different places.
        let first = unusable[0].place.as_ref().unwrap();
        assert_ne!(Some(first), unusable[2].place.as_ref());
        assert_eq!(failure.place(), Some(first));
    }

    #[test]
    fn a_development_build_renders_untranslated_messages_as_source_and_reports_them() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        assert!(prepare(&config).is_err());
        let build = prepare_for(&config, Mode::Development).unwrap();
        assert_eq!(build.untranslated().len(), 3);
        assert!(build
            .untranslated()
            .iter()
            .all(|requirement| requirement.locale == "ja"));
        // Each is named by its declaration's place and text.
        let texts: Vec<String> = build
            .untranslated()
            .iter()
            .map(|requirement| build.place_of(&requirement.intent_id).unwrap().to_string())
            .collect();
        assert!(
            texts.contains(&"src/app.ts:10:22  'Save'".to_owned()),
            "{texts:?}"
        );
        let module = build.locale_module("ja").unwrap();
        assert!(module.contains("return \"Save\""));
        assert!(prepare_for(&config, Mode::Production).is_err());
    }

    #[test]
    fn a_development_build_throws_value_failures_and_a_production_build_reports_them() {
        let (_dir, config) = project(APP);
        let production = prepare(&config).unwrap();
        assert!(production.catalog_module().starts_with(&format!(
            concat!(
                "// Generated by intlify. Do not edit.\n",
                "export const errors = \"report\"\n",
                "export const release = \"{}\"\n",
                "export const locales = {{\n",
            ),
            production.release().unwrap().link
        )));
        let development = prepare_for(&config, Mode::Development).unwrap();
        assert!(development
            .catalog_module()
            .contains("\nexport const errors = \"throw\"\nexport const release = null\n"));
    }

    #[test]
    fn a_development_build_records_the_text_each_locale_gives() {
        let (_dir, config) = project(APP);
        let development = prepare_for(&config, Mode::Development).unwrap();
        assert_eq!(
            development.catalog_module(),
            concat!(
                "// Generated by intlify. Do not edit.\n",
                "import { recorded } from \"virtual:intlify/passed\"\n",
                "export const errors = \"throw\"\n",
                "export const release = null\n",
                "export const locales = {\n",
                "  \"en\": () => import(\"virtual:intlify/locale/en\").then(recorded),\n",
                "}\n",
            )
        );
    }

    #[test]
    fn a_development_build_records_what_a_unit_keeps_as_written() {
        let (_dir, config) = project(APP);
        let build = prepare_for(&config, Mode::Development).unwrap();
        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(
            lowered.contains("  brand.textContent = kept('Intlify', true)\n"),
            "{lowered}"
        );
        assert!(
            lowered.ends_with("}\nimport { kept as kept } from \"virtual:intlify/passed\"\n"),
            "{lowered}"
        );
    }

    #[test]
    fn a_script_that_is_no_module_records_nothing_and_so_imports_nothing() {
        let (_dir, config) = project(APP);
        let build = prepare_for(&config, Mode::Development).unwrap();
        let lowered = build.transform_script("src/app.ts", APP).unwrap().unwrap();
        assert!(
            lowered.contains("  brand.textContent = ('Intlify')\n"),
            "{lowered}"
        );
        assert!(!lowered.contains(PASSED_MODULE), "{lowered}");
    }

    #[test]
    fn a_production_build_lowers_a_script_as_it_does_a_module() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let lowered = build.transform("src/app.ts", APP).unwrap();
        assert!(lowered.is_some());
        assert_eq!(build.transform_script("src/app.ts", APP).unwrap(), lowered);
    }

    #[test]
    fn a_production_build_records_nothing() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let catalog = build.catalog_module();
        assert!(
            catalog.contains("  \"en\": () => import(\"virtual:intlify/locale/en\"),\n"),
            "{catalog}"
        );
        assert!(!catalog.contains(PASSED_MODULE), "{catalog}");
        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(
            lowered.contains("  brand.textContent = ('Intlify')\n"),
            "{lowered}"
        );
        assert!(!lowered.contains(PASSED_MODULE), "{lowered}");
        let module = build.locale_module("en").unwrap();
        assert!(!module.contains(PASSED_MODULE), "{module}");
    }

    /// A Japanese definition of each message of [`APP`].
    fn in_japanese(message: &SourceMessage) -> String {
        if message.parameters.is_empty() {
            "訳".to_owned()
        } else {
            "こんにちは {$name}".to_owned()
        }
    }

    #[test]
    fn a_production_build_gives_its_modules_and_units_one_link_identity() {
        let (dir, _config) = project(APP);
        let config = translated_into_ja(&dir, in_japanese);
        let build = prepare(&config).unwrap();
        let release = build.release().unwrap();
        let exported = format!("export const release = \"{}\"\n", release.link);
        assert!(build.catalog_module().contains(&exported));
        for locale in ["en", "ja"] {
            assert!(build.locale_module(locale).unwrap().ends_with(&exported));
        }
        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(
            lowered.contains(&format!(".admit(\"{}\", \"src/app.ts\")\n", release.link)),
            "{lowered}"
        );
        // Each requested locale selects one definition of each message,
        // written in that locale.
        let messages = source_messages(&config).unwrap();
        assert_eq!(release.selections.len(), messages.len() * 2);
        for selection in &release.selections {
            assert_eq!(selection.definition_locale, selection.locale);
            assert!(messages.iter().any(|message| {
                message.intent_id == selection.intent_id && message.revision == selection.revision
            }));
        }
        let ja: Vec<&str> = release
            .selections
            .iter()
            .filter(|selection| selection.locale == "ja")
            .map(|selection| selection.intent_id.as_str())
            .collect();
        assert_eq!(ja.len(), messages.len());
    }

    #[test]
    fn a_development_build_carries_no_link_identity() {
        let (_dir, config) = project(APP);
        let build = prepare_for(&config, Mode::Development).unwrap();
        assert!(build.release().is_none());
        assert!(!build
            .locale_module("en")
            .unwrap()
            .contains("export const release"));
        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(!lowered.contains(".admit("), "{lowered}");
    }

    #[test]
    fn the_link_identity_follows_the_messages_and_not_the_rest_of_the_sources() {
        let (dir, _config) = project(APP);
        let config = translated_into_ja(&dir, in_japanese);
        let built = |config: &ProjectConfig| prepare(config).unwrap();
        let first = built(&config);
        fs::write(dir.path().join("src/main.ts"), format!("{MAIN}// end\n")).unwrap();
        let edited = built(&config);
        let release = |build: &Build| build.release().unwrap().clone();
        assert_ne!(
            release(&edited).basis.sources,
            release(&first).basis.sources
        );
        assert_eq!(release(&edited).link, release(&first).link);
        assert_eq!(edited.locale_module("ja"), first.locale_module("ja"));
        translated_into_ja(&dir, |message| format!("{}!", in_japanese(message)));
        let retranslated = built(&config);
        assert_ne!(release(&retranslated).link, release(&first).link);
        assert_ne!(
            release(&retranslated).selections,
            release(&first).selections
        );
    }

    #[test]
    fn a_build_names_what_changed_since_it_read_the_project() {
        for mode in [Mode::Production, Mode::Development] {
            let (dir, _config) = project(APP);
            let config = translated_into_ja(&dir, in_japanese);
            let build = prepare_for(&config, mode).unwrap();
            let changed = |config: &ProjectConfig| match build.unchanged(config) {
                Err(BuildFailure::Changed(part)) => part,
                other => panic!("the change is not named: {other:?}"),
            };
            assert_eq!(build.unchanged(&config), Ok(()));
            translated_into_ja(&dir, |message| format!("{}!", in_japanese(message)));
            assert_eq!(changed(&config), "Store");
            translated_into_ja(&dir, in_japanese);
            let main = dir.path().join("src/main.ts");
            fs::write(&main, format!("{MAIN}// end\n")).unwrap();
            assert_eq!(changed(&config), "sources");
            fs::write(&main, MAIN).unwrap();
            let mut other = config.clone();
            other.default_requested_locale = "ja".to_owned();
            assert_eq!(changed(&other), "configuration");
            // What is as it was again is no change.
            assert_eq!(build.unchanged(&config), Ok(()));
            let app = dir.path().join("src/app.ts");
            fs::write(&app, APP.replace("'Save'", "'Save changes'")).unwrap();
            update(&config).unwrap();
            fs::write(&app, APP).unwrap();
            assert_eq!(changed(&config), "identity registry");
            assert_eq!(
                build.unchanged(&config).unwrap_err().to_string(),
                "the identity registry changed during the build; build again from one state of the project"
            );
        }
    }

    #[test]
    fn a_unit_that_comes_or_goes_is_a_change_of_the_sources() {
        let (dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let added = dir.path().join("src/added.ts");
        fs::write(&added, "export {}\n").unwrap();
        assert_eq!(
            build.unchanged(&config),
            Err(BuildFailure::Changed("sources"))
        );
        fs::remove_file(&added).unwrap();
        assert_eq!(build.unchanged(&config), Ok(()));
        fs::remove_file(dir.path().join("src/main.ts")).unwrap();
        assert_eq!(
            build.unchanged(&config),
            Err(BuildFailure::Changed("sources"))
        );
    }

    #[test]
    fn a_file_the_configuration_excludes_is_no_change_of_the_sources() {
        let (dir, mut config) = project(APP);
        config.exclude = Exclude::new(vec![Pattern::parse("**/*.test.*").unwrap()]);
        let build = prepare(&config).unwrap();
        fs::write(dir.path().join("src/app.test.ts"), "export {}\n").unwrap();
        assert_eq!(build.unchanged(&config), Ok(()));
    }

    #[test]
    fn a_build_names_the_file_it_cannot_read_again() {
        let (dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let store = dir.path().join(".intlify/store/en.json");
        fs::create_dir_all(&store).unwrap();
        assert!(matches!(
            build.unchanged(&config),
            Err(BuildFailure::Store(StoreFailure::Unreadable(path, _))) if path == store
        ));
        fs::remove_dir(&store).unwrap();
        let current = dir.path().join(".intlify/registry/current.json");
        let kept = fs::read(&current).unwrap();
        fs::write(&current, "<<<<<<< HEAD\n").unwrap();
        assert!(matches!(
            build.unchanged(&config),
            Err(BuildFailure::Identity(IdentityFailure::State(StateFailure::Unreadable(path, _))))
                if path == current
        ));
        fs::remove_file(&current).unwrap();
        assert!(matches!(
            build.unchanged(&config),
            Err(BuildFailure::Identity(IdentityFailure::Uninitialized(_)))
        ));
        fs::write(&current, kept).unwrap();
        fs::remove_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src"), "").unwrap();
        assert!(matches!(
            build.unchanged(&config),
            Err(BuildFailure::Identity(IdentityFailure::Capture(_)))
        ));
    }

    #[test]
    fn a_prepared_build_makes_every_module_without_reading_a_file() {
        for mode in [Mode::Production, Mode::Development] {
            let (dir, _config) = project(APP);
            let config = translated_into_ja(&dir, in_japanese);
            let made = |build: &Build| {
                let units = [("src/app.ts", APP), ("src/main.ts", MAIN)]
                    .map(|(path, code)| build.transform(path, code).unwrap());
                let modules =
                    ["en", "ja"].map(|locale| build.locale_module(locale).map(str::to_owned));
                (units, modules, build.catalog_module())
            };
            let build = prepare_for(&config, mode).unwrap();
            let before = made(&build);
            assert!(before.0[0].is_some() && before.1.iter().all(Option::is_some));
            fs::remove_dir_all(dir.path()).unwrap();
            assert_eq!(made(&build), before);
        }
    }

    #[test]
    fn a_build_holds_a_unit_as_it_read_it() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        assert!(build.holds("src/app.ts", APP));
        assert!(!build.holds("src/app.ts", MAIN));
        assert!(!build.holds("src/added.ts", APP));
    }

    #[test]
    fn a_production_build_of_a_project_without_a_registry_says_to_keep_one() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
        fs::create_dir_all(dir.path().join("src")).unwrap();
        fs::write(dir.path().join("src/app.ts"), APP).unwrap();
        let config = read_config(&dir.path().join("intlify.config.json"), None).unwrap();
        let failure = prepare(&config).unwrap_err();
        assert!(
            matches!(
                failure,
                BuildFailure::Identity(IdentityFailure::Uninitialized(_))
            ),
            "{failure}"
        );
    }

    #[test]
    fn a_production_build_names_a_store_file_it_cannot_read() {
        let (dir, config) = project(APP);
        fs::create_dir_all(dir.path().join(".intlify/store/en.json")).unwrap();
        let failure = prepare(&config).unwrap_err();
        assert!(
            matches!(&failure, BuildFailure::Store(StoreFailure::Unreadable(path, _)) if path.ends_with(".intlify/store/en.json")),
            "{failure}"
        );
    }

    #[test]
    fn a_build_that_cannot_read_a_file_of_the_store_says_to_put_it_back() {
        let failure = BuildFailure::Store(StoreFailure::Unreadable(
            std::path::PathBuf::from("ja.json"),
            "not JSON".to_owned(),
        ));
        assert_eq!(
            failure.to_string(),
            "ja.json: not JSON; put that file back as it was before a merge, an editor, or a formatter broke it, such as from version control, which loses the translations imported since, and those of the other side of a merge, or, only when no copy from before is left, remove it and translate into its locale anew"
        );
    }

    #[test]
    fn the_patterns_of_a_build_are_those_it_read() {
        let (_dir, mut config) = project(APP);
        config.exclude = Exclude::new(vec![Pattern::parse("**/*.test.*").unwrap()]);
        for mode in [Mode::Production, Mode::Development] {
            let build = prepare_for(&config, mode).unwrap();
            let by = |path: &str| build.excluded_by(path).map(Pattern::as_str);
            assert_eq!(by("src/app.test.ts"), Some("**/*.test.*"));
            assert_eq!(by("src/app.ts"), None);
        }
    }

    #[test]
    fn a_build_reads_no_file_the_registry_does_not_name() {
        let (dir, config) = project(APP);
        let stray = dir.path().join(".intlify/registry/notes.json");
        fs::create_dir(&stray).unwrap();
        let build = prepare_for(&config, Mode::Development).unwrap();
        fs::remove_dir(&stray).unwrap();
        fs::write(&stray, "{}").unwrap();
        assert_eq!(build.unchanged(&config), Ok(()));
    }

    #[test]
    fn a_development_update_publishes_what_a_manual_one_would_and_refuses_the_rest() {
        let (dir, config) = project(APP);
        let path = dir.path().join("src/app.ts");
        let edited = APP.replace("'Save'", "'Save changes'");
        fs::write(&path, &edited).unwrap();
        assert!(matches!(
            crate::identity::update_in_development(&config).map(|outcome| outcome.report),
            Ok(crate::identity::UpdateReport::Updated(changes))
                if (changes.kept, changes.continued.len()) == (2, 1)
        ));
        fs::write(
            &path,
            edited.replace("'Save changes'\n", "intent('Save changes')\n"),
        )
        .unwrap();
        assert!(matches!(
            crate::identity::update_in_development(&config),
            Err(IdentityFailure::Unresolved(items, _)) if !items.is_empty()
        ));
    }

    #[test]
    fn a_development_update_that_stops_leaves_the_warnings_to_the_session() {
        let (_dir, config) = project_with_a_page(&APP.replace("intent('Welcome')", "String(1)"));
        let stopped = update(&config).unwrap_err();
        let IdentityFailure::Blocked(items, warnings) = &stopped else {
            panic!("a stop of the analysis: {stopped}");
        };
        assert_eq!((items.len(), warnings.len()), (1, 1));
        assert_eq!(
            crate::identity::update_in_development(&config),
            Err(IdentityFailure::Blocked(items.clone(), Vec::new()))
        );
    }

    /// The application with a help sentence whose link the page assembles
    /// into DOM nodes, `help` written in place of its use.
    fn with_help(help: &str) -> String {
        APP.replace(
            "import { intent, mf2, noIntent } from 'intlify'\n",
            "import { intent, mf2, noIntent } from 'intlify'\nimport { intentNodes } from 'intlify/dom'\n\nconst help = mf2`Read the {#link}guide{/link}, {$name}.`\n",
        )
        .replace(
            "  brand.textContent = noIntent('Intlify', 'Product name')\n",
            &format!("  brand.textContent = noIntent('Intlify', 'Product name')\n{help}"),
        )
    }

    #[test]
    fn an_assembling_use_is_lowered_to_the_bindings_nodes_and_its_message_has_parts() {
        let app = with_help(
            "  const link = () => document.createElement('a')\n  document.body.append(intentNodes(help, { link }, { name }))\n",
        );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        // The help sentence has parts and no text function; the others
        // have text and no parts.
        let line = module
            .lines()
            .find(|line| line.starts_with("export const parts = "))
            .unwrap();
        let entries: Vec<&str> = line["export const parts = [".len()..line.len() - 1]
            .split(", ")
            .collect();
        let help = entries.iter().position(|entry| *entry != "null").unwrap();
        assert_eq!(entries.iter().filter(|entry| **entry != "null").count(), 1);
        assert!(module.contains(&format!("function parts{help}(slots, context) {{")));
        assert!(!module.contains(&format!("function message{help}(")));
        assert!(module.contains("[0, \"link\"], \"guide\", [1, \"link\"]"));
        let markup = module
            .lines()
            .find(|line| line.starts_with("export const markup = "))
            .unwrap();
        assert_eq!(markup.matches("[\"link\"]").count(), 1);

        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        assert!(!lowered.contains("from 'intlify"));
        assert!(lowered.contains("  const nodes = binding.nodes\n"));
        // The mapping and the parameters are kept as written, in order.
        assert!(lowered.contains("document.body.append(nodes(help, 3, { link }, { name }))"));
    }

    #[test]
    fn a_choice_and_an_inline_message_are_assembled_as_a_declaration_is() {
        let app = with_help(
            "  const link = () => document.createElement('a')\n  document.body.append(intentNodes(name ? help : other, { link }, { name }))\n  document.body.append(intentNodes('Open the {#link}guide{/link}.', { link }))\n",
        )
        .replace(
            "const help = mf2`Read the {#link}guide{/link}, {$name}.`\n",
            "const help = mf2`Read the {#link}guide{/link}, {$name}.`\nconst other = mf2`See the {#link}guide{/link}, {$name}.`\n",
        );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let line = module
            .lines()
            .position(|line| line.contains("return [\"Open the \""))
            .unwrap();
        // `function partsN(slots, context) {` is the line before.
        let header = module.lines().nth(line - 1).unwrap();
        let open: usize = header["function parts".len()..header.find('(').unwrap()]
            .parse()
            .unwrap();
        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        assert!(lowered
            .contains("document.body.append(nodes(name ? help : other, 3, { link }, { name }))"));
        assert!(lowered.contains(&format!(
            "document.body.append(nodes(handles[{open}], 4, {{ link }}))"
        )));
    }

    #[test]
    fn a_module_no_use_assembles_ships_no_parts() {
        let (_dir, config) = project(APP);
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        assert!(!module.contains("export const parts"));
        let lowered = build.transform("src/app.ts", APP).unwrap().unwrap();
        assert!(!lowered.contains("binding.nodes"));
    }

    #[test]
    fn a_message_no_use_reads_is_built_in_neither_form() {
        // Declared and never used, the help sentence is an intent all the
        // same, which nothing formats to text or assembles.
        let (_dir, config) = project(&with_help(""));
        let build = prepare(&config).unwrap();
        let module = build.locale_module("en").unwrap();
        let messages = module
            .lines()
            .find(|line| line.starts_with("export const messages = "))
            .unwrap();
        assert_eq!(messages.matches("null").count(), 1, "{messages}");
        assert!(!module.contains("export const parts"));
    }

    #[test]
    fn a_unit_that_imports_only_the_dom_intrinsics_is_lowered() {
        // As with `intlify`, the import is removed though nothing uses it.
        let (dir, config) = project(APP);
        let unused = "import { intentNodes } from 'intlify/dom'\nexport function render() {}\n";
        fs::write(dir.path().join("src/unused.ts"), unused).unwrap();
        update(&config).unwrap();
        let build = prepare(&config).unwrap();
        let lowered = build.transform("src/unused.ts", unused).unwrap().unwrap();
        assert!(!lowered.contains("from 'intlify/dom'"), "{lowered}");
    }

    #[test]
    fn a_message_formatted_to_text_and_assembled_has_both_forms_from_one_evaluation() {
        let app = with_help(
            "  const link = () => document.createElement('a')\n  save.title = intent(help, { name })\n  document.body.append(intentNodes(help, { link }, { name }))\n",
        );
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        // The text use draws no warning once a use assembles the message.
        assert!(build.warnings().is_empty(), "{:?}", build.warnings());
        let module = build.locale_module("en").unwrap();
        // The text function joins the strings of the parts function.
        let handle = handle_of(module, "  return joined(parts");
        assert!(module.contains(&format!("  return joined(parts{handle}(slots, context))\n")));
        assert!(module.contains(&format!("function parts{handle}(slots, context) {{")));
        let lowered = build.transform("src/app.ts", &app).unwrap().unwrap();
        assert!(lowered.contains("save.title = format(help, 3, { name })"));
        assert!(lowered.contains("nodes(help, 4, { link }, { name })"));
    }

    #[test]
    fn a_message_with_markup_only_formatted_to_text_warns_at_its_declaration() {
        let app = with_help("  save.title = intent(help, { name })\n");
        let (_dir, config) = project(&app);
        let build = prepare(&config).unwrap();
        let warnings: Vec<(String, &str)> = build
            .warnings()
            .iter()
            .map(|warning| (warning.place.location(), warning.reason.as_str()))
            .collect();
        assert_eq!(
            warnings,
            [("src/app.ts:4:14".to_owned(), "markup-not-assembled")]
        );
        let module = build.locale_module("en").unwrap();
        assert!(!module.contains("export const parts"));
    }

    #[test]
    fn a_mapping_without_a_markup_name_of_the_message_stops_the_build() {
        let assembling = with_help(
            "  const link = () => document.createElement('a')\n  document.body.append(intentNodes(help, { link }, { name }))\n",
        );
        let (_dir, config) = project(&assembling);
        let edited = assembling.replace("{ link }, { name }", "{ anchor: link }, { name }");
        std::fs::write(config.root.join("src/app.ts"), edited).unwrap();
        let failure = prepare(&config).unwrap_err();
        let BuildFailure::Identity(IdentityFailure::Blocked(items, _)) = &failure else {
            panic!("a blocked analysis: {failure}");
        };
        assert_eq!(items.len(), 1);
        let text = failure.to_string();
        assert!(text.contains("link"), "{text}");
    }

    /// The Japanese Store of the help sentence's project in `dir`, with
    /// `help` as its translation.
    fn help_in_japanese(dir: &tempfile::TempDir, help: &str) -> ProjectConfig {
        translated_into_ja(dir, |message| {
            if message.mf2_source.contains("{#link}") {
                help.to_owned()
            } else if message.parameters.is_empty() {
                "訳".to_owned()
            } else {
                "こんにちは、{$name}".to_owned()
            }
        })
    }

    #[test]
    fn a_translation_whose_markup_does_not_nest_stops_only_a_build_that_assembles_it() {
        // The same markup as the source's, in another order.
        let unnested = "{$name}さん、{/link}ガイド{#link}を読んでください。";
        // A text use shows no markup, so the translation builds.
        let (dir, _config) = project(&with_help("  save.title = intent(help, { name })\n"));
        let config = help_in_japanese(&dir, unnested);
        let build = prepare(&config).unwrap();
        assert!(build.locale_module("ja").unwrap().contains("ガイド"));

        let (dir, _config) = project(&with_help(
            "  const link = () => document.createElement('a')\n  document.body.append(intentNodes(help, { link }, { name }))\n",
        ));
        let config = help_in_japanese(&dir, unnested);
        let failure = prepare(&config).unwrap_err();
        let (translation, why) = invalid(&failure);
        assert_eq!(translation.locale, "ja");
        assert_eq!(why, Unsupported::MarkupUnnested.to_string());
        assert!(translation.place.is_some());
        // A translation that nests builds, with its link moved.
        let config = help_in_japanese(&dir, "{$name}さん、{#link}ガイド{/link}を読んでください。");
        let build = prepare(&config).unwrap();
        assert!(build
            .locale_module("ja")
            .unwrap()
            .contains("\"さん、\", [0, \"link\"], \"ガイド\", [1, \"link\"]"));
    }

    #[test]
    fn a_translation_that_drops_a_link_stops_the_build() {
        let (dir, _config) = project(&with_help("  save.title = intent(help, { name })\n"));
        let config = help_in_japanese(&dir, "{$name}さん、ガイドを読んでください。");
        let failure = prepare(&config).unwrap_err();
        let (_, why) = invalid(&failure);
        assert_eq!(why, Unsupported::MarkupMismatch(String::new()).to_string());
    }

    /// The one translation `failure` names as not valid, and why.
    fn invalid(failure: &BuildFailure) -> (&UnusableTranslation, &str) {
        let BuildFailure::Translations(unusable) = failure else {
            panic!("the translation is not refused: {failure}");
        };
        assert_eq!(unusable.len(), 1, "{failure}");
        let TranslationProblem::Invalid(why) = &unusable[0].problem else {
            panic!("the translation is not named as not valid: {failure}");
        };
        (&unusable[0], why)
    }
}
