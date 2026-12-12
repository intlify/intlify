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

use std::collections::BTreeMap;
use std::fmt::{self, Write as _};

use intlify_authoring::{AuthoringArtifact, Detail, Diagnostic, Occurrence, OccurrenceRole};
use intlify_authoring_identity::{
    compile, Compilation, CompileEvidence, CompiledScope, IdentityWorkspace, PreviousUpdate,
    RetainedSources,
};
use intlify_authoring_js::Grammar;
use intlify_local_host::host::{read_state, StateRead};
use intlify_planning::{link, link_for_development, LinkFailure, Message, Requirement};
use intlify_store::{Store, StoreFailure};
use intlify_sync::SourceMessage;
use intlify_target_web::{
    check_message, emit_locale_module, imports_values_from, lower_module, LocaleMessage,
    LoweringFailure, Site, Unsupported,
};

use crate::analysis::{self, Analysis, INTRINSICS_MODULE};
use crate::config::ProjectConfig;
use crate::identity::{
    edits_from_kept, identity_limits, restored, state_dir, IdentityFailure, Place, Places,
    CAPTURE_LIMITS, STATE_LIMITS,
};
use crate::sources::{capture_sources, snapshot_of, unit_of, CapturedUnit};
use crate::sync::store_dir;

/// The prefix of the virtual module of one locale.
pub const LOCALE_MODULE: &str = "virtual:intlify/locale/";

/// A prepared build.
#[derive(Debug, Clone)]
pub struct Build {
    units: BTreeMap<String, UnitBuild>,
    locales: Vec<String>,
    modules: BTreeMap<String, String>,
    untranslated: Vec<Requirement>,
    places: BTreeMap<String, Place>,
}

#[derive(Debug, Clone)]
struct UnitBuild {
    grammar: Grammar,
    bytes: Vec<u8>,
    sites: Vec<Site>,
}

/// Why a build cannot be prepared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuildFailure {
    /// The registry or the sources cannot be read or analyzed.
    Identity(IdentityFailure),
    /// The registry does not establish some declarations, each with its
    /// place and why; an identity update has to settle them first.
    Unresolved(Vec<Uncovered>),
    /// Compilation could not run.
    Compile(String),
    /// The Store cannot be read.
    Store(StoreFailure),
    /// Some requested locale has no definition for some message; the places
    /// of the messages' declarations, by Intent ID, name them.
    Link(LinkFailure, BTreeMap<String, Place>),
    /// A message is outside the first execution profile.
    Unsupported {
        /// Its Intent ID.
        intent_id: String,
        /// The locale of the definition.
        locale: String,
        /// Why.
        reason: Unsupported,
    },
    /// A module could not be lowered.
    Lowering(String, LoweringFailure),
    /// The code to transform is not the code the build was prepared from.
    Stale(String),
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
    /// one in a source unit: a declaration the registry does not establish,
    /// or a message without a definition. A unit that cannot be lowered, or
    /// is stale, is the unit being lowered, and the other failures name no
    /// declaration.
    #[must_use]
    pub fn place(&self) -> Option<&Place> {
        // A place at line 0 names only a unit.
        let in_unit = |place: &&Place| place.line > 0;
        match self {
            Self::Unresolved(items) => items.iter().map(|item| &item.place).find(in_unit),
            Self::Link(LinkFailure::Missing(requirements), places) => requirements
                .iter()
                .filter_map(|requirement| places.get(&requirement.intent_id))
                .find(in_unit),
            _ => None,
        }
    }
}

impl fmt::Display for BuildFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Identity(failure) => write!(f, "{failure}"),
            Self::Unresolved(items) => {
                write!(
                    f,
                    "the identity registry does not cover {} declaration(s); run `intlify identity update`:",
                    items.len()
                )?;
                for item in items {
                    write!(f, "\n  {}\n    {}", item.place, item.reason)?;
                }
                Ok(())
            }
            Self::Compile(reason) => write!(f, "the sources cannot be compiled: {reason}"),
            Self::Store(failure) => write!(f, "{failure}"),
            Self::Link(LinkFailure::Missing(requirements), places) => {
                write!(
                    f,
                    "{} message(s) have no selected definition; run `intlify sync` and `intlify import`:",
                    requirements.len()
                )?;
                for requirement in requirements {
                    match places.get(&requirement.intent_id) {
                        Some(place) => write!(f, "\n  {place}  in {}", requirement.locale)?,
                        None => write!(
                            f,
                            "\n  {} ({}) in {}",
                            requirement.intent_id, requirement.revision, requirement.locale
                        )?,
                    }
                }
                Ok(())
            }
            Self::Unsupported {
                intent_id,
                locale,
                reason,
            } => write!(f, "message {intent_id} in {locale}: {reason}"),
            Self::Lowering(path, failure) => write!(f, "{path}: {failure}"),
            Self::Stale(path) => write!(f, "{path} changed since the build was prepared"),
        }
    }
}

