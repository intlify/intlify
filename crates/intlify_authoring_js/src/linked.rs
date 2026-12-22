// @license MIT
// @author kazuya kawaguchi (a.k.a. kazupon)

//! What the units of a scope pass each other through their imports: the
//! names a value at a sink is traced through, those that give a string the
//! code formats, the `mf2` declarations a use may name, and the `const`
//! objects an assembling use may take as its mapping.
//!
//! The caller resolves each import between units, as it resolves every
//! module reference; nothing here searches for a file. A unit's exports hold
//! what its own bindings hold, given what the names it imports hold, and an
//! export it passes on from another unit, by name or with `export *`, holds
//! what that unit's does. Since a unit's exports can depend on another
//! unit's, and imports can form a cycle, this is repeated over the units
//! until nothing changes. A unit that cannot be read passes nothing on; its
//! own analysis reports why.

use std::collections::{BTreeMap, BTreeSet};

use intlify_authoring::{Occurrence, OccurrenceRole};
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    Argument, BindingPattern, CallExpression, Declaration, ExportDefaultDeclarationKind,
    Expression, ImportDeclarationSpecifier, Program, Statement, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{walk, Visit};
use oxc_semantic::{Scoping, SymbolFlags, SymbolId};

use crate::binding::{self, Intrinsic, IntrinsicSymbols};
use crate::dom::{Traced, Traces};
use crate::formatted::{ways_of_members, Formats, Holder, Ways};
use crate::limits::JsAuthoringLimits;
use crate::mapping::Survey;
use crate::parse::{self, Parsed, Reading};
use crate::producer::failure::ProducerFailure;
use crate::producer::report::Reporter;
use crate::producer::unit::AdmittedUnit;
use crate::profile::JsAuthoringProfile;
use crate::span::SpanReporter;
use crate::syntax::transparent;

/// Given an importing unit's identity and a specifier it imports, the
/// identity of the unit the caller resolves it to, if it resolves it to one.
pub type Resolve<'r> = dyn Fn(&str, &str) -> Option<String> + 'r;

/// What the names a unit imports from other units hold, by local name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Linked {
    /// The names a value at a sink is traced through to explicit authoring.
    pub(crate) traces: BTreeMap<String, Traced>,
    /// The names that give a string the code formats, each by how it does.
    pub(crate) formats: BTreeMap<String, Ways>,
    /// The `mf2` declarations, each by the occurrence of its tag in the unit
    /// that declares it.
    pub(crate) declarations: BTreeMap<String, Occurrence>,
    /// The `const` object literals an assembling use may take as its
    /// mapping.
    pub(crate) mappings: BTreeMap<String, SharedMapping>,
    /// Where the `const` object literals of the unit itself are written that
    /// an assembling use of another unit takes as its mapping.
    pub(crate) used_objects: BTreeSet<(u32, u32)>,
}

/// A `const` object literal of one unit, which a unit that imports it may
/// give an assembling use as its mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SharedMapping {
    /// The identity of the unit that declares the object.
    pub(crate) unit: String,
    /// Where the object literal is written in that unit.
    pub(crate) object: (u32, u32),
    /// The names reading the object as a mapping gave, or `None` when it
    /// cannot be read as one.
    pub(crate) names: Option<Vec<String>>,
    /// Whether an assembling use of any unit takes the object as its
    /// mapping.
    pub(crate) used: bool,
}

/// One name a unit's imports bind: the local name, the specifier, and the
/// name its module exports it by, `default` for a default import, or none
/// for the module's namespace.
struct Imported {
    local: String,
    specifier: String,
    name: Option<String>,
}

/// What stands for the binding of what a unit exports by default without a
/// name: no binding has this one.
const UNNAMED: &str = "default";

/// One export of a unit.
enum Exported {
    /// A top-level binding, or the default export it names.
    Local { exported: String, local: String },
    /// `export { name as exported } from 'specifier'`.
    Named {
        exported: String,
        specifier: String,
        name: String,
    },
    /// `export * from 'specifier'`.
    All { specifier: String },
    /// `export * as exported from 'specifier'`.
    Namespace { exported: String, specifier: String },
}

/// What a unit says of its imports and exports.
struct Module<'u> {
    unit: &'u AdmittedUnit<'u>,
    imported: Vec<Imported>,
    exported: Vec<Exported>,
}

impl Module<'_> {
    fn identity(&self) -> &str {
        self.unit.snapshot().unit().as_str()
    }
}

/// What the top level of one unit declares that another may import, apart
/// from what is traced, by binding name, and the objects its assembling uses
/// name as their mappings.
#[derive(Debug, Default)]
struct Shared {
    declarations: BTreeMap<String, Occurrence>,
    mappings: BTreeMap<String, SharedMapping>,
    /// The `const` bindings that only rename an import, by binding name,
    /// with the import's local name: each holds what the import holds.
    renamed_imports: BTreeMap<String, String>,
    uses: Vec<MappingUse>,
}

/// What a top-level binding of one unit holds, as far as it depends on what
/// the names the unit imports hold.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Held {
    /// What a value at a sink is traced through it to.
    traced: Option<Traced>,
    /// How it gives a string the code formats.
    formatted: Ways,
}

impl Held {
    /// How it gives a string the code formats, if it does.
    fn formats(&self) -> Option<Ways> {
        (!self.formatted.is_empty()).then(|| self.formatted.clone())
    }
}

/// What the namespace of a unit that exports `exports` holds: how its
/// members give a string the code formats. No value at a sink is traced
/// through one.
fn namespace(exports: &BTreeMap<String, Held>) -> Option<Held> {
    let members = exports
        .iter()
        .map(|(name, held)| (name.as_str(), &held.formatted));
    let held = Held {
        traced: None,
        formatted: ways_of_members(members),
    };
    held.formats().is_some().then_some(held)
}

/// Follow nothing through the namespace of a unit.
fn no_namespace<V>(_exports: &BTreeMap<String, V>) -> Option<V> {
    None
}

/// The object an assembling use names as its mapping.
#[derive(Debug)]
enum MappingUse {
    /// One a `const` binding of the unit holds, by where it is written.
    Own((u32, u32)),
    /// One an import of the unit names, by the import's local name.
    Import(String),
}

/// What the names each unit imports from other units hold, by the unit's
/// identity. A unit whose imports hold nothing is left out.
pub(crate) fn linked(
    profile: &JsAuthoringProfile,
    units: &[AdmittedUnit<'_>],
    limits: &JsAuthoringLimits,
    resolve: &Resolve<'_>,
) -> Result<BTreeMap<String, Linked>, ProducerFailure> {
    let modules: Vec<Module<'_>> = units.iter().filter_map(module_of).collect();
    if modules.iter().all(|module| module.imported.is_empty()) {
        return Ok(BTreeMap::new());
    }
    let held = settle(&modules, resolve, namespace, |module, imported| {
        local_values(profile, module.unit, imported, limits)
    })?;
    let mut shared = BTreeMap::new();
    for module in &modules {
        shared.insert(
            module.identity(),
            local_shared(profile, module.unit, limits)?,
        );
    }
    // What a unit declares does not depend on what it imports, so only the
    // names it passes on from other units take more than one round.
    let declarations = settle(&modules, resolve, no_namespace, |module, _| {
        Ok(shared[module.identity()].declarations.clone())
    })?;
    let mappings = settle(
        &modules,
        resolve,
        no_namespace,
        |module, imported: &BTreeMap<String, SharedMapping>| {
            let shared = &shared[module.identity()];
            let mut own = shared.mappings.clone();
            for (renaming, import) in &shared.renamed_imports {
                if let Some(mapping) = imported.get(import) {
                    own.insert(renaming.clone(), mapping.clone());
                }
            }
            Ok(own)
        },
    )?;
    let mut linked: BTreeMap<String, Linked> = modules
        .iter()
        .map(|module| {
            let held = imports_of(module, &held, resolve, namespace);
            let linked = Linked {
                traces: each(&held, |held| held.traced.clone()),
                formats: each(&held, Held::formats),
                declarations: imports_of(module, &declarations, resolve, no_namespace),
                mappings: imports_of(module, &mappings, resolve, no_namespace),
                used_objects: BTreeSet::new(),
            };
            (module.identity().to_owned(), linked)
        })
        .collect();
    // An object an assembling use of any unit takes as its mapping may not
    // be written by any unit, so each unit learns which of its own objects
    // another unit uses, and which of the objects it imports some unit uses.
    let mut anywhere = BTreeSet::new();
    let mut elsewhere = BTreeSet::new();
    for module in &modules {
        let identity = module.identity();
        for named in &shared[identity].uses {
            match named {
                MappingUse::Own(object) => {
                    anywhere.insert((identity.to_owned(), *object));
                }
                MappingUse::Import(name) => {
                    if let Some(mapping) = linked[identity].mappings.get(name) {
                        let object = (mapping.unit.clone(), mapping.object);
                        anywhere.insert(object.clone());
                        elsewhere.insert(object);
                    }
                }
            }
        }
    }
    for (identity, linked) in &mut linked {
        for mapping in linked.mappings.values_mut() {
            mapping.used = anywhere.contains(&(mapping.unit.clone(), mapping.object));
        }
        linked.used_objects = elsewhere
            .iter()
            .filter(|(unit, _)| unit == identity)
            .map(|(_, object)| *object)
            .collect();
    }
    linked.retain(|_, linked| *linked != Linked::default());
    Ok(linked)
}

/// What each unit exports, by the unit's identity and then by exported
/// name, given what `own` says the unit's top-level bindings hold when the
/// names it imports hold what the units it imports from export, and what
/// `namespace` says the namespace of a unit holds given its exports.
///
/// Each export and each import is resolved as ES resolves one, to the
/// binding of the unit that declares it: a name the unit exports itself,
/// whatever it holds, comes before `export *`, a cycle resolves to nothing,
/// and a name that `export *` passes on from two different bindings is
/// ambiguous and resolves to nothing. That depends on the units' statements
/// alone, so it is done once; only what the bindings hold is repeated over
/// the units until nothing changes.
fn settle<V: Clone + PartialEq>(
    modules: &[Module<'_>],
    resolve: &Resolve<'_>,
    namespace: impl Fn(&BTreeMap<String, V>) -> Option<V>,
    mut own: impl FnMut(
        &Module<'_>,
        &BTreeMap<String, V>,
    ) -> Result<BTreeMap<String, V>, ProducerFailure>,
) -> Result<BTreeMap<String, BTreeMap<String, V>>, ProducerFailure> {
    let index: BTreeMap<&str, &Module<'_>> = modules
        .iter()
        .map(|module| (module.identity(), module))
        .collect();
    let found = |unit: &str, name: Option<&str>| match resolve_export(
        &index,
        resolve,
        unit,
        name,
        &mut BTreeSet::new(),
    ) {
        Resolution::Found(origin) => Some(origin),
        Resolution::Missing | Resolution::Ambiguous => None,
    };
    let mut exports: BTreeMap<&str, BTreeMap<String, Origin>> = BTreeMap::new();
    let mut imports: BTreeMap<&str, BTreeMap<String, Origin>> = BTreeMap::new();
    for module in modules {
        let unit = module.identity();
        exports.insert(
            unit,
            exported_names(&index, resolve, unit, &mut BTreeSet::new())
                .into_iter()
                .filter_map(|name| found(unit, Some(&name)).map(|origin| (name, origin)))
                .collect(),
        );
        imports.insert(
            unit,
            module
                .imported
                .iter()
                .filter_map(|import| {
                    let target = resolve(unit, &import.specifier)?;
                    let origin = found(&target, import.name.as_deref())?;
                    Some((import.local.clone(), origin))
                })
                .collect(),
        );
    }
    let bound = |held: &BTreeMap<&str, BTreeMap<String, V>>, (unit, binding): &Origin| {
        held.get(unit.as_str())?.get(binding.as_ref()?).cloned()
    };
    let at = |held: &BTreeMap<&str, BTreeMap<String, V>>, origin: &Origin| {
        if origin.1.is_some() {
            return bound(held, origin);
        }
        // A namespace among a unit's exports is not followed further.
        let exports = exports.get(origin.0.as_str())?.iter();
        namespace(
            &exports
                .filter_map(|(name, origin)| Some((name.clone(), bound(held, origin)?)))
                .collect(),
        )
    };
    let mut held: BTreeMap<&str, BTreeMap<String, V>> = BTreeMap::new();
    loop {
        let mut changed = false;
        for module in modules {
            let unit = module.identity();
            let imported = imports[unit]
                .iter()
                .filter_map(|(local, origin)| Some((local.clone(), at(&held, origin)?)))
                .collect();
            let next = own(module, &imported)?;
            if held.get(unit) != Some(&next) {
                held.insert(unit, next);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    Ok(exports
        .iter()
        .map(|(unit, names)| {
            let names = names
                .iter()
                .filter_map(|(name, origin)| Some((name.clone(), at(&held, origin)?)))
                .collect();
            ((*unit).to_owned(), names)
        })
        .collect())
}

/// The unit that declares a binding, by its identity, and the binding's
/// name there, or none for the unit's namespace.
type Origin = (String, Option<String>);

/// What resolving one exported name of a unit gives.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Resolution {
    /// The binding, or the namespace, it names.
    Found(Origin),
    /// No binding: the unit does not export the name, the name names a
    /// module outside the scope, or it resolves through a cycle.
    Missing,
    /// `export *` passes the name on from two different bindings, so an
    /// import cannot name it.
    Ambiguous,
}

/// Resolve the export `name` of `unit`, or without a name its namespace, to
/// the binding it names, as ES resolves an export; `seen` holds the exports
/// already asked for, so a cycle resolves to nothing.
fn resolve_export(
    index: &BTreeMap<&str, &Module<'_>>,
    resolve: &Resolve<'_>,
    unit: &str,
    name: Option<&str>,
    seen: &mut BTreeSet<(String, String)>,
) -> Resolution {
    let Some(module) = index.get(unit) else {
        return Resolution::Missing;
    };
    let Some(name) = name else {
        return Resolution::Found((unit.to_owned(), None));
    };
    if !seen.insert((unit.to_owned(), name.to_owned())) {
        return Resolution::Missing;
    }
    let follow = |specifier: &str, imported: Option<&str>, seen: &mut BTreeSet<_>| {
        resolve(unit, specifier).map_or(Resolution::Missing, |target| {
            resolve_export(index, resolve, &target, imported, seen)
        })
    };
    for export in &module.exported {
        match export {
            Exported::Local { exported, local } if exported == name => {
                return match module.imported.iter().find(|import| import.local == *local) {
                    Some(import) => follow(&import.specifier, import.name.as_deref(), seen),
                    None => Resolution::Found((unit.to_owned(), Some(local.clone()))),
                };
            }
            Exported::Named {
                exported,
                specifier,
                name: imported,
            } if exported == name => return follow(specifier, Some(imported), seen),
            Exported::Namespace {
                exported,
                specifier,
            } if exported == name => return follow(specifier, None, seen),
            _ => {}
        }
    }
    if name == "default" {
        return Resolution::Missing;
    }
    let mut star = None;
    for export in &module.exported {
        let Exported::All { specifier } = export else {
            continue;
        };
        match follow(specifier, Some(name), seen) {
            Resolution::Found(origin) => match &star {
                None => star = Some(origin),
                Some(first) if *first == origin => {}
                Some(_) => return Resolution::Ambiguous,
            },
            Resolution::Ambiguous => return Resolution::Ambiguous,
            Resolution::Missing => {}
        }
    }
    star.map_or(Resolution::Missing, Resolution::Found)
}

/// Every name `unit` exports, its own and those `export *` passes on, but
/// the default; `visited` holds the units already read, so a cycle of
/// `export *` ends.
fn exported_names(
    index: &BTreeMap<&str, &Module<'_>>,
    resolve: &Resolve<'_>,
    unit: &str,
    visited: &mut BTreeSet<String>,
) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let Some(module) = index.get(unit) else {
        return names;
    };
    if !visited.insert(unit.to_owned()) {
        return names;
    }
    for export in &module.exported {
        match export {
            Exported::Local { exported, .. }
            | Exported::Named { exported, .. }
            | Exported::Namespace { exported, .. } => {
                names.insert(exported.clone());
            }
            Exported::All { specifier } => {
                if let Some(target) = resolve(unit, specifier) {
                    names.extend(
                        exported_names(index, resolve, &target, visited)
                            .into_iter()
                            .filter(|name| name != "default"),
                    );
                }
            }
        }
    }
    names
}

/// What the names `module` imports hold, by local name, as far as
/// `exported` says, and `namespace` of what a unit's namespace holds.
fn imports_of<V: Clone>(
    module: &Module<'_>,
    exported: &BTreeMap<String, BTreeMap<String, V>>,
    resolve: &Resolve<'_>,
    namespace: impl Fn(&BTreeMap<String, V>) -> Option<V>,
) -> BTreeMap<String, V> {
    module
        .imported
        .iter()
        .filter_map(|import| {
            let target = resolve(module.identity(), &import.specifier)?;
            let exported = exported.get(&target)?;
            let held = match &import.name {
                Some(name) => exported.get(name)?.clone(),
                None => namespace(exported)?,
            };
            Some((import.local.clone(), held))
        })
        .collect()
}

/// What `of` gives of each name's value, for the names it gives something of.
fn each<K: Clone + Ord, V, T>(
    values: &BTreeMap<K, V>,
    of: impl Fn(&V) -> Option<T>,
) -> BTreeMap<K, T> {
    values
        .iter()
        .filter_map(|(name, value)| Some((name.clone(), of(value)?)))
        .collect()
}

/// Give what `read` gives of `unit`, parsed as its analysis parses it, with
/// the intrinsics its imports bind; or nothing when it cannot be read.
fn reading<T: Default>(
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    limits: &JsAuthoringLimits,
    read: impl FnOnce(&Parsed<'_>, &IntrinsicSymbols, &Reporter, &str) -> Result<T, ProducerFailure>,
) -> Result<T, ProducerFailure> {
    let Some(text) = unit.text() else {
        return Ok(T::default());
    };
    let allocator = Allocator::default();
    let parsed = match parse::read(
        &allocator,
        text,
        unit.grammar(),
        limits,
        unit.snapshot().unit(),
        &|| false,
    )? {
        Reading::Accepted(parsed) => parsed,
        Reading::Rejected(_) => return Ok(T::default()),
    };
    let mut reporter = Reporter::new(unit.snapshot().clone(), limits.authoring.diagnostics);
    let intrinsics = binding::scan(parsed.program, profile.binding_set(), &mut reporter)?;
    read(&parsed, &intrinsics, &reporter, text)
}

/// What each top-level binding of `unit` holds, by name, given what its
/// imported names hold.
fn local_values(
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    imported: &BTreeMap<String, Held>,
    limits: &JsAuthoringLimits,
) -> Result<BTreeMap<String, Held>, ProducerFailure> {
    reading(profile, unit, limits, |parsed, intrinsics, _, _| {
        let scoping = parsed.semantic.scoping();
        let root = scoping.root_scope_id();
        let imported: BTreeMap<SymbolId, Held> = imported
            .iter()
            .filter_map(|(name, held)| {
                scoping
                    .get_binding(root, name.as_str().into())
                    .map(|symbol| (symbol, held.clone()))
            })
            .collect();
        let traces = Traces::of(
            parsed.program,
            scoping,
            intrinsics,
            &each(&imported, |held| held.traced.clone()),
        );
        let formats = Formats::of(parsed.program, scoping, each(&imported, Held::formats));
        let formatted = |holder| formats.get(holder).cloned().unwrap_or_default();
        let unnamed = Held {
            traced: None,
            formatted: formatted(Holder::Default),
        };
        Ok(scoping
            .iter_bindings_in(root)
            .map(|symbol| {
                let held = Held {
                    traced: traces.get(symbol).cloned(),
                    formatted: formatted(Holder::Binding(symbol)),
                };
                (scoping.symbol_name(symbol).to_owned(), held)
            })
            .chain([(UNNAMED.to_owned(), unnamed)])
            .filter(|(_, held)| *held != Held::default())
            .collect())
    })
}

/// The `mf2` declarations and the `const` object literals at the top level
/// of `unit`, by binding name.
///
/// A declaration is a `const` binding initialized with an `mf2` tag, as the
/// recognizer reads one, and it is named by the occurrence the recognizer
/// gives the tag. An object is one a `const` binding holds, directly or
/// through `const` bindings that only rename another, read as the
/// recognizer reads a mapping. A `const` binding that only renames an
/// import holds what the import holds, which the caller knows.
fn local_shared(
    profile: &JsAuthoringProfile,
    unit: &AdmittedUnit<'_>,
    limits: &JsAuthoringLimits,
) -> Result<Shared, ProducerFailure> {
    reading(
        profile,
        unit,
        limits,
        |parsed, intrinsics, reporter, text| {
            let scoping = parsed.semantic.scoping();
            let mut shared = Shared::default();
            for declaration in top_level_constants(parsed.program) {
                for declarator in &declaration.declarations {
                    let (BindingPattern::BindingIdentifier(binding), Some(init)) =
                        (&declarator.id, &declarator.init)
                    else {
                        continue;
                    };
                    let Expression::TaggedTemplateExpression(tag) = transparent(init) else {
                        continue;
                    };
                    let Expression::Identifier(callee) = &tag.tag else {
                        continue;
                    };
                    let intrinsic = callee
                        .reference_id
                        .get()
                        .and_then(|reference| scoping.get_reference(reference).symbol_id())
                        .and_then(|symbol| intrinsics.get(symbol));
                    if intrinsic == Some(Intrinsic::Mf2) {
                        shared.declarations.insert(
                            binding.name.to_string(),
                            reporter.occurrence(tag.span, OccurrenceRole::Mf2Declaration)?,
                        );
                    }
                }
            }
            let root = scoping.root_scope_id();
            let imports: BTreeSet<SymbolId> = scoping
                .iter_bindings_in(root)
                .filter(|symbol| scoping.symbol_flags(*symbol).contains(SymbolFlags::Import))
                .collect();
            let survey = Survey::of(
                parsed.program,
                scoping,
                text,
                limits,
                reporter.source(),
                &imports,
                &|| false,
            )?;
            for symbol in scoping.iter_bindings_in(root) {
                if !imports.contains(&symbol) {
                    if let Some(import) = survey.import(symbol) {
                        shared.renamed_imports.insert(
                            scoping.symbol_name(symbol).to_owned(),
                            scoping.symbol_name(import).to_owned(),
                        );
                    }
                }
                if let Some(mapping) = survey.mapping(symbol) {
                    shared.mappings.insert(
                        scoping.symbol_name(symbol).to_owned(),
                        SharedMapping {
                            unit: unit.snapshot().unit().as_str().to_owned(),
                            object: (mapping.span.start, mapping.span.end),
                            names: mapping.reading.names.clone(),
                            used: false,
                        },
                    );
                }
            }
            let mut named = MappingNames {
                scoping,
                intrinsics,
                found: Vec::new(),
            };
            named.visit_program(parsed.program);
            for symbol in named.found {
                if let Some(mapping) = survey.mapping(symbol) {
                    shared
                        .uses
                        .push(MappingUse::Own((mapping.span.start, mapping.span.end)));
                } else if let Some(import) = survey.import(symbol) {
                    shared
                        .uses
                        .push(MappingUse::Import(scoping.symbol_name(import).to_owned()));
                }
            }
            Ok(shared)
        },
    )
}

/// The bindings the assembling uses of a unit name as their mappings, as
/// written: each `intentNodes()` call whose mapping is an identifier.
struct MappingNames<'s> {
    scoping: &'s Scoping,
    intrinsics: &'s IntrinsicSymbols,
    found: Vec<SymbolId>,
}

impl MappingNames<'_> {
    fn symbol(&self, expression: &Expression<'_>) -> Option<SymbolId> {
        let Expression::Identifier(identifier) = expression else {
            return None;
        };
        self.scoping
            .get_reference(identifier.reference_id.get()?)
            .symbol_id()
    }
}

impl<'a> Visit<'a> for MappingNames<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let assembles = !call.optional
            && self
                .symbol(&call.callee)
                .and_then(|symbol| self.intrinsics.get(symbol))
                == Some(Intrinsic::IntentNodes);
        if assembles {
            if let Some(symbol) = call
                .arguments
                .get(1)
                .and_then(Argument::as_expression)
                .and_then(|mapping| self.symbol(transparent(mapping)))
            {
                self.found.push(symbol);
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// The `const` declarations at the top level of `program`, exported or not.
fn top_level_constants<'p, 'a>(
    program: &'p Program<'a>,
) -> impl Iterator<Item = &'p VariableDeclaration<'a>> {
    program.body.iter().filter_map(|statement| {
        let declaration = match statement {
            Statement::VariableDeclaration(declaration) => declaration,
            Statement::ExportNamedDeclaration(export) => match &export.declaration {
                Some(Declaration::VariableDeclaration(declaration)) => declaration,
                _ => return None,
            },
            _ => return None,
        };
        (declaration.kind == VariableDeclarationKind::Const).then_some(&**declaration)
    })
}

/// What `unit` says of its imports and exports, unless it cannot be read.
fn module_of<'u>(unit: &'u AdmittedUnit<'u>) -> Option<Module<'u>> {
    let text = unit.text()?;
    let allocator = Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, text, unit.grammar().source_type()).parse();
    if parsed.panicked {
        return None;
    }
    let (imported, exported) = read_module(&parsed.program);
    Some(Module {
        unit,
        imported,
        exported,
    })
}

fn read_module(program: &Program<'_>) -> (Vec<Imported>, Vec<Exported>) {
    let mut imported = Vec::new();
    let mut exported = Vec::new();
    for statement in &program.body {
        match statement {
            Statement::ImportDeclaration(import) if import.import_kind.is_value() => {
                let specifier = import.source.value.to_string();
                for binding in import.specifiers.iter().flatten() {
                    let (local, name) = match binding {
                        ImportDeclarationSpecifier::ImportSpecifier(named)
                            if named.import_kind.is_value() =>
                        {
                            (&named.local, Some(named.imported.name().to_string()))
                        }
                        ImportDeclarationSpecifier::ImportSpecifier(_) => continue,
                        ImportDeclarationSpecifier::ImportDefaultSpecifier(default) => {
                            (&default.local, Some("default".to_owned()))
                        }
                        ImportDeclarationSpecifier::ImportNamespaceSpecifier(namespace) => {
                            (&namespace.local, None)
                        }
                    };
                    imported.push(Imported {
                        local: local.name.to_string(),
                        specifier: specifier.clone(),
                        name,
                    });
                }
            }
            Statement::ExportNamedDeclaration(export) if export.export_kind.is_value() => {
                if let Some(declaration) = &export.declaration {
                    for name in declared_names(declaration) {
                        exported.push(Exported::Local {
                            exported: name.clone(),
                            local: name,
                        });
                    }
                    continue;
                }
                for specifier in &export.specifiers {
                    if !specifier.export_kind.is_value() {
                        continue;
                    }
                    let name = specifier.exported.name().to_string();
                    let local = specifier.local.name().to_string();
                    exported.push(match &export.source {
                        Some(source) => Exported::Named {
                            exported: name,
                            specifier: source.value.to_string(),
                            name: local,
                        },
                        None => Exported::Local {
                            exported: name,
                            local,
                        },
                    });
                }
            }
            Statement::ExportAllDeclaration(export) if export.export_kind.is_value() => {
                exported.push(match &export.exported {
                    Some(name) => Exported::Namespace {
                        exported: name.name().to_string(),
                        specifier: export.source.value.to_string(),
                    },
                    None => Exported::All {
                        specifier: export.source.value.to_string(),
                    },
                });
            }
            Statement::ExportDefaultDeclaration(export) => {
                let local = match &export.declaration {
                    ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                        function.id.as_ref().map(|id| id.name.to_string())
                    }
                    ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                        class.id.as_ref().map(|id| id.name.to_string())
                    }
                    expression => match expression.as_expression().map(transparent) {
                        Some(Expression::Identifier(identifier)) => {
                            Some(identifier.name.to_string())
                        }
                        _ => None,
                    },
                };
                exported.push(Exported::Local {
                    exported: "default".to_owned(),
                    local: local.unwrap_or_else(|| UNNAMED.to_owned()),
                });
            }
            _ => {}
        }
    }
    (imported, exported)
}

/// The names `declaration` binds.
fn declared_names(declaration: &Declaration<'_>) -> Vec<String> {
    match declaration {
        Declaration::VariableDeclaration(variables) => variables
            .declarations
            .iter()
            .flat_map(|declarator| declarator.id.get_binding_identifiers())
            .map(|identifier| identifier.name.to_string())
            .collect(),
        Declaration::FunctionDeclaration(function) => function
            .id
            .iter()
            .map(|identifier| identifier.name.to_string())
            .collect(),
        Declaration::ClassDeclaration(class) => class
            .id
            .iter()
            .map(|identifier| identifier.name.to_string())
            .collect(),
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grammar::Grammar;
    use crate::limits::tests::generous;
    use crate::test_support::{admit, nodes_profile, profile};

    const SHARED: &str = "import { intent } from 'fixture-authoring'\n\
                          export function label() { return intent('Hi') }\n\
                          export const labels = { save: intent('Save') }\n\
                          export const plain = 1\n\
                          function shout() { return label() }\n\
                          export { shout as loud }\n\
                          export default label\n";

    /// Resolve `./x` from any unit to the unit `x`.
    fn by_name(_importer: &str, specifier: &str) -> Option<String> {
        specifier.strip_prefix("./").map(str::to_owned)
    }

    fn linked_under(
        profile: &JsAuthoringProfile,
        units: &[(&str, &str)],
    ) -> BTreeMap<String, Linked> {
        let supplied: Vec<(&str, Grammar, &[u8])> = units
            .iter()
            .map(|(unit, text)| (*unit, Grammar::JsModule, text.as_bytes()))
            .collect();
        let admitted = admit(&supplied);
        linked(profile, &admitted, &generous(), &by_name).unwrap()
    }

    fn linked_units(units: &[(&str, &str)]) -> BTreeMap<String, Linked> {
        linked_under(&profile(), units)
    }

    fn traced(units: &[(&str, &str)]) -> BTreeMap<String, BTreeMap<String, Traced>> {
        linked_units(units)
            .into_iter()
            .filter(|(_, linked)| !linked.traces.is_empty())
            .map(|(unit, linked)| (unit, linked.traces))
            .collect()
    }

    #[test]
    fn an_imported_name_is_traced_as_its_unit_exports_it() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "app",
                "import show, { label, labels, plain, loud } from './shared'\nexport const x = 1\n",
            ),
        ]);
        assert_eq!(
            found["app"],
            BTreeMap::from([
                ("label".to_owned(), Traced::Function),
                (
                    "labels".to_owned(),
                    Traced::Table(BTreeMap::from([("save".to_owned(), Traced::Value)]))
                ),
                ("loud".to_owned(), Traced::Function),
                ("show".to_owned(), Traced::Function),
            ])
        );
    }

    #[test]
    fn a_name_passed_on_through_another_unit_is_traced() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "index",
                "export { label as shown } from './shared'\nexport * from './shared'\n",
            ),
            ("app", "import { shown, labels, label } from './index'\n"),
        ]);
        let names: Vec<&String> = found["app"].keys().collect();
        assert_eq!(names, ["label", "labels", "shown"]);
    }

    #[test]
    fn a_function_traced_through_an_import_is_traced_in_turn() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "middle",
                "import { label } from './shared'\nexport function twice() { return label() }\n",
            ),
            ("app", "import { twice } from './middle'\n"),
        ]);
        assert_eq!(found["app"]["twice"], Traced::Function);
    }

    #[test]
    fn units_whose_imports_form_a_cycle_settle() {
        let found = traced(&[
            (
                "a",
                "import { intent } from 'fixture-authoring'\nimport { b } from './b'\n\
                 export function a() { return intent('A') }\n\
                 export function viaB() { return b() }\n",
            ),
            (
                "b",
                "import { a } from './a'\nexport function b() { return a() }\n",
            ),
        ]);
        assert_eq!(found["a"]["b"], Traced::Function);
        assert_eq!(found["b"]["a"], Traced::Function);
        // Functions that call each other are not followed: what they give
        // is decided from what is traced already.
        let found = traced(&[
            (
                "c",
                "import { intent } from 'fixture-authoring'\nimport { d } from './d'\n\
                 export function c(n) { return n === 0 ? intent('C') : d(n) }\n",
            ),
            (
                "d",
                "import { c } from './c'\nexport function d(n) { return c(n - 1) }\n",
            ),
        ]);
        assert!(found.is_empty());
    }

    /// How the names each unit imports give a string the code formats, each
    /// as code would have one: `price()` of a function, `fmt.price()` of a
    /// member.
    fn formatted(units: &[(&str, &str)]) -> BTreeMap<String, Vec<String>> {
        linked_units(units)
            .into_iter()
            .filter(|(_, linked)| !linked.formats.is_empty())
            .map(|(unit, linked)| {
                let written = linked.formats.iter().flat_map(|(name, ways)| {
                    ways.iter().map(move |way| {
                        let member = way.member.as_ref().map(|member| format!(".{member}"));
                        let calls = "()".repeat(usize::from(way.calls));
                        format!("{name}{}{calls}", member.unwrap_or_default())
                    })
                });
                (unit, written.collect())
            })
            .collect()
    }

    #[test]
    fn a_name_that_gives_a_string_the_code_formats_is_passed_on() {
        let found = formatted(&[
            (
                "format",
                "export const price = (n) => n.toFixed(2)\n\
                 export const zero = price(0)\n\
                 export const round = (n) => Math.round(n)\n",
            ),
            (
                "index",
                "import { price, round } from './format'\n\
                 export * from './format'\n\
                 export function amount(n) { return `$${price(n)}` }\n\
                 export const total = (n) => round(n)\n",
            ),
            (
                "app",
                "import { price as cost, zero, amount, total, round } from './index'\n",
            ),
        ]);
        assert_eq!(found["app"], ["amount()", "cost()", "zero"]);
        assert_eq!(found["index"], ["price()"]);
        assert_eq!(found.len(), 2);
    }

    /// A unit whose names give a string the code formats, each in a way of
    /// its own.
    const FORMAT: &str = "export const price = (n) => n.toFixed(2)\n\
                          export const zero = price(0)\n\
                          export const fmt = { price, zero, plain: 1 }\n\
                          export const round = (n) => Math.round(n)\n\
                          export default (n) => price(n)\n";

    #[test]
    fn what_a_unit_exports_by_default_without_a_name_is_passed_on() {
        for (format, given) in [
            (FORMAT, "usd()"),
            ("export default (0).toFixed(2)\n", "usd"),
            (
                "export default { price: (n) => n.toFixed(2) }\n",
                "usd.price()",
            ),
            (
                "export default function (n) { return n.toFixed(2) }\n",
                "usd()",
            ),
        ] {
            let found = formatted(&[
                ("format", format),
                ("again", "export { default as money } from './format'\n"),
                (
                    "app",
                    "import usd from './format'\nimport { money } from './again'\n",
                ),
            ]);
            assert_eq!(
                found["app"],
                [given.replace("usd", "money"), given.to_owned()]
            );
        }
    }

    #[test]
    fn a_namespace_gives_what_its_unit_exports() {
        // The members of a member are not followed.
        let given = |name: &str| {
            [".default()", ".price()", ".zero"].map(|member| format!("{name}{member}"))
        };
        for (index, app) in [
            ("", "import * as f from './format'\n"),
            (
                "export * as f from './format'\n",
                "import { f } from './index'\n",
            ),
            (
                "import * as f from './format'\nexport { f }\n",
                "import { f } from './index'\n",
            ),
            (
                "import * as f from './format'\nexport const g = f\n",
                "import { g as f } from './index'\n",
            ),
        ] {
            let found = formatted(&[("format", FORMAT), ("index", index), ("app", app)]);
            assert_eq!(found["app"], given("f"), "{app}");
        }
        // Nor is a namespace in one.
        let found = formatted(&[
            ("format", FORMAT),
            (
                "index",
                "export * as f from './format'\nexport { price } from './format'\n",
            ),
            ("app", "import * as all from './index'\n"),
        ]);
        assert_eq!(found["app"], ["all.price()"]);
    }

    #[test]
    fn a_member_is_passed_on_with_what_has_it() {
        let found = formatted(&[
            ("format", FORMAT),
            (
                "index",
                "import { fmt } from './format'\nexport { fmt as money }\nexport const more = { ...fmt }\nexport const { price: cost } = fmt\n",
            ),
            ("app", "import { money, more, cost } from './index'\n"),
        ]);
        assert_eq!(
            found["app"],
            [
                "cost()",
                "money.price()",
                "money.zero",
                "more.price()",
                "more.zero"
            ]
        );
    }

    #[test]
    fn a_namespace_that_leads_to_itself_ends() {
        let found = formatted(&[
            (
                "a",
                "import * as b from './b'\nexport * as self from './a'\nexport const price = (n) => b.price(n)\n",
            ),
            (
                "b",
                "import * as a from './a'\nexport const price = (n) => n > 1 ? a.price(n) : n.toFixed(2)\n",
            ),
        ]);
        assert_eq!(found["a"], ["b.price()"]);
        assert_eq!(found["b"], ["a.price()"]);
    }

    #[test]
    fn a_name_two_units_pass_on_is_a_namespace_once() {
        let units = |second: &'static str| {
            formatted(&[
                ("format", FORMAT),
                ("one", "export * as f from './format'\n"),
                ("two", second),
                ("index", "export * from './one'\nexport * from './two'\n"),
                ("app", "import { f } from './index'\n"),
            ])
        };
        assert_eq!(units("export * as f from './format'\n")["app"].len(), 3);
        // Any other binding of the name makes it ambiguous.
        assert!(!units("export const f = 1\n").contains_key("app"));
    }

    #[test]
    fn a_name_may_be_traced_and_another_formatted_in_one_unit() {
        let units = [
            (
                "shared",
                "import { intent } from 'fixture-authoring'\n\
                 export const label = () => intent('Hi')\n\
                 export const price = (n) => n.toFixed(2)\n",
            ),
            ("app", "import { label, price } from './shared'\n"),
        ];
        assert_eq!(
            traced(&units)["app"],
            BTreeMap::from([("label".to_owned(), Traced::Function)])
        );
        assert_eq!(formatted(&units)["app"], ["price()"]);
    }

    const MESSAGES: &str = "import { mf2 } from 'fixture-authoring'\n\
                            export const greeting = mf2`Hello {$name}!`\n\
                            const farewell = (mf2`Bye`)\n\
                            export { farewell as bye }\n\
                            export default farewell\n\
                            export const plain = 1\n\
                            export const hello = greeting\n";

    /// The unit and range of an occurrence.
    fn place(occurrence: &Occurrence) -> (&str, u64, u64) {
        let range = occurrence.range();
        (
            occurrence.source().unit().as_str(),
            range.start(),
            range.end(),
        )
    }

    /// The range of `needle` in `text`.
    fn span(text: &str, needle: &str) -> (u64, u64) {
        let start = text.find(needle).unwrap() as u64;
        (start, start + needle.len() as u64)
    }

    #[test]
    fn a_declaration_is_passed_on_as_the_occurrence_of_its_tag() {
        let found = linked_units(&[
            ("messages", MESSAGES),
            (
                "app",
                "import welcome, { greeting, bye, plain, hello } from './messages'\n",
            ),
        ]);
        let declarations = &found["app"].declarations;
        let at = |name: &str| place(&declarations[name]);
        let (start, end) = span(MESSAGES, "mf2`Hello {$name}!`");
        assert_eq!(at("greeting"), ("messages", start, end));
        let (start, end) = span(MESSAGES, "mf2`Bye`");
        assert_eq!(at("bye"), ("messages", start, end));
        assert_eq!(at("welcome"), ("messages", start, end));
        // A value, and a binding that only renames a declaration, are not
        // declarations.
        let names: Vec<&String> = declarations.keys().collect();
        assert_eq!(names, ["bye", "greeting", "welcome"]);
        assert_eq!(
            declarations["greeting"].role(),
            OccurrenceRole::Mf2Declaration
        );
    }

    #[test]
    fn a_declaration_passed_on_through_another_unit_is_its_declaring_units() {
        let found = linked_units(&[
            ("messages", MESSAGES),
            (
                "index",
                "import { bye } from './messages'\n\
                 export { bye as farewell }\n\
                 export { greeting as hi } from './messages'\n\
                 export * from './messages'\n",
            ),
            ("app", "import { farewell, hi, greeting } from './index'\n"),
        ]);
        let declarations = &found["app"].declarations;
        let (start, end) = span(MESSAGES, "mf2`Bye`");
        assert_eq!(place(&declarations["farewell"]), ("messages", start, end));
        let (start, end) = span(MESSAGES, "mf2`Hello {$name}!`");
        assert_eq!(place(&declarations["hi"]), ("messages", start, end));
        assert_eq!(place(&declarations["greeting"]), ("messages", start, end));
    }

    #[test]
    fn an_object_a_unit_exports_is_passed_on_with_its_names() {
        const ELEMENTS: &str = "export const elements = { link: () => a(), strong: () => b() }\n\
                                const base = { em: () => c() }\n\
                                export const renamed = base\n\
                                export const spread = { ...more }\n\
                                export const plain = 1\n\
                                export function make() { return { link: () => a() } }\n";
        let found = linked_units(&[
            ("elements", ELEMENTS),
            (
                "app",
                "import { elements, renamed, spread, plain, make } from './elements'\n",
            ),
        ]);
        let mappings = &found["app"].mappings;
        let names: Vec<&String> = mappings.keys().collect();
        assert_eq!(names, ["elements", "renamed", "spread"]);
        let elements = &mappings["elements"];
        assert_eq!(elements.unit, "elements");
        let (start, end) = span(ELEMENTS, "{ link: () => a(), strong: () => b() }");
        assert_eq!(elements.object, (start as u32, end as u32));
        assert_eq!(
            elements.names.as_deref(),
            Some(["link".to_owned(), "strong".to_owned()].as_slice())
        );
        // A renaming holds the object it renames.
        let (start, end) = span(ELEMENTS, "{ em: () => c() }");
        assert_eq!(mappings["renamed"].object, (start as u32, end as u32));
        // An object that cannot be read as a mapping is passed on without
        // names, for its use to report.
        assert_eq!(mappings["spread"].names, None);
    }

    #[test]
    fn an_imported_name_passed_on_by_an_export_list_is_traced() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "middle",
                "import { label } from './shared'\nexport { label }\n",
            ),
            ("app", "import { label } from './middle'\n"),
        ]);
        assert_eq!(found["app"]["label"], Traced::Function);
    }

    #[test]
    fn units_listed_before_the_units_they_import_from_settle() {
        let found = traced(&[
            ("app", "import { twice } from './middle'\n"),
            (
                "middle",
                "import { label } from './shared'\nexport function twice() { return label() }\n",
            ),
            ("shared", SHARED),
        ]);
        assert_eq!(found["app"]["twice"], Traced::Function);
    }

    #[test]
    fn export_all_passes_on_every_name_but_the_default() {
        let found = traced(&[
            ("shared", SHARED),
            ("index", "export * from './shared'\n"),
            ("app", "import def, { label } from './index'\n"),
        ]);
        let names: Vec<&String> = found["app"].keys().collect();
        assert_eq!(names, ["label"]);
    }

    #[test]
    fn a_name_a_unit_exports_itself_wins_over_one_export_all_passes_on() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "index",
                "export { labels as label } from './shared'\nexport * from './shared'\n",
            ),
            ("app", "import { label } from './index'\n"),
        ]);
        assert!(
            matches!(found["app"]["label"], Traced::Table(_)),
            "{found:?}"
        );
    }

    #[test]
    fn a_namespace_export_passes_on_no_name() {
        let found = traced(&[
            ("shared", SHARED),
            ("index", "export * as space from './shared'\n"),
            ("app", "import { label } from './index'\n"),
        ]);
        assert!(!found.contains_key("app"), "{found:?}");
    }

    #[test]
    fn a_default_function_with_a_name_is_traced_as_the_default() {
        let found = traced(&[
            (
                "shared",
                "import { intent } from 'fixture-authoring'\nexport default function label() { return intent('Hi') }\n",
            ),
            ("app", "import shown from './shared'\n"),
        ]);
        assert_eq!(found["app"]["shown"], Traced::Function);
    }

    #[test]
    fn a_name_a_unit_exports_itself_shadows_export_all_whatever_it_holds() {
        let found = traced(&[
            ("shared", SHARED),
            (
                "index",
                "export const label = 'plain'\n\
                 export * as labels from './shared'\n\
                 export * from './shared'\n",
            ),
            ("app", "import { label, labels, loud } from './index'\n"),
        ]);
        // The plain label and the namespace are the index's own, so only
        // the name `export *` passes on unshadowed is traced.
        let names: Vec<&String> = found["app"].keys().collect();
        assert_eq!(names, ["loud"]);
    }

    #[test]
    fn only_a_const_bound_to_an_mf2_tag_is_passed_on_as_a_declaration() {
        let found = linked_units(&[
            (
                "messages",
                "import { intent, mf2 } from 'fixture-authoring'\n\
                 export const odd = intent`Hi`\n\
                 export let changing = mf2`Hi`\n\
                 export var old = mf2`Old`\n",
            ),
            ("app", "import { odd, changing, old } from './messages'\n"),
        ]);
        assert!(!found.contains_key("app"), "{found:?}");
    }

    #[test]
    fn only_a_direct_intent_nodes_call_takes_an_object_as_its_mapping() {
        let found = linked_under(
            &nodes_profile(),
            &[
                ("elements", "export const elements = { link: () => a() }\n"),
                (
                    "help",
                    "import { intent } from 'fixture-authoring'\n\
                     import { intentNodes } from 'fixture-authoring/dom'\n\
                     import { elements } from './elements'\n\
                     intentNodes?.(help, elements)\n\
                     intent(help, elements)\n",
                ),
            ],
        );
        assert!(!found["help"].mappings["elements"].used);
        assert!(!found.contains_key("elements"), "{found:?}");
    }

    #[test]
    fn a_mapping_is_named_through_parentheses() {
        let found = linked_under(
            &nodes_profile(),
            &[
                ("elements", "export const elements = { link: () => a() }\n"),
                (
                    "help",
                    "import { intentNodes } from 'fixture-authoring/dom'\n\
                     import { elements } from './elements'\n\
                     intentNodes(help, (elements))\n",
                ),
            ],
        );
        assert!(found["help"].mappings["elements"].used);
    }

    /// A unit that declares one `mf2` message, `text`, as `name`.
    fn declaring(name: &str, text: &str) -> String {
        format!("import {{ mf2 }} from 'fixture-authoring'\nexport const {name} = mf2`{text}`\n")
    }

    #[test]
    fn export_all_that_passes_on_two_declarations_by_one_name_passes_on_neither() {
        let (x, y) = (declaring("msg", "X"), declaring("msg", "Y"));
        let found = linked_units(&[
            ("x", &x),
            ("y", &y),
            ("index", "export * from './x'\nexport * from './y'\n"),
            (
                "app",
                "import { msg } from './index'\nimport { msg as fromX } from './x'\n",
            ),
        ]);
        let names: Vec<&String> = found["app"].declarations.keys().collect();
        assert_eq!(names, ["fromX"]);
    }

    #[test]
    fn export_all_that_reaches_one_declaration_two_ways_passes_it_on() {
        let x = declaring("msg", "X");
        let found = linked_units(&[
            ("x", &x),
            ("y", "export * from './x'\n"),
            ("index", "export * from './x'\nexport * from './y'\n"),
            ("app", "import { msg } from './index'\n"),
        ]);
        let (start, end) = span(&x, "mf2`X`");
        assert_eq!(place(&found["app"].declarations["msg"]), ("x", start, end));
    }

    #[test]
    fn export_all_that_reaches_one_declaration_by_two_names_passes_it_on() {
        // `x` exports its declaration as `msg` and as `other`; `index`
        // reaches it through each.
        let x = format!("{}export {{ msg as other }}\n", declaring("msg", "X"));
        let found = linked_units(&[
            ("x", &x),
            ("y", "export { other as msg } from './x'\n"),
            ("z", "export * from './x'\n"),
            ("index", "export * from './y'\nexport * from './z'\n"),
            ("app", "import { msg } from './index'\n"),
        ]);
        let (start, end) = span(&x, "mf2`X`");
        assert_eq!(place(&found["app"].declarations["msg"]), ("x", start, end));
    }

    #[test]
    fn export_all_passes_on_no_default_to_trace_through() {
        let found = traced(&[
            ("shared", SHARED),
            ("index", "export * from './shared'\n"),
            (
                "app",
                "import show from './index'\nexport function shout() { return show() }\n",
            ),
            ("other", "import { shout } from './app'\n"),
        ]);
        assert!(!found.contains_key("other"), "{found:?}");
    }

    #[test]
    fn export_all_passes_on_no_default_declaration() {
        let found = linked_units(&[
            ("messages", MESSAGES),
            ("index", "export * from './messages'\n"),
            ("app", "import welcome, { greeting } from './index'\n"),
        ]);
        let names: Vec<&String> = found["app"].declarations.keys().collect();
        assert_eq!(names, ["greeting"]);
    }

    #[test]
    fn units_whose_export_all_forms_a_cycle_over_one_name_settle() {
        // Each of a, b, and c passes on the next with `export *`, and a unit
        // that declares `msg` of its own, so `msg` is ambiguous in each.
        let (d, e, f) = (
            declaring("msg", "D"),
            declaring("msg", "E"),
            declaring("msg", "F"),
        );
        let found = linked_units(&[
            (
                "a",
                "export * from './b'\nexport * from './d'\nexport const ok = 1\n",
            ),
            ("b", "export * from './c'\nexport * from './e'\n"),
            ("c", "export * from './a'\nexport * from './f'\n"),
            ("d", &d),
            ("e", &e),
            ("f", &f),
            (
                "app",
                "import { ok, msg } from './a'\nimport { msg as own } from './d'\n",
            ),
        ]);
        let names: Vec<&String> = found["app"].declarations.keys().collect();
        assert_eq!(names, ["own"]);
    }

    #[test]
    fn a_const_that_renames_an_imported_object_passes_it_on() {
        const ELEMENTS: &str = "export const elements = { link: () => a() }\n";
        let found = linked_under(
            &nodes_profile(),
            &[
                ("elements", ELEMENTS),
                (
                    "middle",
                    "import { elements } from './elements'\n\
                     export const alias = elements\n\
                     export const again = alias\n",
                ),
                (
                    "help",
                    "import { intentNodes } from 'fixture-authoring/dom'\n\
                     import { alias, again } from './middle'\n\
                     intentNodes(help, alias)\n",
                ),
            ],
        );
        let (start, end) = span(ELEMENTS, "{ link: () => a() }");
        for name in ["alias", "again"] {
            let mapping = &found["help"].mappings[name];
            assert_eq!(mapping.unit, "elements");
            assert_eq!(mapping.object, (start as u32, end as u32));
            assert!(mapping.used);
        }
        assert_eq!(
            found["elements"].used_objects,
            BTreeSet::from([(start as u32, end as u32)])
        );
    }

    #[test]
    fn each_unit_learns_which_shared_objects_an_assembling_use_takes() {
        const ELEMENTS: &str = "export const elements = { link: () => a() }\n\
                                export const unused = { em: () => b() }\n";
        let found = linked_under(
            &nodes_profile(),
            &[
                ("elements", ELEMENTS),
                (
                    "help",
                    "import { intentNodes } from 'fixture-authoring/dom'\n\
                 import { elements, unused } from './elements'\n\
                 const shared = elements\n\
                 intentNodes(help, shared)\n",
                ),
                ("other", "import { elements } from './elements'\n"),
            ],
        );
        let (start, end) = span(ELEMENTS, "{ link: () => a() }");
        assert_eq!(
            found["elements"].used_objects,
            BTreeSet::from([(start as u32, end as u32)])
        );
        assert!(found["help"].mappings["elements"].used);
        assert!(!found["help"].mappings["unused"].used);
        // A unit that only imports the object learns that another uses it.
        assert!(found["other"].mappings["elements"].used);
        assert!(found["help"].used_objects.is_empty());
    }

    #[test]
    fn an_import_the_caller_does_not_resolve_is_not_traced() {
        let found = traced(&[
            ("shared", SHARED),
            ("app", "import { label } from 'shared'\n"),
        ]);
        assert!(!found.contains_key("app"));
    }
}