/// Lower the unit at `path` from `code`, the build tool's code of that unit,
/// in a build of `mode` prepared from the project's files. The generated
/// modules come from the files too, so code that differs from the unit's
/// file is refused as stale rather than lowered against messages it does not
/// have.
pub fn transform_unit(
    config: &ProjectConfig,
    path: &str,
    code: &str,
    mode: Mode,
) -> Result<Option<String>, BuildFailure> {
    prepare_for(config, &BTreeMap::new(), mode)?.transform(path, code)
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
    units: Vec<CapturedUnit>,
    analysis: Analysis,
    scope: Box<CompiledScope>,
}

/// Compile the project against its kept registry, with `overrides`
/// replacing the captured bytes of units by their path below the project
/// root. Nothing is written.
pub(crate) fn compile_project(
    config: &ProjectConfig,
    overrides: &BTreeMap<String, Vec<u8>>,
) -> Result<Compiled, BuildFailure> {
    let dir = state_dir(&config.root);
    let kept = match read_state(&dir, &STATE_LIMITS)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::State(failure)))?
    {
        StateRead::Absent => {
            return Err(BuildFailure::Identity(IdentityFailure::Uninitialized(dir)));
        }
        StateRead::Present(kept) => kept,
    };
    let context = analysis::context_for(config)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Analysis(failure)))?;
    let generation = restored(&context, &kept).map_err(BuildFailure::Identity)?;

    let mut units = capture_sources(&config.root, &config.owner, &CAPTURE_LIMITS)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Capture(failure)))?;
    for unit in &mut units {
        if let Some(bytes) = overrides.get(&unit.path) {
            let token = unit_of(&unit.path).expect("a captured unit has a name");
            unit.snapshot = snapshot_of(&config.owner, &token, unit.grammar, bytes);
            unit.bytes.clone_from(bytes);
        }
    }
    let analysis = analysis::analyze(config, &context, &units)
        .map_err(|failure| BuildFailure::Identity(IdentityFailure::Analysis(failure)))?;
    let (edits, retained) = edits_from_kept(&kept, &units).map_err(BuildFailure::Identity)?;
    let retained = RetainedSources::new(retained)
        .map_err(|failure| BuildFailure::Compile(format!("retained sources: {failure:?}")))?;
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
    .map_err(|failure| BuildFailure::Compile(format!("{failure:?}")))?;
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
        units,
        analysis,
        scope,
    })
}

/// What synchronization needs of each compiled message, in Intent ID order.
pub fn source_messages(config: &ProjectConfig) -> Result<Vec<SourceMessage>, BuildFailure> {
    let Compiled {
        units,
        analysis,
        scope,
    } = compile_project(config, &BTreeMap::new())?;
    let inventory = analysis.inventory.inventory();
    let places = Places::new(&units);
    let mut messages = Vec::with_capacity(scope.intents().len());
    for intent in scope.intents().iter().map(AuthoringArtifact::body) {
        let declaration = inventory
            .declarations()
            .iter()
            .find(|facts| facts.occurrence() == intent.declaration())
            .ok_or_else(|| BuildFailure::Compile("an Intent without its declaration".to_owned()))?;
        let place = places.of(declaration.occurrence());
        messages.push(SourceMessage {
            intent_id: intent.intent_id().value().as_str().to_owned(),
            revision: intent.intent_revision().as_str().to_owned(),
            mf2_source: declaration.mf2_source().to_owned(),
            parameters: declaration.projection().parameters.to_vec(),
            description: declaration
                .projection()
                .description
                .as_ref()
                .map(|description| description.as_str().to_owned()),
            place: place.location(),
            text: place.text,
        });
    }
    messages.sort_by(|left, right| left.intent_id.cmp(&right.intent_id));
    Ok(messages)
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

/// Prepare a production build of the project, with `overrides` replacing
/// the captured bytes of units by their path below the project root.
pub fn prepare(
    config: &ProjectConfig,
    overrides: &BTreeMap<String, Vec<u8>>,
) -> Result<Build, BuildFailure> {
    prepare_for(config, overrides, Mode::Production)
}

/// Prepare a build of the project in `mode`.
pub fn prepare_for(
    config: &ProjectConfig,
    overrides: &BTreeMap<String, Vec<u8>>,
    mode: Mode,
) -> Result<Build, BuildFailure> {
    let Compiled {
        units,
        analysis,
        scope,
    } = compile_project(config, overrides)?;

    // Handles in Intent ID order.
    let inventory = analysis.inventory.inventory();
    let mut intents: Vec<_> = scope
        .intents()
        .iter()
        .map(AuthoringArtifact::body)
        .collect();
    intents.sort_by(|left, right| {
        left.intent_id()
            .value()
            .as_str()
            .cmp(right.intent_id().value().as_str())
    });
    let mut handles: BTreeMap<&Occurrence, usize> = BTreeMap::new();
    let mut messages = Vec::with_capacity(intents.len());
    for (handle, intent) in intents.iter().enumerate() {
        let declaration = inventory
            .declarations()
            .iter()
            .find(|facts| facts.occurrence() == intent.declaration())
            .ok_or_else(|| BuildFailure::Compile("an Intent without its declaration".to_owned()))?;
        handles.insert(intent.declaration(), handle);
        messages.push(Message {
            intent_id: intent.intent_id().value().as_str().to_owned(),
            revision: intent.intent_revision().as_str().to_owned(),
            parameters: declaration.projection().parameters.to_vec(),
            source: declaration.projection().message.clone(),
        });
    }
    let store = Store::read(
        &store_dir(&config.root),
        &config.owner,
        &config.requested_locales,
    )
    .map_err(BuildFailure::Store)?;
    // Where each message is declared, to name it for a reader.
    let places: BTreeMap<String, Place> = {
        let places = Places::new(&units);
        intents
            .iter()
            .map(|intent| {
                (
                    intent.intent_id().value().as_str().to_owned(),
                    places.of(intent.declaration()),
                )
            })
            .collect()
    };
    let (linked, untranslated) = match mode {
        Mode::Production => (
            link(
                &messages,
                &config.requested_locales,
                &config.default_source_locale,
                &store,
            )
            .map_err(|failure| BuildFailure::Link(failure, places.clone()))?,
            Vec::new(),
        ),
        Mode::Development => link_for_development(
            &messages,
            &config.requested_locales,
            &config.default_source_locale,
            &store,
        ),
    };

    let mut modules = BTreeMap::new();
    for (locale, definitions) in linked.locales.iter().zip(&linked.definitions) {
        let mut entries = Vec::with_capacity(definitions.len());
        for (message, definition) in messages.iter().zip(definitions) {
            let segments = check_message(definition, &message.parameters).map_err(|reason| {
                BuildFailure::Unsupported {
                    intent_id: message.intent_id.clone(),
                    locale: locale.clone(),
                    reason,
                }
            })?;
            entries.push(LocaleMessage {
                segments,
                parameters: message.parameters.clone(),
            });
        }
        modules.insert(locale.clone(), emit_locale_module(locale, &entries));
    }

    let mut by_unit: BTreeMap<&str, UnitBuild> = units
        .iter()
        .map(|unit| {
            (
                unit.snapshot.unit().as_str(),
                UnitBuild {
                    grammar: unit.grammar,
                    bytes: unit.bytes.clone(),
                    sites: Vec::new(),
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
    let role_of = |occurrence: &Occurrence| occurrence.role();
    for facts in inventory.declarations() {
        if role_of(facts.occurrence()) == OccurrenceRole::Mf2Declaration {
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
        let [declaration] = facts.declarations() else {
            return Err(BuildFailure::Compile(
                "a use with other than one declaration".to_owned(),
            ));
        };
        let handle = *handles
            .get(declaration)
            .ok_or_else(|| BuildFailure::Compile("a use of an unknown declaration".to_owned()))?;
        let site = match role_of(declaration) {
            OccurrenceRole::UiLiteral => Site::UiLiteral {
                range: range(declaration),
                handle,
                use_index,
            },
            OccurrenceRole::IntentLiteral => Site::InlineIntent {
                call: range(facts.occurrence()),
                handle,
                use_index,
            },
            _ => Site::DeclarationUse {
                call: range(facts.occurrence()),
                use_index,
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
    let units = units
        .iter()
        .map(|unit| {
            let build = by_unit
                .remove(unit.snapshot.unit().as_str())
                .expect("every captured unit has an entry");
            (unit.path.clone(), build)
        })
        .collect();
    Ok(Build {
        units,
        locales: linked.locales,
        modules,
        untranslated,
        places,
    })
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

    /// Where the message of `intent_id` is declared, for a reader.
    pub fn place_of(&self, intent_id: &str) -> Option<&Place> {
        self.places.get(intent_id)
    }

    /// Whether `path`, below the project root, is a source unit.
    pub fn is_unit(&self, path: &str) -> bool {
        self.units.contains_key(path)
    }

    /// The lowered code of the unit at `path`, when it uses the intrinsics
    /// or imports them; `None` for a unit that does neither, or a path that
    /// is no unit.
    pub fn transform(&self, path: &str, code: &str) -> Result<Option<String>, BuildFailure> {
        let Some(unit) = self.units.get(path) else {
            return Ok(None);
        };
        if unit.bytes != code.as_bytes() {
            return Err(BuildFailure::Stale(path.to_owned()));
        }
        let typescript = matches!(unit.grammar, Grammar::TsModule | Grammar::TsScript);
        if unit.sites.is_empty() && !imports_values_from(code, typescript, INTRINSICS_MODULE) {
            return Ok(None);
        }
        lower_module(code, typescript, INTRINSICS_MODULE, &unit.sites)
            .map(Some)
            .map_err(|failure| BuildFailure::Lowering(path.to_owned(), failure))
    }

    /// The generated module of `locale`.
    pub fn locale_module(&self, locale: &str) -> Option<&str> {
        self.modules.get(locale).map(String::as_str)
    }

    /// The module listing each locale's module, for the runtime to load.
    pub fn catalog_module(&self) -> String {
        let mut out =
            String::from("// Generated by intlify. Do not edit.\nexport const locales = {\n");
        for locale in &self.locales {
            let name = serde_json::to_string(locale).expect("a string serializes");
            let module = serde_json::to_string(&format!("{LOCALE_MODULE}{locale}"))
                .expect("a string serializes");
            let _ = writeln!(out, "  {name}: () => import({module}),");
        }
        out.push_str("}\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::config::read_config;
    use crate::identity::{init, update};

    const CONFIG: &str = r#"{
  "schemaVersion": "0",
  "profiles": {
    "web-app": {
      "projectId": "storefront",
      "selectionScope": "storefront.web",
      "requestedLocales": ["en"],
      "defaultRequestedLocale": "en",
      "defaultSourceLocale": "en",
      "policies": {},
      "targetProfiles": {},
      "deploymentGroups": {}
    }
  }
}
"#;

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

    fn project(app: &str) -> (tempfile::TempDir, ProjectConfig) {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("intlify.config.json"), CONFIG).unwrap();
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
        // `function messageN(slots) {` is the line before.
        let header = module.lines().nth(line - 1).unwrap();
        header["function message".len()..header.find('(').unwrap()]
            .parse()
            .unwrap()
    }

    #[test]
    fn a_build_lowers_the_application_and_generates_each_locale() {
        let (dir, config) = project(APP);
        let build = prepare(&config, &BTreeMap::new()).unwrap();
        assert_eq!(build.locales(), ["en"]);
        let module = build.locale_module("en").unwrap();
        assert!(module.contains("export const locale = \"en\""));
        assert!(module.contains("return \"Hello \" + \"\\u2068\" + slots[0] + \"\\u2069\" + \"!\""));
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
    fn a_unit_that_only_mentions_the_module_is_left_as_it_is() {
        let (dir, config) = project(APP);
        let log = "console.log('intlify') // from 'intlify'\n";
        fs::write(dir.path().join("src/log.ts"), log).unwrap();
        update(&config).unwrap();
        let build = prepare(&config, &BTreeMap::new()).unwrap();
        assert_eq!(build.transform("src/log.ts", log).unwrap(), None);
        // A unit that imports the intrinsics without using one is lowered,
        // so the import is removed.
        let unused = "import { intent } from 'intlify'\nexport function render() {}\n";
        fs::write(dir.path().join("src/unused.ts"), unused).unwrap();
        update(&config).unwrap();
        let build = prepare(&config, &BTreeMap::new()).unwrap();
        let lowered = build.transform("src/unused.ts", unused).unwrap().unwrap();
        assert!(!lowered.contains("from 'intlify'"));
        // One that names only types is left to the TypeScript compiler,
        // though lowering would refuse its exported type.
        let types = "import { type MessageParameters } from 'intlify'\n\
                     export type Params = MessageParameters\n";
        fs::write(dir.path().join("src/types.ts"), types).unwrap();
        update(&config).unwrap();
        let build = prepare(&config, &BTreeMap::new()).unwrap();
        assert_eq!(build.transform("src/types.ts", types).unwrap(), None);
    }

    #[test]
    fn a_unit_lowers_only_from_the_code_of_its_file() {
        let (_dir, config) = project(APP);
        assert!(transform_unit(&config, "src/app.ts", APP, Mode::Production)
            .unwrap()
            .is_some());
        let edited = APP.replace("'Save'", "'Save changes'");
        assert_eq!(
            transform_unit(&config, "src/app.ts", &edited, Mode::Development),
            Err(BuildFailure::Stale("src/app.ts".to_owned()))
        );
    }

    #[test]
    fn a_build_from_edited_code_resolves_through_the_derived_edit() {
        let (_dir, config) = project(APP);
        let edited = APP.replace("'Save'", "'Save changes'");
        let overrides = BTreeMap::from([("src/app.ts".to_owned(), edited.as_bytes().to_vec())]);
        let build = prepare(&config, &overrides).unwrap();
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
        let overrides = BTreeMap::from([("src/app.ts".to_owned(), edited.into_bytes())]);
        let failure = prepare(&config, &overrides).unwrap_err();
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
        let overrides = BTreeMap::from([("src/app.ts".to_owned(), edited.into_bytes())]);
        let failure = prepare(&config, &overrides).unwrap_err();
        assert!(matches!(&failure, BuildFailure::Unresolved(items) if items.len() == 2));
        assert_eq!(
            failure.place().map(Place::location),
            Some("src/app.ts:13:23".to_owned())
        );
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
    fn a_failure_without_a_declaration_has_no_place() {
        // Lowering and staleness are about the unit being lowered.
        let failures = [
            BuildFailure::Stale("src/app.ts".to_owned()),
            BuildFailure::Lowering(
                "src/app.ts".to_owned(),
                LoweringFailure {
                    at: 0,
                    reason: "an unexpected call".to_owned(),
                },
            ),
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
    fn a_message_outside_the_profile_stops_the_build() {
        let app = APP.replace("Hello {$name}!", "Hello {$name :string}!");
        let (_dir, config) = project(&app);
        assert!(matches!(
            prepare(&config, &BTreeMap::new()),
            Err(BuildFailure::Unsupported { reason: Unsupported::Function(name), .. }) if name == "string"
        ));
    }

    #[test]
    fn a_requested_locale_without_translations_stops_the_build() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let failure = prepare(&config, &BTreeMap::new()).unwrap_err();
        assert!(matches!(
            &failure,
            BuildFailure::Link(LinkFailure::Missing(missing), _) if missing.len() == 3
        ));
        // Each message is named by its declaration's place and text.
        let text = failure.to_string();
        assert!(text.starts_with("3 message(s) have no selected definition; run `intlify sync`"));
        assert!(
            text.contains("\n  src/app.ts:10:22  'Save'  in ja"),
            "{text}"
        );
    }

    #[test]
    fn a_failure_is_placed_at_the_first_message_without_a_definition() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        let failure = prepare(&config, &BTreeMap::new()).unwrap_err();
        let BuildFailure::Link(LinkFailure::Missing(missing), places) = &failure else {
            panic!("the build is not refused for the missing translations");
        };
        // The messages are declared in different places.
        let first = &places[&missing[0].intent_id];
        assert_ne!(first, &places[&missing[2].intent_id]);
        assert_eq!(failure.place(), Some(first));
    }

    #[test]
    fn a_development_build_renders_untranslated_messages_as_source_and_reports_them() {
        let (dir, _config) = project(APP);
        let path = dir.path().join("intlify.config.json");
        fs::write(&path, CONFIG.replace("[\"en\"]", "[\"en\", \"ja\"]")).unwrap();
        let config = read_config(&path, None).unwrap();
        assert!(prepare(&config, &BTreeMap::new()).is_err());
        let build = prepare_for(&config, &BTreeMap::new(), Mode::Development).unwrap();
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
        assert!(prepare_for(&config, &BTreeMap::new(), Mode::Production).is_err());
    }

    #[test]
    fn a_development_update_publishes_what_a_manual_one_would_and_refuses_the_rest() {
        let (dir, config) = project(APP);
        let path = dir.path().join("src/app.ts");
        let edited = APP.replace("'Save'", "'Save changes'");
        fs::write(&path, &edited).unwrap();
        assert!(matches!(
            crate::identity::update_in_development(&config),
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
            Err(IdentityFailure::Unresolved(items)) if !items.is_empty()
        ));
    }
}
